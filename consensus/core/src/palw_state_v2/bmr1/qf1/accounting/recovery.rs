//! Reopen individual CCU collections at their actual journal position.
//! Use the selected child on attach and detach. Historical aggregate Court
//! verdicts do not have a BMR1 collection and retain their own settlement.
use super::*;
use crate::{
    palw_minimal_review_v1::court::WorkFaultActorV1 as Actor,
    palw_state_v2::{PalwDeltaEntryV2 as Entry, qf1_terminal_court::selected_v3 as journal},
    palw_vesting_v1::{PalwVestingLegKindV1 as Leg, PalwVestingNoteV1 as Note, PalwVestingSourceV1 as CashSource},
};
use std::io;

fn totals(entry: Option<&Entry>, r: RecoveryReceipt, opening: bool) -> Checked<()> {
    let Some(Entry::KernelRouteRow { table: TABLE, key, old, new: Some(raw) }) = entry else { return Err(INVALID) };
    if *key != row(TOTALS, &[]) {
        return Err(INVALID);
    }
    let mut expected = old.as_deref().map(borsh::from_slice::<SupplyTotals>).transpose().map_err(|_| INVALID)?.unwrap_or_default();
    let reserve = u128::from(r.finder_reserve);
    if opening {
        expected.recovered = expected.recovered.checked_add(r.principal_debit.into()).ok_or(INVALID)?;
        expected.finder_reserved = expected.finder_reserved.checked_add(reserve).ok_or(INVALID)?;
        expected.court_burn = expected.court_burn.checked_add(r.initial_burn.into()).ok_or(INVALID)?;
    } else {
        expected.finder_reserved = expected.finder_reserved.checked_sub(reserve).ok_or(INVALID)?;
        expected.finder_awarded = expected.finder_awarded.checked_add(r.awarded.into()).ok_or(INVALID)?;
        expected.court_burn = expected.court_burn.checked_add(r.terminal_burn.into()).ok_or(INVALID)?;
    }
    if borsh::from_slice::<SupplyTotals>(raw).map_err(|_| INVALID)? != expected {
        return Err(INVALID);
    }
    Ok(())
}

