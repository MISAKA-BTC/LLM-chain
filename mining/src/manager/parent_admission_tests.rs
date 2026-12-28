//! Exercise the gap between contextual validation and admission deterministically.
//! Each change happens on the caller's thread, with the pool lock released.
use super::*;
use crate::testutils::consensus_mock::ConsensusMock;
use kaspa_consensus_core::{
    constants::{SOMPI_PER_KASPA, TX_VERSION},
    errors::tx::TxResult,
    mass::{ContextualMasses, NonContextualMasses},
    palw_state_v2::moe3_order::{Order, Side, batch::TAG},
    subnets::SUBNETWORK_ID_NATIVE,
};
use kaspa_txscript::test_helpers::{create_transaction, op_true_script};
use std::sync::atomic::{AtomicUsize, Ordering};

fn fixture() -> (MiningManager, ConsensusMock, Transaction, Transaction) {
    let manager = MiningManager::new(1_000, true, 500_000, Some(u64::MAX), Arc::new(MiningCounters::default()));
    let consensus = ConsensusMock::new();
    let funding = Transaction::new(
        TX_VERSION,
        vec![],
        vec![TransactionOutput::new(500 * SOMPI_PER_KASPA, op_true_script().0)],
        0,
        SUBNETWORK_ID_NATIVE,
        0,
        vec![],
    );
    let mut parent = create_transaction(&funding, 100_000);
    consensus.add_transaction(funding, 1);
    parent.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
    parent.payload = TAG.to_vec();
    parent.finalize();
    let mut child = create_transaction(&parent, 100_000);
    child.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
    child.payload = Order {
        genesis: TransactionId::from_u64_word(11),
        model: TransactionId::from_u64_word(12),
        bond: None,
        deadline: 1000,
        side: Side::Cancel { period: 1, target: parent.id(), nonce: 2 },
    }
    .payload();
    child.finalize();
    (manager, consensus, parent, child)
}

fn submit(manager: &MiningManager, consensus: &dyn ConsensusApi, tx: &Transaction) -> TransactionInsertion {
    manager.validate_and_insert_transaction(consensus, tx.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden).unwrap()
}

#[derive(Clone, Copy)]
enum Change {
    Arrive,
    Leave,
    Replace,
    ReplaceAgain,
    LedgerChanged,
    LedgerUnavailable,
    Confirm,
}

struct Probe<'a> {
    pool: &'a MiningManager,
    native: &'a ConsensusMock,
    parent: &'a Transaction,
    child: TransactionId,
    change: Change,
    calls: AtomicUsize,
}

impl Probe<'_> {
    fn change_after_validation(&self, tx: &MutableTransaction, verdict: &TxResult<()>) {
        if tx.id() != self.child {
            return;
        }
        let pass = self.calls.fetch_add(1, Ordering::SeqCst);
        assert!(pass < 2, "an unstable input must not run an unbounded retry loop");
        let missing = matches!((pass, self.change), (0, Change::Arrive) | (1, Change::Leave));
        assert_eq!(verdict.is_ok(), !missing);
        if matches!(self.change, Change::LedgerChanged | Change::LedgerUnavailable)
            || (pass != 0 && !matches!(self.change, Change::ReplaceAgain))
        {
            return;
        }
        let mut pool = self.pool.mempool.try_write().expect("validation must not hold the pool lock");
        if !matches!(self.change, Change::Arrive) {
            pool.remove_transaction(&self.parent.id(), false, TxRemovalReason::Muted, "").unwrap();
        }
        drop(pool);
        if matches!(self.change, Change::Confirm) {
            self.native.add_transaction(self.parent.clone(), 17);
        } else if !matches!(self.change, Change::Leave) {
            let mut next = self.parent.clone();
            if !matches!(self.change, Change::Arrive) {
                next.inputs[0].signature_script.push(pass as u8);
                next.finalize();
                assert_eq!(next.id(), self.parent.id());
            }
            submit(self.pool, self.native, &next);
        }
    }
}

