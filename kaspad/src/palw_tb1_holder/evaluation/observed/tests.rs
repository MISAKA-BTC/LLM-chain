use super::*;
use kaspa_consensus_core::{
    errors::{consensus::HistoryReadV1, pruning::PruningImportError},
    header::Header,
    pruning::PruningImportSessionStateV1,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

fn record(payloads: &[Vec<u8>]) -> Block {
    let txs: Vec<_> = payloads
        .iter()
        .map(|payload| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload.clone()))
        .collect();
    let mut header = Header::from_precomputed_hash(Hash64::default(), Vec::new());
    header.hash_merkle_root = kaspa_consensus_core::merkle::calc_hash_merkle_root(txs.iter());
    header.finalize();
    Block::new(header, txs)
}

#[test]
fn same_claim_cannot_change_the_execution_or_spending_reference() {
    let id = Hash64::from_u64_word;
    let reference = Moe2AwardReference { claim: id(1), attempt: [2; 32], close: id(3), slot: 4, reservation: Hash64::default() };
    let check = |payloads: &[Vec<u8>]| check_reference(&record(payloads), reference, b"selected");
    check(&[reference.encode().to_vec()]).unwrap();
    check(&[reference.encode_with_registration(b"selected").unwrap()]).unwrap();
    for other in [
        Moe2AwardReference { claim: id(5), ..reference },
        Moe2AwardReference { attempt: [6; 32], ..reference },
        Moe2AwardReference { close: id(7), ..reference },
        Moe2AwardReference { slot: 8, ..reference },
        Moe2AwardReference { reservation: id(9), ..reference },
    ] {
        assert_eq!(check(&[other.encode().to_vec()]).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
    for invalid in
        [vec![reference.encode_with_registration(b"different").unwrap()], vec![reference.encode().to_vec(); 2], vec![vec![0]]]
    {
        assert_eq!(check(&invalid).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}

#[test]
fn history_fallback_requires_the_exact_missing_id_and_an_intact_body() {
    struct Store(ConsensusError, Option<Result<Block, ConsensusError>>);
    impl ConsensusApi for Store {
        fn get_block(&self, _: Hash64) -> Result<Block, ConsensusError> {
            Err(self.0.clone())
        }
        fn palw_qf1_source_body(&self, _: Hash64) -> Result<Block, ConsensusError> {
            self.1.clone().expect("unrelated failure must not consult retained history")
        }
    }
    let good = record(&[vec![1]]);
    let id = good.hash();
    let other = record(&[vec![2]]);
    let lookup = |result| body(&Store(ConsensusError::BlockNotFound(id), Some(result)), id);
    assert_eq!(lookup(Ok(good.clone())).unwrap().hash(), id);
    let swapped = Block::from_arcs(good.header.clone(), other.transactions.clone());
    for bad in [Ok(swapped), Ok(other.clone()), Err(ConsensusError::BlockNotFound(other.hash()))] {
        assert_eq!(lookup(bad).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
    assert_eq!(lookup(Err(ConsensusError::BlockNotFound(id))).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    for (cause, expected) in [
        (ConsensusError::BlockNotFound(other.hash()), io::ErrorKind::InvalidData),
        (ConsensusError::History(HistoryReadV1::InvalidData, "damaged".into()), io::ErrorKind::InvalidData),
        (ConsensusError::History(HistoryReadV1::Storage, "pending".into()), io::ErrorKind::WouldBlock),
        (ConsensusError::History(HistoryReadV1::Interrupted, "cancelled".into()), io::ErrorKind::Interrupted),
    ] {
        assert_eq!(body(&Store(cause, None), id).unwrap_err().kind(), expected);
    }
}

#[test]
fn publication_change_invalidates_observed_absent_and_failed_reads() {
    #[derive(Default)]
    struct View {
        tip: AtomicU64,
        generation: AtomicU64,
        epoch: AtomicU64,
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
            Some(self.generation.load(SeqCst))
        }
    }
    let view = View::default();
    assert_eq!(selected(&view, view.get_sink(), || Ok(None::<Hash64>)).unwrap(), None);
    for field in [&view.tip, &view.generation, &view.epoch] {
        for result in [Ok(None), Ok(Some(view.get_sink())), Err(invalid("old snapshot"))] {
            let read = selected(&view, view.get_sink(), || {
                field.fetch_add(1, SeqCst);
                result
            });
            assert_eq!(read.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
    }
}

#[test]
fn unpublished_view_never_counts_as_no_approval() {
    struct MissingGeneration;
    impl ConsensusApi for MissingGeneration {
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            None
        }
    }
    let result = selected(&MissingGeneration, Hash64::default(), || -> io::Result<()> { panic!("unpublished history read") });
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
}
