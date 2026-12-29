//! Public fields of a paid GC2 contract and the separate model record at a
//! selected parent. The caller verifies the Original (or builds the unsigned
//! quote), pins the enclosing state root and closes the publication.
mod genesis;
mod reopen;
mod rule_read;
pub use reopen::observe_accepted;
pub use rule_read::model_rule_read;

use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_minimal_review_v1::digest,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        exec_registration::{ExecRegistration, ExecRegistrationProfile},
        mad2_admission::AdmissionDecision,
    },
    palw_tir_class_v1::PALW_TIR_CLASS_VERSION_V1,
};
use serde_json::{Value, json};
use std::io;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Context {
    Accepted,
    Candidate { close_daa: u64 },
}

fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

// Use the same fixed-size preimage as palw_gc2::runtime::terms_for and
// minimal_operator::check_native_body. No model-program serialization here.
fn numerical_rule(graph: Hash64, layout: Hash64) -> Hash64 {
    digest(b"MISAKA/PALW/GC2/numerical-rule/v1", &(PALW_TIR_CLASS_VERSION_V1, graph, layout))
}

fn decision(block: Hash64, row: AdmissionDecision) -> Value {
    let proposal = &row.proposal;
    json!({
        "block":block, "anchor":row.anchor, "proposal":proposal.proposal_id, "yes":row.yes,
        "model":proposal.model, "artifact":proposal.artifact_root, "descriptor":proposal.descriptor,
        "registrationRef":proposal.registration_ref, "kernel":proposal.kernel_contract,
        "generation":proposal.generation.to_string(), "policyVersion":proposal.policy_version.to_string()
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    decision: Hash64,
    descriptor: Hash64,
    artifact: Hash64,
    rule: Hash64,
}

fn compare(original: Identity, effective: Option<Identity>) -> &'static str {
    match effective {
        None => "unobserved",
        Some(current) if current == original => "same",
        Some(_) => "changed",
    }
}

fn check_intake(
    context: Context,
    required: bool,
    confirmed: Option<(Hash64, Hash64)>,
    expected: (Hash64, Hash64),
) -> io::Result<()> {
    if matches!(context, Context::Candidate { .. }) && required && confirmed != Some(expected) {
        return Err(invalid("ModelBindingUnavailable: refresh the selected paid model before registering a new Job"));
    }
    Ok(())
}

/// Report only the authority of a selected autonomous genesis profile.
/// An earlier registry, or a client without this profile, makes no assertion
/// about the allowed actions. The model policy is never an EXEC rule ID.
pub fn model_authority(params: &Params, evaluated: u64) -> Option<Value> {
    let profile = params.mainnet_model_profile_at(evaluated)?;
    if !params.autonomous_model_governance_at(evaluated) {
        return None;
    }
    Some(json!({
        "kind":"autonomous-model-authority-v1","policy":profile.policy_id,
        "activationDaa":profile.activation_daa.to_string(),"evaluatedDaa":evaluated.to_string(),
        "newDecisions":["MODEL_ADMISSION","MODEL_STOP"],"ruleUpdateAuthorized":false,
        "retargetAcceptedClaims":false
    }))
}

/// A MAD2 generation is not a rule generation. Neither a newer YES nor a
/// stopped model can replace the rule or expiry of an accepted Claim.
/// Pre-GC2 registrations have no GC2 projection.
pub fn observe(
    params: &Params,
    state: &PalwChainStateV2,
    registration: &ExecRegistration<'_>,
    context: Context,
) -> io::Result<Option<Value>> {
    let Some(terms) = registration.gc2_terms else { return Ok(None) };
    let ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, source } = registration.profile else {
        return Err(invalid("GC2 execution requires its registered decoder"));
    };
    let parent = state.last_point().ok_or_else(|| invalid("missing committed execution parent"))?;
    let model = registration.class_id;
    let (scope, evaluated) = match context {
        Context::Accepted => ("accepted", parent.daa_score),
        Context::Candidate { close_daa } => ("candidate", close_daa),
    };
    // Match the close fold for new work. For a selected Original use the
    // signed opening, even if the latest intake window is now closed.
    let profile_at = match context {
        Context::Accepted => registration.open_daa,
        Context::Candidate { close_daa } => close_daa,
    };
    let profile = params.isolated_gc2_profile_at(profile_at);
    let profile_status = match profile {
        None => "ExecutionContractUnsupported",
        Some(p) => {
            let check = match context {
                Context::Accepted => terms.check_profile(p, registration),
                Context::Candidate { close_daa } => terms.check_new_registration(p, registration, close_daa),
            };
            match check {
                Ok(()) => "profileChecked",
                Err(kaspa_consensus_core::palw_gc2::registration::RegistrationError::Boundary) => "LegacyAdmissionClosed",
                Err(_) => "ContractBindingMismatch",
            }
        }
    };
    if let Context::Candidate { close_daa } = context {
        if profile_status != "profileChecked" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{profile_status}: GC2 registration cannot enter EXEC at DAA {close_daa}"),
            ));
        }
        if !(registration.open_daa..registration.deadline_exclusive_daa).contains(&close_daa)
            || !registration.ticket_qualified_panel
            || registration.court_policy.is_none()
            || registration.quote.is_none()
        {
            return Err(invalid("ContractBindingMismatch: GC2 close is outside its funded registration"));
        }
    }
    let retained = state.common_admission_decision(accepted);
    if retained.as_ref().is_some_and(|d| {
        !d.yes
            || d.proposal.model != model
            || d.proposal.descriptor != descriptor
            || d.proposal.artifact_root != registration.model_root
    }) {
        return Err(invalid("retained model decision differs from the signed EXEC contract"));
    }
    let cut = params.palw_current_protocol_cut();
    let current = state.effective_admission_receipt_at_cut(model, evaluated, cut);
    if current.as_ref().is_some_and(|(block, d)| d.proposal.model != model || *block == accepted && retained.as_ref() != Some(d))
    {
        return Err(invalid("effective decision and retained model history disagree"));
    }
    let (current_rule, rule_selection, confirmed) = rule_read::selection(params, state, model, evaluated, profile_at)?;
    // A matching old vote or TIR graph alone does not re-open intake. Keep
    // older profiles on their original checks. Accepted jobs can always be
    // inspected independently of the current paid model and meter.
    check_intake(
        context,
        registration.fast_final.is_some() || params.autonomous_model_governance_at(evaluated),
        confirmed,
        (accepted, descriptor),
    )?;
    let current_artifact = state.class(&model).map(|row| row.artifact_root);
    let genesis = genesis::inspect(params, state, registration, accepted, descriptor, evaluated)?;
    let effective = if let Some((_, active)) = &genesis {
        if *active && current_artifact == Some(registration.model_root) {
            current_rule.map(|rule| Identity { decision: accepted, descriptor, artifact: registration.model_root, rule })
        } else {
            None
        }
    } else {
        current.and_then(|(block, d)| {
            if !d.yes || state.common_admission_conflict(d.anchor).is_some() || current_artifact? != d.proposal.artifact_root {
                return None;
            }
            Some(Identity {
                decision: block,
                descriptor: d.proposal.descriptor,
                artifact: d.proposal.artifact_root,
                rule: current_rule?,
            })
        })
    };
    let relation =
        compare(Identity { decision: accepted, descriptor, artifact: registration.model_root, rule: terms.rule }, effective);
    if matches!(context, Context::Candidate { .. }) && relation != "same" {
        return Err(invalid("ContractBindingMismatch: GC2 close differs from the selected model decision or numerical rule"));
    }
    let stopped = state.common_model_stopped(model);
    let retired = state.bmr1_retirement(model).is_some();
    let conflict = current.is_some_and(|(_, d)| state.common_admission_conflict(d.anchor).is_some());
    let mining = state.class(&model).map(|_| state.model_mining_authorized_at_cut(model, evaluated, cut));
    let reason = if retired {
        "ModelRetired"
    } else if stopped {
        "ModelStopped"
    } else if conflict {
        "ModelDecisionConflict"
    } else if relation == "changed" {
        "ModelBindingChanged"
    } else if relation == "unobserved" {
        "ModelBindingUnavailable"
    } else if mining != Some(true) {
        "MiningAuthorizationUnavailable"
    } else {
        "ModelBindingCurrent"
    };
    let mut report = json!({
        "scope":scope,"parent":parent.block,"parentDaa":parent.daa_score.to_string(),"evaluatedDaa":evaluated.to_string(),
        "registrationKey":Hash64::from_bytes(registration.key),"model":model,"artifact":registration.model_root,
        "acceptedDecision":accepted,"inputSource":source,"descriptor":descriptor,"tokenizer":registration.tokenizer,
        "preparation":registration.preparation,"registrationAnchor":registration.registration_anchor,
        "openDaa":registration.open_daa.to_string(),"deadlineExclusiveDaa":registration.deadline_exclusive_daa.to_string(),
        "version":terms.version,"protocolProfile":terms.protocol_profile,"originalContract":terms.original_contract,
        "rule":terms.rule,"decoder":terms.decoder,"runtimeSemantics":terms.runtime_semantics,
        "inputGenerator":terms.input_generator,"prompt":terms.prompt,"resourceEnvelope":terms.resource_envelope,
        "expiryPolicy":terms.expiry_policy
    });
    let comparison = json!({
        "geometry":{
            "seedTokens":kaspa_consensus_core::palw_gc2::runtime::SEED_TOKENS,
            "jobTokens":registration.job_tokens,"decodeTokens":registration.decode_tokens,
            "maxPositions":registration.max_positions,"maxLeaves":registration.max_leaves.to_string()
        },
        "currentArtifact":current_artifact, "ruleSelection":rule_selection,
        "retainedDecision":retained.map(|d|rule_read::admission(params,state,accepted,d)).transpose()?,
        "currentDecision":current.map(|(block,d)|rule_read::admission(params,state,block,d)).transpose()?,"currentRule":current_rule,
        "currentConflict":conflict,"stopped":stopped,"retired":retired,"miningAuthorized":mining,
        "binding":relation,"modelStatus":reason,"contractStatus":profile_status,
        "runtimeConformance":"RuntimeConformanceUnknown","freshSignatureAllowed":false
    });
    if let (Value::Object(into), Value::Object(from)) = (&mut report, comparison) {
        into.extend(from);
    }
    if let Some(authority) = model_authority(params, evaluated) {
        report["modelAuthority"] = authority;
    }
    if let Some((work, _)) = genesis {
        report["genesisWork"] = work;
    }
    Ok(Some(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }

    #[test]
    fn selected_model_authority_starts_at_the_genesis_cut_and_cannot_replace_signed_rules() {
        use kaspa_consensus_core::{
            config::params::{ForkActivation, MAINNET_PARAMS}, palw_tb1::mad2_profile::ModelGovernanceProfile,
        };
        let policy = ModelGovernanceProfile {
            activation_daa: 100, full_protocol_daa: 90, admission_plan: h(1), policy_id: h(2),
            safety_assignment: h(3), resume_assignment: h(4), pause_sompi: 0, resume_sompi: 0,
            service_until_exclusive: 190, evidence_window_daa: 21, service_bond_sompi: 13,
            max_retirement_review_daa: 8, registered_hex64: true, service_grant: false,
            retirement_review_grant: false, retirement_grant: false,
        };
        let mut params = MAINNET_PARAMS;
        let mut payload = params.genesis.coinbase_payload.to_vec();
        payload.extend(policy.autonomous_genesis_trailer().unwrap());
        params.genesis.coinbase_payload = Box::leak(payload.into_boxed_slice());
        params.palw_full_protocol_v1 = Some(ForkActivation::new(90));
        params.palw_current_protocol_v1 = Some(ForkActivation::new(100));
        params.palw_common_admission_v1 = params.palw_current_protocol_v1;
        assert!(model_authority(&params, 99).is_none());
        for at in [100, 190, u64::MAX] {
            let current = model_authority(&params, at).unwrap();
            assert_eq!(current["newDecisions"], json!(["MODEL_ADMISSION","MODEL_STOP"]));
            assert_eq!(current["evaluatedDaa"], at.to_string());
            assert_eq!(current["ruleUpdateAuthorized"], false);
            assert_eq!(current["retargetAcceptedClaims"], false);
        }
        params.palw_common_admission_v1 = Some(ForkActivation::new(101));
        assert!(model_authority(&params, 101).is_none());
    }

    #[test]
    fn current_intake_holds_a_missing_or_replaced_source_without_rewriting_accepted_work() {
        let expected = (h(1), h(2));
        let next = Context::Candidate { close_daa: 32 };
        for observation in [None, Some((h(3), h(2))), Some((h(1), h(4)))] {
            check_intake(Context::Accepted, true, observation, expected).unwrap();
            check_intake(next, false, observation, expected).unwrap();
            assert!(check_intake(next, true, observation, expected).is_err());
            check_intake(next, true, Some(expected), expected).unwrap();
        }
    }

    #[test]
    fn identical_decoder_cannot_rebind_a_previous_decision_or_rule() {
        let original = Identity { decision: h(1), descriptor: h(2), artifact: h(3), rule: numerical_rule(h(4), h(5)) };
        assert_eq!(compare(original, None), "unobserved");
        for other in [
            Identity { decision: h(9), ..original },
            Identity { descriptor: h(9), ..original },
            Identity { artifact: h(9), ..original },
            Identity { rule: numerical_rule(h(9), h(5)), ..original },
            Identity { rule: numerical_rule(h(4), h(9)), ..original },
        ] {
            assert_eq!(compare(original, Some(other)), "changed");
            assert_eq!(compare(original, Some(original)), "same");
        }
    }
}
