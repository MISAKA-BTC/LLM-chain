//! Exercise the state lookup used by Original quoting. Job economics, signature
//! and payment validation belong to separate tests. No live debit is made here.
use super::*;
use crate::palw_fast_final600::{CycleTermsV1, cycle::CycleLeaseV1};
use crate::palw_state_v2::fast_cycle::tests::lease_fixture;

#[test]
fn independent_round_original_quote_preserves_both_anchors_and_the_exact_slot() {
    let h = Hash64::from_u64_word;
    let point = |n| PalwBlockContextV2 { block: h(n), blue_score: n, daa_score: n, subsidy: 0 };
    for version in [1, CycleLeaseV1::INDEPENDENT] {
        let keys = std::array::from_fn(|i| [71 + i as u8; 2592]);
        let (_, mut state, lease, _) = lease_fixture(keys, version);
        let duty = state.fast_cycle_lease(lease).unwrap().unwrap();
        let profile = duty.profile;
        let n = duty.lease.first_sequence;
        let cut = duty.lease.intake_cut(&profile, n).unwrap();
        // Seed only the ledger shape read by the quote's registration guard.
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
        let id = offer.id();
        let reward = offer.reward_reservation();
        let row = AcceptedJobOfferV1 {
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
        };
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
