//! The native reveal sweep can finish after the last Court calendar has
//! been archived. Reopen the original reserve on that edge as well as on
//! immediate priority awards. An award is not a physical coinbase drain.
use super::*;
use crate::{
    palw_native_resource_v1::{NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1},
    palw_state_v2::{PalwBondKeyV2, PalwPendingRewardV1, palw_bond_budget_fold_v1::native_reporter_binding_id_v1},
    palw_vesting_v1::PalwVestingNoteV1,
};

struct Items {
    rows: Vec<Collection>,
    lease: Option<NativeDemandLeaseV1>,
}

pub(in super::super) fn check(state: &State, entries: &[Entry], point: &Point) -> io::Result<()> {
    let Some(route) = state.kernel_route.as_ref() else { return Ok(()) };
    if rows(route, CLAIM).next().is_none() {
        return Ok(());
    }
    // Several positions of one panel can be paid by the same sweep.
    // Reopen its evidence once, even when other claims are interleaved.
    let mut claims = BTreeMap::new();
    let selected = |id: Hash64| -> io::Result<Option<(RecoveryReceipt, Option<PalwBondKeyV2>)>> {
        let Some(consumed) = state.consumed_offence(&id) else { return Ok(None) };
        if let std::collections::btree_map::Entry::Vacant(slot) = claims.entry(consumed.claim_id) {
            let Some(row) = read::<Selected>(route, CLAIM, consumed.claim_id)? else { return Ok(None) };
            let mut rows = read_selected(route, &row, Some(state))?;
            rows.sort_unstable_by_key(|r| r.offence);
            let bytes = rows
                .capacity()
                .checked_mul(std::mem::size_of::<Collection>())
                .and_then(|n| n.checked_add(btree_node_envelope_bytes_v1::<Hash64, Items>()))
                .ok_or_else(invalid)?;
            let lease =
                reserve_native_pending_requests_v1(bytes as u64).map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
            let item = slot.insert(Items { rows, lease });
            if let Some(l) = &item.lease {
                l.materialized_v1();
            }
        }
        // A different role on the same claim keeps its own release rules.
        let rows = &claims.get(&consumed.claim_id).ok_or_else(invalid)?.rows;
        let Ok(index) = rows.binary_search_by_key(&id, |r| r.offence) else { return Ok(None) };
        payment::check_issue(state, consumed.claim_id, &rows[index])?;
        let receipt = qf1::recovery_from_route(route, id)?.ok_or_else(invalid)?;
        let award = native_reporter_binding_id_v1(id);
        let reporter = state.bond_budget().and_then(|b| b.reporter_income.get(&award)).and_then(|b| b.recipient);
        Ok(Some((receipt, reporter)))
    };
    check_reporter_journal(state, entries, point, selected)
}

// Only the selection of eligible offences depends on the Court contract.
// Pending rewards, vesting notes and deferred grants use one native writer.
pub(in crate::palw_state_v2) fn check_reporter_journal(
    state: &State,
    entries: &[Entry],
    point: &Point,
    selected: impl FnMut(Hash64) -> io::Result<Option<(RecoveryReceipt, Option<PalwBondKeyV2>)>>,
) -> io::Result<()> {
    walk(entries, point, selected, |id, index| payment::history::grant::selected(state, id, point, entries, index))
}

// collect_roles and collect_position both open the entire reserve.
// Only apply_reporter_revealed may improve the winning precommit. A
// later replacement cannot restart the window or change its evidence.
pub(in super::super) fn check_pending(
    r: &RecoveryReceipt,
    point: &Point,
    previous: Option<PalwPendingRewardV1>,
    next: PalwPendingRewardV1,
) -> io::Result<()> {
    if next.amount == 0 || next.amount != r.finder_reserve || next.evidence_id != r.evidence || point.daa_score > next.reveal_until {
        return Err(invalid());
    }
    match previous {
        None if point.block == r.decision && next.best.is_none() => Ok(()),
        Some(old) if old.accepts_reveals() && (PalwPendingRewardV1 { best: next.best, ..old }) == next => {
            let best = next.best.ok_or_else(invalid)?;
            if best.committed_daa >= r.filing_daa
                || old.best.is_some_and(|prior| (prior.committed_daa, prior.commitment) <= (best.committed_daa, best.commitment))
            {
                return Err(invalid());
            }
            Ok(())
        }
        _ => Err(invalid()),
    }
}

enum Step<'a> {
    Sweep(PalwPendingRewardV1),
    Award(PalwBondKeyV2, Hash64, u64),
    Close(&'a [u8], Option<&'a [u8]>),
}

