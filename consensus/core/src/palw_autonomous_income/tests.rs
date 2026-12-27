use super::*;
use crate::{block::Block, config::genesis::GENESIS, tx::UtxoEntry};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn bundle() -> NativeServiceIncomeV1 {
    let first = ServiceIncomeEventV1 {
        claim: h(1),
        work: h(2),
        protocol_profile: h(3),
        award: h(4),
        original_funding: TransactionOutpoint::new(h(5), 0),
        allocated_at: h(6),
        allocated_daa: 20,
        recipient: h(7),
        sompi: 41,
    };
    let second = ServiceIncomeEventV1 {
        claim: h(8),
        work: h(9),
        award: h(10),
        original_funding: TransactionOutpoint::new(h(5), 1),
        sompi: 59,
        ..first
    };
    let mut events = vec![first, second];
    events.sort_by_key(|e| e.claim);
    NativeServiceIncomeV1 {
        genesis: h(11),
        recipient: first.recipient,
        allocation_block: first.allocated_at,
        allocation_root: h(12),
        payment_block: h(13),
        outpoint: TransactionOutpoint::new(h(14), 0),
        sompi: 100,
        utxo_daa: first.allocated_daa,
        events,
    }
}

#[test]
fn one_output_requires_distinct_claims_work_and_funding_at_one_allocation() {
    let proof = bundle();
    // Distinct output indices and tied DAA on successive blocks are valid.
    proof.check_bundle().unwrap();
    let first = proof.events[0];
    let other = proof.events[1];
    for event in [
        ServiceIncomeEventV1 { claim: first.claim, ..other },
        ServiceIncomeEventV1 { work: first.work, ..other },
        ServiceIncomeEventV1 { original_funding: first.original_funding, ..other },
        ServiceIncomeEventV1 { allocated_daa: first.allocated_daa - 1, ..other },
        ServiceIncomeEventV1 { protocol_profile: h(15), ..other },
        ServiceIncomeEventV1 { allocated_at: h(16), ..other },
        ServiceIncomeEventV1 { sompi: u64::MAX, ..other },
    ] {
        let altered = NativeServiceIncomeV1 { events: vec![first, event], ..proof.clone() };
        assert_eq!(altered.check_bundle().unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
    for altered in [
        NativeServiceIncomeV1 { utxo_daa: first.allocated_daa - 1, ..proof.clone() },
        NativeServiceIncomeV1 { payment_block: first.allocated_at, ..proof.clone() },
        NativeServiceIncomeV1 { events: vec![other, first], ..proof.clone() },
        NativeServiceIncomeV1 { sompi: first.sompi, ..proof.clone() },
    ] {
        assert!(altered.check_bundle().is_err());
    }
}

#[test]
fn a_current_coinbase_id_cannot_replace_the_committed_body() {
    let block = Block::from(&GENESIS);
    check_income_body(&block, block.hash()).unwrap();
    let coinbase = block.transactions.first().unwrap();
    let mut altered = coinbase.clone();
    altered.payload.push(1);
    altered.finalize();
    assert!(altered.id_is_current());
    let replaced = Block::new((*block.header).clone(), vec![altered.clone()]);
    assert_eq!(check_income_body(&replaced, block.hash()).unwrap_err().kind(), io::ErrorKind::InvalidData);
    let mut header = (*block.header).clone();
    let txs = vec![coinbase.clone(), altered];
    header.hash_merkle_root = crate::merkle::calc_hash_merkle_root(txs.iter());
    header.finalize();
    let doubled = Block::new(header, txs);
    assert_eq!(check_income_body(&doubled, doubled.hash()).unwrap_err().kind(), io::ErrorKind::InvalidData);
}

struct Views {
    selected: Option<bool>,
    virtual_entry: Option<bool>,
}

fn entry(live: Option<bool>) -> io::Result<Option<UtxoEntry>> {
    Ok(live.ok_or(io::ErrorKind::WouldBlock)?.then(|| {
        UtxoEntry::new(100, crate::mldsa87_primitives::p2pkh_mldsa87_spk(&h(7).as_bytes()), 20, true)
    }))
}

impl ConsensusApi for Views {
    fn get_checked_selected_utxo_entry_v1(&self, _: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
        entry(self.selected)
    }
    fn get_checked_virtual_utxo_entry_v1(&self, _: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
        entry(self.virtual_entry)
    }
}

#[test]
fn spent_origin_excludes_virtual_only_spends_restored_outputs_and_missing_reads() {
    let outpoint = bundle().outpoint;
    for selected in [None, Some(false), Some(true)] {
        for virtual_entry in [None, Some(false), Some(true)] {
            let result = spent_in_both_views(&Views { selected, virtual_entry }, outpoint);
            match (selected, virtual_entry) {
                (Some(a), Some(b)) => assert_eq!(result.unwrap(), !a && !b),
                _ => assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock),
            }
        }
    }
}

#[test]
fn missing_or_pruned_income_history_stays_unavailable() {
    use crate::errors::consensus::{ConsensusError, ConsensusResult};
    struct Missing;
    impl ConsensusApi for Missing {
        fn get_block(&self, hash: Hash64) -> ConsensusResult<Block> {
            Err(ConsensusError::BlockNotFound(hash))
        }
    }
    assert_eq!(checked_income_block(&Missing, h(1)).err().unwrap().kind(), io::ErrorKind::WouldBlock);
    assert_eq!(history_read(ConsensusError::MissingData(h(2))).kind(), io::ErrorKind::WouldBlock);
    assert_eq!(history_read(ConsensusError::HeaderNotFound(h(3))).kind(), io::ErrorKind::WouldBlock);
    assert_ne!(history_read(ConsensusError::InvalidBlock(h(4))).kind(), io::ErrorKind::WouldBlock);
}

#[test]
fn page_and_payment_errors_require_the_same_selected_publication() {
    use crate::{
        config::params::MAINNET_PARAMS, errors::pruning::PruningImportResult,
        palw_state_v2::{PalwBlockContextV2, PalwChainStateV2}, pruning::PruningImportSessionStateV1,
    };
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Change { None, Tip, Epoch, Generation }

    struct Reader {
        change: Change,
        sampled: AtomicBool,
        fail: bool,
    }
    impl Reader {
        fn changed(&self, field: Change) -> bool {
            self.change == field && self.sampled.load(Ordering::SeqCst)
        }

        fn sample(&self) -> io::Result<()> {
            assert!(!self.sampled.swap(true, Ordering::SeqCst));
            if self.fail { return Err(bad("selected income row mismatch")); }
            Ok(())
        }
    }
    impl ConsensusApi for Reader {
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            Some(if self.changed(Change::Generation) { 12 } else { 10 })
        }
        fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
            let epoch = if self.changed(Change::Epoch) { 2 } else { 1 };
            Ok((PruningImportSessionStateV1 { epoch, ..Default::default() }, true))
        }
        fn get_sink(&self) -> Hash64 {
            if self.changed(Change::Tip) { h(2) } else { h(1) }
        }
        fn is_consensus_in_transitional_ibd_state(&self) -> bool {
            false
        }
        fn palw_tb1_read_schedule_state(
            &self, tip: Hash64, _: Hash64, visit: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
        ) -> io::Result<()> {
            self.sample()?;
            let mut state = PalwChainStateV2::genesis();
            state.set_last_point_for_tests(Some(PalwBlockContextV2 { block: tip, daa_score: 1, blue_score: 1, subsidy: 0 }));
            visit(&state)
        }
        fn palw_gc2_checked_ancestor_v1(&self, _: Hash64, _: Hash64) -> io::Result<bool> {
            self.sample()?;
            Ok(false)
        }
    }

    for change in [Change::None, Change::Tip, Change::Epoch, Change::Generation] {
        let reader = |fail| Reader { change, sampled: AtomicBool::new(false), fail };
        let expected = if change == Change::None { io::ErrorKind::InvalidData } else { io::ErrorKind::WouldBlock };
        assert_eq!(allocation_page(&reader(true), h(1), h(7), Some(h(9))).unwrap_err().kind(), expected);
        let proof = bundle();
        assert_eq!(read(&reader(true), &MAINNET_PARAMS, h(1), h(6), h(7)).unwrap_err().kind(), expected);
        assert_eq!(recheck_spent_origin(&reader(true), &MAINNET_PARAMS, h(1), &proof).unwrap_err().kind(), expected);
        let absent = read(&reader(false), &MAINNET_PARAMS, h(1), h(6), h(7));
        let page = allocation_page(&reader(false), h(1), h(7), None);
        // The ordinary virtual-chain reader can surface a general history
        // error during a generation change. Never match on its message.
        let chain = reader(false);
        let failure = in_publication(&chain, h(1), |_| -> io::Result<()> {
            chain.sample()?;
            Err(history_read(crate::errors::consensus::ConsensusError::General("history read failed")))
        });
        if change == Change::None {
            assert!(absent.unwrap().is_none());
            assert_eq!(page.unwrap(), (Vec::new(), None));
            assert_eq!(failure.unwrap_err().kind(), io::ErrorKind::Other);
        } else {
            assert_eq!(absent.unwrap_err().kind(), io::ErrorKind::WouldBlock);
            assert_eq!(page.unwrap_err().kind(), io::ErrorKind::WouldBlock);
            assert_eq!(failure.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
    }
}
