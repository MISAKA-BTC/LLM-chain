use super::*;
use kaspa_consensus_core::{
    BlockHash,
    api::ConsensusApi,
    errors::consensus::{ConsensusError, ConsensusResult},
    evm::{CanonicalEvmHeads, EvmAccountSnapshot, EvmAddress, EvmBlockResponse, EvmExecutionHeader, EvmStateSnapshot, EvmU256},
};
use std::sync::Mutex;

struct Reader {
    result: ConsensusResult<Option<EvmBlockResponse>>,
    canonical: ConsensusResult<bool>,
    heads: ConsensusResult<Option<CanonicalEvmHeads>>,
    head: ConsensusResult<Option<EvmExecutionHeader>>,
    snapshot: ConsensusResult<Option<EvmStateSnapshot>>,
    reconstructed: ConsensusResult<Option<EvmStateSnapshot>>,
    calls: Mutex<Vec<String>>,
}
impl Reader {
    fn new(result: ConsensusResult<Option<EvmBlockResponse>>) -> Self {
        Self {
            result,
            canonical: Ok(true),
            heads: Ok(Some(CanonicalEvmHeads { latest: hash(1), safe: hash(2), finalized: hash(3) })),
            head: Ok(Some(EvmExecutionHeader { evm_number: 30_000, ..Default::default() })),
            snapshot: Ok(None),
            reconstructed: Ok(None),
            calls: Mutex::new(Vec::new()),
        }
    }
    fn record(&self, call: String) {
        self.calls.lock().unwrap().push(call);
    }
}
impl ConsensusApi for Reader {
    fn get_sink(&self) -> BlockHash {
        hash(1)
    }
    fn get_evm_header_of(&self, target: BlockHash) -> ConsensusResult<Option<EvmExecutionHeader>> {
        assert_eq!(target, hash(1));
        self.record("head-header".into());
        self.head.clone()
    }
    fn get_evm_state_snapshot_of(&self, target: BlockHash) -> ConsensusResult<Option<EvmStateSnapshot>> {
        assert_eq!(target, hash(9));
        self.record("snapshot".into());
        self.snapshot.clone()
    }
    fn reconstruct_evm_state_at(&self, target: BlockHash) -> ConsensusResult<Option<EvmStateSnapshot>> {
        assert_eq!(target, hash(9));
        self.record("reconstruct".into());
        self.reconstructed.clone()
    }
    fn get_evm_block_by_number(&self, n: u64) -> ConsensusResult<Option<EvmBlockResponse>> {
        self.record(format!("number:{n}"));
        self.result.clone()
    }
    fn get_evm_block_by_rpc_hash(&self, _: EvmH256) -> ConsensusResult<Option<EvmBlockResponse>> {
        self.record("hash".into());
        self.result.clone()
    }
    fn is_chain_block(&self, _: BlockHash) -> ConsensusResult<bool> {
        self.record("canonical".into());
        self.canonical.clone()
    }
    fn get_evm_canonical_heads(&self) -> ConsensusResult<Option<CanonicalEvmHeads>> {
        self.record("heads".into());
        self.heads.clone()
    }
}
fn hash(n: u8) -> BlockHash {
    BlockHash::from_bytes([n; 64])
}
fn response() -> EvmBlockResponse {
    EvmBlockResponse { header: Default::default(), l1_hash: hash(9), tx_hashes: vec![], encoded_size: 0 }
}
fn selectors() -> Vec<BlockId> {
    vec![BlockId::Number(42), BlockId::Tag("earliest".into()), BlockId::Hash { hash: [4; 32], require_canonical: false }]
}

#[test]
fn state_selector_api_errors_stop_actual_continuation_instead_of_empty_or_unknown() {
    for selector in selectors() {
        let reader = Reader::new(Err(ConsensusError::General("selector read fault")));
        let calls = std::cell::Cell::new(0);
        let result = with_resolved_state_selector(&reader, &selector, |_| {
            calls.set(calls.get() + 1);
            Ok(())
        });
        assert_eq!(result.unwrap_err().code, -32000);
        assert_eq!(calls.get(), 0, "account/snapshot downstream must not run");
        assert_eq!(reader.calls.lock().unwrap().len(), 1);
    }
}

#[test]
fn state_selector_real_absence_and_exact_target_remain_distinct() {
    for selector in selectors() {
        for (result, expected) in [(Ok(None), None), (Ok(Some(response())), Some(hash(9)))] {
            let reader = Reader::new(result);
            assert_eq!(with_resolved_state_selector(&reader, &selector, Ok).unwrap(), expected);
            assert_eq!(reader.calls.lock().unwrap().len(), 1);
        }
    }
}

#[test]
fn state_selector_canonical_denial_is_not_a_read_error_and_opt_out_does_not_read() {
    let selector = BlockId::Hash { hash: [4; 32], require_canonical: true };
    for (canonical, code) in [(Ok(false), -32602), (Err(ConsensusError::General("canonical fault")), -32000)] {
        let mut reader = Reader::new(Ok(Some(response())));
        reader.canonical = canonical;
        let result = with_resolved_state_selector(&reader, &selector, |_| panic!("downstream after refusal"));
        let result: EthResult<()> = result;
        assert_eq!(result.unwrap_err().code, code);
        assert_eq!(*reader.calls.lock().unwrap(), vec!["hash", "canonical"]);
    }
    let mut reader = Reader::new(Ok(Some(response())));
    reader.canonical = Err(ConsensusError::General("unused canonical fault"));
    assert_eq!(
        with_resolved_state_selector(&reader, &BlockId::Hash { hash: [4; 32], require_canonical: false }, Ok).unwrap(),
        Some(hash(9))
    );
    assert_eq!(*reader.calls.lock().unwrap(), vec!["hash"]);
}

