use kaspa_consensus_core::pruning::PruningPointProof;
use kaspa_consensus_core::{config::genesis::GENESIS, header::Header, pow_layer0::POW_ALGO_ID_PALW_COMMITTED_V2};
use std::sync::Arc;

pub const POOL: usize = 997;

pub fn proof(mut commitment: impl FnMut() -> Vec<u8>) -> Arc<PruningPointProof> {
    let mut header = Header::from(&GENESIS);
    header.pow_algo_id = POW_ALGO_ID_PALW_COMMITTED_V2;
    // Vary adjacent slots across every page and the empty level while
    // bounding the resident header pool independently of the wire volume.
    let pool: Vec<_> = (0..POOL)
        .map(|nonce| {
            let mut h = header.clone();
            h.nonce = u64::try_from(nonce).unwrap();
            Arc::new(h.with_palw_commitment(commitment()))
        })
        .collect();
    assert_ne!(pool[0].hash, pool[1].hash);
    let level = |start: usize| (start..start + 32_000).map(|i| pool[i % pool.len()].clone()).collect();
    Arc::new(vec![level(0), vec![], level(32_000)])
}
