use super::*;
use kaspa_consensus_core::{
    acceptance_data::AcceptedTxEntry,
    errors::consensus::{ConsensusError, ConsensusResult},
    subnets::SUBNETWORK_ID_NATIVE,
    tx::ScriptPublicKey,
};
use kaspa_rpc_core::RpcDataVerbosityLevel;

fn h(n: u64) -> BlockHash {
    BlockHash::from_u64_word(n)
}
fn entry(n: u64, index: u32) -> AcceptedTxEntry {
    AcceptedTxEntry { transaction_id: h(n), index_within_block: index }
}
fn group(block_hash: BlockHash, accepted_transactions: Vec<AcceptedTxEntry>) -> MergesetBlockAcceptanceData {
    MergesetBlockAcceptanceData { block_hash, accepted_transactions }
}

#[test]
fn security_parent_coinbase_is_first_and_unique_even_across_empty_groups() {
    let parent = group(h(1), vec![entry(9, 0), entry(7, 4)]);
    let empty = group(h(2), vec![]);
    let side = group(h(3), vec![entry(4, 1), entry(5, 7)]);
    let original = vec![parent, empty, side];
    let root = chained_accepted_id_root(h(42), vec![h(9), h(7), h(4), h(5)]);
    let check = |data: &AcceptanceData| check_groups(data, h(1), h(42), root);
    assert!(check(&original).is_ok());
    assert!(check(&vec![]).is_err());
    assert!(check_groups(&original, h(8), h(42), root).is_err());
    assert!(check_groups(&original, h(1), h(43), root).is_err());
    let mut changed = original.clone();
    changed[2].accepted_transactions[0].index_within_block = 0;
    assert!(check(&changed).is_err());
    let mut changed = original.clone();
    changed[0].accepted_transactions[0].index_within_block = 1;
    assert!(check(&changed).is_err());
    let mut changed = original.clone();
    changed[2].accepted_transactions.swap(0, 1);
    assert!(check(&changed).is_err());
    let mut changed = original.clone();
    changed[1].block_hash = h(1);
    assert!(check(&changed).is_err());
    let mut changed = original;
    changed[1].accepted_transactions.push(entry(7, 1));
    let duplicate = chained_accepted_id_root(h(42), vec![h(9), h(7), h(7), h(4), h(5)]);
    assert!(check_groups(&changed, h(1), h(42), duplicate).is_err());
}

struct History {
    join: Arc<Header>,
    accepting: Arc<Header>,
    data: Option<Arc<AcceptanceData>>,
    importing: bool,
}

impl ConsensusApi for History {
    fn is_consensus_in_transitional_ibd_state(&self) -> bool {
        self.importing
    }
    fn get_virtual_chain_from_block(&self, low: BlockHash, limit: Option<usize>) -> ConsensusResult<ChainPath> {
        assert_eq!(low, h(11));
        let mut added = vec![self.accepting.hash, h(12)];
        added.truncate(limit.unwrap());
        Ok(ChainPath { removed: vec![h(11), h(10)], added })
    }
    fn get_blocks_acceptance_data(&self, _: &[BlockHash], _: Option<usize>) -> ConsensusResult<Vec<Arc<AcceptanceData>>> {
        self.data.clone().map(|row| vec![row]).ok_or(ConsensusError::MissingData(self.accepting.hash))
    }
    fn get_selected_parent_hash(&self, block: BlockHash) -> ConsensusResult<BlockHash> {
        assert_eq!(block, h(10));
        Ok(self.join.hash)
    }
    fn get_header(&self, block: BlockHash) -> ConsensusResult<Arc<Header>> {
        if block == self.join.hash {
            Ok(self.join.clone())
        } else if block == self.accepting.hash {
            Ok(self.accepting.clone())
        } else {
            Err(ConsensusError::HeaderNotFound(block))
        }
    }
}

#[test]
fn reorg_page_keeps_the_join_and_acceptance_order_or_returns_the_read_error() {
    let mut join = Header::from_precomputed_hash(h(0), vec![h(5)]);
    join.finalize();
    let mut accepting = Header::from_precomputed_hash(h(0), vec![join.hash]);
    accepting.accepted_id_merkle_root = chained_accepted_id_root(join.accepted_id_merkle_root, vec![h(8), h(1)]);
    accepting.finalize();
    let groups = vec![group(join.hash, vec![entry(8, 0)]), group(h(3), vec![]), group(h(4), vec![entry(1, 1)])];
    let mut db = History { join: Arc::new(join), accepting: Arc::new(accepting), data: Some(Arc::new(groups)), importing: false };
    let read = |db: &History| AcceptancePage::read(db, h(11), 3, 0, true);
    let page = read(&db).unwrap();
    assert_eq!(page.delta.added, vec![db.accepting.hash]);
    assert_eq!(page.delta.removed, vec![h(11), h(10)]);
    assert_eq!(page.groups[0].len(), 3);
    assert_eq!(page.ids()[0].accepted_transaction_ids, vec![h(8), h(1)]);
    let mut next = path(&db, h(11), 3, 0, None).unwrap();
    assert!(same_prefix(&page.delta, &next));
    next.added[0] = h(99);
    assert!(!same_prefix(&page.delta, &next));
    next.added[0] = db.accepting.hash;
    next.removed.pop();
    assert!(!same_prefix(&page.delta, &next));
    db.data = None;
    assert!(matches!(read(&db), Err(RpcError::ConsensusError(ConsensusError::MissingData(_)))));
    assert!(AcceptancePage::read(&db, h(11), 3, 0, false).unwrap().ids().is_empty());
    db.importing = true;
    assert!(matches!(read(&db), Err(RpcError::ConsensusInTransitionalIbdState)));
}