#[test]
fn state_selector_existing_tags_use_exact_canonical_head_source() {
    for (tag, expected) in [("latest", 1), ("pending", 1), ("safe", 2), ("finalized", 3)] {
        let reader = Reader::new(Err(ConsensusError::General("number/hash must not run")));
        assert_eq!(with_resolved_state_selector(&reader, &BlockId::Tag(tag.into()), Ok).unwrap(), Some(hash(expected)));
        assert_eq!(*reader.calls.lock().unwrap(), vec!["heads"]);
    }
    let reader = Reader::new(Ok(None));
    assert_eq!(with_resolved_state_selector(&reader, &BlockId::Tag("earliest".into()), Ok).unwrap(), None);
    assert_eq!(*reader.calls.lock().unwrap(), vec!["number:0"]);
}

#[test]
fn simulation_certified_missing_or_unreadable_head_stops_before_snapshot() {
    for tag in ["safe", "finalized"] {
        for heads in [
            Ok(None),
            Ok(Some(CanonicalEvmHeads { latest: hash(1), safe: hash(0), finalized: hash(0) })),
            Err(ConsensusError::General("head read fault")),
        ] {
            let mut reader = Reader::new(Ok(None));
            reader.heads = heads;
            let result: EthResult<()> = with_resolved_simulation_target(&reader, &BlockId::Tag(tag.into()), |_| {
                panic!("snapshot/environment must not run without an executed target")
            });
            assert_eq!(result.unwrap_err().code, -32000);
            assert_eq!(*reader.calls.lock().unwrap(), vec!["heads"]);
        }
    }
}

#[test]
fn simulation_exact_target_and_historical_absence_remain_distinct() {
    for (tag, expected) in [("safe", 2), ("finalized", 3)] {
        let reader = Reader::new(Ok(None));
        assert_eq!(with_resolved_simulation_target(&reader, &BlockId::Tag(tag.into()), Ok).unwrap(), hash(expected));
        assert_eq!(*reader.calls.lock().unwrap(), vec!["heads"]);
    }
    for selector in selectors() {
        let reader = Reader::new(Ok(None));
        let result: EthResult<()> = with_resolved_simulation_target(&reader, &selector, |_| panic!("missing historical target"));
        assert_eq!(result.unwrap_err().code, -32602);
    }
}

#[test]
fn historical_account_errors_on_header_only_number_or_hash_but_preserves_future_number() {
    let number = BlockId::Number(28_409);
    let by_hash = BlockId::Hash { hash: [4; 32], require_canonical: true };
    let reader = Reader::new(Ok(None));
    let error = read_account_at(&reader, [1; 20], &number).unwrap_err();
    assert_eq!(error.code, -32000);
    assert!(error.message.contains("EVM history unavailable at block 28409"));

    let error = read_account_at(&reader, [1; 20], &by_hash).unwrap_err();
    assert_eq!(error.code, -32000);
    assert!(error.message.contains("unknown or its history is unavailable"));

    assert!(read_account_at(&reader, [1; 20], &BlockId::Number(30_001)).unwrap().is_none());
    assert_eq!(*reader.calls.lock().unwrap(), vec!["number:28409", "head-header", "hash", "number:30001", "head-header"]);
}

#[test]
fn unresolved_number_requires_an_executed_head_to_classify_as_future() {
    let mut reader = Reader::new(Ok(None));
    reader.head = Ok(None);
    let selector = BlockId::Number(28_409);
    let error = read_account_at(&reader, [1; 20], &selector).unwrap_err();
    assert_eq!(error.code, -32000);
    assert!(error.message.contains("executed EVM head unavailable"));

    reader.head = Err(ConsensusError::General("head header read fault"));
    let error = read_account_at(&reader, [1; 20], &selector).unwrap_err();
    assert_eq!(error.code, -32000);
    assert!(error.message.contains("head header read fault"));
}

#[test]
fn historical_account_defaults_only_after_reading_resolved_state() {
    let selectors = [BlockId::Number(28_409), BlockId::Hash { hash: [4; 32], require_canonical: true }];
    for selector in selectors {
        let mut reader = Reader::new(Ok(Some(response())));
        let error = read_account_at(&reader, [1; 20], &selector).unwrap_err();
        assert_eq!(error.code, -32000);
        assert!(error.message.contains("EVM state unavailable"));

        reader.reconstructed = Err(ConsensusError::General("historic diff unavailable"));
        let error = read_account_at(&reader, [1; 20], &selector).unwrap_err();
        assert_eq!(error.code, -32000);
        assert!(error.message.contains("historic diff unavailable"));

        reader.reconstructed = Ok(Some(EvmStateSnapshot::default()));
        assert!(read_account_at(&reader, [1; 20], &selector).unwrap().is_none());

        reader.snapshot = Ok(Some(EvmStateSnapshot {
            accounts: vec![EvmAccountSnapshot {
                address: EvmAddress::from_bytes([1; 20]),
                nonce: 7,
                balance: EvmU256::from_u128(123),
                ..Default::default()
            }],
        }));
        let account = read_account_at(&reader, [1; 20], &selector).unwrap().unwrap();
        assert_eq!(account.nonce, 7);
        assert_eq!(account.balance, EvmU256::from_u128(123));
        assert!(read_account_at(&reader, [2; 20], &selector).unwrap().is_none());
    }
}