impl ConsensusApi for Probe<'_> {
    fn palw_producer_read_generation_v1(&self) -> Option<u64> {
        // Publish a different selected view exactly once, on completion
        // of the first contextual check. The pool parent never changes.
        let calls = self.calls.load(Ordering::SeqCst);
        match self.change {
            Change::LedgerChanged => Some(calls.min(1) as u64),
            Change::LedgerUnavailable if calls == 0 => Some(1),
            _ => None,
        }
    }

    fn get_virtual_daa_score(&self) -> u64 {
        self.native.get_virtual_daa_score()
    }
    fn get_sink_blue_score(&self) -> u64 {
        self.native.get_sink_blue_score()
    }
    fn calculate_transaction_non_contextual_masses(&self, tx: &Transaction) -> NonContextualMasses {
        self.native.calculate_transaction_non_contextual_masses(tx)
    }
    fn calculate_transaction_contextual_masses(&self, tx: &MutableTransaction) -> Option<ContextualMasses> {
        self.native.calculate_transaction_contextual_masses(tx)
    }
    fn validate_mempool_transaction(&self, tx: &mut MutableTransaction, args: &TransactionValidationArgs) -> TxResult<()> {
        let verdict = self.native.validate_mempool_transaction(tx, args);
        self.change_after_validation(tx, &verdict);
        verdict
    }
    fn validate_mempool_transactions_in_parallel(
        &self,
        txs: &mut [MutableTransaction],
        args: &TransactionValidationBatchArgs,
    ) -> Vec<TxResult<()>> {
        let results = self.native.validate_mempool_transactions_in_parallel(txs, args);
        for (tx, result) in txs.iter().zip(&results) {
            self.change_after_validation(tx, result);
        }
        results
    }
}

#[test]
fn reverse_batch_resolves_three_generations_without_another_inventory() {
    let (manager, consensus, parent, child) = fixture();
    let last = create_transaction(&child, 100_000);
    let results = manager.validate_and_insert_transaction_batch(
        &consensus,
        vec![last.clone(), child.clone(), parent.clone()],
        Priority::Low,
        Orphan::Allowed,
        RbfPolicy::Allowed,
    );
    let ids = results.into_iter().map(|result| result.unwrap().id()).collect::<Vec<_>>();
    assert_eq!(ids, [parent.id(), child.id(), last.id()]);
    for id in ids {
        assert!(manager.has_transaction(&id, TransactionQuery::TransactionsOnly));
        assert!(!manager.has_transaction(&id, TransactionQuery::OrphansOnly));
    }
    assert_eq!(manager.counters.snapshot().low_priority_tx_counts, 3);
}

#[test]
fn rejected_batch_parent_cannot_supply_an_input_until_later_admission() {
    let (manager, consensus, parent, child) = fixture();
    consensus.set_palw_market_carrier_refusal(parent.id(), Some("not eligible at this tip".into()));
    let results = manager.validate_and_insert_transaction_batch(
        &consensus,
        vec![child.clone(), parent.clone()],
        Priority::Low,
        Orphan::Allowed,
        RbfPolicy::Allowed,
    );
    assert!(matches!(results.as_slice(), [Err(MiningManagerError::MempoolError(_))]));
    assert!(!manager.has_transaction(&parent.id(), TransactionQuery::All));
    assert!(manager.has_transaction(&child.id(), TransactionQuery::OrphansOnly));
    consensus.set_palw_market_carrier_refusal(parent.id(), None);
    assert_eq!(submit(&manager, &consensus, &parent).accepted, [Arc::new(parent), Arc::new(child)]);
}

