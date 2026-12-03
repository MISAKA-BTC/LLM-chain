//! Mapping activation through template production, selected-parent validation,
//! branch reconstruction, persisted virtual state and the pruning import path.
//! This target uses the normal library's public APIs; unrelated legacy unit-test
//! compilation failures do not change or exclude any acceptance assertions here.
use kaspa_consensus::{
    consensus::test_consensus::TestConsensus,
    model::stores::{
        pruning_meta::PruningMetaStores,
        utxo_multisets::{DbUtxoMultisetsStore, UtxoMultisetsStoreReader},
        utxo_set::{UtxoSetStore, UtxoSetStoreReader},
        virtual_state::{VirtualState, VirtualStateStoreReader},
    },
};
use kaspa_consensus_core::{
    BlockHash,
    api::ConsensusApi,
    block::{Block, BlockTemplate, TemplateBuildMode, TemplateTransactionSelector},
    blockstatus::BlockStatus,
    coinbase::MinerData,
    config::{
        Config, ConfigBuilder,
        params::{ForkActivation, MAINNET_PARAMS},
        premine::genesis_premine_utxos_for,
    },
    errors::pruning::PruningImportError,
    header::Header,
    mldsa87_primitives::p2pkh_mldsa87_spk,
    muhash::MuHashExtensions,
    tx::{Transaction, TransactionId},
};
use kaspa_database::{
    create_temp_db,
    prelude::{CachePolicy, ConnBuilder, DB},
};
use kaspa_muhash::{MuHash, MuHashScheme};
use std::{sync::Arc, thread::JoinHandle};

struct EmptyTransactionSelector;

impl TemplateTransactionSelector for EmptyTransactionSelector {
    fn select_transactions(&mut self) -> Vec<Transaction> {
        Vec::new()
    }

    fn reject_selection(&mut self, _: TransactionId) {
        panic!("the empty selector cannot contain a rejected transaction");
    }

    fn is_successful(&self) -> bool {
        true
    }
}

struct TestContext {
    consensus: TestConsensus,
    join_handles: Vec<JoinHandle<()>>,
    miner_data: MinerData,
    simulated_time: u64,
}

impl TestContext {
    fn new(consensus: TestConsensus) -> Self {
        // These fixtures use the ordinary native chain. They require neither
        // a private PALW signer nor a test-only validation clock.
        assert!(consensus.params().palw_consensus_mode.required_algo_id().is_none());
        let simulated_time = consensus.params().genesis.timestamp;
        let join_handles = consensus.init();
        Self { consensus, join_handles, miner_data: new_miner_data(), simulated_time }
    }

    fn build_block_template(&self, nonce: u64, timestamp: u64) -> BlockTemplate {
        let mut template = self
            .consensus
            .build_block_template(self.miner_data.clone(), Box::new(EmptyTransactionSelector), TemplateBuildMode::Standard)
            .unwrap();
        assert!(
            !self.consensus.params().is_evm_active(template.block.header.daa_score),
            "re-stamping an EVM-active template would invalidate its commitment",
        );
        template.block.header.timestamp = timestamp;
        template.block.header.nonce = nonce;
        template.block.header.finalize();
        template
    }

    async fn validate_and_insert_block(&mut self, block: Block) -> &mut Self {
        let status = self.consensus.validate_and_insert_block(block).virtual_state_task.await.unwrap();
        assert!(status.has_block_body());
        self
    }
}

impl Drop for TestContext {
    fn drop(&mut self) {
        self.consensus.shutdown(std::mem::take(&mut self.join_handles));
    }
}

fn new_miner_data() -> MinerData {
    let mut payload = [0u8; 64];
    for byte in &mut payload {
        *byte = rand::random();
    }
    MinerData::new(p2pkh_mldsa87_spk(&payload), Vec::new())
}

fn virtual_state(consensus: &TestConsensus) -> Arc<VirtualState> {
    let stores = consensus.virtual_stores();
    let state = stores.read().state.get().unwrap();
    state
}

fn stored_multiset(db: &Arc<DB>, hash: BlockHash) -> MuHash {
    // Read the actual persisted row with no second accumulator cache. The
    // temporary reader releases its DB ownership before a cold reopen.
    DbUtxoMultisetsStore::new(db.clone(), CachePolicy::Empty).get(hash).unwrap()
}

fn assert_virtual_matches_rows(consensus: &TestConsensus) {
    let stores = consensus.virtual_stores();
    let stores = stores.read();
    let state = stores.state.get().unwrap();
    let scheme = consensus.params().utxo_commitment_scheme_at(state.daa_score);
    assert_eq!(state.multiset.scheme(), scheme);
    let mut rebuilt = MuHash::new_with_scheme(scheme);
    for row in stores.utxo_set.iterator() {
        let (outpoint, entry) = row.unwrap();
        rebuilt.add_utxo(&outpoint, &entry);
    }
    assert_eq!(state.multiset.clone().finalize(), rebuilt.finalize());
}

