//! The material-income fence is independent of the settlement marker.
//! A post-fence Court award binds the original Claim, not its payee's
//! pooled balance. Follow its existing budget writes without a second
//! durable index or a new right to spend.
use super::*;
use crate::palw_bond_budget_v1::{
    PALW_BUDGET_TABLE_MATERIAL_INCOME_V1 as MATERIAL, PalwMaterialIncomeV1 as Hold, PalwMaterialPaymentV1 as Payment,
    material_pending_id_v1,
};

fn pending(root: Option<Hash64>, award: Hash64, debt: Debt) -> io::Result<Option<Hold>> {
    let amount = debt.reserved.reward_sompi.checked_sub(debt.consumed.reward_sompi).ok_or_else(invalid)?;
    Ok((amount > 0).then_some(Hold { root, accepted_daa: debt.accepted_daa, amount, payment: Payment::Pending { income: award } }))
}

fn write(entry: Option<&Entry>, id: Hash64, before: Option<Hold>, after: Option<Hold>) -> io::Result<()> {
    let Some(Entry::BondBudgetRow { table: MATERIAL, key, old, new }) = entry else { return Err(invalid()) };
    if key.as_slice() != id.as_byte_slice()
        || old.as_deref().map(borsh::from_slice::<Hold>).transpose()? != before
        || new.as_deref().map(borsh::from_slice::<Hold>).transpose()? != after
    {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn grant(run: &[Entry], claim: Hash64, award: Hash64, debt: Debt) -> io::Result<()> {
    let id = material_pending_id_v1(award);
    write(run.first(), id, None, pending(Some(claim), award, debt)?)?;
    if run
        .iter()
        .skip(1)
        .any(|e| matches!(e, Entry::BondBudgetRow { table: MATERIAL, key, .. } if key.as_slice() == id.as_byte_slice()))
    {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn current(tip: &State, claim: Hash64, award: Hash64, debt: Debt) -> io::Result<()> {
    let book = tip.bond_budget().ok_or_else(invalid)?;
    if book.material_income.get(&material_pending_id_v1(award)).copied() != pending(Some(claim), award, debt)? {
        return Err(invalid());
    }
    Ok(())
}

// Only for the original v3 activation edge. The native migration first
// stages every outstanding income without a root, then authenticates
// named, awarded reporter balances through their consumed verdicts.
// A legacy payout queue has no such subject and cannot replace either row.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Import {
    Absent,
    Staged,
    Bound,
}

impl Trace {
    pub(super) fn check_import(&mut self, entries: &[Entry], params: &Params) -> io::Result<()> {
        // The migration precedes new grants and tranche redemptions.
        // One scan of this tick, with no replay per reporter or new index.
        for entry in entries {
            if let Entry::BondBudgetRow { table: CLAIMS, key, .. } = entry {
                let id = Hash64::from_bytes(key.as_slice().try_into().map_err(|_| invalid())?);
                if self.awards.contains_key(&id) {
                    break;
                }
            }
            let Entry::BondBudgetRow { table: MATERIAL, new: Some(new), .. } = entry else { continue };
            let row: Hold = borsh::from_slice(new)?;
            let Payment::Pending { income } = row.payment else { continue };
            let Some(Held(a, _)) = self.awards.get_mut(&income) else { continue };
            let debt = a.next.ok_or_else(invalid)?;
            let id = material_pending_id_v1(income);
            let stage = pending(None, income, debt)?.ok_or_else(invalid)?;
            a.import = match a.import {
                Import::Absent => {
                    write(Some(entry), id, None, Some(stage))?;
                    Import::Staged
                }
                Import::Staged => {
                    write(Some(entry), id, Some(stage), Some(Hold { root: Some(a.claim), ..stage }))?;
                    Import::Bound
                }
                Import::Bound => return Err(invalid()),
            };
        }
        for Held(a, _) in self.awards.values() {
            let Some(debt) = a.next else { continue };
            let remaining = debt.reserved.reward_sompi.checked_sub(debt.consumed.reward_sompi).ok_or_else(invalid)?;
            let expected = if remaining == 0 { Import::Absent } else { Import::Bound };
            if params.material_income_active_at(debt.accepted_daa) || a.import != expected {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Receipt {
    id: Hash64,
    row: Hold,
}

impl Receipt {
    // Only remember a complete change of clock on the physical drain.
    // Other income kinds can share this bond and are ignored here.
    pub(super) fn payment(entry: Option<&Entry>, income: Hash64, now: u64, end: u64) -> Option<Self> {
        let Entry::BondBudgetRow { table: MATERIAL, key, old: Some(old), new: Some(new) } = entry? else { return None };
        let mut row: Hold = borsh::from_slice(old).ok()?;
        let Payment::Queued { income: Some(id), queue: None, queued_daa, paid_daa: None, release_daa: None } = row.payment else {
            return None;
        };
        row.payment = Payment::Queued { income: Some(id), queue: None, queued_daa, paid_daa: Some(now), release_daa: Some(end) };
        (income == id && borsh::from_slice::<Hold>(new).ok() == Some(row))
            .then_some(Self { id: Hash64::from_bytes(key.as_slice().try_into().ok()?), row })
    }

    pub(super) fn expiration(entry: &Entry) -> Option<(Hash64, Self)> {
        let Entry::BondBudgetRow { table: MATERIAL, key, old: Some(old), new: None } = entry else { return None };
        let row: Hold = borsh::from_slice(old).ok()?;
        let Payment::Queued { income: Some(id), paid_daa: Some(_), .. } = row.payment else { return None };
        Some((id, Self { id: Hash64::from_bytes(key.as_slice().try_into().ok()?), row }))
    }
}

// Other income kinds on the same bond may have coalesced several
// material subjects. Only a tracked Court tranche requires uniqueness.
#[derive(Clone, Copy)]
pub(super) enum Expiry {
    Missing,
    One(Receipt),
    Multiple,
}

pub(super) enum Stage {
    Queued,
    Paid(Receipt),
    Expired(Receipt),
}

impl Tranche {
    pub(super) fn check_material(
        &self,
        run: &[Entry],
        claim: Hash64,
        next: Debt,
        tip: &State,
        now: u64,
        stage: Stage,
    ) -> io::Result<()> {
        let root = Some(claim);
        let mut previous = next;
        previous.consumed.reward_sompi = self.offset;
        let before = pending(root, self.award, previous)?;
        let after = pending(root, self.award, next)?;
        let id = material_queue_receipt_id_v1(self.award, self.income, now);
        let row = Hold {
            root,
            amount: self.credit.amount,
            accepted_daa: next.accepted_daa,
            payment: Payment::Queued { income: Some(self.income), queue: None, queued_daa: now, paid_daa: None, release_daa: None },
        };
        // The native tick writes income, release and bond, then transfers
        // this exact share from the pending subject to its own queue id.
        write(run.get(3), material_pending_id_v1(self.award), before, after)?;
        write(run.get(4), id, None, Some(row))?;
        let active = tip.bond_budget().ok_or_else(invalid)?.material_income.get(&id).copied();
        match (stage, active) {
            (Stage::Queued, Some(live)) if live == row => Ok(()),
            (Stage::Paid(r), Some(live)) if r.id == id && r.row == live && r.matches(row) => Ok(()),
            (Stage::Expired(r), None) if r.id == id && r.matches(row) => Ok(()),
            _ => Err(invalid()),
        }
    }
}

impl Receipt {
    fn matches(self, queued: Hold) -> bool {
        let Payment::Queued { income, queue, queued_daa, .. } = self.row.payment else { return false };
        let payment = Payment::Queued { income, queue, queued_daa, paid_daa: None, release_daa: None };
        Hold { payment, ..self.row } == queued
    }
}