#[test]
fn single_admission_discards_old_verdict_on_arrival_or_replacement_and_bounds_retries() {
    for change in [Change::Arrive, Change::Replace, Change::ReplaceAgain] {
        let (manager, native, parent, child) = fixture();
        if !matches!(change, Change::Arrive) {
            submit(&manager, &native, &parent);
        }
        let probe = Probe { pool: &manager, native: &native, parent: &parent, child: child.id(), change, calls: AtomicUsize::new(0) };
        let result =
            manager.validate_and_insert_transaction(&probe, child.clone(), Priority::Low, Orphan::Allowed, RbfPolicy::Allowed);
        assert_eq!(probe.calls.load(Ordering::SeqCst), 2);
        if matches!(change, Change::ReplaceAgain) {
            assert!(matches!(result, Err(MiningManagerError::LocalSubmissionWithheld(_))));
            assert!(!manager.has_transaction(&child.id(), TransactionQuery::All));
            assert_eq!(manager.counters.snapshot().low_priority_tx_counts, 0);
        } else {
            assert_eq!(result.unwrap().accepted, [Arc::new(child.clone())]);
            assert!(!manager.has_transaction(&child.id(), TransactionQuery::OrphansOnly));
            assert_eq!(manager.counters.snapshot().low_priority_tx_counts, 1);
        }
    }
}

#[test]
fn parent_loss_during_single_admission_or_promotion_restores_the_missing_input() {
    for promote in [false, true] {
        let (manager, native, parent, child) = fixture();
        let probe = Probe {
            pool: &manager,
            native: &native,
            parent: &parent,
            child: child.id(),
            change: Change::Leave,
            calls: AtomicUsize::new(0),
        };
        let admit_child = |consensus: &dyn ConsensusApi| {
            manager
                .validate_and_insert_transaction(consensus, child.clone(), Priority::Low, Orphan::Allowed, RbfPolicy::Allowed)
                .unwrap()
        };
        if promote {
            assert!(admit_child(&native).accepted.is_empty());
            submit(&manager, &probe, &parent);
        } else {
            submit(&manager, &native, &parent);
            assert!(admit_child(&probe).accepted.is_empty());
        }
        assert_eq!(probe.calls.load(Ordering::SeqCst), 2);
        assert!(!manager.has_transaction(&child.id(), TransactionQuery::TransactionsOnly));
        let waiting = manager.get_transaction(&child.id(), TransactionQuery::OrphansOnly).unwrap();
        assert_eq!(waiting.entries, [None]);
        assert_eq!(waiting.calculated_fee, None);
        assert_eq!(manager.counters.snapshot().low_priority_tx_counts, 0);
        let accepted = submit(&manager, &native, &parent).accepted;
        assert_eq!(accepted, [Arc::new(parent), Arc::new(child)]);
        assert_eq!(manager.counters.snapshot().low_priority_tx_counts, 1);
    }
}

#[test]
fn promotion_rebuilds_even_inputs_that_were_already_known_when_orphaned() {
    use kaspa_txscript::test_helpers::create_transaction_with_change;

    let (manager, consensus, parent, _) = fixture();
    let deposit = Transaction::new(
        TX_VERSION,
        vec![],
        vec![TransactionOutput::new(30 * SOMPI_PER_KASPA, op_true_script().0)],
        0,
        SUBNETWORK_ID_NATIVE,
        0,
        vec![],
    );
    consensus.add_transaction(deposit.clone(), 2);
    let child = create_transaction_with_change([&deposit, &parent].into_iter(), vec![0], None, 100_000);
    let initial = manager
        .validate_and_insert_transaction(&consensus, child.clone(), Priority::Low, Orphan::Allowed, RbfPolicy::Allowed)
        .unwrap();
    assert!(initial.accepted.is_empty());
    let orphan = manager.get_transaction(&child.id(), TransactionQuery::OrphansOnly).unwrap();
    assert!(orphan.entries[0].is_some() && orphan.entries[1].is_none());

    // The other input is spent on the selected ledger before the pool
    // parent arrives. The original orphan's entry is no longer evidence.
    consensus.add_transaction(create_transaction(&deposit, 200_000), 3);
    let arrivals = submit(&manager, &consensus, &parent);
    assert_eq!(arrivals.accepted, [Arc::new(parent)]);
    assert!(!manager.has_transaction(&child.id(), TransactionQuery::TransactionsOnly));
    let waiting = manager.get_transaction(&child.id(), TransactionQuery::OrphansOnly).unwrap();
    assert!(waiting.entries[0].is_none() && waiting.entries[1].is_some());
    assert_eq!(waiting.calculated_fee, None);
    assert_eq!(manager.counters.snapshot().low_priority_tx_counts, 0);
}