#[tokio::test]
async fn utxo_commitment_v2_pipeline_crosses_fork_rebuilds_branches_and_cold_reopens() {
    const ACTIVATION: u64 = 4;
    let config = ConfigBuilder::new(MAINNET_PARAMS)
        .skip_proof_of_work()
        .edit_consensus_params(|params| params.utxo_commitment_v2 = Some(ForkActivation::new(ACTIVATION)))
        .build();
    let (lifetime, db) = create_temp_db!(ConnBuilder::default().with_files_limit(20));
    let (sender, _) = async_channel::unbounded();
    let consensus = TestConsensus::with_db(db.clone(), &config, sender);
    let premine: Vec<_> = genesis_premine_utxos_for(config.params.net).into_iter().collect();
    let mut imported = MuHash::new();
    consensus.append_imported_pruning_point_utxos(&premine, &mut imported).unwrap();
    consensus.import_pruning_point_utxo_set(config.params.genesis.hash, imported).unwrap();
    let mut ctx = TestContext::new(consensus);
    let mut historical = Vec::new();
    let mut branch_parent = None;
    let mut observed = [false; 2];
    for nonce in 0..8 {
        ctx.simulated_time += config.params.target_time_per_block();
        let block = ctx.build_block_template(nonce, ctx.simulated_time).block.to_immutable();
        let scheme = config.params.utxo_commitment_scheme_at(block.header.daa_score);
        observed[usize::from(scheme == MuHashScheme::Shake256V2)] = true;
        ctx.validate_and_insert_block(block.clone()).await;
        assert_eq!(ctx.consensus.block_status(block.hash()), BlockStatus::StatusUTXOValid);
        let stored = stored_multiset(&db, block.hash());
        assert_eq!(stored.scheme(), scheme);
        assert_eq!(stored.clone().finalize(), block.header.utxo_commitment);
        if block.header.daa_score < ACTIVATION {
            historical.push((block.hash(), stored.serialize_versioned()));
            branch_parent.get_or_insert(block.hash());
        }
        assert_virtual_matches_rows(&ctx.consensus);
    }
    assert_eq!(observed, [true, true], "the chain must exercise both sides of the real fence");

    // The live UTXO table is now V2. Building from an earlier parent uses
    // the reversed UTXO walk, then crosses the fence again on another branch.
    let mut parent = branch_parent.unwrap();
    let mut branch_observed = [false; 2];
    for nonce in 100..112 {
        let mut block =
            ctx.consensus.build_utxo_valid_block_with_parents(BlockHash::default(), vec![parent], new_miner_data(), Vec::new());
        block.header.nonce = nonce;
        block.header.finalize();
        parent = block.header.hash;
        branch_observed[usize::from(config.params.utxo_commitment_scheme_at(block.header.daa_score) == MuHashScheme::Shake256V2)] =
            true;
        ctx.validate_and_insert_block(block.to_immutable()).await;
        assert_virtual_matches_rows(&ctx.consensus);
    }
    assert_eq!(branch_observed, [true, true], "branch reconstruction must exercise the old and new mappings");
    assert_eq!(
        ctx.consensus.block_status(parent),
        BlockStatus::StatusUTXOValid,
        "the replacement branch tip must pass UTXO validation"
    );
    assert_eq!(
        virtual_state(&ctx.consensus).ghostdag_data.selected_parent,
        parent,
        "the virtual selected parent must actually move to the replacement branch tip",
    );
    for (hash, bytes) in historical {
        assert_eq!(stored_multiset(&db, hash).serialize_versioned(), bytes);
    }
    let virtual_before = virtual_state(&ctx.consensus);
    let before_bytes = virtual_before.multiset.serialize_versioned();
    let clock = ctx.simulated_time.max(virtual_before.past_median_time + config.params.target_time_per_block());
    let path = db.path().to_path_buf();
    let original_handle = std::sync::Arc::downgrade(&db);
    drop(virtual_before);
    // Orderly shutdown joins the processors before closing the native RocksDB
    // handle. This is a cold reopen test, not a simulated process crash.
    drop(ctx);
    db.flush_wal(true).unwrap();
    drop(db);
    assert_eq!(original_handle.strong_count(), 0, "every original DB owner must close before cold reopen");

    let db = ConnBuilder::default().with_db_path(path).with_create_if_missing(false).with_files_limit(20).build().unwrap();
    let reopened_handle = std::sync::Arc::downgrade(&db);
    let (sender, _) = async_channel::unbounded();
    // Match Factory::new_active_consensus for an Existing consensus: preserve
    // the stored genesis and run the normal resumed-history startup checks.
    // A fresh Config would try to append the genesis header a second time.
    let mut resumed = config.clone();
    resumed.process_genesis = false;
    let restarted = TestConsensus::with_db(db.clone(), &resumed, sender);
    let virtual_after = virtual_state(&restarted);
    assert_eq!(virtual_after.ghostdag_data.selected_parent, parent, "cold reopen must preserve the replacement branch tip");
    assert_eq!(virtual_after.multiset.scheme(), MuHashScheme::Shake256V2);
    assert_eq!(virtual_after.multiset.serialize_versioned(), before_bytes);
    assert_virtual_matches_rows(&restarted);
    let mut ctx = TestContext::new(restarted);
    ctx.simulated_time = clock;
    ctx.simulated_time += config.params.target_time_per_block();
    let next = ctx.build_block_template(0, ctx.simulated_time).block.to_immutable();
    let next_hash = next.hash();
    ctx.validate_and_insert_block(next).await;
    assert_eq!(ctx.consensus.block_status(next_hash), BlockStatus::StatusUTXOValid);
    assert_eq!(virtual_state(&ctx.consensus).ghostdag_data.selected_parent, next_hash);
    assert!(ctx.consensus.body_tips().iter().copied().any(|hash| ctx.consensus.block_status(hash) == BlockStatus::StatusUTXOValid));
    assert_virtual_matches_rows(&ctx.consensus);
    drop(virtual_after);
    drop(ctx);
    db.flush_wal(true).unwrap();
    drop(db);
    assert_eq!(reopened_handle.strong_count(), 0, "the reopened DB must close before its directory is removed");
    drop(lifetime);
}

