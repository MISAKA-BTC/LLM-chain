//! Native state fixture after the ROLE grant. Signed Ready inputs model an
//! honest private exchange. No networking, holder secrets or Job credits.
use super::super::fast_cycle::tests::{finish, independent_fixture};
use super::*;
use libcrux_ml_dsa::ml_dsa_87;

pub(super) fn joint_ready_fixture() -> (PalwChainStateV2, Hash64) {
    joint_ready_with(independent_fixture)
}

pub(super) fn joint_ready_with(
    grant: impl FnOnce([[u8; 2592]; 4]) -> (
        crate::palw_state_v2::PalwStateParamsV2, PalwChainStateV2, Hash64, crate::palw_state_v2::PalwTransitionExtrasV1,
    ),
) -> (PalwChainStateV2, Hash64) {
    let actors: [_; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([33 + i as u8; 32]));
    let keys: [[u8; 2592]; 4] = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
    let (params, mut state, lease, extras) = grant(keys);
    let duty = state.fast_cycle_lease(lease).unwrap().unwrap();
    let start = duty.profile.cycle_start(102).unwrap() - duty.profile.origin_ms - duty.lease.phases.lead_ms;
    // Cross multiple phase boundaries at once. No polling at an exact Blue.
    // 102 receives only EXEC. 103 starts exchange before 102 closes.
    for (i, (offset, n)) in
        [(17, 0), (600_021, 0), (720_011, 102), (900_021, 0), (1_320_011, 103), (1_500_021, 0)].into_iter().enumerate()
    {
        let blue = 123 + i as u64 * 2;
        let point = PalwBlockContextV2 { block: Hash64::from_u64_word(blue), daa_score: 123 + i as u64, blue_score: blue, subsidy: 0 };
        let elapsed = start + offset;
        let clock = duty.elapsed_clock(elapsed).unwrap();
        let mut b = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        advance(&mut b, &point, elapsed).unwrap();
        if n != 0 {
            let (_, refs) = b.state.fast_vss_plan(lease, n).unwrap().unwrap();
            for (purpose, r) in refs.iter().enumerate() {
                if n == 102 && purpose == 1 {
                    continue;
                }
                let ends = b.state.fast_vss_dealer_ends(r.id()).unwrap().unwrap();
                for dealer in 0..3 {
                    for holder in 0..3 {
                        let mut payload = crypto::ready_message(r.id(), dealer, holder, ends[dealer].unwrap().end).unwrap();
                        let sig = ml_dsa_87::sign(&actors[holder].signing_key, &payload, crypto::READY_CONTEXT, [0; 32]).unwrap();
                        payload.extend_from_slice(sig.as_slice());
                        crypto::verify_ready(&keys, &payload, r.id(), &ends, blue).unwrap();
                        let packet = VerifiedCyclePacketV1 {
                            expected_parent: state.last_point().unwrap().block,
                            storage_key: packet_key(&payload).unwrap().0,
                            row: AcceptedCyclePacketV1 {
                                cycle: cycle_id(lease, n),
                                purpose: purpose as u8,
                                accepted: PhaseCutV1::at(point, clock),
                                payload,
                            },
                        };
                        bind_packet(&mut b, &point, &packet).unwrap();
                        assert!(bind_packet(&mut b, &point, &packet).is_err());
                    }
                }
            }
        }
        let (next, delta) = finish(b, point, elapsed);
        validate_restored_state(&next).unwrap();
        finish_delta(&next, &delta).unwrap();
        if offset == 900_021 {
            assert!(matches!(
                next.fast_vss_cycle(cycle_id(lease, 102)).unwrap().unwrap().outcome,
                Some(PreparationOutcomeV1::Failed(_))
            ));
            assert!(!next.fast_job_window(&duty, 102, clock, blue + 1, point.daa_score).unwrap());
            assert!(next.fast_vss_plan(lease, 103).unwrap().is_some());
        }
        state = next;
    }
    (state, lease)
}

