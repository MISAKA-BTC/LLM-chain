//! Actual native/store guard controls. No pruning-depth override or accepted
//! claim/Final facts are supplied by these snapshot reader fixtures.
#![allow(warnings)]
use super::*;
use crate::{model::stores::block_transactions::BlockTransactionsStoreReader, pipeline::virtual_processor::PalwPruningCaptureFaultV1};
use kaspa_consensus_core::palw_mode_v2::PalwConsensusMode;
use kaspa_database::{
    prelude::{CachePolicy, DbKey},
    registry::DatabaseStorePrefixes,
};

fn context() -> TestContext {
    context_with_config(|_| {})
}

fn context_with_config(edit: impl FnOnce(&mut kaspa_consensus_core::config::Config)) -> TestContext {
    let catalog = palw_v2_test_catalog();
    let bundle = palw_v2_test_bundle_funded_for(&catalog, 8);
    let mut config = ConfigBuilder::new(MAINNET_PARAMS)
        .skip_proof_of_work()
        .edit_consensus_params(|p| {
            p.palw_consensus_mode = PalwConsensusMode::ConsensusV2(bundle.clone());
            *p = p.clone().with_palw_v2_cadence();
        })
        .build();
    edit(&mut config);
    TestContext::new(TestConsensus::new(&config))
}
/// Real configured genesis classes have canonical builtin declarations. The
/// corruption-only fixture above deliberately uses synthetic class IDs and
/// cannot be a complete class-material serving fixture.
fn rfc37_context() -> TestContext {
    let authentic = kaspa_consensus_core::config::params::palw_t12_launch_params_v1();
    assert!(matches!(authentic.palw_consensus_mode, PalwConsensusMode::ConsensusV2(_)));
    let config = ConfigBuilder::new(authentic)
        .skip_proof_of_work()
        .edit_consensus_params(|p| {
            *p = p.clone().with_palw_v2_cadence();
            if !cfg!(feature = "evm") {
                p.evm_activation_daa_score = u64::MAX;
                p.palw_model_evm = None;
            }
        })
        .build();
    TestContext::new(TestConsensus::new(&config))
}

async fn rfc37_build_points(ctx: &mut TestContext) -> Vec<kaspa_hashes::Hash64> {
    let mut points = Vec::new();
    for nonce in 0..3 {
        // With EVM enabled the template commits its timestamp into the EVM root.
        // Preserve the timestamp while advancing real blocks on either build.
        let template = ctx.build_block_template_keeping_time(nonce);
        let (template, _) = ctx.consensus.heartbeat_adapt_block_template(template).unwrap();
        let block = template.block.to_immutable();
        let hash = block.hash();
        // Advance the existing instance-local fixture clock to the real slot
        // chosen by the adapter; never alter a committed header or drift rule.
        ctx.simulated_time = ctx.simulated_time.max(block.header.timestamp);
        ctx.consensus.set_validation_time_for_test(ctx.simulated_time);
        ctx.validate_and_insert_block(block).await;
        assert_eq!(ctx.consensus.get_sink(), hash, "the unchanged active-lane template must become the real sink");
        points.push(hash);
    }
    points
}

struct RestoreRow {
    db: std::sync::Arc<kaspa_database::prelude::DB>,
    key: DbKey,
    old: Vec<u8>,
}
impl RestoreRow {
    fn corrupt(db: std::sync::Arc<kaspa_database::prelude::DB>, key: DbKey) -> Self {
        let old = db.get(&key).unwrap().unwrap();
        db.put(&key, [0xff]).unwrap();
        Self { db, key, old }
    }
}
impl Drop for RestoreRow {
    fn drop(&mut self) {
        self.db.put(&self.key, &self.old).unwrap();
    }
}

#[tokio::test]
async fn anticone_ack_requires_current_owner_and_a_readable_uncached_body() {
    use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1 as H};
    let mut ctx = context();
    ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
    let tc = &ctx.consensus;
    let vp = tc.virtual_processor();
    let block = tc.get_sink();
    let _warm = vp.block_transactions_store.get(block).unwrap();
    let mut batch = rocksdb::WriteBatch::default();
    vp.pruning_meta_stores.write().set_body_missing_anticone(&mut batch, vec![block]).unwrap();
    vp.db.write(batch).unwrap();
    let (owner, ids) = tc.pending_anticone_v1().unwrap();
    let mut stale = owner;
    stale.epoch += 1;
    assert!(matches!(tc.acknowledge_anticone_v1(stale, &ids), Err(ConsensusError::History(H::GenerationChanged, _))));
    assert!(matches!(tc.acknowledge_anticone_v1(owner, &[]), Err(ConsensusError::History(H::GenerationChanged, _))));
    let key = DbKey::new(&Vec::<u8>::from(DatabaseStorePrefixes::BlockTransactions), block);
    let fault = RestoreRow::corrupt(vp.db.clone(), key);
    assert!(matches!(tc.acknowledge_anticone_v1(owner, &ids), Err(ConsensusError::History(H::InvalidData, _))));
    vp.db.delete(&fault.key).unwrap();
    assert!(matches!(tc.acknowledge_anticone_v1(owner, &ids), Err(ConsensusError::History(H::Source, _))));
    assert_eq!(tc.pending_anticone_v1().unwrap(), (owner, vec![block]));
    drop(fault);
    tc.acknowledge_anticone_v1(owner, &ids).unwrap();
    assert!(tc.checked_pruning_import_v1().unwrap().2);
}

