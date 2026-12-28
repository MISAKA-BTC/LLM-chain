//! Read-only, same-lease projection. Neither an admission nor a new
//! reservation. An estimate cannot invalidate the current checked offer.
use super::*;
mod horizon;
pub(super) use horizon::review_baseline;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreparedJobRoomV1 {
    /// Later Ready rounds which still have no selected or proposed owner.
    pub sequences: Vec<u64>,
    /// Incremental concurrent Jobs at this quote, after native budget and service checks, excluding every earlier
    /// owner and the current offer. This is not a count of certified Work.
    pub additional: usize,
    pub hold: Option<ClaimCapacityHold>,
    /// Selected, active preparations with no final outcome. These are
    /// never counted as Ready. The two lists are disjoint and ascending.
    pub preparing: Vec<u64>,
    /// Conditional room for the preparing list alone. It is not additive
    /// with additional, and neither value grants an intake or reserves funds.
    pub projected_additional: usize,
    pub projected_hold: Option<ClaimCapacityHold>,
    /// Each purpose has three currently backed holders with accepted
    /// Ready records for every qualified dealer. No promise of response.
    pub current_release_support: Option<bool>,
}

fn extend(
    sequences: Vec<u64>,
    proposed: usize,
    stock: &LeaseStock,
    bytes: u64,
    review: u64,
    mut check: impl FnMut(usize, &LeaseStock) -> io::Result<()>,
) -> io::Result<PreparedJobRoomV1> {
    let mut next = LeaseStock { bytes: stock.bytes, review: stock.review, jobs: stock.jobs };
    let mut room = PreparedJobRoomV1 { sequences, ..Default::default() };
    for n in 1..=room.sequences.len() {
        next.add(bytes, review)?;
        let total = proposed.checked_add(n).ok_or_else(|| invalid("prepared Job count overflow"))?;
        if let Err(e) = check(total, &next) {
            // A damaged row or failed read discards the entire estimate.
            // Only a typed capacity limit permits a smaller prefix.
            let Some(hold) = e.get_ref().and_then(|v| v.downcast_ref::<ClaimCapacityHold>()) else { return Err(e) };
            room.hold = Some(*hold);
            break;
        }
        room.additional = n;
    }
    Ok(room)
}

// No prediction of a new model allocation, future income or an epoch
// rollover. Only charge the candidate's own terms on the already debited
// scratch book. Projection keys never enter an offer, journal or snapshot.
fn probe_id(claim: Hash64, sequence: u64) -> Hash64 {
    kaspa_hashes::blake2b_512_address_payload(
        &[b"FastJob/room/v1/".as_slice(), claim.as_byte_slice(), &sequence.to_be_bytes()].concat(),
    )
}

pub(super) fn with_rewards(
    mut room: PreparedJobRoomV1,
    selected: &PalwBondBudgetStateV1,
    projected: &mut PalwBondBudgetStateV1,
    mirror: &PalwBondBudgetMirrorV1,
    requests: &[RewardReservation],
) -> io::Result<PreparedJobRoomV1> {
    if room.preparing.len().checked_add(room.sequences.len()).is_none_or(|n| n > PREPARED_CYCLES_AHEAD as usize)
        || room.preparing.iter().any(|n| room.sequences.contains(n))
    {
        return Err(invalid("overlapping or excessive Job preparation horizon"));
    }
    if !room.preparing.is_empty() {
        // Both alternatives start from the same debited scratch book,
        // never from the full selected ledger or the other forecast.
        let mut scratch = projected.clone();
        charge_prefix(
            &room.preparing,
            &mut room.projected_additional,
            &mut room.projected_hold,
            selected,
            &mut scratch,
            mirror,
            requests,
        )?;
    } else if room.projected_additional != 0 {
        return Err(invalid("missing preparing Job sequence"));
    }
    charge_prefix(&room.sequences, &mut room.additional, &mut room.hold, selected, projected, mirror, requests)?;
    Ok(room)
}

fn charge_prefix(
    sequences: &[u64],
    additional: &mut usize,
    deficit: &mut Option<ClaimCapacityHold>,
    selected: &PalwBondBudgetStateV1,
    projected: &mut PalwBondBudgetStateV1,
    mirror: &PalwBondBudgetMirrorV1,
    requests: &[RewardReservation],
) -> io::Result<()> {
    use crate::palw_bond_budget_v1::{PalwHoldViewV1, palw_bond_hold_shadow_claim_v1};
    let current = requests.last().ok_or_else(|| invalid("missing current Job budget"))?;
    if *additional > sequences.len() || sequences.windows(2).any(|w| w[0] >= w[1]) {
        return Err(invalid("invalid prepared Job horizon"));
    }
    for (i, &sequence) in sequences.iter().take(*additional).enumerate() {
        let claim = probe_id(current.claim, sequence);
        // The selected book can contain owners omitted by the bounded
        // projection. Reject aliases there and in every tentative debit.
        for key in [
            claim,
            palw_bond_hold_shadow_claim_v1(PalwHoldViewV1::Day, &claim),
            palw_bond_hold_shadow_claim_v1(PalwHoldViewV1::Burst, &claim),
        ] {
            if selected.claim_row(&key).is_some() || projected.claim_row(&key).is_some() {
                return Err(invalid("ambiguous prepared Job budget key"));
            }
        }
        let quote = RewardReservation { claim, ..*current };
        if let Err(e) = charge_quote(projected, mirror, &quote) {
            let Some(hold @ ClaimCapacityHold::Reward { .. }) = e.get_ref().and_then(|v| v.downcast_ref::<ClaimCapacityHold>()) else {
                return Err(e);
            };
            *additional = i;
            *deficit = Some(*hold);
            break;
        }
    }
    Ok(())
}

