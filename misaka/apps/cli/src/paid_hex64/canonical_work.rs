//! Canonical model disclosure for an ordinary, independently voted MAD2 proposal.
//! No work count, graph identity or pricing rule is taken from operator JSON.
use super::*;
use kaspa_consensus_core::{
    palw_canonical_ccu_v1::{CanonicalJobGeometryV1, CheckedTirMeterV1, ModelWorkAdmissionV1, ModelWorkProfileV1, VERSION},
    palw_tb1::mad2_admission::{AdmissionProposal, registration},
};

type Error = Box<dyn std::error::Error>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    pub expected_profile: Hash64,
    pub expected_meter: Hash64,
    pub maximum: Maximum,
    pub disclosure_fee: Funding,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Maximum {
    input_tokens: u32,
    generated_tokens: u32,
}
pub(super) struct Prepared {
    pub body: ModelWorkAdmissionV1,
    pub report: serde_json::Value,
}

pub(super) fn derive(
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
    proposal: &AdmissionProposal,
    wire: &[u8],
    request: &Request,
) -> Result<Prepared, Error> {
    if proposal.deadline_exclusive == u64::MAX {
        return Err("canonical model approval requires a finite proposal deadline".into());
    }
    let profile = params
        .palw_fast_final600_at(daa)
        .filter(|profile| profile.id() == request.expected_profile)
        .ok_or("canonical model request differs from the active, reviewed profile")?;
    let policy = profile
        .meter
        .filter(|meter| meter.id() == request.expected_meter)
        .ok_or("canonical model request differs from the adopted common meter")?;
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    if profile.network != network {
        return Err("canonical profile belongs to another native network".into());
    }
    let decoder = registration::open_registered_hex64(proposal, state, wire, params, daa)
        .ok_or("canonical model needs the actual authenticated registered decoder")?;
    let record = state.tir_class_v1(&proposal.model).ok_or("canonical model has no retained registered TIR")?;
    record.check_program_v1()?;
    let maximum =
        CanonicalJobGeometryV1 { input_tokens: request.maximum.input_tokens, generated_tokens: request.maximum.generated_tokens };
    if maximum.positions()? > decoder.max_positions || maximum.generated_tokens > decoder.spec.max_new_tokens {
        return Err("canonical maximum exceeds the signed registered decoder envelope".into());
    }
    let meter = CheckedTirMeterV1::compile(record.program.as_ref(), policy)?;
    let reference = meter.work(policy.reference)?;
    let maximum_work = meter.work(maximum)?;
    let model = ModelWorkProfileV1 {
        version: VERSION,
        network,
        model: proposal.model,
        artifact: proposal.artifact_root,
        tokenizer: record.tokenizer_id,
        descriptor: proposal.descriptor,
        kernel_contract: proposal.kernel_contract,
        graph: kaspa_consensus_core::palw_tir_artifact_v1::palw_tir_graph_ir_root_v1(record.program.as_ref()),
        meter: policy.id(),
        reference_job: policy.reference_job_id(),
        maximum,
        w_ref: reference.ccu()?,
        w_max: maximum_work.ccu()?,
        work_unit: policy.work_unit,
        target_rule: kaspa_consensus_core::palw_minimal_economics_v1::target_rule_id(),
        reward_rule: kaspa_consensus_core::palw_minimal_economics_v1::reward_rule_id(),
    };
    model.validate(&policy)?;
    let body =
        ModelWorkAdmissionV1 { version: VERSION, network_profile: profile.id(), base_registration: proposal.registration_ref, model };
    // Decimal strings preserve the entire u128 range in the human review JSON.
    // The actual carrier is the native canonical Borsh payload below.
    let vector = |work: &kaspa_consensus_core::palw_canonical_ccu_v1::CanonicalWorkVectorV1| {
        serde_json::json!({
            "arithmetic":work.arithmetic.map(|n| n.to_string()),
            "weightTrafficBytes":work.weight_traffic_bytes.to_string(),
            "kvReadBytes":work.kv_read_bytes.to_string(), "kvWriteBytes":work.kv_write_bytes.to_string(),
        })
    };
    let report = serde_json::json!({
        "profile":profile.id(), "modelWorkProfile":model.id(), "meter":model.meter,
        "model":model.model, "artifact":model.artifact, "tokenizer":model.tokenizer, "graph":model.graph,
        "descriptor":model.descriptor, "kernelContract":model.kernel_contract, "primitiveSet":policy.primitive_set,
        "baseRegistration":body.base_registration, "registrationRef":body.registration_ref(),
        "referenceJob":model.reference_job, "referenceInputTokens":policy.reference.input_tokens,
        "referenceGeneratedTokens":policy.reference.generated_tokens,
        "maximumInputTokens":maximum.input_tokens, "maximumGeneratedTokens":maximum.generated_tokens,
        "wRef":model.w_ref.to_string(), "wMax":model.w_max.to_string(), "workUnit":model.work_unit.to_string(),
        "targetRule":model.target_rule, "rewardRule":model.reward_rule,
        "referenceWork":vector(&reference), "maximumWork":vector(&maximum_work),
        "admissionPayloadHex":faster_hex::hex_string(&body.payload()?),
    });
    Ok(Prepared { body, report })
}