#[tokio::test]
async fn pruning_snapshot_readiness_fault_preserves_body_delta_and_same_point_repairs() {
    let mut ctx = context();
    for _ in 0..3 {
        ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
    }
    let vp = ctx.consensus.virtual_processor();
    let point = ctx.consensus.get_sink();
    let before_body = vp.block_transactions_store.get(point).unwrap();
    assert!(vp.palw_state_v2_store.read().has_delta(point).unwrap());
    let tip_key = DbKey::prefix_only(&Vec::<u8>::from(DatabaseStorePrefixes::PalwStateV2Tip));
    let fault = RestoreRow::corrupt(vp.db.clone(), tip_key);
    let entered = std::cell::Cell::new(0);
    let refusal = vp.with_pruning_snapshots_before_delete_v1(point, || {
        entered.set(1);
    });
    assert!(matches!(refusal, Err(PalwPruningCaptureFaultV1::Store(_))));
    assert_eq!(entered.get(), 0);
    assert!(vp.palw_state_v2_store.read().has_delta(point).unwrap());
    assert_eq!(vp.block_transactions_store.get(point).unwrap().len(), before_body.len());
    drop(fault);
    vp.with_pruning_snapshots_before_delete_v1(point, || {
        entered.set(entered.get() + 1);
        let mut batch = rocksdb::WriteBatch::default();
        let mut palw = vp.palw_state_v2_store.write();
        palw.delete_delta_batch(&mut batch, point).unwrap();
        vp.block_transactions_store.delete_batch(&mut batch, point).unwrap();
        vp.db.write(batch).unwrap();
    })
    .unwrap();
    assert_eq!(entered.get(), 1, "same-point retry enters deletion exactly once after repair");
    assert!(!vp.palw_state_v2_store.read().has_delta(point).unwrap());
    assert!(vp.block_transactions_store.get(point).is_err());
    assert_eq!(ctx.consensus.pruning_point_palw_state_shared_v1(point).unwrap().last_point.as_ref().unwrap().block, point);
}

