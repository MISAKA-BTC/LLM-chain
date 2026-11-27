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
    /// Normal registration admission has validated the signature, bond, typed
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

const CANDIDATE_TAG: &[u8; 8] = b"MAD2CD01";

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

pub(crate) fn compatible(
    proposal: &AdmissionProposal,
    transactions: &[crate::tx::Transaction],
    params: &Params,
    state: &crate::palw_state_v2::PalwChainStateV2,
    daa: u64,
    signed: impl FnOnce(&crate::palw_state_v2::PalwChainStateV2, &PalwConsensusObjectV2) -> bool,
) -> Option<()> {
    use crate::palw_mode_v2::PalwConsensusMode;
    use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1};
    use crate::palw_state_v2::PalwCertifiedLaneV1;
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return None };
    let kernel = active_kernel(params, daa)?;
    if proposal.kernel_contract != kernel {
        return None;
    }
    let bytes = super::carrier(transactions, CANDIDATE_TAG)?;
    // Lifecycle tag 61 is the existing TIR registration. Reject other object
    // kinds before walking nested collections, and scan lengths before decoding.
    if bytes.first() != Some(&61) || bytes.len() as u64 > params.max_block_mass {
        return None;
    }
    let mut frame = NativeWireReaderV1::new(bytes, bytes.len() as u64);
    let shape = PalwConsensusObjectV2::scan_native_wire_v1(&mut frame).ok()?;
    if frame.remaining() != 0 || shape.heap > params.max_block_mass {
        return None;
    }
    let object = borsh::from_slice(bytes).ok()?;
    if !signed(state, &object) {
        return None;
    }
    let families = state.chain_certified_families(PalwCertifiedLaneV1::Attempt);
    crate::palw_tir_registration_dispatch_v1::palw_tir_registration_preflight_selected_at_v1(params, bundle, &object, daa, &families)
        .ok()?;
    proposal.matches_registration(&object, kernel).then_some(())
}
