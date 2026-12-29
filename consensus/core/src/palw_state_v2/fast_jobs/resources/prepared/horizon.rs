//! Conditional estimates on the current selected branch. No local or
//! predicted clock is allowed to advance a preparation or create a Ready.
use super::*;
use crate::{
    palw_fast_final600::cycle::CyclePlanV1,
    palw_minimal_review_v1::MinimalCandidateSnapshotV1,
    palw_state_v2::{
        fast_cycle::FastCycleLeaseReceipt,
        fast_vss::{self, CycleVssStateV1},
    },
    palw_tb1::fast_cycle_vss,
};

fn active_cycle<'a>(
    state: &PalwChainStateV2,
    duty: &FastCycleLeaseReceipt,
    active: &'a [CycleVssStateV1],
    sequence: u64,
) -> io::Result<Option<&'a CycleVssStateV1>> {
    let id = fast_vss::cycle_id(duty.id(), sequence);
    let Some(row) = active.iter().find(|row| row.id() == id) else {
        if state.fast_vss_cycle(id)?.is_some_and(|row| row.reclaimed_at.is_none()) {
            return Err(invalid("Job projection lost its active preparation index"));
        }
        return Ok(None);
    };
    if row.profile != duty.profile
        || row.plan != CyclePlanV1::independent(&duty.lease, sequence).map_err(invalid)?
        || row.reclaimed_at.is_some()
    {
        return Err(invalid("Job preparation differs from its selected lease"));
    }
    for (purpose, reference) in row.round_refs(state)?.iter().enumerate() {
        let round = reference.id();
        if state.fast_vss_round(round)?.as_ref().is_none_or(|(owner, index)| owner != row || *index as usize != purpose) {
            return Err(invalid("Job projection lost its original round"));
        }
        if state.fast_vss_freeze(round)?.is_some() || state.fast_vss_certificate(round)?.is_some() {
            return Ok(None);
        }
    }
    Ok(Some(row))
}

fn possible_cut(initialized: u64, bounds: [u64; 6], now: u64, daa: u64, opening: std::ops::RangeInclusive<u64>, until: u64) -> bool {
    (bounds[0]..=bounds[1]).contains(&initialized)
        && (initialized..=bounds[5]).contains(&now)
        && daa.max(*opening.start()) <= *opening.end()
        && daa.max(*opening.start()) < until
}

/// The lease stock projection already includes the unfilled packet slots
/// for every active preparation. Never charge them twice, or infer them
/// from the calendar alone. A failed outcome is not a pending round.
pub(super) fn pending(
    state: &PalwChainStateV2,
    duty: &FastCycleLeaseReceipt,
    active: &[CycleVssStateV1],
    sequence: u64,
    clock: ConsensusTimeMs,
    daa: u64,
    opening: std::ops::RangeInclusive<u64>,
) -> io::Result<bool> {
    let Some(row) = active_cycle(state, duty, active, sequence)? else { return Ok(false) };
    if row.outcome.is_some() || row.cuts[4].is_some() {
        return Ok(false);
    }
    let parent = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
    let init = row.initialized;
    if init.block == Hash64::default()
        || init.blue_score > parent.blue_score
        || init.daa_score > parent.daa_score
        || init.daa_score < duty.accepted_daa
        || init.clock_ms < duty.accepted_clock_ms
    {
        return Err(invalid("preparing Job is outside its selected duty"));
    }
    Ok(possible_cut(init.clock_ms, row.phase_bounds(state)?, clock.0, daa, opening, duty.lease.original_service_until_exclusive_daa))
}

// Each release carries every qualified dealer column. A different set
// of three receipts per column need not yield three complete holders.
fn full_holders(dealers: u8, by_dealer: [u8; 4], backed: u8) -> bool {
    let mut common = backed & 0xf;
    for (i, holders) in by_dealer.into_iter().enumerate() {
        if dealers & (1 << i) != 0 {
            common &= holders;
        }
    }
    dealers & !0xf == 0 && dealers.count_ones() >= 3 && common.count_ones() >= 3
}

