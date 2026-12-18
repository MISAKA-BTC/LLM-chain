use kaspa_consensus_core::{
    block::Block,
    constants::EVM_HEADER_VERSION,
    merkle::calc_hash_merkle_root,
    pow_layer0::{POW_ALGO_ID_HEARTBEAT_V1, is_palw_attempt_algo_id},
};
use kaspa_rpc_core::RpcBlock;
use serde_json::json;
use std::io::BufRead;

use kaspa_consensus_core::{
    Hash64,
    config::params::palw_t12_shipped_params,
    palw_clock_cursor_v1::{
        ClockWindowBlockV1, palw_clock_cursor_from_reference_v1, palw_clock_reference_v2, palw_clock_slot_admits_v1,
    },
    palw_heartbeat_v1::HEARTBEAT_RECOVERY_INTERVAL_MS,
    palw_real_share_v1::{PalwClockMergesetFactsV1, palw_clock_tick_source_v1},
};

/// Only the same-score portion of the window is consumed by the cursor.
/// All supplied members are assumed to be in the DAA window. Neither
/// pruning nor GHOSTDAG recoloring is simulated by this diagnostic.
fn clocks(profile: std::ffi::OsString) {
    let p = palw_t12_shipped_params().override_params(serde_json::from_slice(&std::fs::read(profile).unwrap()).unwrap()).unwrap();
    type Case = (u64, Vec<(Hash64, u64, u64, u64)>, Vec<u64>, Vec<u64>);
    for line in std::io::stdin().lock().lines() {
        let (daa, window, beats, attempts): Case = serde_json::from_str(&line.unwrap()).unwrap();
        assert!(p.palw_clock_floor.unwrap().is_active(daa) && p.palw_clock_cursor.unwrap().is_active(daa));
        let tick = p.palw_real_clock_tick_v1.is_some_and(|a| a.is_active(daa));
        let reference = palw_clock_reference_v2(
            daa,
            window.into_iter().map(|(hash, blue_score, daa_score, timestamp_ms)| ClockWindowBlockV1 {
                hash,
                blue_score,
                daa_score,
                timestamp_ms,
            }),
        )
        .unwrap();
        let cursor = palw_clock_cursor_from_reference_v1(reference, HEARTBEAT_RECOVERY_INTERVAL_MS);
        let facts = PalwClockMergesetFactsV1 {
            priced: 0,
            heartbeats: beats.len() as u64,
            attempts: attempts.len() as u64,
            newest_beat_ms: beats.into_iter().max(),
            newest_attempt_ms: attempts.into_iter().max(),
        };
        let (stand_in, stamp) = palw_clock_tick_source_v1(&facts, tick);
        let granted = stand_in && palw_clock_slot_admits_v1(&cursor, stamp).is_ok();
        println!("{}", json!([cursor.next_slot_ms, granted, tick]));
    }
}

fn main() {
    if let Some(profile) = std::env::args_os().nth(1) {
        return clocks(profile);
    }
    for line in std::io::stdin().lock().lines() {
        let raw: RpcBlock = serde_json::from_str(&line.unwrap()).unwrap();
        let expected = raw.header.hash;
        let v = raw.verbose_data.as_ref().unwrap();
        let txids = v.transaction_ids.clone();
        let block = Block::try_from(raw).unwrap();
        let mut h = (*block.header).clone();
        h.finalize();
        assert_eq!(h.hash, expected);
        assert_eq!(h.version, EVM_HEADER_VERSION);
        assert_eq!(h.evm_payload_hash, block.evm_payload.payload_hash());
        assert_eq!(calc_hash_merkle_root(block.transactions.iter()), h.hash_merkle_root);
        assert_eq!(block.transactions.iter().map(|t| t.id()).collect::<Vec<_>>(), txids);
        assert!(block.transactions.first().unwrap().is_coinbase());
        let eligible = is_palw_attempt_algo_id(h.pow_algo_id) && block.transactions.len() == 1 && block.evm_payload.is_empty();
        println!(
            "{}",
            json!({"hash":h.hash.to_string(),"count":block.transactions.len(),"eligible":eligible,"heartbeat":h.pow_algo_id==POW_ALGO_ID_HEARTBEAT_V1})
        );
    }
}
