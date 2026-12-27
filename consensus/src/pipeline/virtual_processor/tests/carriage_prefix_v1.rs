use super::*;
use crate::model::stores::{ghostdag::GhostdagStoreReader, palw_state_v2::PalwStateDeltaRecordV2};
use kaspa_consensus_core::{palw_state_carriage_rpc_v1::*, palw_state_v2::revert_delta_v2, pruning::PruningImportSessionV1};
use kaspa_database::prelude::CachePolicy;
use std::sync::atomic::Ordering;

const MIN: usize = PALW_CARRIAGE_RPC_MIN_PAGE_BYTES_V1;

#[tokio::test]
async fn repeated_tip_prefix_is_canonical_and_other_cursors_still_walk() {
    let (config, bundle) = adr0125_config();
    let mut ctx = TestContext::new(TestConsensus::new(&config));
    for _ in 0..3 {
        ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
    }
    let vp = ctx.consensus.virtual_processor().clone();
    let (sink, state) = vp.palw_state_v2_store.read().load_tip(&bundle.state).unwrap().unwrap();
    let parent = vp.ghostdag_store.get_selected_parent(sink).unwrap();
    let (_, delta) = vp.palw_state_v2_store.read().delta_of(sink).unwrap();
    let prior = revert_delta_v2(&state, &delta, &bundle.state).unwrap();
    let canonical = palw_state_carriage_bytes_v1(&prior).unwrap();
    let hits = || vp.carriage_prefix_v1.hits.load(Ordering::Relaxed);
    let read = |offset, limit| vp.palw_state_carriage_page_v1_impl(sink, offset, limit);
    let first = read(0, MIN).unwrap();
    assert_eq!(first.state_root, prior.state_root());
    assert_eq!(first.total_bytes, canonical.len() as u64);
    assert_eq!(first.bytes, palw_state_carriage_window_v1(&canonical, 0, MIN).unwrap());
    let warm = read(0, MIN).unwrap();
    assert_eq!(hits(), 1);
    assert_eq!(warm.bytes, first.bytes);
    assert_eq!(warm.state_root, first.state_root);
    assert_eq!(warm.fork_choice, first.fork_choice);
    let mut pages = PalwStateCarriageAssemblerV1::new(sink, &warm, first.total_bytes).unwrap();
    pages.push(&warm).unwrap();
    while !pages.is_complete() {
        let next = read(pages.cursor(), PALW_CARRIAGE_RPC_MAX_PAGE_BYTES_V1).unwrap();
        pages.push(&next).unwrap();
    }
    let verified = pages.finish(&config.params).unwrap();
    assert_eq!(verified.carriage, canonical);
    assert_eq!(verified.parent, parent);
    assert_eq!(verified.state_root, prior.state_root());
    assert_eq!(read(0, MIN + 1).unwrap().bytes, palw_state_carriage_window_v1(&canonical, 0, MIN + 1).unwrap());
    assert_eq!(read(first.total_bytes - 1, MIN).unwrap().bytes, &canonical[canonical.len() - 1..]);
    assert!(read(first.total_bytes, MIN).is_err());
    assert!(read(0, MIN - 1).is_err());
    assert!(read(0, PALW_CARRIAGE_RPC_MAX_PAGE_BYTES_V1 + 1).is_err());
    assert_eq!(hits(), 1);

    ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
    assert_eq!(read(0, MIN).unwrap().bytes, first.bytes);
    assert_eq!(hits(), 1, "the old pin is no longer the tip");
}

