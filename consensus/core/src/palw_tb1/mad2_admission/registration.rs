//! Bind the normal, node-validated TIR registration to the exact voted instance.
use super::AdmissionProposal;
use crate::{
    Hash64,
    config::params::Params,
    palw_qf1::{ReadoutBinding, ReadoutMetadata},
    palw_state_v2::PalwConsensusObjectV2,
    palw_tir_step_v1::PalwTirStepSpaceV1,
};
use sha3::{Digest, Sha3_512};

pub fn active_kernel(params: &Params, daa: u64) -> Option<Hash64> {
    let fence = params.palw_tir_v1_fence().filter(|f| f.activation.is_active(daa))?;
    let mut h = kaspa_hashes::ConsensusParamsId::new();
    h.write(b"MISAKA/private/MAD2/common/kernel/v1");
    fence.write_value_into(&mut h);
    h.write([u8::from(params.palw_tir_fence2_active_at(daa))]);
    Some(Hash64::from_bytes(*blake2b_simd::blake2b(&h.finalize().as_bytes()).as_array()))
}

pub fn registration_ref(object: &PalwConsensusObjectV2) -> Option<Hash64> {
    if !matches!(object, PalwConsensusObjectV2::ClassRegisteredTirV1 { .. }) {
        return None;
    }
    let mut hash = Sha3_512::new().chain_update(b"MISAKA/private/MAD2/TIR-registration/v1");
    borsh::to_writer(&mut hash, object).ok()?;
    Some(Hash64::from_bytes(hash.finalize().into()))
}

impl AdmissionProposal {
    /// Normal registration admission has validated the signature, origin, typed
    /// program, resource limits and initial target before the state fold.
    pub fn matches_registration(&self, object: &PalwConsensusObjectV2, kernel: Hash64) -> bool {
        let PalwConsensusObjectV2::ClassRegisteredTirV1 { class_id, artifact_root, admission, .. } = object else { return false };
        if self.kernel_contract != kernel
            || self.model != *class_id
            || self.artifact_root != *artifact_root
            || admission.class.class_id(artifact_root) != *class_id
            || registration_ref(object) != Some(self.registration_ref)
        {
            return false;
        }
        let Ok(space) = PalwTirStepSpaceV1::new(&admission.class) else { return false };
        let ReadoutMetadata { manifest, final_norm, scales } = &self.readout;
        ReadoutBinding::from_step_space(&space, *final_norm)
            .is_ok_and(|binding| binding.instance_descriptor(*manifest, *class_id, scales) == self.descriptor)
    }
}

pub const CANDIDATE_TAG: &[u8; 8] = b"MAD2CD01";

/// A technical disclosure accompanying the opening. It carries the exact future
/// registration but its own transaction cannot perform that registration.
pub fn candidate_payload(object: &PalwConsensusObjectV2) -> std::io::Result<Vec<u8>> {
    use borsh::BorshSerialize;
    if !matches!(object, PalwConsensusObjectV2::ClassRegisteredTirV1 { .. }) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "expected TIR registration"));
    }
    let mut bytes = CANDIDATE_TAG.to_vec();
    object.serialize(&mut bytes)?;
    Ok(bytes)
}

/// HEX64 definitions for an existing class use a separate disclosure. The
/// signed registration reference commits to its codec and the bound container.
pub const HEX64_TAG: &[u8; 8] = b"MAD2HX01";

pub fn hex64_registration_ref(model: Hash64, inventory: Hash64, container: Hash64, wire: &[u8]) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/MAD2/registered-hex64/v1")
        .chain_update(model.as_bytes()).chain_update(inventory.as_bytes()).chain_update(container.as_bytes())
        .chain_update(wire).finalize().into())
}

/// Encode the opening shared by the registered model decision and the EXEC close.
pub fn hex64_program_disclosure(layout: &[u8], base: &[u8], frame: &[u8]) -> Result<Vec<u8>, &'static str> {
    let size = [layout.len(), base.len(), frame.len()].into_iter().try_fold(8usize, usize::checked_add)
        .filter(|size| *size <= crate::palw_qf1::readout_court::MAX_PROGRAM_DISCLOSURE_BYTES)
        .ok_or("oversize HEX64 program disclosure")?;
    let mut wire = Vec::with_capacity(size);
    wire.extend_from_slice(&u32::try_from(layout.len()).map_err(|_| "layout length")?.to_le_bytes());
    wire.extend_from_slice(&u32::try_from(base.len()).map_err(|_| "decoder length")?.to_le_bytes());
    wire.extend_from_slice(layout);
    wire.extend_from_slice(base);
    wire.extend_from_slice(frame);
    Ok(wire)
}