fn physical(r: RecoveryReceipt, actor: Actor, owner: Hash64, model: Hash64, before: &[Entry]) -> Checked<()> {
    // A previously retired mining lot may have no collectible principal.
    if r.principal_debit == 0 {
        return Ok(());
    }
    let rows = &before[before.len().checked_sub(4).ok_or(INVALID)?..];
    journal::check_journal_debit((r.funding, r.lot, r.opening_sequence), owner, r.principal_debit, rows, |lot| {
        if !lot.held || lot.model != model || lot.remaining > r.cap {
            return Err(io::ErrorKind::InvalidData.into());
        }
        match (actor, lot.purpose) {
            (Actor::Miner, Purpose::Mining) => Ok(balance_key(r.funding)),
            (Actor::G14, Purpose::Panel) | (Actor::GateC, Purpose::GateC)
                if lot.remaining == r.cap && lot.sequence == 0 && lot.liability_until.is_none() =>
            {
                Ok(panel_v2::balance_key(r.funding))
            }
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    })
    .map_err(|_| INVALID)
}

fn opened(
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    entries: &[Entry],
    i: usize,
    id: Hash64,
    r: RecoveryReceipt,
) -> Checked<()> {
    let at = i.checked_sub(1).ok_or(INVALID)?;
    let Entry::ConsumedOffence { key, old: None, new: Some(mark) } = &entries[at] else { return Err(INVALID) };
    let original = state.gc2_original_source(r.claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
    if *key != id
        || mark.execution_root != original.work.execution_anchor
        || mark.kind != PalwOffenceKindV1::CourtConviction
        || mark.claim_id != r.claim
        || mark.accused != r.funding.0
        || mark.amount != r.cap
        || mark.collected != r.principal_debit
        || mark.accepted_daa != point.daa_score
        || r.filing_daa != point.daa_score
        || r.decision != point.block
        || r.evidence_case != r.decision
        || r.remaining_reserve() != Some(r.finder_reserve)
    {
        return Err(INVALID);
    }
    let (actor, decision, evidence) =
        state.minimal_work_debit_actor(r.claim, |actor| minimal_work_offence_id(actor) == id).map_err(|_| INVALID)?;
    if point != decision
        || evidence != r.evidence
        || actor.fault != r.case
        || actor.responsibility_source != r.funding
        || actor.liability_lot != r.lot
    {
        return Err(INVALID);
    }
    // Reopen the frozen role price and the retained lot even on a zero
    // collection or after release. Neither needs the current seat holder.
    check_minimal_work_recovery(state, &actor, &r)?;
    let lot = state.bmr1_lot_checked_v1(r.funding, r.lot)?.ok_or(INVALID)?;
    physical(r, actor.actor, actor.operator, lot.model, &entries[..at])?;
    // A zero debit may elide a no-op totals write. It never creates a reward.
    if r.principal_debit > 0 {
        totals(entries.get(i + 1), r, true)?;
    }
    if r.finder_reserve > 0
        && !matches!(entries.get(i + 2), Some(Entry::RewardPending { key, old: None, new: Some(p) })
            if *key == id && p.best.is_none())
    {
        return Err(INVALID);
    }
    Ok(())
}

fn selected(state: &PalwChainStateV2, id: Hash64) -> io::Result<Option<(RecoveryReceipt, Option<PalwBondKeyV2>)>> {
    let Some(v) = state.consumed_offence(&id).filter(|v| v.kind == PalwOffenceKindV1::CourtConviction) else { return Ok(None) };
    let Some(route) = state.kernel_route.as_ref() else { return Ok(None) };
    let Some(r) = recovery_from_route(route, id)? else { return Ok(None) };
    if v.claim_id != r.claim
        || v.accepted_daa != r.filing_daa
        || v.collected != r.principal_debit
        || v.amount != r.cap
        || v.accused != r.funding.0
        || r.decision != r.evidence_case
        || split_from_route(route, r.claim)?.reserve(r.principal_debit.into()) != u128::from(r.finder_reserve)
        || r.remaining_reserve().is_none()
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let reporter =
        state.bond_budget().and_then(|b| b.reporter_income.get(&native_reporter_binding_id_v1(id))).and_then(|b| b.recipient);
    Ok(Some((r, reporter)))
}

// A pre-fence conviction keeps a one-shot award through migration.
// Step 3d queues its sole leg, removes the vested row, then records the
// movement. A drain here could only consume a prior block's queue.
fn one_shot(
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    entries: &[Entry],
    i: usize,
    id: Hash64,
    r: RecoveryReceipt,
    params: &PalwStateParamsV2,
) -> Checked<()> {
    let queue = palw_reporter_payout_key_v1(&id);
    let credit = PalwPayoutV2 { payload: r.finder_output.ok_or(INVALID)?, amount: r.awarded };
    if params.reporter_income_active_at(r.filing_daa)
        || point.daa_score <= r.filing_daa.checked_add(params.window_receipt()).ok_or(INVALID)?
        || params.reporter_income_active_at(point.daa_score) && state.qf1_reporter_income(id).is_none()
    {
        return Err(INVALID);
    }
    check_disbursement(state, id, r.awarded, r.finder_output, None)?;
    match &entries[i] {
        Entry::ReporterReward { old: None, new: Some(p), .. } => {
            if *p != credit
                || !matches!(
                    entries.get(i + 1),
                    Some(Entry::VestingNote(Note::ReporterAwarded { offence_id, .. })) if *offence_id == id
                )
                || state.reporter_reward(&id).or_else(|| state.pending_payout(&queue)) != Some(&credit)
            {
                return Err(INVALID);
            }
        }
        Entry::ReporterReward { old: Some(p), new: None, .. } => {
            let Some(Entry::Payout { key, old: None, new: Some(queued) }) = i.checked_sub(1).and_then(|j| entries.get(j)) else {
                return Err(INVALID);
            };
            let Some(Entry::VestingNote(Note::Moved { source: CashSource::Reporter { offence_id }, legs })) = entries.get(i + 1)
            else {
                return Err(INVALID);
            };
            let [leg] = legs.as_slice() else { return Err(INVALID) };
            if *p != credit
                || *key != queue
                || *queued != credit
                || *offence_id != id
                || leg.kind != Leg::Reporter
                || leg.payee_bond.is_some()
                || leg.payload != credit.payload
                || leg.amount != credit.amount
                || leg.queue_key != Some(queue)
                || state.reporter_reward(&id).is_some()
                || state.pending_payout(&queue) != Some(&credit)
            {
                return Err(INVALID);
            }
        }
        Entry::VestingNote(Note::Moved { .. })
            if matches!(
                i.checked_sub(1).and_then(|j| entries.get(j)),
                Some(Entry::ReporterReward { key, old: Some(_), new: None }) if *key == id
            ) =>
        {
            ()
        }
        _ => return Err(INVALID),
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn check_recovery_entries(
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    entries: &[Entry],
    params: &PalwStateParamsV2,
) -> Checked<()> {
    journal::check_reporter_tick(state, point.daa_score, entries, params).map_err(|_| INVALID)?;
    let mut touched = false;
    for (i, e) in entries.iter().enumerate() {
        work_filing::check_selected(state, point, e)?;
        let id = match e {
            Entry::KernelRouteRow { table: TABLE, key, .. }
                if key.strip_prefix(PREFIX).is_some_and(|k| k.first() == Some(&COLLECTION)) =>
            {
                Hash64::from_bytes(key[PREFIX.len() + 1..].try_into().map_err(|_| INVALID)?)
            }
            Entry::RewardPending { key, .. } | Entry::ConsumedOffence { key, .. } => *key,
            Entry::ReporterReward { key, .. } => *key,
            Entry::VestingNote(
                Note::ReporterAwarded { offence_id, .. } | Note::Moved { source: CashSource::Reporter { offence_id }, .. },
            ) => *offence_id,
            _ => continue,
        };
        let Some((r, reporter)) = selected(state, id).map_err(|_| INVALID)? else {
            // Deleting a collection must not turn an individual conviction
            // into a historical aggregate verdict on the selected child.
            if matches!(e, Entry::KernelRouteRow { old: Some(_), .. })
                && state.consumed_offence(&id).is_some_and(|v| v.kind == PalwOffenceKindV1::CourtConviction)
            {
                return Err(INVALID);
            }
            continue;
        };
        touched = true;
        match e {
            Entry::ConsumedOffence { old: None, new: Some(_), .. } => {
                if !matches!(entries.get(i + 1), Some(Entry::KernelRouteRow { table: TABLE, key, old: None, new: Some(_) })
                    if *key == recovery_key(id))
                {
                    return Err(INVALID);
                }
            }
            Entry::KernelRouteRow { table: TABLE, old, new: Some(raw), .. } => {
                if borsh::from_slice::<RecoveryReceipt>(raw).map_err(|_| INVALID)? != r {
                    return Err(INVALID);
                }
                if claim_split(state, r.claim)? == CourtSplit::Finder40 {
                    work_filing::check_receipt(state, r)?;
                }
                if old.is_none() {
                    opened(state, point, entries, i, id, r)?;
                } else {
                    // This collector never pays an immediate priority award.
                    if point.daa_score <= r.filing_daa.checked_add(params.window_receipt()).ok_or(INVALID)? {
                        return Err(INVALID);
                    }
                    totals(i.checked_sub(1).and_then(|j| entries.get(j)), r, false)?;
                    check_disbursement(state, id, r.awarded, r.finder_output, reporter)?;
                }
            }
            Entry::RewardPending { old, new, .. } => {
                let until = r.filing_daa.checked_add(params.window_receipt()).ok_or(INVALID)?;
                if old.iter().chain(new.iter()).any(|p| {
                    p.reveal_until != until || !p.accepts_reveals() || p.amount != r.finder_reserve || p.evidence_id != r.evidence
                }) || new.is_none() && old.is_none()
                {
                    return Err(INVALID);
                }
                if let Some(winner) = old.and_then(|p| p.best)
                    && new.is_none()
                    && params.reporter_income_active_at(point.daa_score)
                    && reporter != Some(winner.reporter)
                {
                    return Err(INVALID);
                }
            }
            Entry::ReporterReward { .. } | Entry::VestingNote(Note::Moved { source: CashSource::Reporter { .. }, .. }) => {
                one_shot(state, point, entries, i, id, r, params)?;
            }
            Entry::VestingNote(Note::ReporterAwarded { payload, sompi, .. }) => {
                // The original acceptance fence selects the funded debt.
                // Older rights, including those migrated during the window,
                // issue their one-shot cash immediately before the note.
                let award = native_reporter_binding_id_v1(id);
                let deferred = state.bond_budget().is_some_and(|b| b.claims.contains_key(&award));
                if deferred != params.reporter_income_active_at(r.filing_daa) {
                    return Err(INVALID);
                }
                if !deferred
                    && !matches!(i.checked_sub(1).and_then(|j| entries.get(j)),
                        Some(Entry::ReporterReward { key, old: None, new: Some(cash) })
                        if *key == id && cash.amount == *sompi && cash.payload == *payload)
                {
                    return Err(INVALID);
                }
            }
            _ => return Err(INVALID),
        }
    }
    if touched {
        journal::check_reporter_journal(state, entries, &point, |id| selected(state, id)).map_err(|_| INVALID)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update<T: BorshSerialize>(key: Vec<u8>, old: T, new: T) -> Entry {
        Entry::KernelRouteRow { table: TABLE, key, old: Some(borsh::to_vec(&old).unwrap()), new: Some(borsh::to_vec(&new).unwrap()) }
    }

    #[test]
    fn individual_review_debit_keeps_other_lots_and_the_correct_role_balance() {
        let h = Hash64::from_u64_word;
        let funding = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(1), 0));
        let owner = h(2);
        let model = h(3);
        let before = PalwBondStateV2 {
            pubkey: vec![1],
            operator_id: owner,
            collateral: 130,
            slashed: 5,
            status: PalwBondStatusV2::Active,
            registered_daa: 1,
            payout_payload: owner,
            capable_classes: Default::default(),
        };
        let after = PalwBondStateV2 { collateral: 70, slashed: 65, ..before.clone() };
        let source = Source { funding, owner, reserved: 130, sequence: 2 };
        let lot = Lot {
            funding,
            owner,
            index: 2,
            model,
            purpose: Purpose::Panel,
            remaining: 100,
            liability_until: None,
            held: true,
            sequence: 0,
        };
        let r = RecoveryReceipt {
            claim: h(7),
            decision: h(8),
            case: h(9),
            evidence_case: h(8),
            evidence: h(10),
            funding,
            lot: 2,
            opening_sequence: 0,
            cap: 100,
            principal_debit: 60,
            finder_reserve: 29,
            initial_burn: 31,
            filing_daa: 20,
            finder_output: None,
            awarded: 0,
            terminal_burn: 0,
        };
        let mut entries = vec![
            Entry::Bond { key: funding, old: Some(before), new: Some(after) },
            update(source_key(funding), source, Source { reserved: 70, ..source }),
            update(lot_key(funding, 2), lot, Lot { remaining: 40, sequence: 1, ..lot }),
            update(panel_v2::balance_key(funding), 100u64, 40u64),
        ];
        let check = |rows: &[Entry]| physical(r, Actor::G14, owner, model, rows);
        check(&entries).unwrap();
        assert!(check(&entries[1..]).is_err());
        assert!(physical(r, Actor::GateC, owner, model, &entries).is_err());
        assert!(physical(r, Actor::G14, owner, h(4), &entries).is_err());
        entries[3] = update(balance_key(funding), 100u64, 40u64);
        assert!(check(&entries).is_err());
        entries[3] = update(panel_v2::balance_key(funding), 100u64, 40u64);
        entries[1] = update(source_key(funding), source, Source { reserved: 40, ..source });
        assert!(check(&entries).is_err());
        entries[1] = update(source_key(funding), source, Source { reserved: 70, ..source });
        let Entry::Bond { old: Some(old), new: Some(new), .. } = &mut entries[0] else { panic!() };
        // Keeping the debit unchanged cannot appropriate the other lot's 30.
        old.collateral = 89;
        new.collateral = 29;
        assert!(check(&entries).is_err());
    }
}
