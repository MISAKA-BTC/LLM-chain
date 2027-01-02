//! Read only the supplied selected state. The GC2 numerical rule identifies
//! a TIR program and layout. RFC-0007 §11's ModelExecutionRule also binds the
//! Panel, Court, material and work policies. No current carrier attests that
//! update record, so neither an admission vote nor a class version supplies it.
use super::*;
use kaspa_consensus_core::palw_tb1::mad2_authority::AdmissionAuthorityReceipt;

fn electorate(
    policy: Hash64,
    version: u64,
    deadline: u64,
    authority: AdmissionAuthorityReceipt,
    roster: Option<(u64, Hash64, Hash64, u64)>,
) -> io::Result<Value> {
    if authority.policy != policy || authority.version != version || roster.is_some_and(|(_, _, _, until)| deadline > until) {
        return Err(invalid("MAD2 admission differs from the authority frozen at its opening"));
    }
    Ok(json!({
        "block":authority.block, "marker":Hash64::from_bytes(authority.marker),
        "policy":authority.policy, "policyVersion":authority.version.to_string(),
        "rosterEpoch":roster.map(|r| r.0.to_string()),
        "serviceUntilExclusiveDaa":roster.map(|r| r.3.to_string())
    }))
}

// A listing can happen in a later block than the YES. Its position is
// branch-relative. Never attach the first opening to a new generation.
fn first_opening(
    receipt: Option<(u64, Hash64, Hash64, Hash64)>,
    block: Hash64,
    anchor: Hash64,
    generation: u64,
    yes: bool,
) -> Option<Value> {
    let (position, proposal, decision, opened) = receipt?;
    (yes && generation == 1 && proposal == anchor && decision == block)
        .then(|| json!({"position":position.to_string(),"decision":decision,"anchor":proposal,"block":opened}))
}

pub(super) fn admission(params: &Params, state: &PalwChainStateV2, block: Hash64, row: AdmissionDecision) -> io::Result<Value> {
    let proposal = &row.proposal;
    let authority = state
        .frozen_admission_authority(row.anchor)
        .map(|a| electorate(proposal.policy, proposal.policy_version, proposal.deadline_exclusive, a, state.mad2_generation(a.block)))
        .transpose()?;
    let mut doc = decision(block, row);
    doc["admissionEvidence"] = json!({
        "action":"MODEL_ADMISSION", "policy":proposal.policy,
        "voteDeadlineExclusiveDaa":proposal.deadline_exclusive.to_string(),
        "evidenceDeadlineExclusiveDaa":state.model_evidence_deadline(row.anchor).map(|d| d.to_string()),
        "openingAuthority":authority, "quorumMarker":Hash64::from_bytes(row.marker),
        "firstExecOpening":first_opening(state.first_exec_selected_opening(proposal.model), block, row.anchor, proposal.generation, row.yes),
        "opposingQuorums":state.common_admission_conflict(row.anchor).map(|(yes,no)|json!({"yes":yes,"no":no}))
    });
    if let Some(quorum) = state.mad2_retained_quorum(params, block) {
        doc["admissionEvidence"]["quorum"] = quorum;
    }
    Ok(doc)
}

fn unavailable_update() -> Value {
    json!({
        "action":"MODEL_RULE_UPDATE","status":"unobserved",
        "decision":null,"generation":null,"ruleHash":null,"activationExecEpoch":null,
        "reason":"noAuthenticatedModelRuleUpdateRecord"
    })
}

// The admission index excludes collisions with validated genesis work.
// Reuse exactly the new-input guard and keep its outcome separate from the
// opening contract. A failed current read cannot revoke a retained claim.
fn paid_model(
    kernel: Option<Hash64>,
    read: io::Result<Option<(Hash64, Hash64)>>,
    proposal: impl FnOnce(Hash64) -> Option<Hash64>,
) -> Value {
    let (status, input) = match read {
        Ok(Some((reference, descriptor))) if kernel.is_some() => {
            let original = proposal(reference);
            let source = if original.is_some() { "MODEL_ADMISSION" } else { "genesis-work-v1" };
            ("matched", json!({"source":source,"reference":reference,"descriptor":descriptor,"proposal":original}))
        }
        Ok(None) => ("unavailable", Value::Null),
        Ok(Some(_)) | Err(_) => ("unobserved", Value::Null),
    };
    json!({"activeKernel":kernel,"status":status,"input":input})
}