fn check_masses(rows: impl IntoIterator<Item = [u64; 3]>, block: u64, standard: u64) -> Result<[u64; 3], &'static str> {
    let mut totals = [0u64; 3];
    for row in rows {
        if row.into_iter().any(|mass| mass > standard) {
            return Err("canonical model carrier exceeds the ordinary transaction Mass limit");
        }
        for (total, mass) in totals.iter_mut().zip(row) {
            *total = total.checked_add(mass).ok_or("canonical model group Mass overflow")?;
            if *total > block {
                return Err("canonical model group cannot fit in one native block");
            }
        }
    }
    Ok(totals)
}

/// Price exact native envelopes with the real signature size and UTXO change.
/// The existing quote helper does not open any key or create a signature.
pub(super) fn quote_group(config: &Config, fees: &[Funding], payloads: &[Vec<u8>]) -> Result<serde_json::Value, Error> {
    if fees.len() != 3 || payloads.len() != fees.len() {
        return Err("canonical model proposal requires three separately funded carriers".into());
    }
    quote_carriers(config, fees, payloads)
}

pub(super) fn quote_carriers(config: &Config, fees: &[Funding], payloads: &[Vec<u8>]) -> Result<serde_json::Value, Error> {
    if !(2..=3).contains(&fees.len()) || payloads.len() != fees.len() {
        return Err("each model carrier requires its own fee input".into());
    }
    let quotes = fees
        .iter()
        .zip(payloads)
        .map(|(funding, payload)| {
            let entry = UtxoEntry::new(funding.output.value, funding.output.script_public_key.clone(), funding.accepting_daa, false);
            kaspa_pq_validator_core::palw_carrier::quote_holder_carrier(config, funding.point, &entry, payload, funding.fee_cap, 0)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mass = check_masses(
        quotes.iter().map(|q| [q.compute_mass, q.transient_mass, q.storage_mass]),
        config.params.max_block_mass,
        kaspa_consensus_core::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS,
    )?;
    let total_fee =
        quotes.iter().try_fold(0u64, |total, q| total.checked_add(q.fee_sompi)).ok_or("canonical model fee total overflows")?;
    Ok(serde_json::json!({
        "feeSompi":total_fee, "computeMass":mass[0], "transientMass":mass[1], "storageMass":mass[2],
        "carriers":quotes.iter().map(|q| serde_json::json!({"feeSompi":q.fee_sompi,"changeSompi":q.change_sompi,
            "computeMass":q.compute_mass,"transientMass":q.transient_mass,"storageMass":q.storage_mass})).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_group_checks_all_mass_axes_and_overflow_before_signing() {
        assert_eq!(check_masses([[4, 2, 1], [3, 3, 2], [3, 5, 7]], 10, 8).unwrap(), [10, 10, 10]);
        for row in [[5, 0, 0], [0, 7, 0], [0, 0, 9]] {
            assert!(check_masses([[4, 2, 1], [3, 3, 2], row], 10, 10).is_err());
        }
        assert!(check_masses([[9, 0, 0]], 100, 8).is_err());
        assert!(check_masses([[u64::MAX, 0, 0], [1, 0, 0]], u64::MAX, u64::MAX).is_err());
    }
    #[test]
    fn maximum_geometry_json_rejects_undeclared_count_fields() {
        assert!(serde_json::from_str::<Maximum>(r#"{"inputTokens":2,"generatedTokens":3}"#).is_ok());
        assert!(serde_json::from_str::<Maximum>(r#"{"inputTokens":2,"generatedTokens":3,"wRef":1}"#).is_err());
    }
}