#[test]
fn first_exec_resident_ready_tracks_the_selected_pair_and_original_intake_cut() {
    use crate::palw_bond_budget_v1::first_exec;
    use crate::palw_fast_final600::cycle::CycleLeaseV1;
    use super::super::fast_cycle::tests::lease_fixture;

    for version in [CycleLeaseV1::RESIDENT, CycleLeaseV1::CERTIFIED_SUCCESSOR] {
        let (state, lease) = joint_ready_with(|keys| lease_fixture(keys, version));
        let duty = state.fast_cycle_lease(lease).unwrap().unwrap();
        let at = state.fast_vss_ready(lease, 103).unwrap().unwrap().accepted;
        let elapsed = state.selected_rate_clock_ms().unwrap().unwrap();
        let cut = duty.lease.intake_cut(&duty.profile, 103).unwrap() - duty.profile.origin_ms;
        let child = at.blue_score + 1;
        // No selected handover authorizes the certified successor yet.
        let allowed = version == CycleLeaseV1::RESIDENT;
        assert_eq!(first_exec::current_ready(&state, at.daa_score).unwrap(), allowed);
        assert_eq!(state.first_exec_resident_ready(elapsed, at.blue_score, at.daa_score).unwrap(), Some(false));
        assert_eq!(state.first_exec_resident_ready(elapsed, child, at.daa_score).unwrap(), Some(allowed));
        assert_eq!(state.first_exec_resident_ready(cut, child, at.daa_score).unwrap(), Some(false));
        assert_eq!(state.first_exec_resident_ready(elapsed, child, duty.lease.original_service_until_exclusive_daa).unwrap(), Some(false));
        assert!(state.fast_cycle_collected_offers(lease, 103).unwrap().is_empty());
    }
}

#[test]
fn independent_round_joint_ready_requires_both_and_survives_failed_predecessor() {
    let (state, lease) = joint_ready_fixture();
    let duty = state.fast_cycle_lease(lease).unwrap().unwrap();
    let ready = state.fast_vss_ready(lease, 103).unwrap().unwrap();
    let at = ready.accepted;
    assert_ne!(ready.rounds[0].round, ready.rounds[1].round);
    assert!(!state.fast_job_window(&duty, 103, ConsensusTimeMs(at.clock_ms), at.blue_score, at.daa_score).unwrap());
    assert!(state.fast_job_window(&duty, 103, ConsensusTimeMs(at.clock_ms), at.blue_score + 1, at.daa_score).unwrap());
    // An actual child can jump Blue without advancing DAA. Neither jump
    // buys another intake window, nor can a DAA limit be ignored.
    assert_eq!(state.last_point().unwrap().block, at.block);
    assert!(state.fast_job_window(&duty, 103, ConsensusTimeMs(at.clock_ms), at.blue_score + 7, at.daa_score).unwrap());
    assert!(!state.fast_job_window(&duty, 103, ConsensusTimeMs(at.clock_ms), at.blue_score + 7,
        duty.lease.original_service_until_exclusive_daa).unwrap());
    let cut = duty.lease.intake_cut(&duty.profile, 103).unwrap();
    assert!(!state.fast_job_window(&duty, 103, ConsensusTimeMs(cut), at.blue_score + 1, at.daa_score).unwrap());
    assert!(state.fast_vss_freeze(ready.rounds[1].round).unwrap().is_none());
    assert!(state.fast_cycle_collected_offers(lease, 103).unwrap().is_empty());
    let packet = state.fast_vss_packets(ready.rounds[1].round, true).unwrap().remove(0);
    let k = packet_key(&packet.payload).unwrap().0;
    let mut damaged = state.clone();
    let raw = damaged.kernel_route.as_mut().unwrap().aux.get_mut(&(TABLE, k)).unwrap();
    *raw.last_mut().unwrap() ^= 1;
    assert!(validate_restored_state(&damaged).is_err());
}

#[cfg(unix)]
mod peers;