// A current numerical rule is only one prerequisite for a subsequent
// paid Job. Resolve the effective intake profile and metered model again
// at the selected clock, without changing any retained EXEC fields.
fn next_job(
    params: &Params,
    state: &PalwChainStateV2,
    model: Hash64,
    evaluated: u64,
    source: Option<(Hash64, Hash64)>,
    numerical: Option<Hash64>,
) -> (Value, Option<(Hash64, Hash64)>) {
    let profile = params.isolated_gc2_profile_at(evaluated);
    let metered = params.palw_fast_final600_at(evaluated).is_some_and(|p| p.meter.is_some());
    let work = if metered {
        source.and_then(|(decision, descriptor)| {
            let work = state.verified_model_work(params, model, decision, evaluated).ok()??;
            let record = work.model();
            if work.decision() != decision
                || work.generation() == 0
                || record.model != model
                || record.descriptor != descriptor
                || state.class(&model)?.artifact_root != record.artifact
                || record.kernel_contract
                    != kaspa_consensus_core::palw_tb1::mad2_admission::registration::active_kernel(params, evaluated)?
                || state.tir_class_v1(&model)?.tokenizer_id != record.tokenizer
            {
                return None;
            }
            Some(json!({"modelVersion":work.model_version(),"modelGeneration":work.generation().to_string(),
                "decision":decision,"descriptor":descriptor,"artifact":record.artifact,"kernel":record.kernel_contract}))
        })
    } else {
        None
    };
    let confirmed = source.filter(|_| profile.is_some() && numerical.is_some() && (!metered || work.is_some()));
    let report = json!({"parent":state.last_point().map(|p|p.block),"model":model,
        "atDaa":evaluated.to_string(),"profile":profile.map(|p|json!({
        "id":p.id(),"activationDaa":p.manifest().activation_daa.to_string()})),
        "numericalRule":numerical, "meterRequired":metered,"verifiedModel":work});
    (report, confirmed)
}

pub(super) fn selection(
    params: &Params,
    state: &PalwChainStateV2,
    model: Hash64,
    evaluated: u64,
    profile_at: u64,
) -> io::Result<(Option<Hash64>, Value, Option<(Hash64, Hash64)>)> {
    let parent = state.last_point().ok_or_else(|| invalid("missing committed rule selection parent"))?;
    let class = state.class(&model);
    let tir = state.tir_class_v1(&model);
    let numerical = tir
        .map(|record| {
            record.check_program_v1().map_err(invalid)?;
            if record.facts.class_id != model {
                return Err(invalid("selected TIR facts belong to another class"));
            }
            Ok(numerical_rule(record.graph_ir_root, record.layout_digest))
        })
        .transpose()?;
    let profile = params.isolated_gc2_profile_at(profile_at);
    let kernel = kaspa_consensus_core::palw_tb1::mad2_admission::registration::active_kernel(params, evaluated);
    let input = state.paid_model_input_at(params, model, evaluated);
    let (next, confirmed) = next_job(params, state, model, evaluated, input.as_ref().ok().copied().flatten(), numerical);
    let mut paid = paid_model(kernel, input, |reference| state.common_admission_decision(reference).map(|row| row.proposal.proposal_id));
    if params.isolated_genesis_model(model).is_some() && paid["status"] == "matched" {
        paid["input"]["source"] = json!("isolated-genesis-v1");
    }
    let evidence = json!({
        "parent":parent.block,"model":model,"evaluatedDaa":evaluated.to_string(),
        "classRegisteredDaa":class.map(|row|row.registered_daa.to_string()),
        "currentArtifact":class.map(|row|row.artifact_root),
        "numericalRule":numerical,"paidModel":paid,"nextJob":next,
        "profileCheckedAtDaa":profile_at.to_string(),
        "baseProfile":profile.map(|p|json!({"id":p.id(),"activationDaa":p.manifest().activation_daa.to_string()})),
        "ruleUpdate":unavailable_update()
    });
    Ok((numerical, evidence, confirmed))
}

