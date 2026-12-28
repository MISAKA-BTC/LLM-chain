//! Public fields of a paid GC2 contract and the separate model record at a
//! selected parent. The caller verifies the Original (or builds the unsigned
//! quote), pins the enclosing state root and closes the publication.
mod genesis;
mod reopen;
pub use reopen::observe_accepted;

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
    let profile = params.isolated_gc2_profile_at(match context {
        Context::Accepted => registration.open_daa,
        Context::Candidate { close_daa } => close_daa,
    });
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
    let current_rule = state
        .tir_class_v1(&model)
        .map(|class| {
            class.check_program_v1().map_err(invalid)?;
            Ok::<_, io::Error>(numerical_rule(class.graph_ir_root, class.layout_digest))
        })
        .transpose()?;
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
        "currentArtifact":current_artifact, "retainedDecision":retained.map(|d|decision(accepted,d)),
        "currentDecision":current.map(|(block,d)|decision(block,d)),"currentRule":current_rule,
        "currentConflict":conflict,"stopped":stopped,"retired":retired,"miningAuthorized":mining,
        "binding":relation,"modelStatus":reason,"contractStatus":profile_status,
        "runtimeConformance":"RuntimeConformanceUnknown","freshSignatureAllowed":false
    });
    if let (Value::Object(into), Value::Object(from)) = (&mut report, comparison) {
        into.extend(from);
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
