//! Exercise the state lookup used by Original quoting. Job economics, signature
//! and payment validation belong to separate tests. No live debit is made here.
use super::*;
use crate::palw_fast_final600::{CycleTermsV1, cycle::CycleLeaseV1};
use crate::palw_state_v2::fast_cycle::tests::lease_fixture;

#[test]
fn independent_round_original_quote_preserves_both_anchors_and_the_exact_slot() {
    let h = Hash64::from_u64_word;
    let point = |n| PalwBlockContextV2 { block: h(n), blue_score: n, daa_score: n, subsidy: 0 };
    for version in [1, CycleLeaseV1::INDEPENDENT, CycleLeaseV1::RESIDENT] {
        let keys = std::array::from_fn(|i| [71 + i as u8; 2592]);
        let (_, mut state, lease, _) = lease_fixture(keys, version);
        let duty = state.fast_cycle_lease(lease).unwrap().unwrap();
        let profile = duty.profile;
        let n = duty.lease.first_sequence;
        let cut = duty.lease.intake_cut(&profile, n).unwrap();
        let row = bound_offer(&duty);
        let id = row.id();
        let reward = row.reward_reservation;
        let q = assemble(std::slice::from_ref(&row), h(125), point(126), cut).unwrap();
        assert_ne!(q.source_anchor, duty.lease.source_anchor);
        let aux = &mut state.kernel_route.as_mut().unwrap().aux;
        for (k, raw) in [
            (key(OFFER, id), borsh::to_vec(&row).unwrap()),
            (collect_key(lease, n, id), borsh::to_vec(&id).unwrap()),
            (queue_key(lease, n), borsh::to_vec(&q).unwrap()),
            (key(FUNDING, reward), borsh::to_vec(&id).unwrap()),
        ] {
            assert!(aux.insert((TABLE, k), raw).is_none());
        }
        let (plan, rounds) = state.fast_vss_plan(lease, n).unwrap().unwrap();
        let terms = CycleTermsV1 {
            version: 1,
            profile: profile.id(),
            network: profile.network,
            origin_ms: profile.origin_ms,
            cycle_sequence: n,
            cycle_start_ms: profile.cycle_start(n).unwrap(),
            role_assignment: duty.lease.role_assignment,
            role_epoch: duty.lease.role_epoch,
            exec_round: rounds[0].id(),
            panel_round: rounds[1].id(),
            source_anchor: plan.source_anchor,
            registration_set: q.registration_set,
            funding_reservation: reward,
            resource_envelope: profile.capacity_commitment,
            job_class: profile.job_class,
            max_payload_bytes: profile.max_payload_bytes,
            court_policy: profile.court.id(),
        };
        terms.check_profile(&profile, 128).unwrap();
        // Reproduce the old quote's unconditional queue test on the same inputs.
        assert_eq!(terms.source_anchor != q.source_anchor, duty.lease.independent());
        assert_eq!(state.fast_cycle_offer_for_terms(&terms).unwrap(), Some(row));
        funding::check_original_slot(&state, &terms, id, 0).unwrap();
        let other = if duty.lease.independent() { q.source_anchor } else { duty.lease.source_anchor };
        for changed in [
            CycleTermsV1 { source_anchor: other, ..terms },
            CycleTermsV1 { source_anchor: h(123), ..terms },
            CycleTermsV1 { registration_set: h(41), ..terms },
            CycleTermsV1 { funding_reservation: h(42), ..terms },
            CycleTermsV1 { role_epoch: terms.role_epoch + 1, ..terms },
        ] {
            assert!(funding::check_original_slot(&state, &changed, id, 0).is_err());
        }
        assert!(funding::check_original_slot(&state, &terms, h(888), 0).is_err());
        assert!(funding::check_original_slot(&state, &terms, id, 1).is_err());
        state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, key(FUNDING, reward)));
        assert!(funding::check_original_slot(&state, &terms, id, 0).is_err());
    }
}

fn bound_offer(duty: &crate::palw_state_v2::fast_cycle::FastCycleLeaseReceipt) -> AcceptedJobOfferV1 {
    let h = Hash64::from_u64_word;
    let point = |n| PalwBlockContextV2 { block: h(n), blue_score: n, daa_score: n, subsidy: 0 };
    let lease = duty.id();
    let profile = duty.profile;
    let n = duty.lease.first_sequence;
    let cut = duty.lease.intake_cut(&profile, n).unwrap();
    // Seed only the accepted ledger fields read by these tests.
    let mut bytes = std::io::Cursor::new(vec![0u8; 65536]);
    let mut job = offer::StaticJobV1::deserialize_reader(&mut bytes).unwrap();
    job.gc2.resource_envelope = profile.capacity_commitment;
    let mut review = crate::palw_minimal_review_v1::MinimalReviewJobTermsV1::deserialize_reader(&mut bytes).unwrap();
    review.version = 2;
    let offer = JobOfferV1 {
        version: 2,
        network: profile.network,
        profile: profile.id(),
        lease,
        cycle_sequence: n,
        source_anchor: h(123),
        original_fee: offer::OriginalFeeV1::deserialize_reader(&mut bytes).unwrap(),
        job,
        review: Some(review),
    };
    let reward = offer.reward_reservation();
    AcceptedJobOfferV1 {
        accepted: point(124),
        accepted_clock_ms: cut - 1,
        reward_reservation: reward,
        reserved_reward_sompi: offer.job.quote.limits.max_reward,
        fee_source_amount: offer.original_fee.maximum_fee,
        fee_payer: fee_payer(&offer.original_fee.payer_key),
        phase: JobPhaseV1::ExecBound { close: h(128), slot: 0, reservation: h(129) },
        original_fee_paid: None,
        original_fee_released: false,
        offer,
    }
}

