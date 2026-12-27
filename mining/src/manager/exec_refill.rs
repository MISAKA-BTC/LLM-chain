//! Per-attempt hint for a nonce chain split by selector refill. An earlier
//! batch cannot foresee the child. Rebuild once without early deferral,
//! leaving full selection, fees, validation and the final EXEC filter intact.
use kaspa_consensus_core::{Hash64, hashing};
use kaspa_consensus_core::{
    palw_state_v2::moe3_order::provisional::{TemplateNonce, template_nonce_hint},
    tx::{Transaction, TransactionId},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct SplitOrders {
    held: BTreeSet<TemplateNonce>,
    children: BTreeMap<TransactionId, Hash64>,
}

impl SplitOrders {
    // Only the factory's exact local repeats reach this hook. The producer's
    // two cache pages bound the first set; selected mass bounds the
    // second. Neither transactions nor credentials are retained.
    pub(super) fn deferred(&mut self, tx: &Transaction) {
        if let Some(key) = template_nonce_hint(tx) {
            self.held.insert(key);
        }
    }

    pub(super) fn kept_on_refill(&mut self, tx: &Transaction) {
        if !self.held.is_empty() && template_nonce_hint(tx).and_then(TemplateNonce::previous).is_some_and(|k| self.held.contains(&k)) {
            self.children.insert(tx.id(), hashing::tx::hash(tx));
        }
    }

    pub(super) fn retry(&self, body: &[Transaction], already_rebuilt: bool, attempt: u64, maximum: u64) -> bool {
        // Never switch to the infallible selector merely to recover a hold.
        !already_rebuilt
            && attempt.saturating_add(1) < maximum
            && !self.children.is_empty()
            && body.iter().any(|tx| self.children.get(&tx.id()).is_some_and(|signed| *signed == hashing::tx::hash(tx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN},
        palw_state_v2::moe3_order::{Order, Side},
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{TransactionInput, TransactionOutpoint},
    };

    fn order(nonce: u64, key: u8) -> Transaction {
        let mut script = vec![];
        for len in [MLDSA87_SIGNATURE_LEN + 1, MLDSA87_PUBKEY_LEN] {
            script.extend([0x4d, len as u8, (len >> 8) as u8]);
            script.resize(script.len() + len, key);
        }
        let h = Hash64::from_u64_word;
        let input = TransactionInput::new(TransactionOutpoint::new(h(nonce), 0), script, 0, 1);
        let side = Side::Limit { buy: false, period: 0, tick: 1, lots: 1, max_fee: 1, expires_ms: 10000, nonce };
        let payload = Order { genesis: h(1), model: h(2), bond: None, deadline: 100, side }.payload();
        Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
    }

    #[test]
    fn only_an_actual_exec_hold_can_trigger_one_unfiltered_selection_with_the_original_deadline() {
        use super::super::{ExecRefill, MiningCounters, MiningManager, MiningSelectorFactory, TemplateTransactionSelectorFactory};
        use std::{
            sync::Arc,
            time::{Duration, Instant},
        };
        let manager = MiningManager::new(1_000, false, 500_000, Some(u64::MAX), Arc::new(MiningCounters::default()));
        let parent = order(8, 1);
        let body = [order(9, 1)];
        let tip = Hash64::from_u64_word(12);
        let end = Instant::now() + Duration::from_secs(1);
        let refill = ExecRefill { deadline: end, deferred: Default::default(), select: &|_, _| BTreeSet::from([parent.id()]) };
        let mut factory = MiningSelectorFactory {
            manager: &manager,
            exec_refill: Some(&refill),
            scanned_elected_keys: Default::default(),
            split_orders: Default::default(),
            rebuild_orders: false,
        };
        let initial = std::slice::from_ref(&parent);
        assert!(factory.deferred_exec_limits(tip, initial).contains(&parent.id()));
        factory.note_exec_refill_kept(&body[0]);
        assert!(!factory.split_orders.borrow().retry(&body, false, 1, 5));
        factory.note_exec_held_order(&parent);
        factory.note_exec_refill_kept(&body[0]);
        assert!(refill.deferred.get());
        assert!(factory.split_orders.borrow().retry(&body, false, 1, 5));

        factory.rebuild_orders = true;
        assert!(factory.deferred_exec_limits(tip, initial).is_empty());
        assert_eq!(factory.realtime_exec_deadline(), Some(end));
        factory.exec_refill = None;
        factory.rebuild_orders = false;
        assert!(factory.deferred_exec_limits(tip, initial).is_empty());
        assert_eq!(factory.realtime_exec_deadline(), None);
    }

    #[test]
    fn split_nonce_only_reselects_a_live_refill_child_once_inside_standard_attempts() {
        let mut split = SplitOrders::default();
        let child = order(5, 1);
        let body = std::slice::from_ref(&child);
        split.kept_on_refill(&child);
        split.deferred(&order(4, 1));
        assert!(!split.retry(body, false, 1, 5));
        for unrelated in [order(5, 2), order(6, 1), order(0, 1)] {
            split.kept_on_refill(&unrelated);
            assert!(!split.retry(&[unrelated], false, 1, 5));
        }
        split.kept_on_refill(&child);
        assert!(!split.retry(&[], false, 1, 5));
        let other_witness = order(5, 2);
        assert_eq!(other_witness.id(), child.id());
        assert!(!split.retry(&[other_witness], false, 1, 5));
        assert!(split.retry(body, false, 1, 5));
        assert!(!split.retry(body, true, 2, 5));
        assert!(!split.retry(body, false, 4, 5));
        assert!(!split.retry(body, false, u64::MAX, u64::MAX));
    }
}
