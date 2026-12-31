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
    /// Exact registered decoder disclosure, already authenticated by its descriptor.
    /// Retained for Stop/count checks after the original BFT opening closes.
    pub(crate) program_disclosure: Vec<u8>,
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
            || body.model.maximum.generated_tokens > decoder.spec.max_new_tokens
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
            || body.model.maximum.generated_tokens > admission.canonical.exact_decode_tokens
        {
            return Err(invalid("CCU declaration exceeds signed candidate execution"));
        }
        body.model.check_program(&policy, &admission.class.program)?;
    }
    let program_disclosure = if registered_hex64 {
        mad2_admission::carrier(txs, mad2_admission::registration::HEX64_TAG)
            .ok_or_else(|| invalid("missing authenticated decoder disclosure"))?
            .to_vec()
    } else {
        Vec::new()
    };
    Ok(VerifiedModelWorkOpeningV1 { body, policy, registered_hex64, program_disclosure })
}
crate::palw_native_resource_v1::native_struct!(ModelWorkAdmissionV1;version,network_profile,base_registration,model);
crate::palw_native_resource_v1::wire::wire_struct!(ModelWorkAdmissionV1;u16,Hash64,Hash64,ModelWorkProfileV1);
crate::palw_native_resource_v1::native_struct!(VerifiedModelWorkOpeningV1;body,policy,registered_hex64,program_disclosure);

/// Local signed-packet metadata. This does not supply a native BFT authority or
/// enter any consensus row, signature preimage or Borsh wire format. The normal
/// node must still reproduce this marker from the exact accepted parent state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelAdmissionPacketTermsV1 {
    pub version: u16,
    pub profile: Hash64,
    pub commitment: Hash64,
}
impl ModelAdmissionPacketTermsV1 {
    fn group_body(&self, txs: &[crate::tx::Transaction]) -> io::Result<(AdmissionProposal, ModelWorkAdmissionV1)> {
        let tags = [mad2_admission::PROPOSAL_TAG, mad2_admission::registration::HEX64_TAG, TAG];
        if self.version != VERSION
            || self.profile == Hash64::default()
            || self.commitment == Hash64::default()
            || txs.len() != tags.len()
        {
            return Err(invalid("canonical model packet requires its exact three carriers and marker"));
        }
        let mut inputs = std::collections::HashSet::new();
        for (tx, tag) in txs.iter().zip(tags) {
            if tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
                || !tx.payload.starts_with(tag)
                || tx.inputs.len() != 1
                || tx.inputs[0].signature_script.is_empty()
                || !tx.id_is_current()
                || !inputs.insert(tx.inputs[0].previous_outpoint)
            {
                return Err(invalid("canonical model packet changes order, funding or signed carrier bytes"));
            }
        }
        let proposal = AdmissionProposal::try_from_slice(&txs[0].payload[8..])?;
        let body =
            ModelWorkAdmissionV1::from_transactions(txs)?.ok_or_else(|| invalid("canonical model packet has no CCU disclosure"))?;
        if body.version != VERSION
            || body.network_profile != self.profile
            || proposal.registration_ref != body.registration_ref()
            || proposal.deadline_exclusive == u64::MAX
        {
            return Err(invalid("canonical model packet differs from its finite signed proposal"));
        }
        Ok((proposal, body))
    }

    /// Check the envelope against the adopted profile. Decoder authentication,
    /// model generation and the BFT marker remain native common-admission checks.
    pub fn check_group(&self, params: &Params, txs: &[crate::tx::Transaction], daa: u64) -> io::Result<AdmissionProposal> {
        let (proposal, body) = self.group_body(txs)?;
        let profile = params
            .palw_fast_final600_at(daa)
            .filter(|profile| profile.id() == self.profile)
            .ok_or_else(|| invalid("canonical model packet differs from the active profile"))?;
        let policy = profile.meter.ok_or_else(|| invalid("canonical model packet has no adopted meter"))?;
        let network = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        if body.model.network != network || profile.network != network || daa >= proposal.deadline_exclusive {
            return Err(invalid("canonical model packet network or proposal deadline differs"));
        }
        body.check_proposal(&proposal, &policy)?;
        Ok(proposal)
    }
}