fn step(entry: &Entry) -> Option<(Hash64, Step<'_>)> {
    match entry {
        Entry::RewardPending { key, old: Some(p), new: None } => Some((*key, Step::Sweep(*p))),
        Entry::VestingNote(PalwVestingNoteV1::ReporterAwarded { offence_id, reporter, payload, sompi }) => {
            Some((*offence_id, Step::Award(*reporter, *payload, *sompi)))
        }
        Entry::KernelRouteRow { table: TABLE, key, old: Some(old), new } => {
            let (_, suffix) = key.strip_prefix(qf1::PREFIX)?.split_first()?;
            let id = Hash64::from_bytes(suffix.try_into().ok()?);
            (*key == qf1::recovery_key(id)).then_some((id, Step::Close(old, new.as_deref())))
        }
        _ => None,
    }
}

// Both native collectors and sweep_reward_reveals finish one reserve
// before opening the next. Unrelated journal entries need no storage.
struct Run {
    id: Hash64,
    receipt: RecoveryReceipt,
    reporter: Option<PalwBondKeyV2>,
    swept: Option<PalwPendingRewardV1>,
    noted: bool,
}

fn walk(
    entries: &[Entry],
    point: &Point,
    mut selected: impl FnMut(Hash64) -> io::Result<Option<(RecoveryReceipt, Option<PalwBondKeyV2>)>>,
    mut check_grant: impl FnMut(Hash64, usize) -> io::Result<()>,
) -> io::Result<()> {
    let mut active: Option<Run> = None;
    for (i, entry) in entries.iter().enumerate() {
        if let Entry::RewardPending { key, old, new: Some(next) } = entry {
            if let Some((r, _)) = selected(*key)? {
                if r.remaining_reserve() != Some(next.amount) {
                    return Err(invalid());
                }
                check_pending(&r, point, *old, *next)?;
            }
            continue;
        }
        let Some((id, event)) = step(entry) else { continue };
        if active.as_ref().is_none_or(|r| r.id != id) {
            let Some((receipt, reporter)) = selected(id)? else { continue };
            if active.is_some() || receipt.finder_reserve == 0 || receipt.remaining_reserve() != Some(0) {
                return Err(invalid());
            }
            active = Some(Run { id, receipt, reporter, swept: None, noted: false });
        }
        let run = active.as_mut().ok_or_else(invalid)?;
        let r = run.receipt;
        match event {
            Step::Sweep(p) => {
                if run.swept.is_some()
                    || run.noted
                    || point.block == r.decision
                    || point.daa_score <= p.reveal_until
                    || p.amount != r.finder_reserve
                    || p.evidence_id != r.evidence
                    || p.best.map(|winner| winner.payload) != r.finder_output
                {
                    return Err(invalid());
                }
                run.swept = Some(p);
            }
            Step::Award(bond, payload, amount) => {
                if run.noted
                    || amount != r.awarded
                    || Some(payload) != r.finder_output
                    || run.reporter.is_some_and(|b| b != bond)
                    || run.swept.and_then(|p| p.best).is_some_and(|winner| winner.reporter != bond)
                {
                    return Err(invalid());
                }
                check_grant(id, i)?;
                run.noted = true;
            }
            Step::Close(old, new) => {
                let opened = RecoveryReceipt { finder_output: None, awarded: 0, terminal_burn: 0, ..r };
                if run.noted != r.finder_output.is_some()
                    || run.swept.is_none() && (point.block != r.decision || !run.noted)
                    || old != borsh::to_vec(&opened)?.as_slice()
                    || new != Some(borsh::to_vec(&r)?.as_slice())
                {
                    return Err(invalid());
                }
                active = None;
            }
        }
    }
    if active.is_some() {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::debit;
    use super::*;
    use crate::{palw_state_v2::PalwRewardWinnerV1, tx::TransactionOutpoint};

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn winner() -> PalwRewardWinnerV1 {
        PalwRewardWinnerV1 {
            committed_daa: 41,
            commitment: h(14),
            reporter: PalwBondKeyV2(TransactionOutpoint::new(h(15), 0)),
            payload: h(16),
        }
    }

    fn sweep(best: Option<PalwRewardWinnerV1>) -> Entry {
        let r = debit();
        let old = Some(PalwPendingRewardV1 { amount: r.finder_reserve, reveal_until: 60, evidence_id: r.evidence, best });
        Entry::RewardPending { key: h(6), old, new: None }
    }

    fn award() -> Entry {
        Entry::VestingNote(PalwVestingNoteV1::ReporterAwarded {
            offence_id: h(6),
            reporter: winner().reporter,
            payload: winner().payload,
            sompi: debit().finder_reserve,
        })
    }

    fn close(r: RecoveryReceipt) -> Entry {
        Entry::KernelRouteRow {
            table: TABLE,
            key: qf1::recovery_key(h(6)),
            old: Some(borsh::to_vec(&debit()).unwrap()),
            new: Some(borsh::to_vec(&r).unwrap()),
        }
    }

    fn check_run(entries: &[Entry], r: RecoveryReceipt, daa_score: u64) -> io::Result<()> {
        let block = if daa_score == 44 { r.decision } else { h(30) };
        let point = Point { block, daa_score, blue_score: 3, subsidy: 0 };
        walk(entries, &point, |id| Ok((id == h(6)).then_some((r, r.finder_output.map(|_| winner().reporter)))), |_, _| Ok(()))
    }

    #[test]
    fn pending_finder_cannot_change_disclosure_evidence_or_extend_the_original_deadline() {
        let r = debit();
        let p = PalwPendingRewardV1 { amount: r.finder_reserve, reveal_until: 60, evidence_id: r.evidence, best: None };
        let change = |old, new| Entry::RewardPending { key: h(6), old, new: Some(new) };
        check_run(&[change(None, p)], r, 44).unwrap();
        assert!(check_run(&[change(None, p)], r, 45).is_err());
        let revealed = PalwPendingRewardV1 { best: Some(winner()), ..p };
        check_run(&[change(Some(p), revealed)], r, 60).unwrap();
        assert!(check_run(&[change(Some(p), revealed)], r, 61).is_err());
        for altered in [
            PalwPendingRewardV1 { amount: p.amount - 1, ..revealed },
            PalwPendingRewardV1 { reveal_until: 61, ..revealed },
            PalwPendingRewardV1 { evidence_id: h(93), ..revealed },
            PalwPendingRewardV1 { best: Some(PalwRewardWinnerV1 { committed_daa: r.filing_daa, ..winner() }), ..p },
        ] {
            assert!(check_run(&[change(Some(p), altered)], r, 59).is_err());
        }
        assert!(check_run(&[change(Some(revealed), revealed)], r, 59).is_err());
        assert!(check_run(&[change(Some(revealed), p)], r, 59).is_err());
    }

    #[test]
    fn deferred_finder_requires_the_original_sweep_and_winning_bond_on_undo_and_redo() {
        let r = RecoveryReceipt { finder_output: Some(winner().payload), awarded: debit().finder_reserve, ..debit() };
        let due = sweep(Some(winner()));
        let mut entries = [due.clone(), award(), close(r)];
        check_run(&entries, r, 61).unwrap();
        assert!(check_run(&entries, r, 60).is_err());
        assert!(check_run(&entries[..2], r, 61).is_err());
        assert!(check_run(&entries[1..], r, 61).is_err());
        assert!(check_run(&[due.clone(), close(r)], r, 61).is_err());
        entries[0] = sweep(Some(PalwRewardWinnerV1 { reporter: debit().funding, ..winner() }));
        assert!(check_run(&entries, r, 61).is_err());
        entries[0] = due;
        let Entry::KernelRouteRow { old, .. } = &mut entries[2] else { unreachable!() };
        *old = Some(borsh::to_vec(&RecoveryReceipt { lot: 21, ..debit() }).unwrap());
        assert!(check_run(&entries, r, 61).is_err());
        entries[2] = close(r);
        check_run(&entries, r, 61).unwrap();
    }

    #[test]
    fn priority_award_and_no_winner_burn_cannot_replace_each_others_receipts() {
        let award_r = RecoveryReceipt { finder_output: Some(winner().payload), awarded: debit().finder_reserve, ..debit() };
        let burn_r = RecoveryReceipt { terminal_burn: debit().finder_reserve, ..debit() };
        check_run(&[award(), close(award_r)], award_r, 44).unwrap();
        check_run(&[sweep(None), close(burn_r)], burn_r, 61).unwrap();
        assert!(check_run(&[close(burn_r)], burn_r, 44).is_err());
        assert!(check_run(&[sweep(Some(winner())), close(burn_r)], burn_r, 61).is_err());
        assert!(check_run(&[sweep(None), award(), close(award_r)], award_r, 61).is_err());
        assert!(check_run(&[sweep(None), close(award_r)], burn_r, 61).is_err());
        assert!(check_run(&[sweep(None), close(burn_r)], debit(), 61).is_err());
    }
}
