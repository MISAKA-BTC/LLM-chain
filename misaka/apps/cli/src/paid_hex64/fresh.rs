//! MAD2CD01 carries an already signed registration. It is not an HX01
//! definition and publishing it never registers a class or creates a market.
use super::{
    Config, DecoderSpec, Hash64, PalwChainStateV2, Params, ProposalRequest, canonical_work, check_fee_inputs, fund,
    palw_network_domain_v2_for,
};
use kaspa_consensus_core::{
    palw_mode_v2::PalwConsensusMode,
    palw_qf1::{ReadoutBinding, ReadoutMetadata},
    palw_state_v2::{PalwCertifiedLaneV1, PalwConsensusObjectV2, Qf1TerminalUpdate},
    palw_tb1::mad2_admission::{AdmissionProposal, registration},
    palw_tir_registration_dispatch_v1::palw_tir_registration_preflight_selected_at_v1,
    palw_tir_step_v1::PalwTirStepSpaceV1,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use serde::{Deserialize, Deserializer};
type Error = Box<dyn std::error::Error>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FreshCandidate {
    pub(crate) network: String,
    pub(crate) class_id: Hash64,
    pub(crate) inventory_root: Hash64,
    pub(crate) tokenizer_id: Hash64,
    pub(crate) descriptor: Hash64,
    pub(crate) registration_disclosure_hex: String,
    #[serde(deserialize_with = "readout")]
    pub(crate) readout: ReadoutMetadata,
}

fn readout<'de, D: Deserializer<'de>>(input: D) -> Result<ReadoutMetadata, D::Error> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Input {
        manifest: Hash64,
        final_norm: u16,
        scales: Vec<Hash64>,
    }
    let Input { manifest, final_norm, scales } = Input::deserialize(input)?;
    Ok(ReadoutMetadata {
        manifest,
        final_norm,
        scales: scales.try_into().map_err(|_| serde::de::Error::custom("wrong QF1 readout scale count"))?,
    })
}

impl FreshCandidate {
    fn disclosure(&self) -> Result<Vec<u8>, Error> {
        let hex = self.registration_disclosure_hex.as_bytes();
        if !hex.len().is_multiple_of(2) {
            return Err("odd registration disclosure length".into());
        }
        let mut wire = vec![0; hex.len() / 2];
        faster_hex::hex_decode(hex, &mut wire)?;
        Ok(wire)
    }
}

fn body(wire: &[u8]) -> Result<&[u8], Error> {
    wire.strip_prefix(registration::CANDIDATE_TAG).ok_or_else(|| "expected MAD2CD01 disclosure".into())
}

pub(crate) fn parse_fresh_candidate(bytes: &[u8]) -> Result<Option<FreshCandidate>, Error> {
    if bytes.len() > 1 << 20 {
        return Err("candidate exceeds input limit".into());
    }
    let fields: serde_json::Value = serde_json::from_slice(bytes)?;
    if fields.get("registrationDisclosureHex").is_none() {
        return Ok(None);
    }
    // Decode from the original bytes so duplicate fields and mixed formats fail.
    let candidate: FreshCandidate = serde_json::from_slice(bytes)?;
    let wire = candidate.disclosure()?;
    let object = registration::decode_candidate_bounded(body(&wire)?, 1 << 20).ok_or("invalid TIR registration framing")?;
    let PalwConsensusObjectV2::ClassRegisteredTirV1 { class_id, artifact_root, admission, .. } = &object else {
        return Err("expected TIR registration".into());
    };
    if *class_id != candidate.class_id
        || *artifact_root != candidate.inventory_root
        || admission.class.tokenizer_id != candidate.tokenizer_id
        || admission.class.class_id(artifact_root) != *class_id
    {
        return Err("TIR registration identity differs from candidate".into());
    }
    let space = PalwTirStepSpaceV1::new(&admission.class).map_err(|e| e.to_string())?;
    let metadata = &candidate.readout;
    let binding = ReadoutBinding::from_step_space(&space, metadata.final_norm)?;
    if binding.instance_descriptor(metadata.manifest, *class_id, &metadata.scales) != candidate.descriptor {
        return Err("TIR readout does not match candidate descriptor".into());
    }
    Ok(Some(candidate))
}

fn signed(state: &PalwChainStateV2, object: &PalwConsensusObjectV2, network: Hash64) -> Result<(), String> {
    registration::verify_candidate_signature(state, object, network, |key, msg, sig, context| {
        kaspa_txscript::verify_mldsa87_with_context(key, msg, sig, context).unwrap_or(false)
    })
}