#[cfg(test)]
mod packet_terms_tests {
    use super::*;
    use crate::tx::{Transaction, TransactionInput, TransactionOutpoint};

    // Only the local envelope is exercised here. Native compatibility continues
    // to authenticate the decoder and derive all model CCU before acceptance.
    fn framed_group() -> (ModelAdmissionPacketTermsV1, Vec<Transaction>) {
        let h = Hash64::from_u64_word;
        let body = ModelWorkAdmissionV1 {
            version: VERSION,
            network_profile: h(1),
            base_registration: h(2),
            model: ModelWorkProfileV1 {
                version: VERSION,
                network: h(3),
                model: h(4),
                artifact: h(5),
                tokenizer: h(6),
                descriptor: h(7),
                kernel_contract: h(8),
                graph: h(9),
                meter: h(10),
                reference_job: h(11),
                maximum: CanonicalJobGeometryV1 { input_tokens: 2, generated_tokens: 2 },
                w_ref: 10,
                w_max: 20,
                work_unit: 10,
                target_rule: crate::palw_minimal_economics_v1::target_rule_id(),
                reward_rule: crate::palw_minimal_economics_v1::reward_rule_id(),
            },
        };
        let proposal = AdmissionProposal {
            proposal_id: h(12),
            model: body.model.model,
            artifact_root: body.model.artifact,
            registration_ref: body.registration_ref(),
            readout: crate::palw_qf1::ReadoutMetadata {
                manifest: h(13),
                final_norm: u16::MAX,
                scales: [Hash64::default(); crate::palw_qf1::ROLES],
            },
            descriptor: body.model.descriptor,
            kernel_contract: body.model.kernel_contract,
            measurement_ref: None,
            policy: h(14),
            policy_version: 1,
            generation: 1,
            deadline_exclusive: 20,
        };
        let payloads =
            [proposal.evidence_payload().unwrap(), mad2_admission::registration::HEX64_TAG.to_vec(), body.payload().unwrap()];
        let txs = payloads
            .into_iter()
            .enumerate()
            .map(|(index, payload)| {
                Transaction::new(
                    crate::constants::TX_VERSION,
                    vec![TransactionInput::new(TransactionOutpoint::new(h(15), index as u32), vec![1], 0, 1)],
                    vec![],
                    0,
                    crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
                    0,
                    payload,
                )
            })
            .collect();
        (ModelAdmissionPacketTermsV1 { version: VERSION, profile: h(1), commitment: h(16) }, txs)
    }

    #[test]
    fn model_packet_requires_exact_three_carriers_and_independent_funding() {
        let (terms, txs) = framed_group();
        assert!(terms.group_body(&txs).is_ok());
        assert!(terms.group_body(&txs[..2]).is_err());
        let mut duplicate = txs.clone();
        duplicate.push(txs[2].clone());
        assert!(terms.group_body(&duplicate).is_err());
        let mut reordered = txs.clone();
        reordered.swap(1, 2);
        assert!(terms.group_body(&reordered).is_err());
        let mut funding = txs.clone();
        funding[2].inputs[0].previous_outpoint = funding[1].inputs[0].previous_outpoint;
        funding[2].finalize();
        assert!(terms.group_body(&funding).is_err());
        let mut changed = txs.clone();
        changed[2].payload.push(0);
        changed[2].finalize();
        assert!(terms.group_body(&changed).is_err());
        let mut wrong = terms;
        wrong.profile = Hash64::from_u64_word(99);
        assert!(wrong.group_body(&txs).is_err());
        wrong = terms;
        wrong.commitment = Hash64::default();
        assert!(wrong.group_body(&txs).is_err());
    }
}
