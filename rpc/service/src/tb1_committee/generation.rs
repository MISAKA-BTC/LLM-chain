mod observation;
pub(crate) use observation::observed;

use kaspa_consensus_core::{
    Hash64, config::params::Params,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{rebootstrap::RecoveryPurpose, vss_public::successor_ready::common_round_ref},
};
use serde_json::{Value, json};
use std::io;

/// A retained initial authorization is never evidence that the first cohort is still serving.
/// Report only public records at this exact selected point. This view grants no signing authority.
pub(crate) fn status(params: &Params, state: &PalwChainStateV2, tip: Hash64, daa: u64) -> io::Result<Value> {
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
    if params.palw_tb1_generation.is_some_and(|rule| rule.candidate_intent && daa >= rule.activation_daa) {
        let (required, rows) = kaspa_consensus_core::palw_tb1::common_role::intent::selected_status(params, state, round)?;
        if rows.assigned != selected.is_some() || rows.frozen_candidates != freeze.as_ref().map(|f| f.candidates.len()) {
            return Err(missing());
        }
        status["candidateIntentRequired"] = json!(required);
        status["candidateIntent"] = json!(rows);
        status["registrationUntilExclusiveBlue"] = json!(plan.rounds[2].vss_and_freeze_blue[5]);
        status["registrationUntilExclusiveDaa"] = json!(plan.rounds[2].release_from_daa);
    }
    let stage = if let Some(result) = selected {
        let frozen = freeze.filter(|f| f.id() == result.freeze).ok_or_else(missing)?;
        let keys = key_count(result.freeze)?;
        // Same upper bound as Statement::from_predecessor, even when ROLE lasts longer.
        let prior = state.tb1_common_service_duty(assignment).map_err(io::Error::other)?.ok_or_else(missing)?;
        let certificate_end = deadline.min(prior.service_until_exclusive);
        let mut next = json!({
            "certificateDeadlineExclusiveDaa":certificate_end,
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
        } else if daa >= certificate_end {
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

// A generation profile may be installed for a future draw. Never infer
// enrollment for the current assignment solely from its activation DAA.
pub(crate) fn policy(common: bool, possible: bool, generation: &Value) -> &'static str {
    if !common { return "preCommonRoles"; }
    if !possible { return "allEligibleBondOwners"; }
    match generation.get("candidateIntentRequired").and_then(Value::as_bool) {
        Some(true) => "eligibleBondOwnersWithIntent",
        Some(false) => "allEligibleBondOwners",
        None => "undetermined",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn committee_policy_distinguishes_history_gaps_from_a_legacy_generation() {
        let enrolled = json!({"candidateIntentRequired": true});
        assert_eq!(policy(false, false, &enrolled), "preCommonRoles");
        assert_eq!(policy(true, false, &Value::Null), "allEligibleBondOwners");
        assert_eq!(policy(true, true, &enrolled), "eligibleBondOwnersWithIntent");
        assert_eq!(policy(true, true, &json!({"candidateIntentRequired":false})), "allEligibleBondOwners");
        for row in [Value::Null, json!({"stage":"HistoryUnavailable"}), json!({"candidateIntentRequired":null})] {
            assert_eq!(policy(true, true, &row), "undetermined");
        }
    }
}