#[test]
fn restored_resident_exec_terminal_releases_once_and_reorg_recovers_the_original_hold() {
    use crate::palw_state_v2::{fast_cycle, fast_cycle::tests::finish, apply_delta_v2, revert_delta_v2};
    let h = Hash64::from_u64_word;
    let point = |n| PalwBlockContextV2 { block: h(n), blue_score: n, daa_score: n, subsidy: 0 };
    for version in [CycleLeaseV1::INDEPENDENT, CycleLeaseV1::RESIDENT] {
        let keys = std::array::from_fn(|i| [71 + i as u8; 2592]);
        // Bind the actual fault and failure reserve before the lease is
        // sealed. The base fixture has less than one full opening of room.
        let (fault, failure, _) = crate::palw_state_v2::minimal_review::protected_court_row_sizes().unwrap();
        let required = fault.checked_add(failure).unwrap();
        let with_budget = |bytes| fast_cycle::tests::lease_fixture_with_profile(keys, version, |profile| {
            profile.review.as_mut().unwrap().max_retained_bytes = bytes;
        });
        let (_, short, short_id, _) = with_budget(required - 1);
        let err = fast_cycle::check_review_court_stock(&short, short_id, 0, 0).unwrap_err();
        assert!(matches!(err.get_ref().and_then(|e| e.downcast_ref::<ClaimCapacityHold>()),
            Some(ClaimCapacityHold::Lease { lease, retained: 0, review: 1 }) if *lease == short_id));
        let (p, parent, lease, extras) = with_budget(required);
        fast_cycle::check_review_court_stock(&parent, lease, 0, 0).unwrap();
        let duty = parent.fast_cycle_lease(lease).unwrap().unwrap();
        let n = duty.lease.first_sequence;
        let cut = duty.lease.intake_cut(&duty.profile, n).unwrap();
        let mut row = bound_offer(&duty);
        let id = row.id();
        let q = assemble(std::slice::from_ref(&row), h(125), point(126), cut).unwrap();
        let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
        write(&mut b, lease, key(OFFER, id), Some(&row)).unwrap();
        write(&mut b, lease, collect_key(lease, n, id), Some(&id)).unwrap();
        write(&mut b, lease, queue_key(lease, n), Some(&q)).unwrap();
        fast_cycle::pending_cycle(&mut b, lease, n, true).unwrap();
        fast_cycle::reserve_review_court_stock(&mut b, lease, id).unwrap();
        // Binding EXEC alone can never discharge a pending Job.
        assert!(fast_cycle::release_review_court_stock(&mut b, lease, id).is_err());
        // Start at the existing Original-expiry decision, before its terminal
        // stock release. The expiry writer retains the Job and frozen queue.
        row.original_fee_released = true;
        write(&mut b, lease, key(OFFER, id), Some(&row)).unwrap();
        let end = duty.lease.coverage_until_ms - duty.profile.origin_ms;
        let (mut held, _) = finish(b, point(299), end - 1);
        let raw = borsh::to_vec(&held.kernel_route.as_ref().unwrap().aux).unwrap();
        held.kernel_route.as_mut().unwrap().aux = borsh::from_slice(&raw).unwrap();
        fast_cycle::validate_state(&held).unwrap();
        let mut b = TransitionBuilder::new(&held, &p, false, false, false, false, &extras);
        fast_cycle::release_review_court_stock(&mut b, lease, id).unwrap();
        let changes = b.entries.len();
        fast_cycle::release_review_court_stock(&mut b, lease, id).unwrap();
        assert_eq!(changes, b.entries.len());
        fast_cycle::sweep(&mut b, 299, end).unwrap();
        fast_cycle::sweep(&mut b, 300, end - 1).unwrap();
        assert_eq!(b.state.fast_cycle_lease(lease).unwrap().unwrap().released_seats, 0);
        fast_cycle::sweep(&mut b, 300, end).unwrap();
        let (after, delta) = finish(b, point(300), end);
        let replay = apply_delta_v2(&held, &delta, &p).unwrap();
        assert_eq!(replay.state_root(), after.state_root());
        assert_eq!(replay.fast_cycle_lease(lease).unwrap().unwrap().closed(), version == CycleLeaseV1::RESIDENT);
        assert_eq!(replay.fast_cycle_offer(id).unwrap(), Some(row));
        assert_eq!(replay.fast_cycle_queue(lease, n).unwrap(), Some(q));
        let undone = revert_delta_v2(&replay, &delta, &p).unwrap();
        assert_eq!(undone.state_root(), held.state_root());
        assert_eq!(apply_delta_v2(&undone, &delta, &p).unwrap().state_root(), after.state_root());
    }
}