#[test]
fn utxo_commitment_v2_pruning_import_checks_scheme_and_actual_staged_rows() {
    let mut params = MAINNET_PARAMS;
    params.utxo_commitment_v2 = Some(ForkActivation::always());
    let rows: Vec<_> = genesis_premine_utxos_for(params.net).into_iter().collect();
    let mut expected = MuHash::new_with_scheme(MuHashScheme::Shake256V2);
    for (outpoint, entry) in &rows {
        expected.add_utxo(outpoint, entry);
    }
    // This is an explicitly separate test profile, with a newly pinned genesis.
    // Existing network genesis constants and address derivations are untouched.
    params.genesis.utxo_commitment = expected.finalize();
    params.genesis.hash = Header::from(&params.genesis).hash;
    let config: Config = ConfigBuilder::new(params).skip_proof_of_work().build();
    let (_lifetime, db) = create_temp_db!(ConnBuilder::default().with_files_limit(20));
    let (sender, _) = async_channel::unbounded();
    let consensus = TestConsensus::with_db(db.clone(), &config, sender);
    // Processors are not running in this synchronous import fixture. This
    // public store writes the actual staging table between the public API calls,
    // so the final importer must detect a stream/table discrepancy itself.
    let mut staging = PruningMetaStores::new(db.clone(), CachePolicy::Empty);
    let point = config.params.genesis.hash;
    let mut legacy = MuHash::new();
    assert!(matches!(
        consensus.append_imported_pruning_point_utxos(&rows, &mut legacy),
        Err(PruningImportError::PruningPointImportContextUnavailable(_, _))
    ));
    assert_eq!(staging.utxo_set.iterator().count(), 0);

    let mut imported = MuHash::new_with_scheme(MuHashScheme::Shake256V2);
    consensus.append_imported_pruning_point_utxos(&rows, &mut imported).unwrap();
    assert_eq!(imported.clone().finalize(), expected.finalize());
    let mut damaged = rows[0].clone();
    damaged.1.amount += 1;
    staging.utxo_set.write_many(&[damaged]).unwrap();
    assert!(matches!(
        consensus.import_pruning_point_utxo_set(point, imported.clone()),
        Err(PruningImportError::ImportedMultisetHashMismatch(_, _))
    ));
    assert_eq!(consensus.virtual_stores().read().utxo_set.iterator().count(), 0, "failed staging validation cannot replace virtual");

    staging.utxo_set.write_many(&rows).unwrap();
    consensus.import_pruning_point_utxo_set(point, imported).unwrap();
    assert_eq!(stored_multiset(&db, point).scheme(), MuHashScheme::Shake256V2);
    assert_virtual_matches_rows(&consensus);
    for (outpoint, entry) in rows {
        assert_eq!(*UtxoSetStoreReader::get(&consensus.virtual_stores().read().utxo_set, &outpoint).unwrap(), entry);
    }
}
