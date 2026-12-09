//! New work-profile commitment under the existing model BFT proposal.
use super::*;
use crate::{
    config::params::Params,
    palw_state_v2::{PalwChainStateV2, PalwConsensusObjectV2},
    palw_tb1::mad2_admission::{self, AdmissionProposal},
};
pub const TAG: &[u8; 8] = b"MWACCU01";
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub struct ModelWorkAdmissionV1 {
    pub version: u16,
    pub network_profile: Hash64,
    pub base_registration: Hash64,
    pub model: ModelWorkProfileV1,
}
impl ModelWorkAdmissionV1 {
    pub fn registration_ref(&self) -> Hash64 {
        digest(b"MISAKA/MAD2/CCU-registration/v1", self)
    }
    pub fn payload(&self) -> io::Result<Vec<u8>> {
        let mut out = TAG.to_vec();
        BorshSerialize::serialize(self, &mut out)?;
        Ok(out)
    }
    pub fn from_transactions(txs: &[crate::tx::Transaction]) -> io::Result<Option<Self>> {
        let mut frames =
            txs.iter().filter(|tx| tx.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(TAG));
        let Some(tx) = frames.next() else { return Ok(None) };
        if frames.next().is_some() {
            return Err(invalid("duplicate model CCU disclosure"));
        }
        let bytes = &tx.payload[8..];
        if bytes.len() > 4096 {
            return Err(invalid("oversized model CCU disclosure"));
        }
        use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1};
        let mut r = NativeWireReaderV1::new(bytes, bytes.len() as u64);
        Self::scan_native_wire_v1(&mut r)?;
        if r.remaining() != 0 {
            return Err(invalid("trailing model CCU disclosure"));
        }
        Ok(Some(borsh::from_slice(bytes)?))
    }
    pub fn check_proposal(&self, p: &AdmissionProposal, policy: &CanonicalMeterPolicyV1) -> io::Result<()> {
        self.model.validate(policy)?;
        if self.version != VERSION
            || self.network_profile == Hash64::default()
            || self.base_registration == Hash64::default()
            || p.registration_ref != self.registration_ref()
            || self.model.model != p.model
            || self.model.artifact != p.artifact_root
            || self.model.descriptor != p.descriptor
            || self.model.kernel_contract != p.kernel_contract
        {
            return Err(invalid("BFT proposal does not commit exact CCU model contract"));
        }
        Ok(())
    }
}
/// Produced after normal signed technical disclosure and strict meter checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedModelWorkOpeningV1 {
    pub(crate) body: ModelWorkAdmissionV1,
    pub(crate) policy: CanonicalMeterPolicyV1,
    pub(crate) registered_hex64: bool,
}
impl VerifiedModelWorkOpeningV1 {
    pub fn registered_hex64(&self) -> bool {
        self.registered_hex64
    }
}
#[derive(Clone, Debug)]
pub struct VerifiedModelWorkV1 {
    pub(crate) model: ModelWorkProfileV1,
    pub(crate) policy: CanonicalMeterPolicyV1,
    pub(crate) decision: Hash64,
    pub(crate) generation: u64,
    pub(crate) opening: Hash64,
}
impl VerifiedModelWorkV1 {
    pub fn model(&self) -> &ModelWorkProfileV1 {
        &self.model
    }
    pub fn policy(&self) -> &CanonicalMeterPolicyV1 {
        &self.policy
    }
    pub fn decision(&self) -> Hash64 {
        self.decision
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn model_version(&self) -> Hash64 {
        digest(b"MISAKA/CanonicalCCU/admitted-model-version/v1", &(self.model.id(), self.opening, self.decision, self.generation))
    }
}

/// Called after compatible_base accepts the ordinary signed candidate.
pub(crate) fn verify_opening(
    body: ModelWorkAdmissionV1,
    p: &AdmissionProposal,
    base: &AdmissionProposal,
    txs: &[crate::tx::Transaction],
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
    registered_hex64: bool,
) -> io::Result<VerifiedModelWorkOpeningV1> {
    let profile = params.palw_fast_final600_at(daa).ok_or_else(|| unsupported("CCU model profile is inactive"))?;
    let policy = profile.meter.ok_or_else(|| unsupported("common canonical CCU meter was not adopted"))?;
    let network = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    if body.network_profile != profile.id() || body.model.network != network {
        return Err(invalid("CCU model opening differs from network/profile"));
    }
    body.check_proposal(p, &policy)?;
    if base.registration_ref != body.base_registration {
        return Err(invalid("CCU base registration identity differs"));
    }
    if registered_hex64 {
        let wire = mad2_admission::carrier(txs, mad2_admission::registration::HEX64_TAG)
            .ok_or_else(|| invalid("missing decoder disclosure"))?;
        let decoder = mad2_admission::registration::open_registered_hex64(base, state, wire, params, daa)
            .ok_or_else(|| invalid("invalid authenticated registered decoder"))?;
        let record = state.tir_class_v1(&p.model).ok_or_else(|| invalid("CCU model has no registered TIR"))?;
        if record.tokenizer_id != body.model.tokenizer
            || body.model.maximum.positions()? > decoder.max_positions
            || body.model.maximum.generated_tokens != decoder.spec.max_new_tokens
        {
            return Err(invalid("CCU model bounds differ from registered execution"));
        }
        body.model.check_program(&policy, record.program.as_ref())?;
    } else {
        let bytes = mad2_admission::carrier(txs, b"MAD2CD01").ok_or_else(|| invalid("missing model candidate disclosure"))?;
        let object: PalwConsensusObjectV2 = borsh::from_slice(bytes)?;
        let PalwConsensusObjectV2::ClassRegisteredTirV1 { admission, artifact_root, class_id, .. } = object else {
            return Err(invalid("CCU requires normal TIR registration"));
        };
        if class_id != body.model.model
            || artifact_root != body.model.artifact
            || admission.class.tokenizer_id != body.model.tokenizer
            || body.model.maximum.positions()? > admission.class.layout.max_context
            || body.model.maximum.input_tokens > admission.canonical.declared_prefill_tokens
            || body.model.maximum.generated_tokens != admission.canonical.exact_decode_tokens
        {
            return Err(invalid("CCU declaration exceeds signed candidate execution"));
        }
        body.model.check_program(&policy, &admission.class.program)?;
    }
    Ok(VerifiedModelWorkOpeningV1 { body, policy, registered_hex64 })
}
crate::palw_native_resource_v1::native_struct!(ModelWorkAdmissionV1;version,network_profile,base_registration,model);
crate::palw_native_resource_v1::wire::wire_struct!(ModelWorkAdmissionV1;u16,Hash64,Hash64,ModelWorkProfileV1);
crate::palw_native_resource_v1::native_struct!(VerifiedModelWorkOpeningV1;body,policy,registered_hex64);

impl VerifiedModelWorkV1 {
    /// Full permitted decode is reserved even when the actual execution can
    /// stop at EOS. The caller cannot choose a smaller CCU stopping contract.
    pub fn maximum_job_ccu(&self,state:&PalwChainStateV2,job:&crate::palw_fast_final600::offer::StaticJobV1)->io::Result<u128>{
        let model=&self.model;
        let input=crate::palw_gc2::runtime::SEED_TOKENS.checked_add(job.job_tokens)
            .ok_or_else(||invalid("GC2 maximum input length overflows"))?;
        let geometry=CanonicalJobGeometryV1{input_tokens:input,generated_tokens:job.decode_tokens};
        if job.accepted_model!=self.decision||job.class_id!=model.model||job.model_root!=model.artifact
            ||job.tokenizer!=model.tokenizer||job.descriptor!=model.descriptor||job.gc2.model_descriptor!=model.descriptor
            ||job.gc2.input_generator!=crate::palw_gc2::runtime::byte_seed_alphabet().commitment()
                .map_err(|_|invalid("invalid canonical GC2 input generator"))?
            ||job.job_tokens==0||input>model.maximum.input_tokens||job.decode_tokens!=model.maximum.generated_tokens
            ||geometry.positions()?>job.max_positions||geometry.positions()?>model.maximum.positions()?{
            return Err(invalid("Job maximum differs from admitted model and immutable GC2 geometry"));
        }
        let record=state.tir_class_v1(&model.model).ok_or_else(||invalid("CCU Job lost its admitted TIR"))?;
        let meter=model.check_program(&self.policy,record.program.as_ref())?;
        if meter.program().token_bound!=job.vocab{return Err(invalid("Job vocabulary differs from admitted program"));}
        meter.work(geometry)?.ccu()
    }
}