pub(crate) fn split_hex64_program(wire: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let (layout_len, body) = wire.split_first_chunk::<4>()?;
    let (base_len, body) = body.split_first_chunk::<4>()?;
    let (layout, body) = body.split_at_checked(u32::from_le_bytes(*layout_len) as usize)?;
    let (base, frame) = body.split_at_checked(u32::from_le_bytes(*base_len) as usize)?;
    Some((layout, base, frame))
}

fn hex64_disclosure_active(params: &Params, daa: u64) -> bool {
    params.public_model_profile_at(daa).map_or_else(|| params.palw_t12_initial_recovery_active_at(daa), |profile| profile.registered_hex64)
}

/// Registered HEX64 proposals use both the disclosure rollout and the current admission fold.
pub fn registered_hex64_active(params: &Params, daa: u64) -> bool {
    hex64_disclosure_active(params, daa) && params.palw_current_protocol_active_at(daa)
}

pub fn open_registered_hex64(
    proposal: &AdmissionProposal, state: &crate::palw_state_v2::PalwChainStateV2, wire: &[u8], params: &Params, daa: u64,
) -> Option<crate::palw_qf1::decoder_spec::RegisteredDecoder> {
    if !hex64_disclosure_active(params, daa)
        || active_kernel(params, daa)? != proposal.kernel_contract
        || wire.len() > crate::palw_qf1::readout_court::MAX_PROGRAM_DISCLOSURE_BYTES
        || state.class(&proposal.model)?.artifact_root != proposal.artifact_root
    { return None; }
    let bound = crate::palw_tir_container_v1::palw_tir_bound_container_v1(state, proposal.model)?;
    let container = bound.container_root;
    if state.canonical_base_registration_ref(proposal).ok()? != hex64_registration_ref(proposal.model, proposal.artifact_root, container, wire)
        || proposal.readout.manifest != container || proposal.readout.final_norm != u16::MAX
        || proposal.readout.scales.iter().any(|scale| *scale != Hash64::default())
    { return None; }
    open_bound_hex64(proposal.model, proposal.artifact_root, proposal.descriptor, state, wire, params, daa)
}

/// Validate the pinned source again at the caller's selected point.
pub fn open_initial_hex64(
    accepted: Hash64, state: &crate::palw_state_v2::PalwChainStateV2, wire: &[u8], params: &Params, daa: u64,
) -> Option<crate::palw_qf1::decoder_spec::RegisteredDecoder> {
    let row = params.isolated_model_by_reference(accepted)?;
    if row.disclosure != wire || state.paid_model_input_at(params, row.model, daa).ok()? != Some((accepted, row.descriptor)) {
        return None;
    }
    open_bound_hex64(row.model, row.artifact, row.descriptor, state, wire, params, daa)
}

pub(crate) fn open_bound_hex64(
    model: Hash64, artifact: Hash64, descriptor: Hash64, state: &crate::palw_state_v2::PalwChainStateV2,
    wire: &[u8], params: &Params, daa: u64,
) -> Option<crate::palw_qf1::decoder_spec::RegisteredDecoder> {
    use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1};
    use crate::palw_tir_class_v1::{PalwTirClassV1, PalwTirLayoutV1, PALW_TIR_CLASS_VERSION_V1};
    let bound = crate::palw_tir_container_v1::palw_tir_bound_container_v1(state, model)?;
    let (layout, base, frame) = split_hex64_program(wire)?;
    let mut reader = NativeWireReaderV1::new(layout, layout.len() as u64);
    let shape = PalwTirLayoutV1::scan_native_wire_v1(&mut reader).ok()?;
    if reader.remaining() != 0 || shape.heap > params.max_block_mass { return None; }
    let record = state.tir_class_v1(&model)?;
    let fence = params.palw_tir_v1_fence().filter(|f| f.activation.is_active(daa))?;
    if record.prim_set_id != fence.prim_set_id || record.check_program_v1().is_err() { return None; }
    let class = PalwTirClassV1 {
        version: PALW_TIR_CLASS_VERSION_V1, program: record.program.as_ref().clone(),
        layout: borsh::from_slice(layout).ok()?, tokenizer_id: record.tokenizer_id,
    };
    if class.layout_digest() != record.layout_digest { return None; }
    let decoded = crate::palw_qf1::decoder_spec::DecoderSpec::open_registered(
        &descriptor.as_bytes(), base, frame, model, artifact, &class,
    ).ok()?;
    (bound.bound_daa <= daa && bound.inner_leaf_count == u64::from(decoded.spec.inventory_leaves)).then_some(decoded)
}

