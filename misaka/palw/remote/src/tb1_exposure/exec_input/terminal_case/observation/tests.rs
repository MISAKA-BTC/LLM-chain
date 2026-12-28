use super::*;
use kaspa_consensus_core::{
    coinbase::COINBASE_PAYLOAD_FIXED_PREFIX_LEN,
    errors::{consensus::HistoryReadV1, pruning::PruningImportError},
    pruning::PruningImportSessionStateV1,
    subnets::{SUBNETWORK_ID_COINBASE, SUBNETWORK_ID_PALW_LIFECYCLE},
    tx::Transaction,
};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

const CASE: [u8; 64] = [11; 64];
const VERDICT: [u8; 64] = [12; 64];

fn carrier() -> Qf1TerminalCarrier<'static> {
    Qf1TerminalCarrier { relation: Qf1TerminalRelation::End, original_block: Hash64::from_u64_word(9), disclosure: &[7] }
}

fn record(nonce: u64, commitment: [u8; 64], attached: Option<Qf1TerminalCarrier<'_>>) -> Block {
    let mut payload = vec![0; COINBASE_PAYLOAD_FIXED_PREFIX_LEN];
    payload.extend_from_slice(&commitment);
    let mut txs = vec![Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_COINBASE, 0, payload)];
    if let Some(link) = attached {
        txs.push(Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, link.encode().unwrap()));
    }
    let mut header = Header::from_precomputed_hash(Hash64::default(), Vec::new());
    header.nonce = nonce;
    header.hash_merkle_root = kaspa_consensus_core::merkle::calc_hash_merkle_root(txs.iter());
    header.finalize();
    Block::new(header, txs)
}

#[test]
fn only_exact_case_then_its_own_verdict_can_close_the_evaluation() {
    let candidate = record(3, CASE, Some(carrier()));
    let decision = record(5, VERDICT, None);
    let wrong = Qf1TerminalCarrier { disclosure: &[8], ..carrier() };
    let other = Qf1TerminalCarrier { original_block: Hash64::from_u64_word(8), ..carrier() };
    let mut blocks = vec![record(0, VERDICT, None), record(1, CASE, Some(wrong)), record(2, CASE, Some(other))];
    let lookup = |rows: &[Block]| {
        find_case(
            carrier(),
            CASE,
            rows.iter().cloned().map(Ok),
            |prior, id, marker| {
                if marker == CASE {
                    assert_eq!((prior, id), (carrier().original_block, candidate.hash()));
                } else {
                    assert_eq!((prior, id, marker), (candidate.hash(), decision.hash(), VERDICT));
                }
                Ok(())
            },
            |id| {
                assert_eq!(id, candidate.hash());
                VERDICT
            },
        )
        .unwrap()
    };
    assert_eq!(lookup(&blocks), None);
    blocks.push(candidate.clone());
    blocks.push(record(4, CASE, Some(carrier())));
    let (pending, marker) = lookup(&blocks).unwrap();
    assert_eq!((pending.block, pending.verdict, marker), (candidate.hash(), None, VERDICT));
    blocks.push(decision.clone());
    assert_eq!(lookup(&blocks).unwrap().0.verdict, Some((decision.hash(), TerminalOutcome::ComputationRefuted)));
    blocks.pop();
    assert_eq!(lookup(&blocks), Some((pending, VERDICT)));
}

#[test]
fn missing_history_cannot_be_treated_as_no_case_or_no_verdict() {
    for pending in [false, true] {
        let mut rows = Vec::new();
        if pending {
            rows.push(Ok(record(1, CASE, Some(carrier()))));
        }
        rows.push(Err(io::ErrorKind::WouldBlock.into()));
        let error = find_case(carrier(), CASE, rows, |_, _, _| Ok(()), |_| VERDICT).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    }
    let rows = [Ok(record(1, CASE, Some(carrier()))), Ok(record(2, VERDICT, None))];
    let error = find_case(
        carrier(),
        CASE,
        rows,
        |_, _, marker| {
            if marker == VERDICT { Err(io::ErrorKind::TimedOut.into()) } else { Ok(()) }
        },
        |_| VERDICT,
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
}

#[test]
fn selected_observation_rechecks_even_negative_results_and_failures() {
    struct View {
        tip: AtomicU64,
        epoch: AtomicU64,
        version: AtomicU64,
    }
    impl ConsensusApi for View {
        fn is_consensus_in_transitional_ibd_state(&self) -> bool {
            false
        }
        fn get_sink(&self) -> Hash64 {
            Hash64::from_u64_word(self.tip.load(SeqCst))
        }
        fn pruning_import_status(&self) -> Result<(PruningImportSessionStateV1, bool), PruningImportError> {
            Ok((PruningImportSessionStateV1 { epoch: self.epoch.load(SeqCst), ..Default::default() }, true))
        }
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            Some(self.version.load(SeqCst))
        }
    }
    let view = View { tip: AtomicU64::new(1), epoch: AtomicU64::new(2), version: AtomicU64::new(3) };
    assert_eq!(selected(&view, view.get_sink(), || Ok(None::<u8>)).unwrap(), None);
    for changed in [&view.tip, &view.epoch, &view.version] {
        for fail in [true, false] {
            let result = selected(&view, view.get_sink(), || {
                changed.fetch_add(1, SeqCst);
                if fail { Err(invalid("old view")) } else { Ok(None::<u8>) }
            });
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
    }
}

#[test]
fn pruned_history_uses_only_the_exact_retained_body_without_querying_the_live_sink() {
    struct Store(ConsensusError, Option<Block>);
    impl ConsensusApi for Store {
        fn get_block(&self, _: Hash64) -> Result<Block, ConsensusError> {
            Err(self.0.clone())
        }
        fn palw_qf1_source_body(&self, _: Hash64) -> Result<Block, ConsensusError> {
            Ok(self.1.clone().expect("must not request retained body after unrelated error"))
        }
    }
    let source = record(1, CASE, Some(carrier()));
    let id = source.hash();
    let missing = ConsensusError::BlockNotFound(id);
    let good = Store(missing.clone(), Some(source));
    assert_eq!(published(&good, id, || body(&good, id)).unwrap().hash(), id);
    let pending = published(&good, id, || Err::<(), _>(io::Error::other(ConsensusError::HeaderNotFound(id))));
    assert_eq!(pending.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    let damaged = Store(missing, Some(record(2, CASE, Some(carrier()))));
    assert_eq!(body(&damaged, id).unwrap_err().kind(), io::ErrorKind::InvalidData);
    for (cause, expected) in [
        (ConsensusError::BlockNotFound(Hash64::default()), io::ErrorKind::InvalidData),
        (ConsensusError::History(HistoryReadV1::InvalidData, "bad".into()), io::ErrorKind::InvalidData),
        (ConsensusError::History(HistoryReadV1::Storage, "waiting".into()), io::ErrorKind::WouldBlock),
        (ConsensusError::History(HistoryReadV1::Interrupted, "stop".into()), io::ErrorKind::Interrupted),
    ] {
        assert_eq!(body(&Store(cause, None), id).unwrap_err().kind(), expected);
    }
}
