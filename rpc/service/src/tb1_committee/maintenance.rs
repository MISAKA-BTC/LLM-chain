//! Planned maintenance observes one selected native post-state. A clear
//! result is local to that point and never grants signing or shutdown authority.
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    blockstatus::BlockStatus,
    config::params::Params,
    hashing::header::hash,
    palw_state_v2::{PalwChainStateV2, gc2_protocol_profile::MinimalContract},
    palw_tb1::{
        rebootstrap::RecoveryPurpose,
        vss_public::successor_ready::{CommonVssEpoch, common_round_ref},
    },
};
use std::io;

type Decision = io::Result<Option<&'static str>>;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "missing or inconsistent TB1 maintenance history")
}

pub(crate) fn hold(native: &dyn ConsensusApi, params: &Params, tip: Hash64, daa: u64) -> io::Result<Option<&'static str>> {
    let header = native.get_header(tip).map_err(io::Error::other)?;
    if tip == Hash64::default()
        || header.hash != tip
        || hash(&header) != tip
        || header.daa_score != daa
        || native.get_virtual_daa_score() < daa
        || native.get_block_status_checked_v1(tip).map_err(io::Error::other)? != Some(BlockStatus::StatusUTXOValid)
    {
        return Err(invalid());
    }
    single_read(
        |visit| native.palw_tb1_read_schedule_state(tip, tip, visit),
        |state| inspect(state, params, tip, daa, header.blue_score),
    )
}

// Absence of a callback is distinct from a successfully observed quiet point.
fn single_read<T>(
    read: impl FnOnce(&mut dyn FnMut(&T) -> io::Result<()>) -> io::Result<()>,
    inspect: impl Fn(&T) -> Decision,
) -> Decision {
    let mut result = None;
    read(&mut |state| {
        if result.is_some() {
            result = Some(Err(invalid()));
            return Err(invalid());
        }
        result = Some(inspect(state));
        Ok(())
    })?;
    result.ok_or_else(invalid)?
}

fn inspect(state: &PalwChainStateV2, params: &Params, tip: Hash64, daa: u64, blue: u64) -> Decision {
    let p = state.last_point().ok_or_else(invalid)?;
    if (p.block, p.daa_score, p.blue_score) != (tip, daa, blue) || state.kernel_route_state_v1().is_none() {
        return Err(invalid());
    }
    let profile = params.isolated_gc2_profile_at(daa);
    state.check_gc2_protocol_profile(profile)?;
    if let Some(profile) = profile {
        if state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
            return Ok(Some("gc2-fault"));
        }
    }
    if let Some(a) = state.gc2_minimal_contract()? {
        if Some(a) != params.isolated_gc2_profile().and_then(MinimalContract::configured)
            || params.palw_fast_final600 != Some(a.profile)
            || params.palw_exec_schedule != Some(a.schedule)
        {
            return Err(invalid());
        }
    }

    // Leases can outlive the generation, including its ROLE deadline.
    // Do not infer closure from elapsed time or from a paginated RPC view.
    if !state.fast_cycle_leases()?.is_empty() {
        return Ok(Some("independent-round"));
    }
    if state.tb1_initial_recovery()?.is_some() {
        return Ok(Some("legacy-recovery"));
    }
    let predecessor = params.palw_tb1_bootstrap_plan_at(daa);
    let prepared = predecessor.map(|id| state.tb1_bootstrap_prepared_block(tip, id)).transpose()?.flatten();
    let current = state.tb1_current_common_handover()?;
    let Some(first) = state.tb1_common_initial_recovery()? else {
        if current.is_some() {
            return Err(invalid());
        }
        return Ok(prepared.map(|_| "bootstrap-prepared"));
    };
    let terms = first.terms;
    if terms.genesis != params.genesis.hash
        || terms.generation != 1
        || terms.valid_from_daa > daa
        || Some(terms.predecessor) != predecessor
        || !params.palw_common_recovery_active_at(terms.valid_from_daa)
        || !params.palw_tb1_common_roles_active_at(terms.valid_from_daa)
    {
        return Err(invalid());
    }
    // Reconstruct the selected authority and its immediate parent only.
    // An initial cohort may have expired before collecting all four keys.
    let epoch = CommonVssEpoch::from_state(state)?;
    let (assignment, plan) = match current {
        Some(round) => {
            let row = state.tb1_common_handover(round)?.ok_or_else(invalid)?;
            let active = epoch.as_ref().ok_or_else(invalid)?;
            let parent = CommonVssEpoch::for_role_round(state, row.source_round)?.ok_or_else(invalid)?;
            let edge = state.tb1_cohort_successor(parent.authority_id.ok_or_else(invalid)?)?;
            if row.round() != round
                || row.assignment != active.assignment
                || parent.epoch_number.checked_add(1) != Some(row.epoch_number)
                || edge
                    != Some([row.assignment, active.authority_id.ok_or_else(invalid)?, active.authority_block().ok_or_else(invalid)?])
            {
                return Err(invalid());
            }
            (row.assignment, row.plan)
        }
        None => (terms.assignment(), terms.plan),
    };
    let status = super::generation_status(params, state, tip, daa)?;
    if epoch.is_none() {
        // Absence of a duty or key point is not a partially registered cohort.
        let duty = state.tb1_common_service_duty(assignment).map_err(io::Error::other)?.ok_or_else(invalid)?;
        for seat in 0..4u8 {
            let key = state.tb1_common_duty_keys(assignment, seat)?;
            if key.is_some() != state.tb1_common_key_point(assignment, seat)?.is_some()
                || key.is_some_and(|k| {
                    k.assignment != assignment || k.seat != seat || (k.operator, k.bond) != duty.seats[usize::from(seat)]
                })
            {
                return Err(invalid());
            }
        }
        if status["keysRegistered"].as_u64().is_none_or(|count| count >= 4) {
            return Err(invalid());
        }
    }
    let role = common_round_ref(assignment, RecoveryPurpose::Role);
    let authority = state.tb1_cohort_authority(assignment)?.ok_or_else(invalid)?;
    let successor = state.tb1_cohort_successor(authority)?;
    let selected = state.tb1_common_role_assignment(role)?;
    let freeze = state.tb1_common_role_freeze(role)?;
    if freeze.as_ref().is_some_and(|f| f.round != role || epoch.is_none()) {
        return Err(invalid());
    }
    let until = match (&selected, successor) {
        (None, None) => None,
        (None, Some(_)) => return Err(invalid()),
        (Some(result), certificate) => {
            let frozen = freeze.filter(|f| f.id() == result.freeze).ok_or_else(invalid)?;
            let service = frozen.terms;
            if epoch.is_none()
                || result.round != role
                || service.service_from_daa >= service.service_until_exclusive
                || service.service_until_exclusive > service.evidence_until_exclusive
                || certificate.is_some_and(|[id, _, block]| id != result.freeze || block == Hash64::default())
            {
                return Err(invalid());
            }
            certificate.map(|_| service.service_until_exclusive)
        }
    };
    let windows = plan.rounds.each_ref().map(|r| (r.release_from_daa, r.deadline_exclusive_daa));
    generation_hold(daa, windows, selected.is_some(), until, status["stage"].as_str().ok_or_else(invalid)?)
}