#[test]
fn same_id_does_not_authorize_a_different_source_or_body() {
    let tx = Transaction::new(1, vec![], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
    let entry = AcceptedTxEntry { transaction_id: tx.id(), index_within_block: 7 };
    let verbosity: RpcTransactionVerbosity = RpcDataVerbosityLevel::Full.into();
    let mut row = transaction_fields(&tx, &verbosity);
    row.verbose_data = Some(RpcOptionalTransactionVerboseData {
        transaction_id: Some(tx.id()),
        hash: Some(hash(&tx)),
        block_hash: Some(h(1)),
        compute_mass: Some(1),
        block_time: Some(4),
    });
    assert!(check_origin(&entry, h(1), &tx, &row, &verbosity).is_ok());
    assert!(check_origin(&entry, h(2), &tx, &row, &verbosity).is_err());
    let other = tx.clone();
    other.set_mass(17);
    assert_eq!(tx.id(), other.id());
    assert_ne!(hash(&tx), hash(&other));
    assert!(check_origin(&entry, h(1), &other, &row, &verbosity).is_err());
    row.verbose_data = None;
    assert!(check_origin(&entry, h(1), &tx, &row, &verbosity).is_err());
}

#[test]
fn scripts_without_addresses_do_not_abort_accepted_transaction_reads() {
    let script = ScriptPublicKey::default();
    assert!(address(&script, kaspa_addresses::Prefix::Devnet, Some(true)).is_none());
}

#[test]
fn confirmation_cut_uses_the_same_selected_branch_and_blue_score() {
    struct Chain {
        sink: Arc<Header>,
        added: Arc<Header>,
        on_chain: bool,
    }
    impl ConsensusApi for Chain {
        fn is_consensus_in_transitional_ibd_state(&self) -> bool {
            false
        }
        fn get_virtual_chain_from_block(&self, _: BlockHash, _: Option<usize>) -> ConsensusResult<ChainPath> {
            Ok(ChainPath { removed: vec![], added: vec![self.added.hash] })
        }
        fn get_checked_sink_v1(&self) -> ConsensusResult<BlockHash> {
            Ok(self.sink.hash)
        }
        fn is_chain_ancestor_of(&self, low: BlockHash, high: BlockHash) -> ConsensusResult<bool> {
            assert_eq!((low, high), (self.added.hash, self.sink.hash));
            Ok(self.on_chain)
        }
        fn get_header(&self, block: BlockHash) -> ConsensusResult<Arc<Header>> {
            Ok(if block == self.sink.hash { self.sink.clone() } else { self.added.clone() })
        }
    }
    let mut block = Header::from_precomputed_hash(h(0), vec![h(1)]);
    block.blue_score = 10;
    block.finalize();
    let mut sink = block.clone();
    sink.blue_score = 13;
    sink.finalize();
    let mut db = Chain { sink: Arc::new(sink), added: Arc::new(block), on_chain: true };
    assert_eq!(path(&db, h(1), 1, 2, None).unwrap().added, vec![db.added.hash]);
    assert!(path(&db, h(1), 1, 3, None).unwrap().added.is_empty());
    db.on_chain = false;
    assert!(path(&db, h(1), 1, 2, None).is_err());
}

struct LongPage {
    view: VirtualChainStampV1,
    calls: std::sync::atomic::AtomicUsize,
    headers: Vec<Arc<Header>>,
    data: Vec<Arc<AcceptanceData>>,
    removed: Vec<BlockHash>,
    importing: bool,
}

impl LongPage {
    fn new() -> Self {
        let mut join = Header::from_precomputed_hash(h(0), vec![h(90)]);
        join.finalize();
        let mut headers = vec![Arc::new(join)];
        let mut data = vec![];
        for n in 1..=20 {
            let parent = headers.last().unwrap();
            let mut child = Header::from_precomputed_hash(h(0), vec![parent.hash]);
            child.blue_score = n;
            child.accepted_id_merkle_root = chained_accepted_id_root(parent.accepted_id_merkle_root, vec![h(n)]);
            child.finalize();
            data.push(Arc::new(vec![group(parent.hash, vec![entry(n, 0)])]));
            headers.push(Arc::new(child));
        }
        let view = VirtualChainStampV1 {
            generation: 7,
            sink: headers.last().unwrap().hash,
            history: kaspa_consensus_core::api::ChainHistoryScopeV1 { import_epoch: 1, pruning_point: h(90) },
            retention_root: h(89),
        };
        Self { view, headers, data, calls: Default::default(), removed: vec![], importing: false }
    }
}

impl ConsensusApi for LongPage {
    fn is_consensus_in_transitional_ibd_state(&self) -> bool { self.importing }
    fn virtual_chain_stamp_v1(&self) -> ConsensusResult<Option<VirtualChainStampV1>> { Ok(Some(self.view)) }
    fn get_virtual_chain_from_block(&self, from: BlockHash, limit: Option<usize>) -> ConsensusResult<ChainPath> {
        assert_eq!(from, self.headers[0].hash);
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let added = self.headers.iter().skip(1).take(limit.unwrap()).map(|row| row.hash).collect();
        Ok(ChainPath { added, removed: self.removed.clone() })
    }
    fn get_header(&self, block: BlockHash) -> ConsensusResult<Arc<Header>> {
        self.headers.iter().find(|row| row.hash == block).cloned().ok_or(ConsensusError::HeaderNotFound(block))
    }
    fn get_blocks_acceptance_data(&self, blocks: &[BlockHash], limit: Option<usize>) -> ConsensusResult<Vec<Arc<AcceptanceData>>> {
        // Each accepting block in this fixture carries one merge group.
        Ok(self.data[..blocks.len().min(limit.unwrap_or(usize::MAX))].to_vec())
    }
}

#[test]
fn stable_full_page_uses_one_walk_with_or_without_groups_and_with_blue_cut() {
    for include_data in [false, true] {
        for (confirmations, count) in [(0, 4), (1, 4), (16, 3), (20, 0)] {
            let db = LongPage::new();
            let page = AcceptancePage::read(&db, db.headers[0].hash, 4, confirmations, include_data).unwrap();
            assert_eq!(page.ids().len(), if include_data { count } else { 0 });
            assert_eq!(page.finish_read(&db).unwrap().added.len(), count);
            assert_eq!(db.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        }
    }
}

#[test]
fn page_rechecks_supplied_paths_and_aba_but_never_crosses_import_or_retention() {
    for change in 0..8 {
        let mut db = LongPage::new();
        let mut page = AcceptancePage::read(&db, db.headers[0].hash, 4, 0, true).unwrap();
        match change {
            0 => { page.origin.read_here = false; page.delta.added[0] = h(77); }
            1 => { db.view.generation += 2; db.removed.push(h(88)); }
            2 => db.view.history.import_epoch += 1,
            3 => db.view.history.pruning_point = h(22),
            4 => db.view.retention_root = h(23),
            5 => db.importing = true,
            6 => { db.view.generation += 1; db.view.sink = h(32); }
            _ => { db.view.generation += 1; db.headers.swap(1, 2); }
        }
        let result = page.finish_read(&db);
        match change {
            5 => assert!(matches!(result, Err(RpcError::ConsensusInTransitionalIbdState))),
            6 => assert_eq!(result.unwrap().added.len(), 4),
            _ => assert!(matches!(result, Err(RpcError::ConsensusError(ConsensusError::History(
                kaspa_consensus_core::errors::consensus::HistoryReadV1::GenerationChanged, _
            ))))),
        }
        assert_eq!(db.calls.load(std::sync::atomic::Ordering::SeqCst), if matches!(change, 2..=5) { 1 } else { 2 });
    }
}

#[test]
fn failed_acceptance_reads_require_the_original_stamp_even_at_the_same_tip() {
    use kaspa_consensus_core::errors::consensus::HistoryReadV1 as H;
    let mut db = LongPage::new();
    let page = AcceptancePage::read(&db, db.headers[0].hash, 20, 0, true).unwrap();
    let origin = page.origin;
    let supplied = PageOrigin { read_here: false, ..origin };
    let load = |limit| {
        let delta = ChainPath { added: vec![db.headers[1].hash], removed: vec![] };
        AcceptancePage::load(&db, supplied, db.headers[0].hash, 0, delta, Some(limit))
    };
    assert_eq!(load(0).err().unwrap().history_read_v1(), Some(H::Unavailable));
    assert_eq!(load(1).unwrap().groups.len(), 1);
    let source = || origin.required(ConsensusError::MissingData(h(3)).into());
    assert_eq!(origin.failure(&db, source()).history_read_v1(), Some(H::Source));
    assert_eq!(origin.failure(&db, inconsistent()).history_read_v1(), Some(H::InvalidData));
    for kind in [H::Continue, H::Storage, H::Memory, H::Interrupted, H::Unavailable] {
        let error = ConsensusError::History(kind, "local".into()).into();
        assert_eq!(origin.failure(&db, error).history_read_v1(), Some(kind));
    }
    for change in 0..3 {
        db.view = origin.stamp.unwrap();
        match change {
            0 => db.view.generation += 2,
            1 => db.view.history.import_epoch += 1,
            _ => db.view.retention_root = h(100),
        }
        for error in [source(), inconsistent()] {
            assert_eq!(origin.failure(&db, error).history_read_v1(), Some(H::GenerationChanged));
        }
    }
    assert_eq!(db.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}