impl Batch {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepared_room(
        &self,
        state: &PalwChainStateV2,
        params: &Params,
        candidate: &JobOfferV1,
        clock: ConsensusTimeMs,
        point: PalwBlockContextV2,
        backed: u8,
        bytes: u64,
        review: u64,
        snapshot: Option<&crate::palw_minimal_review_v1::MinimalCandidateSnapshotV1>,
    ) -> io::Result<PreparedJobRoomV1> {
        let lease = candidate.lease;
        let duty = state.fast_cycle_lease(lease)?.ok_or_else(|| invalid("prepared Job lost lease"))?;
        let stock = self.stock.get(&lease).ok_or_else(|| invalid("prepared Job lost stock"))?;
        let daa = point.daa_score;
        // The current candidate already passed selected seat backing, native
        // schedule, active assignment and independent window checks.
        if !duty.lease.independent() || duty.closed() || daa >= duty.lease.original_service_until_exclusive_daa {
            return Ok(PreparedJobRoomV1::default());
        }
        let range = duty.profile.preparation_range(clock).ok_or_else(|| invalid("prepared Job clock"))?;
        let mut sequences = Vec::new();
        let mut preparing = Vec::new();
        let active = state.fast_vss_active()?;
        let support = horizon::release_support(state, &duty, &active, candidate.cycle_sequence, backed)?;
        for sequence in range {
            if sequence <= candidate.cycle_sequence
                || !duty.lease.admits_sequence(sequence)
                || self.rounds.contains_key(&sequence)
                || clock.0 >= duty.lease.intake_cut(&duty.profile, sequence).map_err(invalid)?
                || state.fast_cycle_queue(lease, sequence)?.is_some()
                || !collection::global_ids(state, &duty.profile, sequence)?.is_empty()
            {
                continue;
            }
            // Only test the original time limits. Never turn this copy into
            // a new signed offer, price, target, or synthetic acceptance.
            let mut terms = candidate.clone();
            terms.cycle_sequence = sequence;
            if !duty.review_window_possible(&terms, daa)? {
                continue;
            }
            let opening = candidate.job.earliest_open_daa..=candidate.job.latest_open_daa;
            if state.fast_job_ready_for_sequence(&duty, sequence, clock, point.blue_score, daa, opening.clone())? {
                if horizon::release_support(state, &duty, &active, sequence, backed)? {
                    sequences.push(sequence);
                }
            } else if horizon::pending(state, &duty, &active, sequence, clock, daa, opening)? {
                preparing.push(sequence);
            }
        }
        if sequences.is_empty() && preparing.is_empty() {
            return Ok(PreparedJobRoomV1 { current_release_support: Some(support), ..Default::default() });
        }
        let (bytes, review) = horizon::later_stock(bytes, review, snapshot)?;
        let baseline = horizon::review_baseline(state, lease, stock)?;
        let check = |total, projected: &LeaseStock| {
            if let Some(hold) = state.fast_job_batch_capacity_hold(params, daa, total)? {
                return Err(hold.into_error());
            }
            fast_cycle::check_review_batch_stock(state, lease, projected.bytes, projected.review, projected.jobs)?;
            minimal_review_fee::check_review_batch(state, Some(&duty), u32::try_from(total).map_err(io::Error::other)?)
        };
        let mut room = extend(sequences, self.proposed.len(), &baseline, bytes, review, check)?;
        let trial = extend(preparing, self.proposed.len(), &baseline, bytes, review, check)?;
        room.preparing = trial.sequences;
        room.projected_additional = trial.additional;
        room.projected_hold = trial.hold;
        room.current_release_support = Some(support);
        Ok(room)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::palw_bond_budget_v1::{PalwHoldViewV1, first_exec, palw_bond_hold_shadow_claim_v1};
    use crate::palw_state_v2::fast_jobs::reward_tests::fixture;

    fn capacity(
        budget: &PalwBondBudgetStateV1,
        mirror: &PalwBondBudgetMirrorV1,
        requests: &[RewardReservation],
    ) -> io::Result<PreparedJobRoomV1> {
        let mut projection = check_rewards(budget, mirror, requests)?;
        let room = PreparedJobRoomV1 { sequences: vec![8, 9], additional: 2, ..Default::default() };
        with_rewards(room, budget, &mut projection, mirror, requests)
    }

    #[test]
    fn preparing_horizon_is_separate_and_cannot_reuse_the_current_reward() {
        let (mirror, mut budget, current) = fixture();
        first_exec::prefunded_listing_for_test(&mut budget, current.model, 5);
        let requests = [current];
        let mut preview = check_rewards(&budget, &mirror, &requests).unwrap();
        let before = preview.clone();
        let pending = PreparedJobRoomV1 { preparing: vec![9], projected_additional: 1, ..Default::default() };
        let mixed = PreparedJobRoomV1 { sequences: vec![9], additional: 1, ..pending.clone() };
        assert!(with_rewards(mixed, &budget, &mut preview, &mirror, &requests).is_err());
        let room = with_rewards(pending, &budget, &mut preview, &mirror, &requests).unwrap();
        assert!(room.sequences.is_empty() && room.hold.is_none());
        assert_eq!(room.additional, 0);
        assert_eq!(room.preparing, [9]);
        assert_eq!(room.projected_additional, 0);
        assert!(matches!(room.projected_hold, Some(ClaimCapacityHold::Reward { .. })));
        assert_eq!(preview, before);
    }

    #[test]
    fn later_jobs_cannot_reuse_the_first_exec_allocation() {
        let (mirror, mut budget, current) = fixture();
        first_exec::prefunded_listing_for_test(&mut budget, current.model, 5);
        let before = budget.clone();
        let room = capacity(&budget, &mirror, &[current]).unwrap();
        assert_eq!(room.additional, 0);
        assert!(matches!(room.hold, Some(ClaimCapacityHold::Reward { .. })));
        assert_eq!(before, budget);
    }

    #[test]
    fn later_jobs_charge_each_prior_offer_and_the_current_offer_once() {
        let (mirror, mut budget, current) = fixture();
        budget.accrue(15, &mut vec![]);
        let prior = RewardReservation {
            claim: Hash64::from_u64_word(71),
            origin: PalwBudgetOriginV1::FastJobOffer {
                expires_at: 2500,
                offer: Hash64::from_u64_word(72),
                source_anchor: Hash64::from_u64_word(13),
            },
            ..current
        };
        let before = budget.clone();
        assert_eq!(capacity(&budget, &mirror, std::slice::from_ref(&current)).unwrap().additional, 2);
        let room = capacity(&budget, &mirror, &[prior, current]).unwrap();
        assert_eq!(room.additional, 1);
        assert!(matches!(room.hold, Some(ClaimCapacityHold::Reward { .. })));
        assert_eq!(budget, before);
    }

    #[test]
    fn hidden_shadow_conflict_invalidates_only_the_future_estimate() {
        let (mirror, mut budget, current) = fixture();
        budget.accrue(15, &mut vec![]);
        let requests = [current];
        let debited = check_rewards(&budget, &mirror, &requests).unwrap();
        let shadow = |claim| palw_bond_hold_shadow_claim_v1(PalwHoldViewV1::Burst, &claim);
        let original = requests[0].claim;
        budget.claims.insert(shadow(probe_id(original, 9)), debited.claims[&shadow(original)]);
        let before = budget.clone();
        assert_eq!(capacity(&budget, &mirror, &requests).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(check_rewards(&budget, &mirror, &requests).is_ok());
        assert_eq!(before, budget);
    }

    #[test]
    fn prepared_room_counts_all_workers_but_only_this_lease_stock() {
        let held = LeaseStock { bytes: 70, review: 40, jobs: 2 };
        let limit = ClaimCapacityHold::Lease { lease: Hash64::default(), retained: 1, review: 0 };
        let result = extend(vec![8, 10], 4, &held, 15, 4, |total, next| {
            assert_eq!(next.jobs + 2, total as u64);
            assert_eq!(next.review, 40 + 4 * (next.jobs - 2));
            if next.bytes > 99 {
                return Err(limit.into_error());
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(result.additional, 1);
        assert_eq!(result.hold, Some(limit));
        assert_eq!((held.jobs, held.bytes, held.review), (2, 70, 40));
    }

    #[test]
    fn incomplete_future_read_does_not_return_a_partial_service_estimate() {
        let result = extend(vec![9, 10], 1, &LeaseStock::default(), 10, 2, |total, _| {
            if total == 3 {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let stock = LeaseStock { bytes: u64::MAX, ..Default::default() };
        assert!(extend(vec![1], 1, &stock, 1, 0, |_, _| unreachable!()).is_err());
        assert_eq!(extend(vec![], 1, &stock, 1, 0, |_, _| unreachable!()).unwrap(), PreparedJobRoomV1::default());
    }
}