#[test]
fn batch_refreshes_on_ledger_change_even_if_the_parent_witness_stays_put() {
    let (manager, native, parent, child) = fixture();
    submit(&manager, &native, &parent);
    let probe = Probe {
        pool: &manager,
        native: &native,
        parent: &parent,
        child: child.id(),
        change: Change::LedgerChanged,
        calls: AtomicUsize::new(0),
    };
    let results =
        manager.validate_and_insert_transaction_batch(&probe, vec![child.clone()], Priority::Low, Orphan::Allowed, RbfPolicy::Allowed);
    assert_eq!(probe.calls.load(Ordering::SeqCst), 2);
    assert!(matches!(results.as_slice(), [Ok(tx)] if tx.id() == child.id()));
    assert_eq!(manager.counters.snapshot().low_priority_tx_counts, 1);
}

#[test]
fn parent_confirmation_uses_the_ledger_entry_and_loss_of_a_publication_never_downgrades() {
    for change in [Change::Confirm, Change::LedgerUnavailable] {
        let (manager, native, parent, child) = fixture();
        submit(&manager, &native, &parent);
        let probe = Probe { pool: &manager, native: &native, parent: &parent, child: child.id(), change, calls: AtomicUsize::new(0) };
        let result =
            manager.validate_and_insert_transaction(&probe, child.clone(), Priority::High, Orphan::Forbidden, RbfPolicy::Forbidden);
        if matches!(change, Change::LedgerUnavailable) {
            assert!(matches!(result, Err(MiningManagerError::LocalSubmissionWithheld(_))));
            assert!(!manager.has_transaction(&child.id(), TransactionQuery::All));
            assert_eq!(probe.calls.load(Ordering::SeqCst), 1);
        } else {
            assert_eq!(result.unwrap().accepted.len(), 1);
            assert_eq!(probe.calls.load(Ordering::SeqCst), 2);
            let row = manager.get_transaction(&child.id(), TransactionQuery::TransactionsOnly).unwrap();
            assert_eq!(row.entries[0].as_ref().unwrap().block_daa_score, 17);
        }
    }
}

#[test]
fn refreshed_inputs_do_not_replace_local_authority() {
    let (manager, native, parent, child) = fixture();
    let probe = Probe {
        pool: &manager,
        native: &native,
        parent: &parent,
        child: child.id(),
        change: Change::Arrive,
        calls: AtomicUsize::new(0),
    };
    let calls = AtomicUsize::new(0);
    let guard: LocalTransactionSubmissionGuard = Box::new(move |_| {
        if calls.fetch_add(1, Ordering::SeqCst) == 2 {
            return Err("duty changed during refresh".into());
        }
        Ok(Box::new(|_| Ok(())))
    });
    let result = manager.validate_and_insert_mutable_transaction_guarded(
        &probe,
        MutableTransaction::from_tx(child.clone()),
        Priority::High,
        Orphan::Forbidden,
        RbfPolicy::Forbidden,
        Some(&guard),
        None,
    );
    assert!(matches!(result, Err(MiningManagerError::LocalSubmissionWithheld(reason)) if reason == "duty changed during refresh"));
    assert_eq!(probe.calls.load(Ordering::SeqCst), 2);
    assert!(!manager.has_transaction(&child.id(), TransactionQuery::All));
}

#[test]
fn missing_parent_output_in_the_same_batch_is_not_a_waiting_child() {
    let (manager, native, parent, mut child) = fixture();
    child.inputs[0].previous_outpoint.index = parent.outputs.len() as u32;
    child.finalize();
    let results = manager.validate_and_insert_transaction_batch(
        &native,
        vec![child.clone(), parent.clone()],
        Priority::Low,
        Orphan::Allowed,
        RbfPolicy::Allowed,
    );
    assert!(matches!(results.as_slice(), [Ok(row), Err(MiningManagerError::MempoolError(RuleError::RejectNonStandard(id, _)))]
        if row.id() == parent.id() && *id == child.id()));
    assert!(!manager.has_transaction(&child.id(), TransactionQuery::All));
}
