//! Local execution identity for the token-id decoder and per-decision final-carry Readout.
//! The version domain fixes input (token IDs), greedy lowest-index tie-breaking, EOS inclusion,
//! and the encoding and ordering of the Readout. Public FOW1 registration has a separate scope.
use super::TirArtifactV1;
use crate::readout::DecoderReadout;
use borsh::{BorshDeserialize, BorshSerialize};

pub use kaspa_consensus_core::palw_qf1::decoder_spec::DOMAIN;
pub use kaspa_consensus_core::palw_tb1::mad2_admission::registration::hex64_program_disclosure;
use kaspa_consensus_core::palw_qf1::decoder_spec::DecoderSpec as RegisteredDecoderSpec;

#[derive(Debug, BorshSerialize, BorshDeserialize)]
pub struct DecoderSpec(RegisteredDecoderSpec);

impl std::ops::Deref for DecoderSpec {
    type Target = RegisteredDecoderSpec;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DecoderSpec {
    pub fn from_hex64_preimages(expected: &[u8; 64], base: &[u8], frame: &[u8]) -> Result<Self, String> {
        RegisteredDecoderSpec::from_hex64_preimages(expected, base, frame).map(Self)
    }

    /// Match a class id and decoder id supplied by the caller to the open artifact.
    pub fn verify_registered_frame(
        &self,
        model: &TirArtifactV1,
        class_id: &str,
        expected: &[u8; 64],
        frame: &[u8],
    ) -> Result<(), String> {
        let class_id = class_id.parse().map_err(|_| "invalid registered class id")?;
        let (inventory, _) = model.inventory_root()?;
        RegisteredDecoderSpec::open_registered(expected, &self.encode(), frame, class_id, inventory, &model.class()?)?;
        Ok(())
    }

    pub fn from_artifact(model: &TirArtifactV1, max_new_tokens: u32, eos: Option<u32>) -> Result<Self, String> {
        Self::from_inventory(model.plan(), model.header(), max_new_tokens, eos, || {
            model.check_weights_unmodified()?;
            let identity = model.inventory_root()?;
            model.check_weights_unmodified()?;
            Ok(identity)
        })
    }

    pub(super) fn from_inventory(
        plan: &crate::TirPlan,
        header: &misaka_palw_tir_artifact::PalwTirContainerHeaderV1,
        max_new_tokens: u32,
        eos: Option<u32>,
        identity: impl FnOnce() -> Result<(kaspa_consensus_core::Hash64, u32), String>,
    ) -> Result<Self, String> {
        if header.tokenizer_id == [0; 64] {
            return Err("decoder specification requires a pinned tokenizer".into());
        }
        if eos.is_some_and(|id| id >= plan.program.token_bound) {
            return Err("decoder EOS outside vocabulary".into());
        }
        let source = DecoderReadout::resolve(plan).map_err(|e| e.to_string())?;
        let (inventory_root, inventory_leaves) = identity()?;
        Ok(Self(RegisteredDecoderSpec {
            program_digest: *blake2b_simd::blake2b(&header.program).as_array(),
            inventory_root: inventory_root.as_bytes(),
            inventory_leaves,
            tokenizer_id: header.tokenizer_id,
            max_new_tokens,
            eos,
            block: source.block,
            layer: source.layer,
            node: source.node,
            slot: source.slot,
            width: source.width,
        }))
    }
}
