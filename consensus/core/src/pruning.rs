use crate::{
    BlockHash, BlueWorkType,
    header::Header,
    trusted::{TrustedGhostdagData, TrustedHeader},
};
use std::sync::Arc;

pub type PruningPointProof = Vec<Vec<Arc<Header>>>;

pub type PruningPointsList = Vec<Arc<Header>>;

/// Node-local pruning-import authority. The epoch is durable and never reused,
/// including when the next import has the same pruning point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PruningImportSessionV1 {
    pub point: BlockHash,
    pub epoch: u64,
}

/// Recovery state, committed together with the incomplete/stable marker.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct PruningImportSessionStateV1 {
    pub epoch: u64,
    pub active: Option<PruningImportSessionV1>,
    pub utxos_started: bool,
    pub utxos_imported: bool,
}

pub struct PruningPointTrustedData {
    /// The pruning point anticone from virtual PoV
    pub anticone: Vec<BlockHash>,

    /// Union of DAA window data required to verify blocks in the future of the pruning point
    pub daa_window_blocks: Vec<TrustedHeader>,

    /// Union of GHOSTDAG data required to verify blocks in the future of the pruning point
    pub ghostdag_blocks: Vec<TrustedGhostdagData>,
}

#[derive(Clone, Copy)]
pub struct PruningProofMetadata {
    /// The claimed work of the initial relay block (from the prover)
    pub relay_block_blue_work: BlueWorkType,
}

impl PruningProofMetadata {
    pub fn new(relay_block_blue_work: BlueWorkType) -> Self {
        Self { relay_block_blue_work }
    }
}

/// The request and the completion marker must agree on the same imported
/// L1 header. A missing sidecar never decides whether execution is active.
pub fn pruning_point_requires_evm_state(
    point: BlockHash,
    header: &Header,
    activation_daa: u64,
) -> Result<bool, crate::errors::pruning::PruningImportError> {
    use crate::errors::pruning::PruningImportError::PruningPointImportGenerationMismatch;
    if header.hash != point {
        return Err(PruningPointImportGenerationMismatch(point, "wrong pruning point header".into()));
    }
    if header.daa_score >= activation_daa {
        return Ok(true);
    }
    if header.evm_payload_hash != BlockHash::default() || header.evm_commitment_root != BlockHash::default() {
        return Err(PruningPointImportGenerationMismatch(point, "EVM fields before activation".into()));
    }
    Ok(false)
}

#[test]
fn native_pruning_skips_only_the_matching_inactive_empty_evm_header() {
    let point = BlockHash::from_u64_word(7);
    let mut h = Header::from_precomputed_hash(point, vec![BlockHash::from_u64_word(6)]);
    h.daa_score = 10;
    let required = |header: &Header, activation| pruning_point_requires_evm_state(point, header, activation);
    assert!(!required(&h, u64::MAX).unwrap());
    assert!(!required(&h, 11).unwrap());
    assert!(required(&h, 10).unwrap());
    assert!(required(&h, 0).unwrap());
    h.evm_payload_hash = point;
    assert!(required(&h, 11).is_err());
    h.evm_payload_hash = BlockHash::default();
    h.evm_commitment_root = point;
    assert!(required(&h, 11).is_err());
    h.evm_commitment_root = BlockHash::default();
    h.hash = BlockHash::default();
    assert!(required(&h, 11).is_err());
    assert!(required(&h, 10).is_err());
}
