//! Read-only successor evidence. A missing selected key is not evidence
//! about signatures, availability of a remote signer or a relay attempt.
use super::*;
use kaspa_consensus_core::{
    api::ConsensusApi,
    palw_tb1::common_role::{
        funded,
        handover::{authorization::Statement, generation::key_intake},
    },
};

fn invalid() -> io::Error {
    io::Error::other("inconsistent selected TB1 registration evidence")
}

fn progress(mask: u8, certified: bool, daa: u64, end: u64) -> io::Result<Value> {
    if mask > 15 || (certified && mask != 15) {
        return Err(invalid());
    }
    let missing: Vec<_> = (0..4u8).filter(|i| mask & (1 << i) == 0).collect();
    Ok(json!({
        "requiredKeys":4, "requiredPredecessorVotes":3, "missingSeats":missing,
        "certificateSelected":certified, "certificateDeadlineExclusiveDaa":end,
        "certificateWindowExpired":!certified && daa >= end,
    }))
}

/// Keep header reads and retained ballot verification off the maintenance path.
pub(crate) fn observed(params: &Params, state: &PalwChainStateV2, tip: Hash64, daa: u64, api: &dyn ConsensusApi) -> io::Result<Value> {
    let mut view = status(params, state, tip, daa)?;
    let rules = params.palw_tb1_generation;
    view["roleProtection"] = json!({
        "activationDaa":rules.map(|r| r.activation_daa),
        "candidateIntentRequired":view.get("candidateIntentRequired"),
        "fundedControlsActive":funded::active(params, daa),
        "keyIntakeEnabled":key_intake::enabled(params, daa),
        "localFeeReservation":"Unknown",
    });
    let Some(selected) = state.tb1_common_role_assignment(serde_json::from_value(view["roleRound"].clone())?)? else {
        return Ok(view);
    };
    if view["candidateIntentRequired"] == true {
        kaspa_consensus_core::palw_tb1::common_role::intent::verify_elected_lock(state, &selected)?;
    }
    let id = selected.freeze;
    let next = &mut view["successor"];
    if next["assignment"] != json!(id) {
        return Err(invalid());
    }
    let duty = state.tb1_common_service_duty(id).map_err(io::Error::other)?.ok_or_else(invalid)?;
    let locked = state.tb1_role_key_lock(id)?;
    let mut seats = Vec::with_capacity(4);
    let mut mask = 0u8;
    for (index, member) in selected.seats.iter().enumerate() {
        if duty.seats[index] != (member.operator, member.bond) {
            return Err(invalid());
        }
        let seat = index as u8;
        let mut row = json!({"seat":seat,"operator":member.operator,"bond":member.bond});
        match key_intake::selected_binding(state, id, seat)? {
            None => row["state"] = json!("NotSelected"),
            Some((key, block, blue)) if key.operator == member.operator && key.bond == member.bond => {
                mask |= 1 << seat;
                row["state"] = json!("SelectedAccepted");
                row["block"] = json!(block);
                row["blueScore"] = json!(blue);
                row["commitment"] = json!(key.successor_key_commitment());
            }
            _ => return Err(invalid()),
        }
        seats.push(row);
    }
    let end = next["certificateDeadlineExclusiveDaa"].as_u64().ok_or_else(invalid)?;
    let certified = next.get("certificateBlock").is_some();
    let mut evidence = progress(mask, certified, daa, end)?;
    evidence["seats"] = json!(seats);
    evidence["intentLocked"] = json!(locked.is_some());
    if certified {
        let authority = state.tb1_cohort_authority(id)?.ok_or_else(invalid)?;
        let (statement, _, voters) = Statement::certified_with_voters(params, state, authority)?;
        if statement.deadline_exclusive_daa != end || statement.freeze != id || statement.role_round != selected.round {
            return Err(invalid());
        }
        evidence["predecessorVoters"] = json!(voters);
    }
    // Never present a missing history as available capacity.
    evidence["selectedIntake"] = match key_intake::window_at(params, state, api, daa)? {
        Some(key_intake::Window::Active(hold)) if hold.assignment == id && hold.pending == (!mask & 15) => {
            let remaining = hold.remaining_edges();
            json!({"state":"Protected","edge":hold.edge,"remainingEdges":remaining,
                "insufficientForPending":hold.pending.count_ones() > u32::from(remaining)})
        }
        Some(key_intake::Window::Elapsed(assignment)) if assignment == id => {
            if mask == 15 {
                json!({"state":"NoActiveHold"})
            } else {
                json!({"state":"Exhausted","remainingEdges":0,"insufficientForPending":true})
            }
        }
        Some(_) => return Err(invalid()),
        None => json!({"state":"NoActiveHold"}),
    };
    next["keyRegistration"] = evidence;
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_partial_roster_remains_uncertified_even_at_cutoff() {
        for mask in 0u8..16 {
            let row = progress(mask, false, 49, 50).unwrap();
            assert_eq!(row["missingSeats"].as_array().unwrap().len(), 4 - mask.count_ones() as usize);
            assert_eq!(row["certificateWindowExpired"], false);
            assert_eq!(progress(mask, false, 50, 50).unwrap()["certificateWindowExpired"], true);
            assert_eq!(progress(mask, true, 50, 50).is_ok(), mask == 15);
        }
        assert_eq!(progress(4, false, 50, 50).unwrap()["missingSeats"], json!([0, 1, 3]));
        assert_eq!(progress(13, false, 50, 50).unwrap()["missingSeats"], json!([1]));
        assert!(!progress(15, true, 50, 50).unwrap()["certificateWindowExpired"].as_bool().unwrap());
    }
}
