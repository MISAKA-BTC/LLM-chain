//! A direct start or a legacy common recovery authenticates the four
//! seats. Only a distinct, fully funded resident pair can do paid work
//! on this path. These checks do not alter the fixed rounds of a recovery.
use crate::{
    Hash64,
    config::params::Params,
    palw_fast_final600::{cycle::CycleLeaseV1, permit::owner_key_commitment},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{direct::StartReceipt, stage_capacity::Reservation, vss_public::successor_ready::CommonVssEpoch},
};
use std::io;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "initial resident source differs from selected start, keys or capacity")
}

/// Check the immutable rows before exposing a direct epoch, including
/// to holder readers without a Params argument. No old recovery can
/// coexist with a direct start or supply a missing registration.
pub(crate) fn check_direct(
    state: &PalwChainStateV2,
    start: &StartReceipt,
    commitments: &[Hash64; 4],
    reservation: Option<&Reservation>,
) -> io::Result<()> {
    let row = reservation.ok_or_else(invalid)?;
    if state.tb1_common_initial_recovery()?.is_some()
        || state.tb1_initial_recovery()?.is_some()
        || [start.block, start.parent, start.assignment, start.authority, start.configuration, start.transaction]
            .contains(&Hash64::default())
        || start.parent == start.block
        || start.commitments != *commitments
        || state.tb1_initial_successor_keys(start.assignment)?.as_ref() != Some(commitments)
        || row.assignment != start.assignment
        || row.policy != start.policy
        || row.id() != start.reservations
        || row.accepted_daa != start.daa
        || row.accepted_blue != start.blue
        || start.service_from_daa >= start.service_until_exclusive
        || start.daa >= start.service_until_exclusive
        || start.service_until_exclusive >= start.evidence_until_exclusive
    {
        return Err(invalid());
    }
    row.check_plan_intervals(&start.plan, start.evidence_until_exclusive)
}

/// Called with the native epoch reconstructed at the source and again at
/// admission. No user-provided counter or prospective schedule is a receipt.
pub fn source_block(state: &PalwChainStateV2, params: &Params, epoch: &CommonVssEpoch) -> io::Result<Hash64> {
    let point = state.last_point().ok_or_else(invalid)?;
    if epoch.direct_initial() {
        let start = state.tb1_common_direct_start()?.ok_or_else(invalid)?;
        let config = crate::palw_tb1::direct::Config::selected(params)?;
        start.validate(config, params)?;
        if config.resolve(params)? != start.seats
            || !params.resident_service_v3_active_at(start.daa)
            || params.palw_fast_final600_at(start.daa).is_none_or(|p| p.network != start.network)
            || state.tb1_current_common_handover()?.is_some()
            || epoch.epoch_number != 1
            || epoch.assignment != start.assignment
            || epoch.activated_at != start.block
            || epoch.authority_block() != Some(start.block)
            || epoch.authority_id != Some(start.authority)
            || epoch.capacity_policy != Some(start.policy)
            || params.palw_tb1_stage_capacity_policy().is_none_or(|p| p.id() != start.policy)
            || !selected_start(start.block, start.blue, start.daa, point.block, point.blue_score, point.daa_score)
            || point.daa_score >= start.service_until_exclusive
        {
            return Err(invalid());
        }
        return Ok(start.block);
    }
    if params.palw_tb1_direct.is_some() {
        return Err(invalid());
    }
    let recovery = state.tb1_common_initial_recovery()?.ok_or_else(invalid)?;
    let reservation = state.tb1_stage_reservation(epoch.assignment)?.ok_or_else(invalid)?;
    let terms = &recovery.terms;
    if !params.resident_service_v3_active_at(point.daa_score)
        || state.tb1_current_common_handover()?.is_some()
        || terms.genesis != params.genesis.hash
        || terms.generation != 1
        || epoch.epoch_number != 1
        || terms.assignment() != epoch.assignment
        || recovery.block == Hash64::default()
        || epoch.authority_block() != Some(recovery.block)
        || epoch.authority_id.is_none_or(|id| id == Hash64::default())
        || !epoch.key_blocks.contains(&epoch.activated_at)
        || epoch.key_blocks.iter().any(|id| *id == Hash64::default() || *id == recovery.block)
        || reservation.assignment != epoch.assignment
        || Some(reservation.policy) != epoch.capacity_policy
        || !(terms.valid_from_daa..terms.deadline_exclusive_daa).contains(&reservation.accepted_daa)
        || reservation.accepted_blue >= point.blue_score
        || reservation.accepted_daa > point.daa_score
        || point.daa_score >= terms.terms.service_until_exclusive
    {
        return Err(invalid());
    }
    reservation.check_plan_intervals(&terms.plan, terms.terms.evidence_until_exclusive)?;
    Ok(recovery.block)
}

// Registration precedes the direct start. The start child itself is
// already the first eligible source; do not require a later Blue or DAA.
fn selected_start(block: Hash64, blue: u64, daa: u64, tip: Hash64, tip_blue: u64, tip_daa: u64) -> bool {
    if tip == block { (tip_blue, tip_daa) == (blue, daa) } else { tip_blue > blue && tip_daa >= daa }
}

