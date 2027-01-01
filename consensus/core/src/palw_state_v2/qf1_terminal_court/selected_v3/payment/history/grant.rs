//! The native finder paths (priority and reveal) stage the funded debt,
//! mark the already selected winner, optionally bind the material hold,
//! then append ReporterAwarded. Reopen that operation at its decision.
use super::*;
use crate::{
    palw_bond_budget_v1::{PALW_BUDGET_TABLE_REPORTER_INCOME_V1 as WINNERS, PalwReporterIncomeBindingV1 as Binding},
    palw_vesting_v1::PalwVestingNoteV1 as Note,
};

pub(in super::super::super) fn selected(
    state: &State,
    offence: Hash64,
    point: &Point,
    entries: &[Entry],
    note: usize,
) -> io::Result<()> {
    let award = native_reporter_binding_id_v1(offence);
    let Some(book) = state.bond_budget().filter(|b| b.claims.contains_key(&award)) else {
        return Ok(()); // pre-fence one-shot right
    };
    let verdict = state.consumed_offence(&offence).ok_or_else(invalid)?;
    let binding = book.reporter_income.get(&award).ok_or_else(invalid)?;
    let rooted = book.header.version >= PALW_BOND_BUDGET_STATE_VERSION_V3;
    let i = note.checked_sub(if rooted { 3 } else { 2 }).ok_or_else(invalid)?;
    let mut debt = *book.claims.get(&award).ok_or_else(invalid)?;
    // The actual final state can already include a first redemption.
    debt.consumed = Vector::ZERO;
    if debt.accepted_daa != point.daa_score || binding.accepted_daa != verdict.accepted_daa {
        return Err(invalid());
    }
    let marked = state
        .kernel_route
        .as_ref()
        .ok_or_else(invalid)?
        .aux
        .contains_key(&(ONCE, Obligation::of(Leg::ReporterAward, offence.as_bytes()).id_v1().to_vec()));
    check(&entries[..=note], i, offence, binding.payload, verdict.accepted_daa, debt, rooted.then_some(verdict.claim_id), marked)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn check(
    entries: &[Entry],
    i: usize,
    offence: Hash64,
    payee: Hash64,
    accepted: u64,
    debt: Debt,
    root: Option<Hash64>,
    fenced: bool,
) -> io::Result<()> {
    let award = native_reporter_binding_id_v1(offence);
    let now = debt.accepted_daa;
    let amount = debt.reserved.reward_sompi;
    let winner = Binding {
        recipient: Some(debt.bond),
        payload: payee,
        maximum: amount,
        accepted_daa: accepted,
        awarded_daa: None,
        queue: None,
        paid_daa: None,
        historical_boundary: None,
    };
    let Some(Entry::BondBudgetRow { table: CLAIMS, key, old: None, new: Some(new) }) = entries.get(i) else {
        return Err(invalid());
    };
    if key.as_slice() != award.as_byte_slice()
        || accepted > now
        || debt.consumed != Vector::ZERO
        || borsh::from_slice::<Debt>(new)? != debt
    {
        return Err(invalid());
    }
    let Some(Entry::BondBudgetRow { table: WINNERS, key, old: Some(old), new: Some(new) }) = entries.get(i + 1) else {
        return Err(invalid());
    };
    if key.as_slice() != award.as_byte_slice()
        || borsh::from_slice::<Binding>(old)? != winner
        || borsh::from_slice::<Binding>(new)? != (Binding { awarded_daa: Some(now), ..winner })
    {
        return Err(invalid());
    }
    if let Some(claim) = root {
        material::grant(&entries[i + 2..], claim, award, debt)?;
    }
    if !matches!(entries.get(i+2+usize::from(root.is_some())), Some(Entry::VestingNote(Note::ReporterAwarded {
        offence_id, reporter, payload, sompi,
    })) if (*offence_id, *reporter, *payload, *sompi) == (offence, debt.bond, payee, amount))
    {
        return Err(invalid());
    }

    // Claim-local material lineage may precede the budget journal. Stay
    // within the same operation and use the award fence, not the tip.
    let obligation = Obligation::of(Leg::ReporterAward, offence.as_bytes());
    let id = obligation.id_v1();
    let mut seen = false;
    for row in entries[..i].iter().rev() {
        if matches!(row, Entry::BondBudgetRow { .. } | Entry::VestingNote(_)) {
            break;
        }
        let Entry::KernelRouteRow { table, key, old, new } = row else { continue };
        if *table != ONCE || key.as_slice() != id.as_slice() {
            continue;
        }
        let m: Marker = borsh::from_slice(new.as_deref().ok_or_else(invalid)?)?;
        m.validate_v1(key).map_err(|_| invalid())?;
        if seen
            || old.is_some()
            || m.obligation != obligation
            || m.consumer != Consumer::ReporterReveal
            || m.amount != amount
            || m.debit != (Debit::Held { amount })
            || m.settled_daa != now
        {
            return Err(invalid());
        }
        seen = true;
    }
    if seen != fenced {
        return Err(invalid());
    }
    Ok(())
}