pub(super) fn release_support(
    state: &PalwChainStateV2,
    duty: &FastCycleLeaseReceipt,
    active: &[CycleVssStateV1],
    sequence: u64,
    backed: u8,
) -> io::Result<bool> {
    let row = active_cycle(state, duty, active, sequence)?.ok_or_else(|| invalid("Ready Job lost its active cycle"))?;
    let ready = row.ready().ok_or_else(|| invalid("Job projection lost joint Ready"))?;
    let cut = row.cuts[4].ok_or_else(|| invalid("Ready Job lost its selected cut"))?;
    let keys = fast_vss::role_keys(state, duty.id())?;
    let mut supported = true;
    let cycle_id = row.id();
    for (purpose, q) in ready.rounds.iter().enumerate() {
        if q.ready_cut != cut.block || q.ready_blue != cut.blue_score {
            return Err(invalid("Job qualification differs from its native cut"));
        }
        let ends = state.fast_vss_dealer_ends(q.round)?.ok_or_else(|| invalid("missing selected dealer ends"))?;
        let packets = state.fast_vss_packets(q.round, true)?;
        let mut holders = [0u8; 4];
        let mut records = Vec::with_capacity(packets.len());
        for packet in &packets {
            if packet.cycle != cycle_id || packet.purpose as usize != purpose {
                return Err(invalid("Job projection mixes Ready rounds"));
            }
            let h = fast_cycle_vss::inspect_ready(&packet.payload)?;
            holders[h.dealer as usize] |= 1 << h.holder;
            records.push((packet.accepted.blue_score, packet.payload.as_slice()));
        }
        // The selected ledger already verified each signature. Recompute
        // its fixed qualification, without selecting a smaller dealer set.
        let retained = fast_cycle_vss::qualify_retained(
            &keys,
            q.round,
            duty.lease.capacity_reservation,
            cut.block,
            cut.blue_score,
            &ends,
            &records,
        )?;
        if retained.as_ref() != Some(q) {
            return Err(invalid("Job projection differs from the accepted qualification"));
        }
        supported &= full_holders(q.dealer_mask, holders, backed);
    }
    Ok(supported)
}

// check_review_batch_stock already deducts every outstanding reservation
// from the lease and includes the unconsumed Court rows on both axes.
// The review writer (minimal_review::can_retain) also protects outstanding
// VSS and listing publication bytes under its own ceiling. Carry only their
// remaining amounts into the baseline, once per lease, never per Job.
pub(in super::super) fn review_baseline(state: &PalwChainStateV2, lease: Hash64, stock: &LeaseStock) -> io::Result<LeaseStock> {
    use crate::palw_state_v2::moe3_order::batch::venue::supply;
    let preparations = fast_vss::prepared_stock(state, lease)?;
    let publications = supply::reserved_bytes(state, lease)?;
    with_review_reservations(stock, preparations, publications)
}

fn with_review_reservations(stock: &LeaseStock, preparations: u64, publications: u64) -> io::Result<LeaseStock> {
    let review = stock
        .review
        .checked_add(preparations)
        .and_then(|n| n.checked_add(publications))
        .ok_or_else(|| invalid("outstanding Job review storage overflow"))?;
    Ok(LeaseStock { bytes: stock.bytes, review, jobs: stock.jobs })
}

// A later Job has a new scope and cannot inherit the current snapshot's
// discount. Keep both the total retained bytes and the review sublimit
// large enough for a full roster, without allocating speculative rows.
fn pad_stock(bytes: u64, review: u64, count: usize, limit: u16, unit: usize) -> io::Result<(u64, u64)> {
    let overflow = || invalid("future Job roster storage overflow");
    if review == 0 || review > bytes || count < 2 || unit == 0 {
        return Err(invalid("missing independent review stock basis"));
    }
    let extra = usize::from(limit)
        .checked_sub(count)
        .and_then(|n| n.checked_mul(unit))
        .and_then(|n| u64::try_from(n).ok())
        .ok_or_else(overflow)?;
    Ok((bytes.checked_add(extra).ok_or_else(overflow)?, review.checked_add(extra).ok_or_else(overflow)?))
}