/// The paid-model review has no signed Job. Supply only the selected class
/// evidence and the current MAD2 receipt. The caller pins the state root and
/// rechecks the publication before emitting the report.
pub fn model_rule_read(params: &Params, state: &PalwChainStateV2, model: Hash64, daa: u64) -> io::Result<Value> {
    let (_, selection, _) = selection(params, state, model, daa, daa)?;
    let current = state
        .effective_admission_receipt_at_cut(model, daa, params.palw_current_protocol_cut())
        .map(|(block, row)| {
            if row.proposal.model != model {
                return Err(invalid("selected admission belongs to another model"));
            }
            admission(params, state, block, row)
        })
        .transpose()?;
    Ok(json!({"ruleSelection":selection,"currentDecision":current}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_exec_position_cannot_follow_a_new_vote_or_sibling_at_the_same_height() {
        let h = Hash64::from_u64_word;
        let cut = Some((u64::MAX, h(1), h(2), h(3)));
        let first = first_opening(cut, h(2), h(1), 1, true).unwrap();
        assert_eq!(first["position"], u64::MAX.to_string());
        assert_eq!(first["block"], json!(h(3)));
        assert!(first_opening(None, h(2), h(1), 1, true).is_none());
        assert!(first_opening(cut, h(4), h(1), 1, true).is_none());
        assert!(first_opening(cut, h(2), h(4), 1, true).is_none());
        assert!(first_opening(cut, h(2), h(1), 2, true).is_none());
        assert!(first_opening(cut, h(2), h(1), 1, false).is_none());
        assert_eq!(first_opening(cut, h(2), h(1), 1, true), Some(first));
    }

    #[test]
    fn selected_paid_input_distinguishes_genesis_proposal_and_unreadable_state() {
        let h = Hash64::from_u64_word;
        let selected = || Ok(Some((h(1), h(2))));
        let yes = paid_model(Some(h(3)), selected(), |block| {
            assert_eq!(block, h(1));
            Some(h(4))
        });
        assert_eq!(yes["input"]["proposal"], json!(h(4)));
        assert_eq!(yes["activeKernel"], json!(h(3)));
        let genesis = paid_model(Some(h(3)), selected(), |_| None);
        assert_eq!(genesis["input"]["source"], "genesis-work-v1");
        assert!(genesis["input"]["proposal"].is_null());
        let blocked = paid_model(Some(h(3)), Ok(None), |_| unreachable!());
        assert_eq!(blocked["status"], "unavailable");
        let missing = paid_model(None, Err(invalid("unreadable")), |_| unreachable!());
        assert_eq!(missing["status"], "unobserved");
        assert!(missing["input"].is_null());
    }

    #[test]
    fn admission_electorate_and_policy_do_not_supply_a_rule_update_epoch() {
        let h = Hash64::from_u64_word;
        let authority = AdmissionAuthorityReceipt { block: h(1), marker: h(2).as_bytes(), policy: h(3), version: 5 };
        let roster = Some((9_007_199_254_740_993, h(4), h(5), 800));
        let read = |policy, version, deadline| electorate(policy, version, deadline, authority, roster);
        let opened = read(h(3), 5, 800).unwrap();
        assert_eq!(opened["rosterEpoch"], "9007199254740993");
        assert_eq!(opened["policyVersion"], "5");
        assert_eq!(opened["serviceUntilExclusiveDaa"], "800");
        assert!(read(h(4), 5, 800).is_err());
        assert!(read(h(3), 6, 800).is_err());
        assert!(read(h(3), 5, 801).is_err());
        let old = electorate(h(3), 5, 800, authority, None).unwrap();
        assert!(old["rosterEpoch"].is_null() && old["serviceUntilExclusiveDaa"].is_null());
        let update = unavailable_update();
        for field in ["decision", "generation", "ruleHash", "activationExecEpoch"] {
            assert_eq!(update.get(field), Some(&Value::Null));
        }
    }
}