/// No fresh intake after handover. The historical authority for a paid
/// Original is instead the accepted Job and its own frozen queue.
pub(crate) fn accepts_job(state: &PalwChainStateV2, lease: &CycleLeaseV1, daa: u64) -> io::Result<bool> {
    if !lease.initial_resident() || state.tb1_current_common_handover()?.is_some() {
        return Ok(false);
    }
    if let Some(start) = state.tb1_common_direct_start()? {
        return direct_job(state, &start, lease, daa);
    }
    let Some(receipt) = state.tb1_common_initial_recovery()? else { return Ok(false) };
    let recovery = &receipt.terms;
    if recovery.generation != 1
        || recovery.assignment() != lease.role_assignment
        || !service_open(daa, recovery.terms.service_from_daa, recovery.terms.service_until_exclusive, lease)
        || recovery.terms.evidence_until_exclusive != lease.original_evidence_until_exclusive_daa
    {
        return Ok(false);
    }
    let Some(role) = CommonVssEpoch::from_state(state)? else { return Ok(false) };
    Ok(role.assignment == lease.role_assignment
        && role.epoch_number == 1
        && role.authority_block() == Some(receipt.block)
        && role.capacity_policy.is_some()
        && role.keys.iter().zip(&lease.operational_keys).all(|(k, id)| owner_key_commitment(k) == *id))
}

// A selected direct start owns its original ROLE round even after
// handover. Only accepts_job above can authorize fresh intake.
pub(crate) fn direct_job(state: &PalwChainStateV2, start: &StartReceipt, lease: &CycleLeaseV1, daa: u64) -> io::Result<bool> {
    use crate::palw_tb1::{rebootstrap::RecoveryPurpose, vss_public::successor_ready::common_round_ref};
    if !lease.initial_resident()
        || start.network != lease.network
        || start.assignment != lease.role_assignment
        || lease.source_anchor != start.block
        || !service_open(daa, start.service_from_daa, start.service_until_exclusive, lease)
        || start.evidence_until_exclusive != lease.original_evidence_until_exclusive_daa
    {
        return Ok(false);
    }
    let round = common_round_ref(start.assignment, RecoveryPurpose::Role);
    let role = CommonVssEpoch::for_role_round(state, round)?.ok_or_else(invalid)?;
    Ok(role.direct_initial()
        && role.epoch_number == lease.role_epoch
        && role.assignment == start.assignment
        && role.authority_block() == Some(start.block)
        && role.authority_id == Some(start.authority)
        && role.keys.iter().zip(&lease.operational_keys).all(|(k, id)| owner_key_commitment(k) == *id))
}

fn service_open(daa: u64, from: u64, until: u64, lease: &CycleLeaseV1) -> bool {
    until == lease.original_service_until_exclusive_daa && (from..until).contains(&daa)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_start_uses_the_selected_child_including_stalled_daa_and_blue_jumps() {
        let h = Hash64::from_u64_word;
        assert!(selected_start(h(7), 24, 5, h(7), 24, 5));
        assert!(selected_start(h(7), 24, 5, h(8), 30, 5));
        assert!(!selected_start(h(7), 24, 5, h(7), 24, 6));
        assert!(!selected_start(h(7), 24, 5, h(8), 24, 5));
        assert!(!selected_start(h(7), 24, 5, h(8), 31, 4));
    }

    #[test]
    fn one_initial_term_derives_two_distinct_pairs_without_reusing_a_fixed_round() {
        use crate::{
            palw_fast_final600::{PAYLOAD_EXPIRE_MS, cycle::CyclePlanV1},
            palw_tb1::{rebootstrap::RecoveryPurpose, vss_public::successor_ready::common_round_ref},
        };
        let checked = crate::palw_state_v2::fast_cycle::tests::fixture().2;
        let profile = &checked.receipt().profile;
        let mut lease = checked.receipt().lease;
        lease.role_epoch = 1;
        lease.version = CycleLeaseV1::RESIDENT;
        lease.first_sequence = CycleLeaseV1::preparation_floor(0).unwrap();
        lease.end_sequence_exclusive = lease.first_sequence + 2;
        lease.coverage_until_ms = profile.cycle_start(lease.first_sequence + 1).unwrap() + PAYLOAD_EXPIRE_MS;
        lease.seal_intents();
        let a = CyclePlanV1::independent(&lease, lease.first_sequence).unwrap();
        let b = CyclePlanV1::independent(&lease, lease.first_sequence + 1).unwrap();
        let mut used = std::collections::BTreeSet::new();
        for purpose in RecoveryPurpose::ORDERED {
            used.insert(common_round_ref(lease.role_assignment, purpose));
        }
        for plan in [a, b] {
            assert_eq!(plan.source_anchor, lease.source_anchor);
            for round in plan.round_refs(&lease, profile).unwrap() {
                assert!(used.insert(round.id()));
            }
        }
        let replay = CyclePlanV1 { panel_context: a.panel_context, ..b };
        assert!(replay.round_refs(&lease, profile).is_err());
        assert!(CyclePlanV1::independent(&lease, lease.end_sequence_exclusive).is_err());
    }

    #[test]
    fn initial_service_uses_signed_duty_bounds_without_a_release_daa() {
        let mut lease = crate::palw_state_v2::fast_cycle::tests::fixture().2.receipt().lease;
        lease.version = CycleLeaseV1::RESIDENT;
        lease.role_epoch = 1;
        lease.original_service_until_exclusive_daa = 457;
        assert!(lease.initial_resident());
        assert!(!service_open(156, 157, 457, &lease));
        assert!(service_open(157, 157, 457, &lease));
        assert!(service_open(276, 157, 457, &lease));
        assert!(service_open(456, 157, 457, &lease));
        assert!(!service_open(457, 157, 457, &lease));
        assert!(!service_open(270, 157, 458, &lease));
        assert!(!accepts_job(&PalwChainStateV2::genesis(), &lease, 157).unwrap());
        lease.role_epoch = 2;
        assert!(!lease.initial_resident());
        lease.role_epoch = 1;
        for version in [1, CycleLeaseV1::INDEPENDENT, CycleLeaseV1::CERTIFIED_SUCCESSOR] {
            lease.version = version;
            assert!(!lease.initial_resident());
        }
    }
}