fn generation_hold(daa: u64, windows: [(u64, u64); 3], selected: bool, certified_until: Option<u64>, stage: &str) -> Decision {
    if windows.iter().any(|(start, end)| start >= end) {
        return Err(invalid());
    }
    if windows.iter().any(|(_, end)| daa < *end) {
        return Ok(Some("exchange-open"));
    }
    match (selected, certified_until, stage) {
        (false, None, "RoleExpired") | (true, None, "ScheduleRefused" | "CertificateExpired") => Ok(None),
        (true, Some(end), "SuccessorExpired") if end > 0 && daa >= end => Ok(None),
        _ => Ok(Some("handover-pending")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_checked_observation_is_required() {
        let quiet = |_: &u8| Ok(None);
        assert!(single_read(|_| Ok(()), quiet).is_err());
        assert!(
            single_read(
                |visit| {
                    visit(&0)?;
                    visit(&1)
                },
                quiet
            )
            .is_err()
        );
        assert!(
            single_read(
                |visit| {
                    visit(&0)?;
                    Err(invalid())
                },
                quiet
            )
            .is_err()
        );
        assert!(single_read(|visit| visit(&0u8), |_| Err(invalid())).is_err());
        assert_eq!(single_read(|visit| visit(&0), quiet).unwrap(), None);
    }

    #[test]
    fn every_exchange_must_reach_its_exclusive_end() {
        for mask in 0..8 {
            let windows = std::array::from_fn(|i| (1, if mask & (1 << i) == 0 { 10 } else { 11 }));
            assert_eq!(generation_hold(10, windows, false, None, "RoleExpired").unwrap().is_none(), mask == 0);
        }
        assert!(generation_hold(10, [(1, 1); 3], false, None, "RoleExpired").is_err());
    }

    #[test]
    fn certified_service_blocks_even_after_all_exchanges() {
        let check = |daa, stage| generation_hold(daa, [(1, 10); 3], true, Some(20), stage).unwrap();
        assert!(check(19, "SuccessorExpired").is_some());
        assert!(check(19, "WaitingForService").is_some());
        assert!(check(20, "RecheckSuccessorStart").is_some());
        assert!(check(20, "CertificateExpired").is_some());
        assert_eq!(check(20, "SuccessorExpired"), None);
    }

    #[test]
    fn missing_or_unrecognized_handover_state_never_clears() {
        for stage in ["ScheduleRefused", "CertificateExpired"] {
            assert_eq!(generation_hold(10, [(1, 10); 3], true, None, stage).unwrap(), None);
            assert!(generation_hold(10, [(1, 10); 3], false, None, stage).unwrap().is_some());
        }
        for stage in ["SuccessorExpired", "AwaitingCertificate", "HistoryUnavailable", ""] {
            assert!(generation_hold(10, [(1, 10); 3], true, None, stage).unwrap().is_some());
        }
    }
}
