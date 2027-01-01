//! Check the common native deferred award writer on the selected child.
//! No Court profile is inferred from a queue. All input is the supplied
//! journal; no permanent marker scan is needed in the normal block fold.
use super::*;
use crate::{
    palw_bond_budget_v1::{
        PALW_BUDGET_TABLE_MATERIAL_INCOME_V1 as MATERIAL, PALW_BUDGET_TABLE_REPORTER_INCOME_V1 as WINNERS, PalwMaterialIncomeV1,
        PalwReporterIncomeBindingV1 as Binding,
    },
    palw_state_v2::PALW_V2_MAX_PAYOUTS_PER_BLOCK,
    palw_state_v2::palw_bond_budget_fold_v1::legacy_queue_liability_id_v1,
};

pub(in crate::palw_state_v2) fn check_reporter_tick(state: &State, now: u64, entries: &[Entry], params: &Params) -> io::Result<()> {
    if !params.reporter_income_active_at(now) {
        return Ok(());
    }
    let window = params.bond_budget().ok_or_else(invalid)?.policy.window_daa;
    // The queue prefix is bounded by the coinbase format. Do not index
    // historical receipts, or search by recipient/amount across contracts.
    let mut drained = [None; PALW_V2_MAX_PAYOUTS_PER_BLOCK];
    let mut count = 0;
    let mut waiting = None;
    let fenced = params.settlement_once_active_at(now);
    for (i, e) in entries.iter().enumerate() {
        if let Entry::Payout { key, old: Some(p), new: None } = e {
            if p.amount > 0 {
                *drained.get_mut(count).ok_or_else(invalid)? = Some((*key, p));
                count += 1;
            }
            continue;
        }
        if fenced && let Entry::KernelRouteRow { table: ONCE, key, old, new } = e {
            if let Some(bytes) = old
                && borsh::from_slice::<Marker>(bytes)?.obligation.leg == Leg::ReporterAwardTranche
            {
                return Err(invalid());
            }
            if let Some(bytes) = new {
                let marker: Marker = borsh::from_slice(bytes)?;
                if marker.obligation.leg == Leg::ReporterAwardTranche {
                    // Check the reverse direction too. No detached seal
                    // may outlive or precede its own funded advance.
                    if waiting.take() != Some(marker.obligation)
                        || old.is_some()
                        || key.as_slice() != marker.obligation.id_v1().as_slice()
                        || state.kernel_route.as_ref().and_then(|r| r.aux.get(&(ONCE, key.clone()))) != Some(bytes)
                    {
                        return Err(invalid());
                    }
                }
            }
            continue;
        }
        if let Entry::BondBudgetRow { table: WINNERS, key, old, new: Some(bytes) } = e {
            let paid: Binding = borsh::from_slice(bytes)?;
            // A legacy queue can already have drained on the migration
            // block. Its historical quarantine has no queue or payee.
            if let Some(at) = paid.paid_daa {
                let queue = paid.queue.ok_or_else(invalid)?;
                let id = legacy_queue_liability_id_v1(queue);
                let original = old.as_deref().map(borsh::from_slice::<Binding>).transpose()?;
                if at != now
                    || paid.accepted_daa > at
                    || paid.recipient.is_some()
                    || key.as_slice() != id.as_byte_slice()
                    || original.map_or(paid.accepted_daa != now, |row| row != (Binding { paid_daa: None, ..paid }))
                    || !drained[..count]
                        .iter()
                        .flatten()
                        .any(|(k, p)| *k == queue && p.payload == paid.payload && p.amount >= paid.maximum)
                    || state.bond_budget().and_then(|b| b.reporter_income.get(&id)) != Some(&paid)
                {
                    return Err(invalid());
                }
            }
            continue;
        }
        let Entry::BondBudgetRow { table: CLAIMS, key, old: Some(bytes), new } = e else { continue };
        let before: Debt = borsh::from_slice(bytes)?;
        match before.origin {
            Origin::DeferredReporterIncome => {
                let award = Hash64::from_bytes(key.as_slice().try_into().map_err(|_| invalid())?);
                let book = state.bond_budget().ok_or_else(invalid)?;
                let binding = book.reporter_income.get(&award).ok_or_else(invalid)?;
                let after = *book.claims.get(&award).ok_or_else(invalid)?;
                basis::check_debt(&after, binding.maximum)?;
                if binding.recipient != Some(after.bond)
                    || binding.awarded_daa != Some(after.accepted_daa)
                    || binding.accepted_daa > after.accepted_daa
                    || after.accepted_daa > now
                    || borsh::from_slice::<Debt>(new.as_deref().ok_or_else(invalid)?)? != after
                {
                    return Err(invalid());
                }
                let tranche = Tranche::from_progress(award, binding.payload, before, after)?;
                let run = &entries[i + 1..];
                tranche.check_creation(run, now, window, fenced)?;
                if fenced
                    && waiting
                        .replace(Obligation::with_party(Leg::ReporterAwardTranche, award.as_bytes(), [0; 64], tranche.offset))
                        .is_some()
                {
                    return Err(invalid());
                }
                let held = tranche.receipt(now, now.checked_add(window).ok_or_else(invalid)?, true);
                if state.pending_payout(&tranche.queue) != Some(&tranche.credit) || book.claims.get(&tranche.income) != Some(&held) {
                    return Err(invalid());
                }
                // A historical conviction without a claim may have no
                // material subject. Transfer only an existing one.
                let pending = material_pending_id_v1(award);
                if params.material_income_active_at(now)
                    && (book.material_income.contains_key(&pending)
                        || book.material_income.contains_key(&material_queue_receipt_id_v1(award, tranche.income, now))
                        || matches!(run.get(3), Some(Entry::BondBudgetRow { table: MATERIAL, .. })))
                {
                    // Preserve the exact old root. Imported legacy holds can
                    // be unattributed; this transfer cannot assign a claim.
                    let Some(Entry::BondBudgetRow { table: MATERIAL, old: Some(old), .. }) = run.get(3) else { return Err(invalid()) };
                    let root = borsh::from_slice::<PalwMaterialIncomeV1>(old)?.root;
                    if book.material_income.get(&pending).copied() != material::pending(root, award, after)? {
                        return Err(invalid());
                    }
                    tranche.check_material(run, root, after, state, now, material::Stage::Queued)?;
                }
            }
            Origin::NativeIncomeQueued if before.live => {
                // The shared queue can coalesce income or be credited anew
                // later. Only the live -> paid write consumes this key.
                let after: Debt = borsh::from_slice(new.as_deref().ok_or_else(invalid)?)?;
                if after.live {
                    continue;
                }
                let id = Hash64::from_bytes(key.as_slice().try_into().map_err(|_| invalid())?);
                if after != (Debt { live: false, ..before })
                    || !before.in_window
                    || before.open
                    || before.reuse_not_before < now.checked_add(window).ok_or_else(invalid)?
                    || before.accepted_daa > now
                    || !drained[..count].iter().flatten().any(|(q, _)| native_queued_income_id_v1(*q, &before.bond) == id)
                {
                    return Err(invalid());
                }
            }
            _ => {}
        }
    }
    if waiting.is_some() {
        return Err(invalid());
    }
    Ok(())
}