#[tokio::test]
async fn served_payout_uses_its_own_body_before_and_after_delta_collection() {
    let mut ctx = context();
    for _ in 0..3 {
        ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
    }
    let vp = ctx.consensus.virtual_processor();
    let (point, state) = vp.palw_v2_reader_state(vp.palw_state_params_v2.as_ref().unwrap()).unwrap().unwrap();
    let parent = vp.headers_store.get_header(point).unwrap().direct_parents()[0];
    assert_ne!(parent, vp.genesis.hash);
    assert_eq!(vp.check_served_payouts_v1(parent, &state).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    vp.check_served_payouts_v1(point, &state).unwrap();
    vp.capture_pruning_point_palw_state(point).unwrap();
    let mut batch = rocksdb::WriteBatch::default();
    vp.palw_state_v2_store.write().delete_delta_batch(&mut batch, point).unwrap();
    vp.db.write(batch).unwrap();
    vp.check_served_payouts_v1(point, &state).unwrap();
    let mut batch = rocksdb::WriteBatch::default();
    vp.block_transactions_store.delete_batch(&mut batch, point).unwrap();
    vp.db.write(batch).unwrap();
    assert!(vp.check_served_payouts_v1(point, &state).is_err());
}

#[tokio::test]
async fn payout_restore_checks_installed_acceptance_even_at_a_pruned_checkpoint() {
    use crate::model::stores::virtual_state::VirtualStateStoreReader;
    let mut ctx = context();
    for _ in 0..3 {
        ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
    }
    let vp = ctx.consensus.virtual_processor();
    let (point, state) = vp.palw_v2_reader_state(vp.palw_state_params_v2.as_ref().unwrap()).unwrap().unwrap();
    assert_eq!(point, ctx.consensus.get_sink());
    let check = || {
        let stores = vp.virtual_stores.read();
        let installed = stores.state.get().unwrap();
        vp.check_selected_payouts_v1(point, Some(&state), &stores.utxo_set, &installed).unwrap();
        let mut duplicate = (*installed).clone();
        let id = duplicate.accepted_tx_ids[0];
        duplicate.accepted_tx_ids.push(id);
        let result = vp.check_selected_payouts_v1(point, Some(&state), &stores.utxo_set, &duplicate);
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    };
    check();
    vp.capture_pruning_point_palw_state(point).unwrap();
    let mut batch = rocksdb::WriteBatch::default();
    vp.palw_state_v2_store.write().delete_delta_batch(&mut batch, point).unwrap();
    vp.db.write(batch).unwrap();
    check();
}

#[tokio::test]
async fn pruning_snapshot_readiness_reuses_cold_exact_snapshot_after_partial_prune() {
    let mut ctx = context();
    for _ in 0..3 {
        ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
    }
    let vp = ctx.consensus.virtual_processor();
    let point = ctx.consensus.get_sink();
    vp.capture_pruning_point_palw_state(point).unwrap();
    let record = vp.palw_state_v2_store.read().pruning_snapshot_record().unwrap().unwrap();
    let mut batch = rocksdb::WriteBatch::default();
    vp.palw_state_v2_store.write().delete_delta_batch(&mut batch, point).unwrap();
    vp.db.write(batch).unwrap();
    let old_store = vp.palw_state_v2_store.read().clone_with_new_cache(CachePolicy::Empty);
    *vp.palw_state_v2_store.write() = old_store;
    // Recovery must use the validated exact snapshot even if the old tip source
    // cannot now be decoded. The restored tip fault is unrelated to that snapshot.
    let tip_key = DbKey::prefix_only(&Vec::<u8>::from(DatabaseStorePrefixes::PalwStateV2Tip));
    let fault = RestoreRow::corrupt(vp.db.clone(), tip_key);
    vp.with_pruning_snapshots_before_delete_v1(point, || ()).unwrap();
    let served = ctx.consensus.pruning_point_palw_state_shared_v1(point).unwrap();
    assert_eq!(served.last_point.as_ref().unwrap().block, point);
    assert_eq!(vp.palw_state_v2_store.read().pruning_snapshot_record().unwrap().unwrap().state_root, record.state_root);
    assert!(!vp.palw_state_v2_store.read().has_delta(point).unwrap());
    drop(fault);
}

#[tokio::test]
async fn pruning_snapshot_readiness_valid_genesis_and_inactive_lane_keep_contract() {
    let ctx = context();
    let genesis = ctx.consensus.params().genesis.hash;
    let vp = ctx.consensus.virtual_processor();
    vp.capture_pruning_point_palw_state(genesis).unwrap();
    let served = ctx.consensus.pruning_point_palw_state_shared_v1(genesis).unwrap();
    assert!(served.last_point.as_ref().is_none_or(|p| p.block == genesis));
    let config = ConfigBuilder::new(MAINNET_PARAMS).build();
    let inactive = TestContext::new(TestConsensus::new(&config));
    inactive.consensus.virtual_processor().capture_pruning_point_palw_state(inactive.consensus.get_sink()).unwrap();
}

#[tokio::test]
async fn pruning_snapshot_readiness_missing_walk_history_never_enters_delete() {
    let mut ctx = context();
    let mut points = Vec::new();
    for _ in 0..3 {
        ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
        points.push(ctx.consensus.get_sink());
    }
    let vp = ctx.consensus.virtual_processor();
    let point = points[0];
    // A genuine missing rollback delta, rather than an empty substitute. Only
    // the newest delta is removed; the protected point/body must remain intact.
    let mut batch = rocksdb::WriteBatch::default();
    vp.palw_state_v2_store.write().delete_delta_batch(&mut batch, points[2]).unwrap();
    vp.db.write(batch).unwrap();
    let entered = std::cell::Cell::new(false);
    let refusal = vp.with_pruning_snapshots_before_delete_v1(point, || entered.set(true));
    assert!(matches!(refusal, Err(PalwPruningCaptureFaultV1::Walk(
        crate::processes::palw_state_walk::PalwStateWalkError::MissingDelta(hash)
    )) if hash == points[2]));
    assert!(!entered.get());
    assert!(vp.palw_state_v2_store.read().has_delta(point).unwrap());
    assert!(vp.block_transactions_store.get(point).is_ok());
}

#[tokio::test]
async fn pruning_snapshot_readiness_missing_active_tip_is_context_not_inactive_success() {
    let mut ctx = context();
    ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
    let vp = ctx.consensus.virtual_processor();
    let point = ctx.consensus.get_sink();
    let key = DbKey::prefix_only(&Vec::<u8>::from(DatabaseStorePrefixes::PalwStateV2Tip));
    let old = vp.db.get(&key).unwrap().unwrap();
    let restore = RestoreRow { db: vp.db.clone(), key, old };
    vp.db.delete(&restore.key).unwrap();
    let entered = std::cell::Cell::new(false);
    assert!(matches!(
        vp.with_pruning_snapshots_before_delete_v1(point, || entered.set(true)),
        Err(PalwPruningCaptureFaultV1::Context("active PALW tip is absent"))
    ));
    assert!(!entered.get());
    assert!(vp.palw_state_v2_store.read().has_delta(point).unwrap());
    assert!(vp.block_transactions_store.get(point).is_ok());
    drop(restore);
}

fn row_suffix_v1(
    snapshot: &kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2,
    declarations: &[(kaspa_hashes::Hash64, Vec<u8>)],
) -> Vec<u8> {
    let state = borsh::to_vec(snapshot).unwrap();
    let mut suffix = 1u16.to_le_bytes().to_vec();
    suffix.extend_from_slice(&(state.len() as u64).to_le_bytes());
    suffix.extend_from_slice(&state);
    suffix.extend_from_slice(&borsh::to_vec(declarations).unwrap());
    suffix
}

#[tokio::test]
async fn rfc37_store_bridge_pins_source_and_suffix_before_any_output() {
    let mut ctx = rfc37_context();
    let points = rfc37_build_points(&mut ctx).await;
    let point = points[1];
    let vp = ctx.consensus.virtual_processor();
    vp.capture_pruning_point_palw_state(point).unwrap();
    let snapshot = ctx.consensus.pruning_point_palw_state_shared_v1(point).unwrap();
    let declarations = ctx.consensus.palw_class_carriages_for_snapshot_v1(&snapshot, true).unwrap();
    let suffix = row_suffix_v1(&snapshot, &declarations);
    let before = vp.palw_state_v2_store.read().tip_record().unwrap().unwrap();
    // Force the bridge to reconstruct from the captured DB record, not an Arc
    // cached by the serving API immediately before it.
    let cold = vp.palw_state_v2_store.read().clone_with_new_cache(CachePolicy::Empty);
    *vp.palw_state_v2_store.write() = cold;
    let mut output = Vec::new();
    assert_eq!(
        ctx.consensus
            .write_pruning_point_palw_row_generation_v1(
                points[0],
                &mut std::io::Cursor::new(&suffix),
                suffix.len() as u64,
                &mut output
            )
            .unwrap(),
        None
    );
    assert!(output.is_empty(), "a different captured point never starts a generation");
    let mut changed = suffix.clone();
    changed[10] ^= 1;
    assert!(
        ctx.consensus
            .write_pruning_point_palw_row_generation_v1(point, &mut std::io::Cursor::new(&changed), changed.len() as u64, &mut output)
            .is_err()
    );
    assert!(output.is_empty(), "a mixed source/native suffix is refused before output");
    let length = ctx
        .consensus
        .write_pruning_point_palw_row_generation_v1(point, &mut std::io::Cursor::new(&suffix), suffix.len() as u64, &mut output)
        .unwrap()
        .unwrap();
    assert_eq!(length, output.len() as u64);
    assert_eq!(
        vp.palw_state_v2_store.read().tip_record().unwrap().unwrap().state_root,
        before.state_root,
        "export cannot modify the live tip"
    );
}

#[tokio::test]
async fn pq_pruning_predecessor_is_header_bound_with_or_without_a_live_tip() {
    let mut ctx = rfc37_context();
    let points = rfc37_build_points(&mut ctx).await;
    let vp = ctx.consensus.virtual_processor();
    let header = ctx.consensus.get_header(points[1]).unwrap();
    let warm = vp.pq_pruning_parent_state(points[1], header.palw_state_root).unwrap();
    assert_eq!(warm.last_point().unwrap().block, points[0]);
    vp.capture_pruning_point_palw_state(points[0]).unwrap();
    vp.palw_state_v2_store.write().delete_tip_for_tests().unwrap();
    let cold = vp.pq_pruning_parent_state(points[1], header.palw_state_root).unwrap();
    assert_eq!(cold.state_root(), warm.state_root());
    assert!(vp.pq_pruning_parent_state(points[1], kaspa_hashes::Hash64::from_u64_word(202)).is_err());
    let other = ctx.consensus.get_header(points[2]).unwrap();
    assert!(vp.pq_pruning_parent_state(points[2], other.palw_state_root).is_err());
}

#[tokio::test]
async fn pq_predecessor_transfer_between_independent_stores_needs_only_one_donor_delta() {
    let mut donor = rfc37_context();
    let mut receiver = rfc37_context();
    let points = rfc37_build_points(&mut donor).await;
    for point in &points {
        let block = donor.consensus.get_block(*point).unwrap();
        receiver.simulated_time = receiver.simulated_time.max(block.header.timestamp);
        receiver.consensus.set_validation_time_for_test(receiver.simulated_time);
        receiver.validate_and_insert_block(block).await;
        assert_eq!(receiver.consensus.get_sink(), *point);
    }
    let (parent, point) = (points[0], points[1]);
    let src = donor.consensus.virtual_processor();
    src.capture_pruning_point_palw_state(point).unwrap();
    src.palw_state_v2_store.write().delete_tip_for_tests().unwrap();
    assert!(src.export_pq_pruning_parent(point, points[2]).is_err());
    let (carriage, _lease) = src.export_pq_pruning_parent(point, parent).unwrap().unwrap();
    let canonical = borsh::to_vec(&*carriage).unwrap();
    let dst = receiver.consensus.virtual_processor();
    dst.palw_state_v2_store.write().delete_tip_for_tests().unwrap();
    let root = receiver.consensus.get_header(point).unwrap().palw_state_root;
    assert!(matches!(dst.pq_pruning_parent_state(point, root),
        Err(kaspa_consensus_core::errors::pruning::PruningImportError::MissingPqPruningParent(p, id)) if p == point && id == parent));
    let mut wrong: kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2 = borsh::from_slice(&canonical).unwrap();
    wrong.last_point.as_mut().unwrap().block = points[2];
    assert!(dst.restore_pq_pruning_parent(point, wrong).is_err());
    let mut other_state: kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2 = borsh::from_slice(&canonical).unwrap();
    other_state.last_point.as_mut().unwrap().blue_score += 1;
    assert!(dst.restore_pq_pruning_parent(point, other_state).is_err());
    let imported = dst.restore_pq_pruning_parent(point, borsh::from_slice(&canonical).unwrap()).unwrap();
    assert_eq!(imported.last_point().unwrap().block, parent);
    assert_eq!(dst.palw_committed_root_v1(&imported), root);
    assert!(dst.palw_state_v2_store.read().tip_record().unwrap().is_none());
}

#[tokio::test]
async fn rfc37_actual_snapshot_bridge_inventory_validation_and_native_import_agree() {
    use borsh::BorshDeserialize;
    use kaspa_consensus_core::{
        palw_native_resource_v1::NativeDecodeErrorV1, palw_row_stream_v1::*, palw_state_v2::PalwStateCarriageV2,
    };
    use std::io::Read;
    let mut ctx = rfc37_context();
    let points = rfc37_build_points(&mut ctx).await;
    let point = points[1];
    let vp = ctx.consensus.virtual_processor();
    vp.capture_pruning_point_palw_state(point).unwrap();
    let snapshot = ctx.consensus.pruning_point_palw_state_shared_v1(point).unwrap();
    let declarations = ctx.consensus.palw_class_carriages_for_snapshot_v1(&snapshot, true).unwrap();
    let suffix = row_suffix_v1(&snapshot, &declarations);
    assert!(
        ctx.consensus.pruning_point_palw_row_witness_root_v1(points[2]).is_none(),
        "a point without a selected-chain child has no row witness"
    );
    let root =
        ctx.consensus.pruning_point_palw_row_witness_root_v1(point).expect("the exact selected-chain child witnesses this flat state");
    assert_eq!(root, vp.palw_state_v2_store.read().pruning_snapshot_record().unwrap().unwrap().state_root);
    let mut output = Vec::new();
    let length = ctx
        .consensus
        .write_pruning_point_palw_row_generation_v1(point, &mut std::io::Cursor::new(&suffix), suffix.len() as u64, &mut output)
        .unwrap()
        .unwrap();
    let parsed = palw_verify_row_generation_reader_v1(root, &mut std::io::Cursor::new(&output), length).unwrap();
    kaspa_consensus_core::palw_native_resource_v1::preflight_native_snapshot_v1(&output[parsed.offset as usize..], parsed.length)
        .unwrap();
    let mut cursor = std::io::Cursor::new(&output[parsed.offset as usize..]);
    assert_eq!(u16::deserialize_reader(&mut cursor).unwrap(), 1);
    let n = u64::deserialize_reader(&mut cursor).unwrap();
    let restored = PalwStateCarriageV2::deserialize_reader(&mut (&mut cursor).take(n)).unwrap();
    let restored_declarations = Vec::<(kaspa_hashes::Hash64, Vec<u8>)>::deserialize_reader(&mut cursor).unwrap();
    assert_eq!(restored, **snapshot);
    assert_eq!(restored_declarations, declarations);
    ctx.consensus.palw_validate_row_stream_snapshot_v1(point, &restored, &parsed.inventory).unwrap();
    let preimage_len = u32::from_le_bytes(output[22..26].try_into().unwrap()) as usize;
    let omitted = encode_row_stream_generation_v1(&output[26..26 + preimage_len], &[], &suffix).unwrap();
    let omitted = palw_verify_row_generation_reader_v1(root, &mut std::io::Cursor::new(&omitted), omitted.len() as u64).unwrap();
    assert!(
        matches!(
            ctx.consensus.palw_validate_row_stream_snapshot_v1(point, &restored, &omitted.inventory),
            Err(NativeDecodeErrorV1::Decode(_))
        ),
        "a correct native suffix cannot hide omitted stream collections"
    );
    // Use the existing history authority before the ordinary atomic import;
    // row validation on its own did not authorize replacing the live tip.
    ctx.consensus
        .import_pruning_points(vec![
            ctx.consensus.get_header(ctx.consensus.params().genesis.hash).unwrap(),
            ctx.consensus.get_header(point).unwrap(),
        ])
        .unwrap();
    vp.palw_state_v2_store.write().delete_tip_for_tests().unwrap();
    let stale = ctx.consensus.begin_pruning_point_import(point).unwrap();
    let session = ctx.consensus.begin_pruning_point_import(point).unwrap();
    assert!(
        ctx.consensus
            .import_pruning_point_palw_snapshot_for_session(stale, restored.clone(), restored_declarations.clone(), true)
            .is_err(),
        "row authentication cannot authorize a stale import session"
    );
    assert!(vp.palw_state_v2_store.read().tip_record().unwrap().is_none(), "refused session cannot publish a tip");
    let before_classes: Vec<_> =
        restored_declarations.iter().map(|(id, _)| (*id, vp.palw_class_carriage_store.read().get(*id))).collect();
    let mut tampered = restored.clone();
    tampered.pending_payouts.insert(
        kaspa_hashes::Hash64::from_u64_word(0x37_ffff),
        kaspa_consensus_core::palw_state_v2::PalwPayoutV2 { payload: kaspa_hashes::Hash64::from_u64_word(0x37_aaaa), amount: 1 },
    );
    assert!(
        ctx.consensus.import_pruning_point_palw_snapshot_for_session(session, tampered, restored_declarations.clone(), true).is_err(),
        "a correct authenticated row inventory cannot authorize a changed native suffix"
    );
    assert!(vp.palw_state_v2_store.read().tip_record().unwrap().is_none(), "failed whole-state authentication cannot install a tip");
    for (id, before) in before_classes {
        assert_eq!(
            vp.palw_class_carriage_store.read().get(id),
            before,
            "failed whole-state authentication cannot publish declarations"
        );
    }
    ctx.consensus.import_pruning_point_palw_snapshot_for_session(session, restored.clone(), restored_declarations, true).unwrap();
    assert_eq!(vp.palw_state_v2_store.read().tip_record().unwrap().unwrap().state_root, root);
    // Throw away both decoded caches. The imported native rows and declarations
    // must be sufficient for the ordinary persisted-state recovery path.
    let cold = vp.palw_state_v2_store.read().clone_with_new_cache(CachePolicy::Empty);
    *vp.palw_state_v2_store.write() = cold;
    let (loaded_point, loaded) =
        vp.palw_state_v2_store.read().load_tip_retained_v1(vp.palw_state_params_v2.as_ref().unwrap()).unwrap().unwrap();
    assert_eq!(loaded_point, point);
    assert_eq!(loaded.state_root(), root);
    assert_eq!(PalwStateCarriageV2::from_state(&loaded), restored);
    ctx.consensus.palw_validate_row_stream_snapshot_v1(point, &restored, &parsed.inventory).unwrap();
}

#[tokio::test]
async fn detached_pruning_capture_allows_real_store_writer_and_serves_exact_historical_root() {
    let mut ctx = context();
    let mut points = Vec::new();
    for _ in 0..4 {
        ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
        points.push(ctx.consensus.get_sink());
    }
    let vp = ctx.consensus.virtual_processor();
    let point = points[0];
    let expected = {
        let store = vp.palw_state_v2_store.read().clone();
        let (tip, state) = store.load_tip_retained_v1(vp.palw_state_params_v2.as_ref().unwrap()).unwrap().unwrap();
        let path = vp.dag_traversal_manager.calculate_chain_path(tip, point, None);
        let state = crate::processes::palw_state_walk::walk_chain_path_retained_v1(
            &store,
            vp.palw_state_params_v2.as_ref().unwrap(),
            state,
            &path.removed.to_vec(),
            &path.added.to_vec(),
        )
        .unwrap();
        kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2::from_state(&state)
    };
    let checks = std::cell::Cell::new(0usize);
    let deleted = std::cell::Cell::new(false);
    vp.with_pruning_snapshots_before_delete_while_v1(
        point,
        || {
            // The actual production capture pauses here between real delta replays.
            // A different OS thread must acquire the same writer virtual commits use.
            let writer_entered =
                std::thread::scope(|scope| scope.spawn(|| vp.palw_state_v2_store.try_write().is_some()).join().unwrap());
            assert!(writer_entered, "snapshot replay must not retain the global PALW read/write guard");
            checks.set(checks.get() + 1);
            true
        },
        || deleted.set(true),
    )
    .unwrap();
    assert!(checks.get() >= 8, "the fixture traversed real historical deltas");
    assert!(deleted.get());
    let served = ctx.consensus.pruning_point_palw_state_shared_v1(point).unwrap();
    assert_eq!(&**served, &expected, "detaching changes lock ownership, never the historical serving bytes/root");
    assert_eq!(served.last_point.as_ref().unwrap().block, point);
}

#[tokio::test]
async fn pruning_capture_cancellation_between_deltas_never_publishes_or_deletes() {
    let mut ctx = context();
    let mut points = Vec::new();
    for _ in 0..4 {
        ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
        points.push(ctx.consensus.get_sink());
    }
    let vp = ctx.consensus.virtual_processor();
    let calls = std::cell::Cell::new(0usize);
    let deleted = std::cell::Cell::new(false);
    let refusal = vp.with_pruning_snapshots_before_delete_while_v1(
        points[0],
        || {
            calls.set(calls.get() + 1);
            calls.get() < 5
        },
        || deleted.set(true),
    );
    assert!(matches!(refusal, Err(PalwPruningCaptureFaultV1::Context("pruning capture interrupted"))));
    assert!(!deleted.get());
    assert!(ctx.consensus.pruning_point_palw_state_shared_v1(points[0]).is_none());
    for point in points {
        assert!(vp.palw_state_v2_store.read().has_delta(point).unwrap());
        assert!(vp.block_transactions_store.get(point).is_ok());
    }
}

#[tokio::test]
async fn pruning_capture_same_point_new_import_epoch_refuses_stale_publication() {
    let mut ctx = context();
    let mut points = Vec::new();
    for _ in 0..4 {
        ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
        points.push(ctx.consensus.get_sink());
    }
    let vp = ctx.consensus.virtual_processor();
    let genesis = ctx.consensus.params().genesis.hash;
    let calls = std::cell::Cell::new(0usize);
    let deleted = std::cell::Cell::new(false);
    let refusal = vp.with_pruning_snapshots_before_delete_while_v1(
        points[0],
        || {
            calls.set(calls.get() + 1);
            if calls.get() == 4 {
                // Real durable session begin at the SAME pruning point, not a mocked epoch.
                vp.begin_pruning_point_import(genesis).unwrap();
            }
            true
        },
        || deleted.set(true),
    );
    assert!(matches!(refusal, Err(PalwPruningCaptureFaultV1::Context("pruning/import generation changed during capture"))));
    assert!(!deleted.get());
    assert!(ctx.consensus.pruning_point_palw_state_shared_v1(points[0]).is_none());
    assert!(vp.palw_state_v2_store.read().has_delta(points[0]).unwrap());
    assert!(vp.block_transactions_store.get(points[0]).is_ok());
}

#[tokio::test]
async fn pruning_capture_uses_shorter_verified_checkpoint_instead_of_far_live_tip() {
    let mut ctx = context();
    let mut points = Vec::new();
    for _ in 0..6 {
        ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
        points.push(ctx.consensus.get_sink());
    }
    let vp = ctx.consensus.virtual_processor();
    let params = vp.palw_state_params_v2.as_ref().unwrap();
    let target = points[1];
    let (expected, expected_root) = {
        let store = vp.palw_state_v2_store.read().clone();
        let (tip, state) = store.load_tip_retained_v1(params).unwrap().unwrap();
        let path = vp.dag_traversal_manager.calculate_chain_path(tip, target, None);
        let state =
            crate::processes::palw_state_walk::walk_chain_path_retained_v1(&store, params, state, &path.removed, &path.added).unwrap();
        (kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2::from_state(&state), state.state_root())
    };
    // Install a real verified earlier checkpoint using the production capture.
    vp.capture_pruning_point_palw_state(points[0]).unwrap();
    // The tip's long rollback path now lacks a delta unrelated to the short
    // retained checkpoint -> target path. Success proves that path is not used.
    let mut batch = rocksdb::WriteBatch::default();
    vp.palw_state_v2_store.write().delete_delta_batch(&mut batch, points[5]).unwrap();
    vp.db.write(batch).unwrap();
    let entered = std::cell::Cell::new(false);
    vp.with_pruning_snapshots_before_delete_v1(target, || entered.set(true)).unwrap();
    assert!(entered.get());
    let served = ctx.consensus.pruning_point_palw_state_shared_v1(target).unwrap();
    assert_eq!(&**served, &expected);
    assert_eq!(vp.palw_state_v2_store.read().pruning_snapshot_record().unwrap().unwrap().state_root, expected_root);
    assert_eq!(served.last_point.as_ref().unwrap().block, target);
    assert!(vp.block_transactions_store.get(target).is_ok());
}

#[tokio::test]
async fn pruning_snapshot_checked_reader_preserves_absence_corruption_and_recovery() {
    use kaspa_consensus_core::errors::pruning::PruningSnapshotReadErrorV1;
    let ctx = context();
    let vp = ctx.consensus.virtual_processor();
    let point = ctx.consensus.params().genesis.hash;
    assert!(ctx.consensus.try_pruning_point_palw_state_shared_v1(point).unwrap().is_none());
    vp.capture_pruning_point_palw_state(point).unwrap();
    let checked = ctx.consensus.try_pruning_point_palw_state_shared_v1(point).unwrap().unwrap();
    let legacy = ctx.consensus.pruning_point_palw_state_shared_v1(point).unwrap();
    assert!(std::sync::Arc::ptr_eq(&checked, &legacy), "the checked reader retains the same shared snapshot owner");
    let wrong = BlockHash::from_u64_word(0xBAD);
    assert!(ctx.consensus.try_pruning_point_palw_state_shared_v1(wrong).unwrap().is_none());

    // Force the real cold loader through the malformed persisted frame rather
    // than answering from an already validated immutable carriage cache.
    let cold = vp.palw_state_v2_store.read().clone_with_new_cache(CachePolicy::Empty);
    *vp.palw_state_v2_store.write() = cold;
    let key = DbKey::prefix_only(&Vec::<u8>::from(DatabaseStorePrefixes::PalwPruningPointState));
    let fault = RestoreRow::corrupt(vp.db.clone(), key);
    assert!(matches!(ctx.consensus.try_pruning_point_palw_state_shared_v1(point), Err(PruningSnapshotReadErrorV1::Corrupt)));
    assert!(ctx.consensus.pruning_point_palw_state_shared_v1(point).is_none(), "the old API keeps its Option contract");
    drop(fault);
    let recovered = ctx.consensus.try_pruning_point_palw_state_shared_v1(point).unwrap().unwrap();
    assert_eq!(&**recovered, &**checked);

    let config = ConfigBuilder::new(MAINNET_PARAMS).build();
    let inactive = TestContext::new(TestConsensus::new(&config));
    assert!(inactive.consensus.try_pruning_point_palw_state_shared_v1(inactive.consensus.get_sink()).unwrap().is_none());
}

#[tokio::test]
async fn pruning_snapshot_declaration_read_fault_aborts_sparse_and_complete_export() {
    let ctx = context();
    let vp = ctx.consensus.virtual_processor();
    let point = ctx.consensus.params().genesis.hash;
    vp.capture_pruning_point_palw_state(point).unwrap();
    let captured = ctx.consensus.try_pruning_point_palw_state_shared_v1(point).unwrap().unwrap();
    let mut snapshot = (**captured).clone();
    let id = BlockHash::from_u64_word(30219);
    let class = snapshot.classes.values().next().unwrap().clone();
    snapshot.classes.clear();
    snapshot.classes.insert(id, class);
    let read = |complete| ctx.consensus.palw_class_carriages_for_snapshot_v1(&snapshot, complete);
    assert!(read(false).unwrap().is_empty());
    assert!(read(true).unwrap_err().contains("no declaration index row"));
    let key = DbKey::new(&Vec::<u8>::from(DatabaseStorePrefixes::PalwClassCarriages), id);
    vp.db.put(&key, [0xff]).unwrap();
    for complete in [false, true] {
        assert!(read(complete).unwrap_err().contains("declaration read failed"));
    }
    vp.db.delete(&key).unwrap();
    assert!(read(false).unwrap().is_empty());
}

#[tokio::test]
async fn periodic_prefix_gc_drains_a_fixed_checkpoint_without_expiring_its_boundary() {
    check_periodic_prefix_gc(false).await;
}

#[tokio::test]
#[ignore = "waits for the production pruning worker's 60-second interval"]
async fn periodic_prefix_gc_runs_while_the_node_is_idle() {
    check_periodic_prefix_gc(true).await;
}

async fn check_periodic_prefix_gc(wait_for_worker: bool) {
    use kaspa_consensus_core::{
        palw_constraint_stream_carriage_v1::{PalwConstraintStreamActionV1, PalwConstraintStreamMoveV1},
        palw_constraint_stream_court_v1::PalwConstraintStreamPhaseV1,
        palw_prefix_family_court_v1::PalwPrefixCourtActionV1,
        palw_prefix_history_v1::PalwPrefixHistoryRecordV1,
        palw_state_v2::PalwBondKeyV2,
        tx::TransactionOutpoint,
    };
    let mut ctx = context_with_config(|config| {
        config.params.blockrate.finality_depth = 3;
        config.params.blockrate.pruning_depth = 6;
    });
    let mut points = Vec::new();
    for _ in 0..6 {
        ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
        points.push(ctx.consensus.get_sink());
    }
    let point = points[3];
    let vp = ctx.consensus.virtual_processor();
    let daa = vp.headers_store.get_daa_score(point).unwrap();
    assert!(daa > 1);
    vp.with_pruning_snapshots_before_delete_v1(point, || ()).unwrap();
    let mut batch = rocksdb::WriteBatch::default();
    let mut boundary = None;
    // After the first explicit batch the idle worker must commit a full batch
    // and its short follow-up before its next one-minute polling interval.
    let expired = if wait_for_worker { 129 } else { 65 };
    for n in 0..=expired {
        let record = PalwPrefixHistoryRecordV1::new(
            Default::default(),
            1,
            point,
            0,
            if n == expired { daa } else { daa - 1 },
            PalwConstraintStreamMoveV1 {
                version: 1,
                claim: point,
                reserver: PalwBondKeyV2(TransactionOutpoint::new(point, 0)),
                reserved_daa: 0,
                seed_id: kaspa_hashes::Hash64::from_u64_word(n + 1),
                phase: PalwConstraintStreamPhaseV1::PrefixCourt,
                action: PalwConstraintStreamActionV1::Prefix(PalwPrefixCourtActionV1::FinishTile),
                signature: vec![7; kaspa_consensus_core::mldsa87_primitives::MLDSA87_SIGNATURE_LEN],
            },
        )
        .unwrap();
        vp.palw_state_v2_store.read().insert_prefix_history_record_batch_v1(&mut batch, &record).unwrap();
        if n == expired {
            boundary = Some(kaspa_consensus_core::palw_prefix_history_v1::PalwPrefixHistoryRequestV1 {
                head: record.head_v1().unwrap(),
                sequence: record.sequence,
                material_until_daa: daa,
                claim: record.movement.claim,
                owner: record.movement.reserver,
                reserved_daa: record.movement.reserved_daa,
                seed_id: record.movement.seed_id,
            });
        }
    }
    vp.pruning_point_store.write().set_batch(&mut batch, point, 1).unwrap();
    vp.pruning_point_store.write().set_retention_period_root(&mut batch, point).unwrap();
    vp.pruning_meta_stores.write().set_utxoset_position(&mut batch, point).unwrap();
    vp.db.write(batch).unwrap();
    use kaspa_consensus_core::palw_prefix_history_v1::{PalwSharedClaimCacheLeaseV1, PalwStagedCacheLeaseV1};
    let staged = PalwStagedCacheLeaseV1 {
        claim: point,
        owner: PalwBondKeyV2(TransactionOutpoint::new(point, 0)),
        reserved_daa: 0,
        seed_id: point,
        material_until_daa: daa - 1,
    };
    let shared = PalwSharedClaimCacheLeaseV1 { claim: point, material_until_daa: daa - 1 };
    let held = || {
        assert_eq!(vp.gc_expired_prefix_history().unwrap(), 0);
        assert!(vp.palw_staged_cache_gc_page_v1_impl(None, 64).is_err());
        assert!(vp.palw_shared_claim_cache_gc_page_v1_impl(None, 64).is_err());
        assert!(vp.palw_staged_cache_gc_ack_v1_impl(staged).is_err());
        assert!(vp.palw_shared_claim_cache_gc_ack_v1_impl(shared).is_err());
    };
    held(); // The proposed point is not a completed retention checkpoint.

    // A time-based retention root can lag a perfectly stable pruning point.
    // The archive must keep the entire page even when caches are eligible.
    let older = points[1];
    assert!(vp.headers_store.get_daa_score(older).unwrap() < daa);
    let mut batch = rocksdb::WriteBatch::default();
    vp.pruning_point_store.write().set_retention_period_root(&mut batch, older).unwrap();
    vp.pruning_point_store.write().set_retention_checkpoint(&mut batch, older).unwrap();
    vp.db.write(batch).unwrap();
    assert_eq!(vp.gc_expired_prefix_history().unwrap(), 0);
    assert_eq!(vp.palw_staged_cache_gc_page_v1_impl(None, 64).unwrap().irreversible_daa, daa);
    assert_eq!(vp.palw_shared_claim_cache_gc_page_v1_impl(None, 64).unwrap().pruning_block, point);

    let mut batch = rocksdb::WriteBatch::default();
    vp.pruning_point_store.write().set_retention_period_root(&mut batch, point).unwrap();
    vp.pruning_point_store.write().set_retention_checkpoint(&mut batch, point).unwrap();
    vp.db.write(batch).unwrap();
    let busy = vp.pruning_import_session_lock.lock();
    held();
    drop(busy);

    // An older UTXO position or a new point without its exact PALW snapshot
    // cannot authorize any deletion even with matching retention markers.
    for (proposed, position) in [(point, older), (points[4], points[4]), (point, point)] {
        let mut batch = rocksdb::WriteBatch::default();
        vp.pruning_point_store.write().set_batch(&mut batch, proposed, 1).unwrap();
        vp.pruning_meta_stores.write().set_utxoset_position(&mut batch, position).unwrap();
        vp.db.write(batch).unwrap();
        if proposed != point || position != point {
            held();
        }
    }

    // Simulate restart after persisting an unfinished UTXO import. The
    // in-process import lock alone cannot detect this stored generation.
    let mut import = vp.pruning_meta_stores.read().import_session().unwrap();
    for (started, imported) in [(true, false), (false, true), (false, false)] {
        import.utxos_started = started;
        import.utxos_imported = imported;
        let mut batch = rocksdb::WriteBatch::default();
        vp.pruning_meta_stores.write().set_import_session(&mut batch, &import).unwrap();
        vp.db.write(batch).unwrap();
        if started || imported {
            held();
        }
    }
    assert!(vp.palw_staged_cache_gc_ack_v1_impl(staged).unwrap());
    assert!(vp.palw_shared_claim_cache_gc_ack_v1_impl(shared).unwrap());
    let before = vp.palw_state_v2_store.read().tip_record().unwrap().unwrap().state_root;
    assert_eq!(vp.gc_expired_prefix_history().unwrap(), 64);
    if wait_for_worker {
        let start = std::time::Instant::now();
        loop {
            let mut probe = rocksdb::WriteBatch::default();
            if vp.palw_state_v2_store.read().gc_prefix_history_batch_v1(&mut probe, daa, 1).unwrap() == 0 {
                break;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(75), "idle worker did not reclaim expired history");
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
    } else {
        assert_eq!(vp.gc_expired_prefix_history().unwrap(), 1);
    }
    assert_eq!(vp.gc_expired_prefix_history().unwrap(), 0);
    let store = vp.palw_state_v2_store.read();
    assert!(store.prefix_history_record_v1(&boundary.unwrap()).unwrap().is_some());
    assert_eq!(store.tip_record().unwrap().unwrap().state_root, before);
}

/// Exercise both capacity refusals in a separate process so the pressure
/// reservation cannot affect another consensus test running in parallel.
#[tokio::test]
async fn pruning_capture_native_pressure_retries_tip_before_delete() {
    use kaspa_core::memory_budget::{MemoryClass, global_memory_budget};
    use std::cell::Cell;
    const CHILD: &str = "MISAKA_PRUNING_PRESSURE_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("pruning_capture_native_pressure_retries_tip_before_delete")
            .arg("--nocapture")
            .env(CHILD, "1")
            .env("MISAKA_MEMORY_BUDGET_BYTES", (512u64 << 20).to_string())
            .output()
            .unwrap();
        assert!(child.status.success(), "{}", String::from_utf8_lossy(&child.stderr));
        assert!(String::from_utf8_lossy(&child.stdout).contains("pruning pressure replay verified"));
        return;
    }
    let mut ctx = context();
    let mut points = Vec::new();
    for _ in 0..6 {
        ctx.build_block_template_row(0..1).validate_and_insert_row().await.assert_valid_utxo_tip();
        points.push(ctx.consensus.get_sink());
    }
    let vp = ctx.consensus.virtual_processor();
    let params = vp.palw_state_params_v2.as_ref().unwrap();
    let target = points[1];
    vp.capture_pruning_point_palw_state(points[0]).unwrap();
    let store = vp.palw_state_v2_store.read().clone();
    let expected_root = {
        let (block, state) = store.load_pruning_snapshot_retained_v1(params).unwrap().unwrap();
        let path = vp.dag_traversal_manager.calculate_chain_path(block, target, None);
        crate::processes::palw_state_walk::walk_chain_path_retained_v1(&store, params, state, &path.removed, &path.added)
            .unwrap()
            .state_root()
    };
    let budget = global_memory_budget();
    let available = budget.try_reserve_retained(MemoryClass::Native, u64::MAX).err().unwrap().available_bytes;
    let pressure = Cell::new(Some(budget.try_reserve_retained(MemoryClass::Native, available - (1 << 20)).unwrap()));
    let entered = Cell::new(false);
    let attempt = vp.with_pruning_snapshots_before_delete_v1(target, || entered.set(true));
    assert!(matches!(attempt, Err(PalwPruningCaptureFaultV1::NativeResource(_))));
    assert!(!entered.get());
    assert_eq!(store.pruning_snapshot_key().unwrap().unwrap().0, points[0]);
    let checks = Cell::new(0);
    let before = store.tip_bytes_decoded();
    vp.with_pruning_snapshots_before_delete_while_v1(
        target,
        || {
            checks.set(checks.get() + 1);
            // The second check occurs after checkpoint refusal, before tip admission.
            if checks.get() == 2 {
                drop(pressure.take());
            }
            true
        },
        || entered.set(true),
    )
    .unwrap();
    assert!(entered.get());
    assert!(store.tip_bytes_decoded() > before);
    assert_eq!(store.pruning_snapshot_key().unwrap(), Some((target, expected_root)));
    let cold = store.clone_with_new_cache(CachePolicy::Empty);
    let (point, restored) = cold.load_pruning_snapshot_retained_v1(params).unwrap().unwrap();
    assert_eq!((point, restored.state_root()), (target, expected_root));
    println!("pruning pressure replay verified");
}