#[tokio::test]
async fn replaced_reader_and_import_invalidate_the_warm_prefix() {
    let (config, bundle) = adr0125_config();
    let mut ctx = TestContext::new(TestConsensus::new(&config));
    for _ in 0..3 {
        ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
    }
    let vp = ctx.consensus.virtual_processor().clone();
    let (sink, _) = vp.palw_state_v2_store.read().load_tip(&bundle.state).unwrap().unwrap();
    let hits = || vp.carriage_prefix_v1.hits.load(Ordering::Relaxed);
    let read = || vp.palw_state_carriage_page_v1_impl(sink, 0, MIN);
    let expected = read().unwrap().bytes;
    assert_eq!(read().unwrap().bytes, expected);
    assert_eq!(hits(), 1);
    {
        let mut store = vp.palw_state_v2_store.write();
        *store = store.clone_with_new_cache(CachePolicy::Count(16));
    }
    assert_eq!(read().unwrap().bytes, expected);
    assert_eq!(hits(), 1);
    assert_eq!(read().unwrap().bytes, expected);
    assert_eq!(hits(), 2);
    ctx.consensus.set_pruning_utxoset_stable_flag(false).unwrap();
    assert!(read().is_err());
    ctx.consensus.set_pruning_utxoset_stable_flag(true).unwrap();
    let mut importing = vp.pruning_meta_stores.read().import_session().unwrap();
    importing.epoch += 1;
    importing.active = Some(PruningImportSessionV1 { point: sink, epoch: importing.epoch });
    let mut batch = rocksdb::WriteBatch::default();
    vp.pruning_meta_stores.write().set_import_session(&mut batch, &importing).unwrap();
    vp.db.write(batch).unwrap();
    assert!(read().is_err());
    importing.active = None;
    let mut batch = rocksdb::WriteBatch::default();
    vp.pruning_meta_stores.write().set_import_session(&mut batch, &importing).unwrap();
    vp.db.write(batch).unwrap();
    assert_eq!(read().unwrap().bytes, expected);
    assert_eq!(hits(), 2);
    assert_eq!(read().unwrap().bytes, expected);
    assert_eq!(hits(), 3);
}

#[tokio::test]
async fn concurrent_delta_loss_and_snapshot_recovery_do_not_reuse_or_seed_prefix() {
    let (config, bundle) = adr0125_config();
    let mut ctx = TestContext::new(TestConsensus::new(&config));
    for _ in 0..3 {
        ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
    }
    let vp = ctx.consensus.virtual_processor().clone();
    let (sink, state) = vp.palw_state_v2_store.read().load_tip(&bundle.state).unwrap().unwrap();
    let parent = vp.ghostdag_store.get_selected_parent(sink).unwrap();
    let (root, delta) = vp.palw_state_v2_store.read().delta_of(sink).unwrap();
    let prior = revert_delta_v2(&state, &delta, &bundle.state).unwrap();
    vp.palw_state_v2_store.write().set_pruning_snapshot_for_tests(sink, &state).unwrap();
    let hits = || vp.carriage_prefix_v1.hits.load(Ordering::Relaxed);
    let read = || vp.palw_state_carriage_page_v1_impl(sink, 0, MIN);
    let expected = read().unwrap().bytes;
    let writer = vp.clone();
    *vp.carriage_prefix_v1.hit_probe.lock() = Some(Box::new(move || {
        writer.palw_state_v2_store.try_write().unwrap().delete_delta_for_tests(sink).unwrap();
    }));
    assert!(read().is_err(), "both tip and snapshot need the deleted undo");
    assert!(vp.carriage_prefix_v1.hit_probe.lock().is_none());
    let replace = |delta_borsh| {
        vp.palw_state_v2_store
            .write()
            .set_delta_record_for_tests(sink, PalwStateDeltaRecordV2 { state_root: root, delta_borsh })
            .unwrap();
    };
    replace(vec![0xff; 3]);
    assert!(read().is_err(), "same root with undecodable bytes");
    vp.palw_state_v2_store.write().set_pruning_snapshot_for_tests(parent, &prior).unwrap();
    for _ in 0..2 {
        assert_eq!(read().unwrap().bytes, expected);
    }
    assert_eq!(hits(), 0, "recovery from snapshot is never reusable");
    replace(borsh::to_vec(&delta).unwrap());
    assert_eq!(read().unwrap().bytes, expected);
    assert_eq!(hits(), 0);
    assert_eq!(read().unwrap().bytes, expected);
    assert_eq!(hits(), 1);
}
