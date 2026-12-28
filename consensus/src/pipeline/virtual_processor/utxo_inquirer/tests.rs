use super::*;
use kaspa_consensus_core::{
    acceptance_data::AcceptedTxEntry,
    block::BlockTransactionsV3,
    subnets::{SUBNETWORK_ID_COINBASE, SUBNETWORK_ID_NATIVE},
    tx::{ScriptPublicKey, TransactionInput, TransactionOutput},
    utxo::utxo_collection::UtxoCollection,
};

fn h(word: u64) -> BlockHash {
    BlockHash::from_u64_word(word)
}

fn source() -> Transaction {
    Transaction::new(
        0,
        vec![],
        vec![TransactionOutput::new(9, ScriptPublicKey::default()), TransactionOutput::new(11, ScriptPublicKey::default())],
        0,
        SUBNETWORK_ID_COINBASE,
        0,
        vec![9],
    )
}

fn spend(parent: &Transaction, index: u32) -> Transaction {
    let input = TransactionInput::new(TransactionOutpoint::new(parent.id(), index), vec![1], 0, 1);
    Transaction::new(0, vec![input], vec![TransactionOutput::new(3, ScriptPublicKey::default())], 0, SUBNETWORK_ID_NATIVE, 0, vec![])
}

fn group(hash: u64, txs: &[(u32, &Transaction)]) -> MergesetBlockAcceptanceData {
    MergesetBlockAcceptanceData {
        block_hash: h(hash),
        accepted_transactions: txs
            .iter()
            .map(|(idx, tx)| AcceptedTxEntry { transaction_id: tx.id(), index_within_block: *idx })
            .collect(),
    }
}

fn body(first: &Transaction, second: &Transaction) -> BlockTransactionsV3 {
    vec![first.clone(), second.clone()].into()
}

#[test]
fn filtered_query_keeps_earlier_parents_in_acceptance_order_and_reads_each_required_body_once() {
    let parent = source();
    let left = spend(&parent, 0);
    let right = spend(&parent, 1);
    let groups = vec![group(1, &[(0, &parent)]), group(2, &[(1, &left), (2, &right)])];
    let removed = UtxoCollection::new();
    let mut reads = vec![];
    let mut scan = Accepted::new(&groups, 41, &removed, |id| {
        reads.push(id);
        Ok(if id == h(1) { vec![parent.clone()].into() } else { vec![parent.clone(), left.clone(), right.clone()].into() })
    })
    .unwrap();
    let result = scan.query(Some(&groups[1]), Some(vec![right.id()])).unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].id(), right.id());
    assert_eq!(result[0].entries, vec![Some(UtxoEntry::new(11, ScriptPublicKey::default(), 41, true))]);
    let all = scan.query(None, None).unwrap();
    assert_eq!(all.iter().map(|t| t.id()).collect::<Vec<_>>(), vec![parent.id(), left.id(), right.id()]);
    assert!(matches!(scan.query(Some(&groups[1]), Some(vec![parent.id()])), Err(UtxoInquirerError::MissingQueriedTransactions(_))));
    assert_eq!(reads, vec![h(2), h(1)]);
}

#[test]
fn removed_entries_take_priority_even_if_source_id_is_reused() {
    let parent = source();
    let child = spend(&parent, 0);
    let groups = vec![group(1, &[(0, &parent)]), group(2, &[(1, &child)])];
    let previous = UtxoEntry::new(7, ScriptPublicKey::default(), 29, false);
    let removed = UtxoCollection::from([(child.inputs[0].previous_outpoint, previous.clone())]);
    let mut scan = Accepted::new(&groups, 41, &removed, |id| {
        assert_eq!(id, h(2));
        Ok(body(&parent, &child))
    })
    .unwrap();
    let result = scan.query(None, Some(vec![child.id()])).unwrap();
    assert_eq!(result[0].entries, vec![Some(previous)]);
}

#[test]
fn future_same_body_missing_and_out_of_bounds_outputs_fail_the_whole_read() {
    let parent = source();
    let child = spend(&parent, 0);
    let invalid = spend(&parent, u32::MAX);
    let removed = UtxoCollection::new();
    for groups in [
        vec![group(2, &[(1, &child)]), group(1, &[(0, &parent)])],
        vec![group(2, &[(0, &parent), (1, &child)])],
        vec![group(2, &[(1, &child)])],
        vec![group(1, &[(0, &parent)]), group(2, &[(1, &child), (2, &invalid)])],
    ] {
        let mut scan =
            Accepted::new(&groups, 41, &removed, |_| Ok(vec![parent.clone(), child.clone(), invalid.clone()].into())).unwrap();
        assert!(matches!(scan.query(None, None), Err(UtxoInquirerError::MissingUtxoEntryForOutpoint(_))));
    }
}

