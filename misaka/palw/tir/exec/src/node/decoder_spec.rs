//! Local execution identity for the token-id decoder and per-decision final-carry Readout.
//! The version domain fixes input (token IDs), greedy lowest-index tie-breaking, EOS inclusion,
//! and the encoding and ordering of the Readout. Public FOW1 registration has a separate scope.
use super::TirArtifactV1;
use crate::readout::DecoderReadout;
use borsh::{BorshDeserialize, BorshSerialize};

pub const DOMAIN: &[u8] = b"MISAKA/PALW/TIR/local-decoder-final-carry/v1";

#[derive(Debug, BorshSerialize, BorshDeserialize)]
pub struct DecoderSpec {
    pub program_digest: [u8; 64],
    pub inventory_root: [u8; 64],
    pub inventory_leaves: u32,
    pub tokenizer_id: [u8; 64],
    pub max_new_tokens: u32,
    pub eos: Option<u32>,
    pub block: u8,
    pub layer: u16,
    pub node: u16,
    pub slot: u32,
    pub width: u32,
}

impl DecoderSpec {
    /// Recover the source coordinates only after both layers of the independently pinned profile match.
    pub fn from_hex64_preimages(expected: &[u8; 64], base: &[u8], frame: &[u8]) -> Result<Self, String> {
        if blake2b_simd::Params::new().key(b"MISAKA/PALW/TIR/hex64-decoder-frame/v1").hash(frame).as_bytes() != expected
            || !frame.starts_with(blake2b_simd::Params::new().key(DOMAIN).hash(base).as_bytes())
        {
            return Err("decoder identity mismatch".into());
        }
        borsh::from_slice(base).map_err(|e| e.to_string())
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
        Ok(Self {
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
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        borsh::to_vec(self).expect("writing a fixed-size decoder specification to memory")
    }

    pub fn digest(&self) -> blake2b_simd::Hash {
        blake2b_simd::Params::new().key(DOMAIN).hash_length(64).hash(&self.encode())
    }
}