#[derive(Clone, PartialEq, Eq)]
pub enum RegistrationOpening {
    NewRegistration,
    HfProposal {
        disclosure: Vec<u8>,
        window: Option<u64>,
        work: Option<Box<crate::palw_canonical_ccu_v1::admission::VerifiedModelWorkOpeningV1>>,
    },
    RegisteredHex64,
    CanonicalWork(Box<crate::palw_canonical_ccu_v1::admission::VerifiedModelWorkOpeningV1>),
}
impl RegistrationOpening {
    pub fn registered_hex64(&self) -> bool {
        match self {
            Self::RegisteredHex64 => true,
            Self::CanonicalWork(v) => v.registered_hex64(),
            Self::NewRegistration | Self::HfProposal { .. } => false,
        }
    }
}

pub(crate) fn compatible(
    proposal: &AdmissionProposal, transactions: &[crate::tx::Transaction],
    params: &Params, state: &crate::palw_state_v2::PalwChainStateV2, daa: u64,
    signed: impl FnOnce(&crate::palw_state_v2::PalwChainStateV2, &PalwConsensusObjectV2) -> bool,
) -> Option<RegistrationOpening> {
    use crate::palw_canonical_ccu_v1::admission::{ModelWorkAdmissionV1, verify_opening};
    let body = ModelWorkAdmissionV1::from_transactions(transactions).ok()?;
    let Some(body) = body else { return compatible_base(proposal, transactions, params, state, daa, signed); };
    if proposal.registration_ref != body.registration_ref() { return None; }
    let mut base = *proposal;
    base.registration_ref = body.base_registration;
    let opening = compatible_base(&base, transactions, params, state, daa, signed)?;
    let verified = verify_opening(body, proposal, &base, transactions, params, state, daa, opening.registered_hex64()).ok()?;
    if let RegistrationOpening::HfProposal { disclosure, window, .. } = opening {
        return Some(RegistrationOpening::HfProposal { disclosure, window, work: Some(Box::new(verified)) });
    }
    Some(RegistrationOpening::CanonicalWork(Box::new(verified)))
}

fn compatible_base(
    proposal: &AdmissionProposal,
    transactions: &[crate::tx::Transaction],
    params: &Params,
    state: &crate::palw_state_v2::PalwChainStateV2,
    daa: u64,
    signed: impl FnOnce(&crate::palw_state_v2::PalwChainStateV2, &PalwConsensusObjectV2) -> bool,
) -> Option<RegistrationOpening> {
    use crate::palw_mode_v2::PalwConsensusMode;
    use crate::palw_state_v2::PalwCertifiedLaneV1;
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return None };
    let kernel = active_kernel(params, daa)?;
    if proposal.kernel_contract != kernel {
        return None;
    }
    if hex64_disclosure_active(params, daa)
        && transactions.iter().any(|tx| tx.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(HEX64_TAG))
    {
        if transactions.iter().any(|tx| tx.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(CANDIDATE_TAG)) {
            return None;
        }
        let wire = super::carrier(transactions, HEX64_TAG)?;
        // Existing-model review must never create a new model on the HF profile.
        if params.bondless_model_registration() && state.moe3_market(proposal.model).is_none() { return None; }
        if !registered_hex64_active(params, daa) { return None; }
        return open_registered_hex64(proposal, state, wire, params, daa).map(|_| RegistrationOpening::RegisteredHex64);
    }
    let bytes = super::carrier(transactions, CANDIDATE_TAG)?;
    let object = decode_candidate(bytes, params)?;
    if (params.bondless_model_registration() && !super::identity::matches(proposal, &object)) || !signed(state, &object) {
        return None;
    }
    let families = state.chain_certified_families(PalwCertifiedLaneV1::Attempt);
    crate::palw_tir_registration_dispatch_v1::palw_tir_registration_preflight_selected_at_v1(params, bundle, &object, daa, &families)
        .ok()?;
    if !proposal.matches_registration(&object, kernel) { return None; }
    if params.bondless_model_registration() {
        if state.class(&proposal.model).is_some() || state.moe3_market(proposal.model).is_some()
            || proposal.artifact_root == Hash64::default() { return None; }
        let window = hf_window(params, state, &object, daa)?;
        return Some(RegistrationOpening::HfProposal { disclosure: bytes.to_vec(), window, work: None });
    }
    Some(RegistrationOpening::NewRegistration)
}

