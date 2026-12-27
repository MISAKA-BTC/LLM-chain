use kaspa_consensus_core::{
    Hash64,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{rebootstrap::RecoveryPurpose, vss_public::successor_ready::common_round_ref},
};
use serde_json::{Value, json};
use std::io;

/// A retained initial authorization is never evidence that the first cohort is still serving.
/// Report only public records at this exact selected point. This view grants no signing authority.
pub(crate) fn status(state: &PalwChainStateV2, tip: Hash64, daa: u64) -> io::Result<Value> {
    let missing = || io::Error::other("incomplete TB1 generation history");
    if state.last_point().is_none_or(|p| p.block != tip || p.daa_score != daa) {
        return Err(missing());
    }
    let (assignment, generation, block, plan) = match state.tb1_current_common_handover()? {
        Some(round) => {
            let accepted = state.tb1_common_handover(round)?.filter(|r| r.round() == round).ok_or_else(missing)?;
            (accepted.assignment, accepted.epoch_number, accepted.block, accepted.plan)
        }
        None => {
            let first = state.tb1_common_initial_recovery()?.ok_or_else(missing)?;
            (first.terms.assignment(), first.terms.generation, first.block, first.terms.plan)
        }
    };
    let round = common_round_ref(assignment, RecoveryPurpose::Role);
    let key_count = |id| -> io::Result<usize> {
        let mut count = 0;
        for seat in 0..4 {
            count += usize::from(state.tb1_common_duty_keys(id, seat)?.is_some());
        }
        Ok(count)
    };
    let current_keys = key_count(assignment)?;
    let authority = state.tb1_cohort_authority(assignment)?.ok_or_else(missing)?;
    let successor = state.tb1_cohort_successor(authority)?;
    let freeze = state.tb1_common_role_freeze(round)?;
    let selected = state.tb1_common_role_assignment(round)?;
    // The initial plan can remain in history for many generations. Expose
    // only the EXEC cut and joint receipt for the selected assignment.
    let exec = &plan.rounds[0];
    let joint = state.tb1_common_joint_ready(assignment)?;
    if joint.as_ref().is_some_and(|r| r.plan != assignment) {
        return Err(missing());
    }
    let deadline = plan.rounds[2].deadline_exclusive_daa;
    // This upper bound concerns this cohort only. Independent leases and
    // a pending successor remain separate barriers to a planned outage.
    let exchange_end = plan.rounds.iter().map(|r| r.deadline_exclusive_daa).max().ok_or_else(missing)?;
    let mut status = json!({
        "assignment":assignment, "generation":generation, "startBlock":block, "authority":authority,
        "roleRound":round, "roleDeadlineExclusiveDaa":deadline, "keysRegistered":current_keys,
        "exchangeUntilExclusiveDaa":exchange_end,
        "execWindow": {
            "freezeBlue": exec.vss_and_freeze_blue[5],
            "releaseFromDaa": exec.release_from_daa,
            "jointReadyBlock": joint.map(|r| r.block),
        },
        "signingAuthorized":false, "successor":null,
    });
    let stage = if let Some(result) = selected {
        let frozen = freeze.filter(|f| f.id() == result.freeze).ok_or_else(missing)?;
        let keys = key_count(result.freeze)?;
        let mut next = json!({
            "assignment":result.freeze, "resultBlock":result.block, "keysRegistered":keys,
            "serviceFromDaa":frozen.terms.service_from_daa, "serviceUntilExclusive":frozen.terms.service_until_exclusive,
            "evidenceUntilExclusive":frozen.terms.evidence_until_exclusive, "commitment":frozen.terms.next_schedule,
        });
        let mut refused = false;
        if let Some(decision) = state.tb1_generation_decision(result.freeze)? {
            match decision.opening() {
                Ok(opening) => next["derivedSchedule"] = json!(opening.commitment()),
                Err(reason) => {
                    next["refusal"] = json!(reason.to_string());
                    refused = true;
                }
            }
        }
        let stage = if let Some([id, auth, certificate]) = successor {
            if refused || keys != 4 || id != result.freeze || state.tb1_cohort_authority(id)? != Some(auth) {
                return Err(missing());
            }
            next["authority"] = json!(auth);
            next["certificateBlock"] = json!(certificate);
            if daa >= frozen.terms.service_until_exclusive {
                "SuccessorExpired"
            } else if daa < frozen.terms.service_from_daa || plan.rounds.iter().any(|r| daa < r.deadline_exclusive_daa) {
                "WaitingForService"
            } else {
                "RecheckSuccessorStart"
            }
        } else if refused {
            "ScheduleRefused"
        } else if daa >= deadline {
            "CertificateExpired"
        } else if keys < 4 {
            "AwaitingSuccessorKeys"
        } else {
            "AwaitingCertificate"
        };
        status["successor"] = next;
        stage
    } else if successor.is_some() {
        return Err(missing());
    } else if daa >= deadline {
        "RoleExpired"
    } else if current_keys != 4 {
        "AwaitingInitialKeys"
    } else if freeze.is_some() {
        "AwaitingRolePublication"
    } else {
        "AwaitingRoleFreeze"
    };
    status["stage"] = json!(stage);
    Ok(status)
}
