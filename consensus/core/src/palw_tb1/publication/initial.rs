//! The first common recovery authenticates the four seats. It is not a
//! predecessor handover and it cannot authorize early publication of its
//! original rounds. Only a distinct, fully funded resident pair can do work.
use crate::{
    Hash64,
    config::params::Params,
    palw_fast_final600::{cycle::CycleLeaseV1, permit::owner_key_commitment},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::vss_public::successor_ready::CommonVssEpoch,
};
use std::io;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "initial resident source differs from selected recovery, keys or capacity")
}

/// Called with the native epoch reconstructed at the source and again at
/// admission. No user-provided counter or prospective schedule is a receipt.
pub fn source_block(state: &PalwChainStateV2, params: &Params, epoch: &CommonVssEpoch) -> io::Result<Hash64> {
    let point = state.last_point().ok_or_else(invalid)?;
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

/// No fresh intake after handover. The historical authority for a paid
/// Original is instead the accepted Job and its own frozen queue.
pub(crate) fn accepts_job(state: &PalwChainStateV2, lease: &CycleLeaseV1, daa: u64) -> io::Result<bool> {
    if !lease.initial_resident() || state.tb1_current_common_handover()?.is_some() {
        return Ok(false);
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

fn service_open(daa: u64, from: u64, until: u64, lease: &CycleLeaseV1) -> bool {
    until == lease.original_service_until_exclusive_daa && (from..until).contains(&daa)
}

#[cfg(test)]
mod tests {
    use super::*;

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
