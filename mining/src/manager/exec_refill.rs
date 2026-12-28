//! Per-attempt hint for a nonce chain split by selector refill. An earlier
//! batch cannot foresee the child. Two phase-bound orders must share a
//! signed period in the same fold. Rebuild once without early deferral,
//! leaving full selection, fees, validation and the final EXEC filter intact.
use kaspa_consensus_core::{Hash64, hashing};
use kaspa_consensus_core::{
    palw_state_v2::moe3_order::provisional::{TemplateNonce, template_nonce_period_hint},
    tx::{Transaction, TransactionId},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct SplitOrders {
    held: BTreeSet<(TemplateNonce, u64)>,
    children: BTreeMap<TransactionId, Hash64>,
}

impl SplitOrders {
    // Only the factory's exact local repeats reach this hook. The producer's
    // two cache pages bound the first set; selected mass bounds the
    // second. Neither transactions nor credentials are retained.
    pub(super) fn deferred(&mut self, tx: &Transaction) {
        if let Some((key, Some(period))) = template_nonce_period_hint(tx) {
            self.held.insert((key, period));
        }
    }

    pub(super) fn kept_on_refill(&mut self, tx: &Transaction) {
        if self.held.is_empty() {
            return;
        }
        let Some((key, period)) = template_nonce_period_hint(tx) else { return };
        let Some(previous) = key.previous() else { return };
        // A parent from another auction or across the continuous cutover
        // cannot advance this child's nonce. POSITION has no signed period:
        // check the bounded key range without guessing the active phase.
        let needs_parent = match period {
            Some(period) => self.held.contains(&(previous, period)),
            None => self.held.range((previous, 0)..=(previous, u64::MAX)).next().is_some(),
        };
        if needs_parent {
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
        action(nonce, key, Side::Limit { buy: false, period: 0, tick: 1, lots: 1, max_fee: 1, expires_ms: 10000, nonce })
    }

    fn limit(nonce: u64, key: u8, period: u64) -> Transaction {
        action(nonce, key, Side::Limit { buy: false, period, tick: 1, lots: 1, max_fee: 1, expires_ms: u64::MAX, nonce })
    }

    fn action(input_id: u64, key: u8, side: Side) -> Transaction {
        let mut script = vec![];
        for len in [MLDSA87_SIGNATURE_LEN + 1, MLDSA87_PUBKEY_LEN] {
            script.extend([0x4d, len as u8, (len >> 8) as u8]);
            script.resize(script.len() + len, key);
        }
        let h = Hash64::from_u64_word;
        let input = TransactionInput::new(TransactionOutpoint::new(h(input_id), 0), script, 0, 1);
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
    fn mismatched_auction_rounds_or_phases_do_not_rebuild_a_refill() {
        use kaspa_consensus_core::palw_model_market_v1::moe3::auction::listing::ROUNDS;
        use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::{CONTINUOUS, ROUND_BASE};
        let last = ROUND_BASE + u64::from(ROUNDS) - 1;
        let target = Hash64::from_u64_word(27);
        for (held, period) in [(0, 1), (last - 1, last), (last, CONTINUOUS), (CONTINUOUS, last)] {
            let mut split = SplitOrders::default();
            split.deferred(&limit(4, 1, held));
            let child = limit(5, 1, period);
            split.kept_on_refill(&child);
            assert!(!split.retry(&[child], false, 1, 5));
            if period == last {
                for side in [
                    Side::Cancel { period, target, nonce: 5 },
                    Side::Replace { target, buy: false, period, tick: 1, lots: 1, max_fee: 1, expires_ms: u64::MAX, nonce: 5 },
                ] {
                    let op = action(8, 1, side);
                    split.kept_on_refill(&op);
                    assert!(!split.retry(std::slice::from_ref(&op), false, 1, 5));
                    let mut matching = SplitOrders::default();
                    matching.deferred(&limit(4, 1, period));
                    matching.kept_on_refill(&op);
                    assert!(matching.retry(&[op], false, 1, 5));
                }
            }
        }
    }

    #[test]
    fn competing_phases_do_not_overwrite_each_other_or_block_position_dependencies() {
        use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::{CONTINUOUS, ROUND_BASE};
        for periods in [[ROUND_BASE, CONTINUOUS], [CONTINUOUS, ROUND_BASE]] {
            let mut split = SplitOrders::default();
            for period in periods {
                // Independent inputs, same signer and nonce.
                split.deferred(&action(
                    period,
                    1,
                    Side::Limit { buy: false, period, tick: 1, lots: 1, max_fee: 1, expires_ms: u64::MAX, nonce: 4 },
                ));
            }
            for period in periods {
                let child = limit(5, 1, period);
                split.kept_on_refill(&child);
                assert!(split.retry(&[child], false, 1, 5));
            }
            let cancel = action(6, 1, Side::Cancel { period: CONTINUOUS, target: Hash64::from_u64_word(8), nonce: 5 });
            split.kept_on_refill(&cancel);
            assert!(!split.retry(&[cancel], false, 1, 5));
            for key in [1, 2] {
                let transfer = action(7, key, Side::Transfer { recipient: Hash64::from_u64_word(10), atoms: 1, nonce: 5 });
                split.kept_on_refill(&transfer);
                assert_eq!(split.retry(&[transfer], false, 1, 5), key == 1);
            }
        }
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