/// Use the same selected target and history-dependent Court window at opening and YES.
pub(crate) fn hf_window(
    params: &Params, state: &crate::palw_state_v2::PalwChainStateV2,
    object: &PalwConsensusObjectV2, daa: u64,
) -> Option<Option<u64>> {
    let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return None };
    let PalwConsensusObjectV2::ClassRegisteredTirV1 { admission, initial_target, .. } = object else { return None };
    if state.class_target(&bundle.base_class_id).is_some_and(|t| *initial_target != t.target) { return None; }
    let rules = crate::palw_tir_admission_v1::PalwTirAdmissionRulesV1::at(params, daa)?;
    let Some(k) = rules.court.filter(|_| rules.model_court_window_active) else { return Some(None) };
    let court = crate::palw_court_v2::palw_court_params_held_at_v2(bundle, true, rules.held.armed).ok()?;
    let layout = &admission.class.layout;
    let window = crate::palw_class_admission_v2::palw_court_window_for_history_v1(
        k.window_court_daa, true, rules.held.armed, &court, layout.max_context as u64, layout.h_tile.max(1),
    ).ok()?;
    Some(Some(window))
}

/// The bytes following MAD2CD01, with the same native budget as block acceptance.
pub fn decode_candidate(bytes: &[u8], params: &Params) -> Option<PalwConsensusObjectV2> {
    decode_candidate_bounded(bytes, params.max_block_mass)
}

pub fn decode_candidate_bounded(bytes: &[u8], max_mass: u64) -> Option<PalwConsensusObjectV2> {
    use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1};
    // Lifecycle tag 61 is the existing TIR registration. Reject other object
    // kinds before walking nested collections, and scan lengths before decoding.
    if bytes.first() != Some(&61) || bytes.len() as u64 > max_mass {
        return None;
    }
    let mut frame = NativeWireReaderV1::new(bytes, bytes.len() as u64);
    let shape = PalwConsensusObjectV2::scan_native_wire_v1(&mut frame).ok()?;
    if frame.remaining() != 0 || shape.heap > max_mass {
        return None;
    }
    borsh::from_slice(bytes).ok()
}

/// Check exactly the TIR bond, domain and signed fields used by the node.
/// The caller supplies the normal ML-DSA verifier to avoid a txscript dependency cycle.
pub fn verify_candidate_signature(
    params: &Params,
    state: &crate::palw_state_v2::PalwChainStateV2,
    object: &PalwConsensusObjectV2,
    network: Hash64,
    mut verify: impl FnMut(&[u8], &[u8], &[u8], &[u8]) -> bool,
) -> Result<(), String> {
    if let crate::palw_state_v2::PalwConsensusObjectV2::ClassRegisteredTirV1 {
        class_id,
        share_permille,
        admission,
        activation_daa,
        artifact_root,
        slash_value_per_pwu,
        initial_target,
        pwu_rule,
    } = object
    {
        if params.bondless_model_registration() {
            use super::identity;
            let (terms, key, signature, _, consent) = identity::disclosure(object).ok_or("missing W15 registrant identity")?;
            let msg = identity::message(network, terms, key, object).ok_or("invalid W15 registration")?;
            if !verify(key, msg.as_byte_slice(), signature, identity::CONTEXT) {
                return Err("different W15 registrant signature".into());
            }
            if let Some(proof) = consent {
                let message = proof.grant.message(network, terms);
                if !verify(proof.key, message.as_byte_slice(), proof.signature, identity::DEVELOPER_CONTEXT) {
                    return Err("invalid HF developer consent".into());
                }
            }
            return Ok(());
        }
        let registrant = state
            .bond(&admission.registrant_bond)
            .ok_or_else(|| format!("IR class {class_id} is registered under a bond this chain does not have"))?;
        if !matches!(registrant.status, crate::palw_state_v2::PalwBondStatusV2::Active) {
            return Err(format!("IR class {class_id} is registered under a bond that is not Active"));
        }
        let message = crate::palw_tir_class_v1::palw_tir_class_registration_message_v1(
            network,
            *class_id,
            *share_permille,
            *activation_daa,
            &admission.registrant_bond,
            *artifact_root,
            *slash_value_per_pwu,
            *initial_target,
            pwu_rule,
            &admission.canonical,
            &admission.class,
        );
        if !verify(
            &registrant.pubkey,
            message.as_byte_slice(),
            &admission.signature,
            crate::palw_tir_class_v1::PALW_TIR_CLASS_REGISTRATION_MLDSA87_CONTEXT_V1,
        ) {
            return Err(format!("IR class {class_id}'s registration is not signed by the bond it names"));
        }
        return Ok(());
    }
    Err("expected TIR registration".into())
}