#[test]
fn reject_forged_groups_duplicate_ids_inverted_indices_and_stale_bodies() {
    let parent = source();
    let child = spend(&parent, 0);
    let removed = UtxoCollection::new();
    let g = group(1, &[(0, &parent)]);
    let groups = vec![g.clone()];
    let read = |_| Ok(body(&parent, &child));
    let mut scan = Accepted::new(&groups, 41, &removed, read).unwrap();
    for wrong in [group(2, &[(0, &parent)]), group(1, &[(1, &parent)]), group(1, &[(0, &child)]), group(1, &[])] {
        assert!(matches!(scan.query(Some(&wrong), None), Err(UtxoInquirerError::InvalidAcceptanceData(_))));
    }
    for groups in [
        vec![g.clone(), group(1, &[])],
        vec![g, group(2, &[(1, &parent)])],
        vec![group(2, &[(1, &child), (0, &parent)])],
        vec![group(2, &[(0, &child), (0, &parent)])],
    ] {
        assert!(Accepted::new(&groups, 41, &removed, read).is_err());
    }
    for invalid in [group(1, &[(u32::MAX, &parent)]), group(1, &[(1, &parent)])] {
        let data = vec![invalid];
        assert!(Accepted::new(&data, 41, &removed, read).unwrap().query(None, None).is_err());
    }
    let mut stale = parent.clone();
    stale.outputs[0].value += 1;
    assert!(Accepted::new(&groups, 41, &removed, |_| Ok(body(&stale, &child))).unwrap().query(None, None).is_err());
}

#[test]
fn current_utxo_set_cannot_fill_an_accepted_or_altered_transaction() {
    let parent = source();
    let child = spend(&parent, 0);
    let groups = vec![group(2, &[(1, &child)])];
    let removed = UtxoCollection::new();
    let mut scan = Accepted::new(&groups, 41, &removed, |_| Ok(body(&parent, &child))).unwrap();
    assert!(scan.populate_body(0, vec![child.clone()], |_| panic!("no current-state fallback")).is_err());
    let mut changed = child.clone();
    changed.inputs[0].signature_script = vec![2];
    changed.finalize();
    assert_eq!(changed.id(), child.id());
    assert!(scan.populate_body(0, vec![changed], |_| panic!("wrong witness")).is_err());
}

#[test]
fn first_retained_daa_is_found_across_gaps_plateaus_and_extreme_indices() {
    let read = |idx: u64| Ok((h(idx), [5, 5, 5, 5, 8, 8, 10][idx as usize]));
    assert_eq!(score_range(0, 6, 5, Search::First, read).unwrap(), vec![h(0)]);
    assert_eq!(score_range(1, 6, 5, Search::All, read).unwrap(), vec![h(1), h(2), h(3)]);
    assert_eq!(score_range(0, 6, 8, Search::All, read).unwrap(), vec![h(4), h(5)]);
    assert_eq!(score_range(0, 6, 6, Search::AtLeast, read).unwrap(), vec![h(4)]);
    for target in [0, 6, 9, 11] {
        assert!(matches!(score_range(0, 6, target, Search::All, read), Err(UtxoInquirerError::NoTxAtScore)));
    }
    assert!(score_range(5, 4, 0, Search::First, |_| panic!()).is_err());
    assert_eq!(score_range(0, u64::MAX, u64::MAX, Search::All, |i| Ok((h(i), i))).unwrap(), vec![h(u64::MAX)]);
    assert!(score_range(0, 0, 0, Search::First, read).is_err());
}

#[test]
fn an_oversize_or_incomplete_daa_plateau_never_returns_a_prefix() {
    let n = MAX_SCORE_BLOCKS as u64;
    assert_eq!(score_range(0, n - 1, 1, Search::All, |i| Ok((h(i), 1))).unwrap().len(), MAX_SCORE_BLOCKS);
    assert!(matches!(
        score_range(0, n, 1, Search::All, |i| Ok((h(i), 1))),
        Err(UtxoInquirerError::TooManyBlocksAtScore(1, MAX_SCORE_BLOCKS))
    ));
    assert!(matches!(
        score_range(0, 3, 1, Search::All, |i| if i == 2 { Err(UtxoInquirerError::MissingHashAtIndex(i)) } else { Ok((h(i), 1)) }),
        Err(UtxoInquirerError::MissingHashAtIndex(2))
    ));
}

#[test]
fn populated_acceptance_preserves_body_failure_through_consensus() {
    use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1 as H};
    let groups = vec![group(1, &[(0, &source())])];
    let removed = UtxoCollection::default();
    for kind in [H::Continue, H::Memory, H::Storage, H::Source, H::GenerationChanged, H::Interrupted, H::InvalidData, H::Unavailable] {
        let mut scan = Accepted::new(&groups, 1, &removed, |_| {
            Err(ConsensusError::History(kind, "unavailable".into()).into_history_io_v1())
        }).unwrap();
        let err = scan.query(None, None).err().unwrap();
        assert!(matches!(ConsensusError::from(err), ConsensusError::History(actual, _) if actual == kind));
    }
}