pub(crate) fn check_fresh_candidate_disclosure(
    proposal: &AdmissionProposal,
    state: &PalwChainStateV2,
    wire: &[u8],
    params: &Params,
    daa: u64,
    tokenizer: Hash64,
    require_hex64: bool,
) -> Result<(), Error> {
    if !params.palw_common_admission_active_at(daa)
        || !params.palw_current_protocol_active_at(daa)
        || state.class(&proposal.model).is_some()
        || state.tir_class_v1(&proposal.model).is_some()
        || state.moe3_market(proposal.model).is_some()
        || state.common_model_stopped(proposal.model)
        || state.retired_artifact(proposal.artifact_root)
    {
        return Err("inactive, stopped or already registered TIR candidate".into());
    }
    state.check_registered_hex64_market(proposal.model).map_err(|e| format!("market already in use: {e:?}"))?;
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err("missing PALW V2 bundle".into());
    };
    let object = registration::decode_candidate(body(wire)?, params).ok_or("invalid or oversized registration disclosure")?;
    let PalwConsensusObjectV2::ClassRegisteredTirV1 { admission, initial_target, .. } = &object else {
        return Err("expected TIR registration".into());
    };
    if admission.class.tokenizer_id != tokenizer
        || state.class_target(&bundle.base_class_id).is_some_and(|t| *initial_target != t.target)
    {
        return Err("TIR tokenizer or current base target differs".into());
    }
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    signed(state, &object, network)?;
    let families = state.chain_certified_families(PalwCertifiedLaneV1::Attempt);
    palw_tir_registration_preflight_selected_at_v1(params, bundle, &object, daa, &families)
        .map_err(|e| format!("selected TIR admission failed: {e:?}"))?;
    if !proposal.matches_registration(&object, registration::active_kernel(params, daa).ok_or("inactive kernel")?) {
        return Err("proposal differs from signed TIR registration".into());
    }
    if require_hex64 {
        let space = PalwTirStepSpaceV1::new(&admission.class).map_err(|e| e.to_string())?;
        DecoderSpec::check_final_carry(&space)?;
    }
    Ok(())
}

pub(super) fn prepare(
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
    candidate: FreshCandidate,
    request: ProposalRequest,
) -> Result<serde_json::Value, Error> {
    if candidate.network != params.net.to_string() || request.deadline_exclusive == u64::MAX || request.deadline_exclusive <= daa || request.canonical_work.is_some() {
        return Err("fresh TIR requires matching network, future deadline and separate registered CCU generation".into());
    }
    let point = state.last_point().ok_or("missing selected parent")?;
    state.preflight_model_addition(params, candidate.class_id, daa)?;
    let authority = state.mad2_admission_authority().ok_or("MAD2 authority is not enrolled")?;
    let wire = candidate.disclosure()?;
    let object = registration::decode_candidate(body(&wire)?, params).ok_or("invalid registration")?;
    let proposal = AdmissionProposal {
        proposal_id: request.proposal_id,
        model: candidate.class_id,
        artifact_root: candidate.inventory_root,
        registration_ref: registration::registration_ref(&object).ok_or("missing registration reference")?,
        readout: candidate.readout,
        descriptor: candidate.descriptor,
        kernel_contract: registration::active_kernel(params, daa).ok_or("inactive TIR kernel")?,
        measurement_ref: request.measurement_ref,
        policy: authority.policy,
        policy_version: authority.version,
        generation: state.next_admission_generation(candidate.class_id, daa).ok_or("cannot open a new generation")?,
        deadline_exclusive: request.deadline_exclusive,
    };
    check_fresh_candidate_disclosure(&proposal, state, &wire, params, daa, candidate.tokenizer_id, true)?;
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let marker = proposal.commitment(authority);
    let validate = |txs: &[Transaction]| -> Result<(), Error> {
        let (found, opening) = state
            .common_admission_update(txs, network.as_bytes(), daa, params, |s, obj| signed(s, obj, network).is_ok())
            .ok_or("selected parent refused fresh proposal")?;
        if found != marker
            || !matches!(opening, Qf1TerminalUpdate::CommonOpening(p, registration::RegistrationOpening::NewRegistration) if *p == proposal)
        {
            return Err("unexpected native MAD2 opening".into());
        }
        Ok(())
    };
    let payloads = [proposal.evidence_payload()?, wire];
    // Only review the native opening here. Fee, signatures and UTXOs are checked separately.
    let preview = payloads.each_ref().map(|p| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, p.clone()));
    validate(&preview)?;
    let config = Config::new(params.clone());
    check_fee_inputs(state, &request.fees)?;
    let mut inputs = std::collections::HashSet::new();
    for fee in &request.fees {
        fee.inspect_payer(&mut inputs)?;
    }
    let quote = canonical_work::quote_carriers(&config, &request.fees, &payloads)?;
    let transactions =
        request.fees.into_iter().zip(payloads).map(|(fee, payload)| fund(&config, fee, payload)).collect::<Result<Vec<_>, _>>()?;
    let native = transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>()?;
    validate(&native)?;
    let commitment = Hash64::from_bytes(marker);
    Ok(serde_json::json!({"point":point.block,"selectedParent":point.block,"reviewDaa":daa,"proposalId":proposal.proposal_id,
        "descriptor":proposal.descriptor,"transactionIds":native.iter().map(Transaction::id).collect::<Vec<_>>(),
        "generation":proposal.generation,"deadlineExclusive":proposal.deadline_exclusive,"commitment":commitment,
        "freshCommitment":commitment,"transactions":transactions,"feeQuote":quote}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_qf1::ROLES;
    #[test]
    fn fresh_readout_and_native_frame_are_bounded() {
        #[derive(Deserialize)]
        struct Input {
            #[serde(deserialize_with = "readout")]
            readout: ReadoutMetadata,
        }
        let parse = |n| {
            serde_json::from_value::<Input>(serde_json::json!({"readout":{
            "manifest":Hash64::default(),"finalNorm":3,"scales":vec![Hash64::default();n]}}))
        };
        assert_eq!(parse(ROLES).unwrap().readout.final_norm, 3);
        assert!(parse(ROLES - 1).is_err() && parse(ROLES + 1).is_err());
        assert!(body(b"MAD2HX01").is_err());
        for bytes in [&[60][..], &[61], &[61, 255, 255, 255, 255]] {
            assert!(registration::decode_candidate_bounded(bytes, 64).is_none());
        }
    }
}
