use super::super::{ExecCloseV2, ExecRowV2};
use super::*;
use crate::{
    config::params::palw_t12_shipped_params,
    header::Header,
    palw_state_v2::PalwBlockContextV2,
    subnets::{SUBNETWORK_ID_COINBASE, SUBNETWORK_ID_NATIVE},
    tx::{Transaction, TransactionInput, TransactionOutpoint},
};

fn frame() -> ExecCloseV2 {
    let h = Hash64::from_u64_word;
    ExecCloseV2 {
        version: 2,
        parent: h(1),
        cycle: h(2),
        round: h(3),
        rows: vec![ExecRowV2 { offer: h(4), context: vec![1, 2] }, ExecRowV2 { offer: h(5), context: vec![3, 4] }],
    }
}

fn lifecycle(nonce: u64, payload: Vec<u8>) -> Transaction {
    let point = TransactionOutpoint::new(Hash64::from_u64_word(nonce), 0);
    Transaction::new(0, vec![TransactionInput::new(point, vec![1], 0, 0)], vec![], nonce, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
}

fn program(nonce: u64, descriptor: Hash64, bytes: &[u8]) -> Transaction {
    lifecycle(nonce, [BALLOT_PROGRAM_TAG.as_slice(), descriptor.as_byte_slice(), bytes].concat())
}

fn body() -> Vec<Transaction> {
    let mut coinbase = lifecycle(0, vec![]);
    coinbase.subnetwork_id = SUBNETWORK_ID_COINBASE;
    coinbase.finalize();
    let mut other = lifecycle(2, frame().encode().unwrap());
    other.subnetwork_id = SUBNETWORK_ID_NATIVE;
    other.finalize();
    vec![coinbase, program(1, Hash64::from_u64_word(10), b"opening"), other, lifecycle(3, frame().encode().unwrap())]
}

// Synthetic carriers exercise projection only. They do not authorize a Job.
fn fixture(transactions: Vec<Transaction>) -> (Block, AcceptedExecCloseV2) {
    let h = Hash64::from_u64_word;
    let mut header = Header::from(&palw_t12_shipped_params().genesis);
    header.parents_by_level.set_direct_parents(vec![frame().parent]);
    header.hash_merkle_root = crate::merkle::calc_hash_merkle_root(transactions.iter());
    header.finalize();
    let block = Block::new(header, transactions);
    let receipt = AcceptedExecCloseV2 {
        close: frame(),
        lease: h(6),
        ready: h(7),
        freeze: h(8),
        clock_ms: 10,
        accepted: PalwBlockContextV2 {
            block: block.hash(),
            daa_score: block.header.daa_score,
            blue_score: block.header.blue_score,
            subsidy: 0,
        },
    };
    (block, receipt)
}

#[test]
fn fast_exec_shared_disclosure_keeps_exact_native_indices_and_excludes_unrelated_transactions() {
    let (block, receipt) = fixture(body());
    let mut required = indexed_body(&block, &receipt).unwrap();
    let id = Hash64::from_u64_word(10);
    for _ in &receipt.close.rows {
        required.match_opening(id, b"opening").unwrap();
    }
    let entries = required.finish().unwrap();
    assert_eq!(
        entries.iter().map(|e| (e.index_within_block, e.transaction_id)).collect::<Vec<_>>(),
        [(1, block.transactions[1].id()), (3, block.transactions[3].id())]
    );
    assert_eq!(PalwChainStateV2::genesis().fast_exec_required_transactions_v2(&block).unwrap_err().kind(), io::ErrorKind::NotFound);
}

#[test]
fn fast_exec_requires_exact_openings_and_no_extra_lifecycle_rows() {
    let a = Hash64::from_u64_word(10);
    let b = Hash64::from_u64_word(11);
    let mut rows = body();
    rows.push(program(4, b, b"second"));
    let (block, receipt) = fixture(rows);
    let mut required = indexed_body(&block, &receipt).unwrap();
    required.match_opening(a, b"opening").unwrap();
    assert!(required.match_opening(b, b"other").is_err());
    assert!(required.finish().is_err());
    let mut required = indexed_body(&block, &receipt).unwrap();
    required.match_opening(b, b"second").unwrap();
    required.match_opening(a, b"opening").unwrap();
    assert_eq!(required.finish().unwrap().len(), 3);
    for extra in [program(4, a, b"opening"), lifecycle(4, frame().encode().unwrap()), lifecycle(4, b"other".to_vec())] {
        let mut rows = body();
        rows.push(extra);
        let (block, receipt) = fixture(rows);
        assert!(indexed_body(&block, &receipt).is_err());
    }
    for index in [1, 3] {
        let mut rows = body();
        rows.remove(index);
        let (block, receipt) = fixture(rows);
        assert!(indexed_body(&block, &receipt).is_err());
    }
}

#[test]
fn fast_exec_rejects_stale_receipt_wrong_position_or_substituted_witness() {
    let (block, receipt) = fixture(body());
    let mut stale = receipt.clone();
    stale.close.rows[0].context.push(7);
    assert!(indexed_body(&block, &stale).is_err());
    let mut stale = receipt.clone();
    stale.accepted.daa_score += 1;
    assert!(indexed_body(&block, &stale).is_err());
    let mut stale = receipt.clone();
    stale.accepted.block = Hash64::from_u64_word(99);
    assert!(indexed_body(&block, &stale).is_err());
    for index in [1, 3] {
        let mut rows = body();
        rows[index].inputs[0].signature_script.push(8);
        rows[index].finalize();
        assert_eq!(rows[index].id(), block.transactions[index].id());
        let changed = Block::new(block.header.as_ref().clone(), rows);
        assert!(indexed_body(&changed, &receipt).is_err());
    }
}