pub(super) fn later_stock(bytes: u64, review: u64, snapshot: Option<&MinimalCandidateSnapshotV1>) -> io::Result<(u64, u64)> {
    let row = snapshot.ok_or_else(|| invalid("future Job lost initial snapshot"))?;
    let first = row.candidates.first().ok_or_else(|| invalid("future Job has no reviewer"))?;
    pad_stock(bytes, review, row.candidates.len(), row.policy.max_candidates, borsh::object_length(first)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_lease_only_projects_a_started_and_unconsumed_preparation() {
        use crate::palw_fast_final600::{EXECUTION_CYCLE_MS, cycle::CycleLeaseV1};
        use crate::palw_state_v2::fast_cycle::tests::{finish, lease_fixture_with_profile};
        let keys = std::array::from_fn(|i| [71 + i as u8; 2592]);
        let (fault, failure, _) = crate::palw_state_v2::minimal_review::protected_court_row_sizes().unwrap();
        let (params, parent, id, extras) = lease_fixture_with_profile(keys, CycleLeaseV1::RESIDENT, |profile| {
            profile.review.as_mut().unwrap().max_retained_bytes = fault + failure + fast_vss::independent_stock_floor();
        });
        let duty = parent.fast_cycle_lease(id).unwrap().unwrap();
        let point = PalwBlockContextV2 { block: Hash64::from_u64_word(122), blue_score: 122, daa_score: 122, subsidy: 0 };
        let elapsed = 100 * EXECUTION_CYCLE_MS + 10;
        let clock = duty.elapsed_clock(elapsed).unwrap();
        assert!(!pending(&parent, &duty, &[], 102, clock, 123, 123..=130).unwrap());
        let mut builder = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        fast_vss::advance(&mut builder, &point, elapsed).unwrap();
        let (state, _) = finish(builder, point, elapsed);
        let active = state.fast_vss_active().unwrap();
        let current = LeaseStock { bytes: 100, review: 5, jobs: 1 };
        let prepared = fast_vss::prepared_stock(&state, id).unwrap();
        assert!(prepared > 0);
        let base = review_baseline(&state, id, &current).unwrap();
        assert_eq!((base.bytes, base.review, base.jobs), (100, 5 + prepared, 1));
        assert_eq!(review_baseline(&parent, id, &current).unwrap().review, 5);
        // The running worker and the later projection see the same review
        // ceiling. Neither mutates the raw proposal or debits the lease twice.
        let used = crate::palw_state_v2::minimal_review::retained_bytes(&state, id).unwrap();
        let limit = duty.profile.review.unwrap().max_retained_bytes;
        let mut edge = LeaseStock { bytes: 100, review: limit - used - fault - failure - prepared, jobs: 1 };
        check_worker_stock(&state, id, &edge, duty.lease.independent()).unwrap();
        edge.review += 1;
        let error = check_worker_stock(&state, id, &edge, duty.lease.independent()).unwrap_err();
        assert_eq!(error.get_ref().and_then(|e| e.downcast_ref::<ClaimCapacityHold>()),
            Some(&ClaimCapacityHold::Lease { lease: id, retained: 0, review: 1 }));
        fast_cycle::check_review_batch_stock(&state, id, edge.bytes, edge.review, 1).unwrap();
        assert!(pending(&state, &duty, &active, 102, clock, 123, 123..=130).unwrap());
        assert!(state.fast_vss_ready(id, 102).unwrap().is_none());
        assert!(!pending(&state, &duty, &active, 103, clock, 123, 123..=130).unwrap());
        assert!(pending(&state, &duty, &[], 102, clock, 123, 123..=130).is_err());
        let after_ready = elapsed + duty.lease.phases.ready_end_ms;
        let child = PalwBlockContextV2 { block: Hash64::from_u64_word(123), blue_score: 123, daa_score: 123, subsidy: 0 };
        let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        fast_vss::advance(&mut builder, &child, after_ready).unwrap();
        let (failed, _) = finish(builder, child, after_ready);
        let active = failed.fast_vss_active().unwrap();
        let clock = duty.elapsed_clock(after_ready).unwrap();
        assert!(
            active
                .iter()
                .any(|row| row.plan.cycle_sequence == 102 && matches!(row.outcome, Some(fast_vss::PreparationOutcomeV1::Failed(_))))
        );
        assert!(!pending(&failed, &duty, &active, 102, clock, 124, 123..=130).unwrap());
    }

    #[test]
    fn review_baseline_protects_both_reservations_once_even_for_two_future_jobs() {
        let stock = LeaseStock { bytes: 100, review: 10, jobs: 1 };
        let baseline = with_review_reservations(&stock, 25, 16).unwrap();
        let room = extend(vec![8, 9], 1, &baseline, 20, 3, |_, next| {
            let extra = next.jobs - 1;
            assert_eq!(next.bytes, 100 + 20 * extra);
            assert_eq!(next.review, 10 + 25 + 16 + 3 * extra);
            Ok(())
        })
        .unwrap();
        assert_eq!(room.additional, 2);
        assert_eq!((stock.bytes, stock.review, stock.jobs), (100, 10, 1));
        assert!(with_review_reservations(&stock, u64::MAX, 0).is_err());
        assert!(with_review_reservations(&stock, 1, u64::MAX - 10).is_err());
    }

    #[test]
    fn concurrent_review_shortfall_is_a_projection_hold_not_a_second_lease_charge() {
        use crate::palw_fast_final600::cycle::CycleLeaseV1;
        use crate::palw_state_v2::{fast_cycle::tests::lease_fixture_with_profile, minimal_review::protected_court_row_sizes};
        let (fault, failure, _) = protected_court_row_sizes().unwrap();
        let keys = std::array::from_fn(|i| [71 + i as u8; 2592]);
        let (_, state, lease, _) = lease_fixture_with_profile(keys, CycleLeaseV1::RESIDENT, |profile| {
            profile.review.as_mut().unwrap().max_retained_bytes = 2 * (fault + failure) + 50;
        });
        let current = LeaseStock { bytes: 100, review: 10, jobs: 1 };
        fast_cycle::check_review_batch_stock(&state, lease, current.bytes, current.review, current.jobs).unwrap();
        let quote = |preparing, publishing| {
            let base = with_review_reservations(&current, preparing, publishing).unwrap();
            extend(vec![103], 1, &base, 100, 10, |_, next| {
                fast_cycle::check_review_batch_stock(&state, lease, next.bytes, next.review, next.jobs)
            })
            .unwrap()
        };
        assert_eq!(quote(17, 13).additional, 1);
        for projection in [quote(18, 13), quote(17, 14)] {
            assert_eq!(projection.additional, 0);
            assert_eq!(projection.hold, Some(ClaimCapacityHold::Lease { lease, retained: 0, review: 1 }));
        }
        assert_eq!(quote(0, 0).additional, 1);
    }

    #[test]
    fn preparation_stays_conditional_through_the_exact_ready_cut() {
        let bounds = [100, 110, 120, 130, 140, 150];
        let possible = |init, now, daa, opening| possible_cut(init, bounds, now, daa, opening, 50);
        assert!(possible(100, 150, 49, 49..=49));
        assert!(possible(110, 110, 40, 45..=60));
        assert!(!possible(110, 151, 49, 49..=49));
        assert!(!possible(111, 150, 49, 49..=49));
        assert!(!possible(100, 150, 50, 49..=60));
        assert!(!possible(100, 150, 49, 50..=60));
        assert!(!possible(100, 150, 49, 40..=48));
        assert!(!possible(110, 109, 40, 40..=49));
    }

    #[test]
    fn each_qualified_column_needs_the_same_backed_release_holders() {
        assert!(full_holders(7, [7, 15, 7, 0], 7));
        assert!(!full_holders(7, [7, 11, 13, 0], 15));
        assert!(!full_holders(15, [7, 15, 7, 14], 15));
        assert!(!full_holders(7, [7, 15, 7, 0], 14));
        assert!(!full_holders(3, [15; 4], 15));
        assert!(full_holders(14, [0, 15, 14, 15], 14));
    }

    #[test]
    fn later_scope_charges_both_retention_axes_for_additional_candidates() {
        assert_eq!(pad_stock(90, 50, 2, 4, 5).unwrap(), (100, 60));
        assert_eq!(pad_stock(90, 50, 4, 4, 5).unwrap(), (90, 50));
        assert!(pad_stock(90, 0, 4, 4, 5).is_err());
        assert!(pad_stock(90, 50, 5, 4, 5).is_err());
        assert!(pad_stock(u64::MAX, 50, 2, 4, 5).is_err());
    }
}
