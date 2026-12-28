//! Per-attempt hints for orders split by selector refill. A later batch
//! may require a parent that the local repeat filter has already held.
//! On the first recovery attempt, leave room for the child by continuing
//! to refill unrelated repeats. Never splice rows into a validated body.
use crate::block_template::errors::BuilderResult;
use kaspa_consensus_core::{Hash64, hashing};
use kaspa_consensus_core::{
    palw_state_v2::moe3_order::provisional::{TemplateNonce, template_nonce_period_hint},
    tx::{Transaction, TransactionId},
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

// Every attempt shares the original producer cutoff, including the retry
// decision made after a template has already passed validation.
type Check<'a> = &'a dyn Fn() -> BuilderResult<()>;

// The producer caches two pages of up to 4096 repeats. Bound *additional*
// input references independently of per-transaction fan-in. Exhaustion only
// restores the original unfiltered retry; it never authorizes a hold.
const MAX_INPUT_HINTS: usize = 2 * 4096;

type Predecessor = (TemplateNonce, Option<u64>);

struct Parent {
    position: usize,
    signed: Hash64,
    previous: Option<Predecessor>,
    inputs: Vec<TransactionId>,
}

#[derive(Default)]
pub(super) struct SplitOrders {
    held: BTreeMap<Predecessor, VecDeque<(usize, TransactionId)>>,
    parents: BTreeMap<TransactionId, Parent>,
    input_count: usize,
    nonce_children: BTreeMap<TransactionId, (Hash64, usize)>,
}

// Only the normal producer filter can hold an exact recent signed repeat.
// This allowlist can narrow that filter, never add to it.
#[derive(Default)]
pub(super) struct Recovery {
    known: BTreeMap<TransactionId, Hash64>,
    independent: BTreeSet<TransactionId>,
}

impl Recovery {
    pub(super) fn unfiltered(&self) -> bool {
        self.independent.is_empty()
    }

    pub(super) fn narrow_checked(
        &self,
        batch: &[Transaction],
        holds: BTreeSet<TransactionId>,
        check: Check<'_>,
    ) -> BuilderResult<BTreeSet<TransactionId>> {
        check()?;
        let mut mixed = false;
        let mut any = false;
        for id in &holds {
            check()?;
            if self.independent.contains(id) {
                any = true;
            } else {
                mixed = true;
            }
            if mixed && any {
                break;
            }
        }
        if !any {
            check()?;
            return Ok(BTreeSet::new());
        }

        // The fresh selector may order B before A on the first attempt
        // and A before B on recovery. Restoring B now makes A a possible
        // predecessor, even in the initial batch (no refill notification).
        // Follow links from the newly restored rows in this batch's order.
        let mut current = SplitOrders::default();
        let mut restored = Vec::new();
        let mut seen = BTreeSet::new();
        for tx in batch {
            check()?;
            let id = tx.id();
            if !holds.contains(&id) {
                continue;
            }
            let signed = hashing::tx::hash(tx);
            if self.known.get(&id) != Some(&signed) || !seen.insert(id) {
                // No unique graph for a new repeat, duplicate or changed witness.
                check()?;
                return Ok(BTreeSet::new());
            }
            if mixed {
                if self.independent.contains(&id) {
                    current.record_parent(tx, signed, check)?;
                } else {
                    // This exact signed row is already in hand. Preserve
                    // its cutoff directly, without hashing it twice more.
                    restored.push((tx, Some(current.parents.len())));
                }
            }
        }
        let narrowed = if seen.len() != holds.len() {
            BTreeSet::new()
        } else if mixed {
            current.remaining_after(restored, check)?
        } else {
            holds
        };
        check()?;
        Ok(narrowed)
    }
}

impl SplitOrders {
    // Only actual holds reach this hook. Retain no transactions or credentials.
    pub(super) fn deferred_checked(&mut self, tx: &Transaction, check: Check<'_>) -> BuilderResult<()> {
        check()?;
        self.record_parent(tx, hashing::tx::hash(tx), check)
    }

    fn record_parent(&mut self, tx: &Transaction, signed: Hash64, check: Check<'_>) -> BuilderResult<()> {
        let input_count = self.input_count.saturating_add(tx.inputs.len());
        let mut inputs = Vec::new();
        if input_count <= MAX_INPUT_HINTS {
            inputs.reserve_exact(tx.inputs.len());
            for input in &tx.inputs {
                check()?;
                inputs.push(input.previous_outpoint.transaction_id);
            }
        }
        let hint = template_nonce_period_hint(tx);
        // Stage the complete row before adding either index.
        check()?;
        let position = self.parents.len();
        let edge = match hint {
            Some((key, Some(period))) => {
                // POSITION has no signed period. Keep a separate cursor so
                // it can match all earlier alternatives without rescanning.
                for phase in [Some(period), None] {
                    self.held.entry((key, phase)).or_default().push_back((position, tx.id()));
                }
                key.previous().map(|prev| (prev, Some(period)))
            }
            _ => None,
        };
        self.input_count = input_count;
        if self.parents.insert(tx.id(), Parent { position, signed, previous: edge, inputs }).is_some() {
            // Repeated IDs across batches have no unique dependency graph.
            self.input_count = MAX_INPUT_HINTS + 1;
        }
        Ok(())
    }

    pub(super) fn kept_on_refill(&mut self, tx: &Transaction) {
        if self.parents.is_empty() {
            return;
        }
        let Some((key, period)) = template_nonce_period_hint(tx) else { return };
        let Some(previous) = key.previous() else { return };
        if self.held.contains_key(&(previous, period)) {
            // Only earlier limits can advance this row's nonce. A different
            // chain may cause recovery after still more limits were held.
            self.nonce_children.insert(tx.id(), (hashing::tx::hash(tx), self.parents.len()));
        }
    }

    fn nonce_cutoff(&self, tx: &Transaction) -> Option<usize> {
        let &(signed, before) = self.nonce_children.get(&tx.id())?;
        (signed == hashing::tx::hash(tx)).then_some(before)
    }

    fn retry_checked(
        &self,
        body: &[Transaction],
        already_rebuilt: bool,
        attempt: u64,
        maximum: u64,
        check: Check<'_>,
    ) -> BuilderResult<bool> {
        // Never switch to the infallible selector merely to recover a hold.
        // Inputs can reference either direction in the selector. The child
        // may even have survived the initial batch, before the first hold.
        check()?;
        if already_rebuilt || attempt.saturating_add(1) >= maximum || self.parents.is_empty() {
            return Ok(false);
        }
        for tx in body {
            check()?;
            if self.nonce_cutoff(tx).is_some() {
                return Ok(true);
            }
            for input in &tx.inputs {
                check()?;
                if self.parents.contains_key(&input.previous_outpoint.transaction_id) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    fn take_earlier(
        &mut self,
        edge: Predecessor,
        before: usize,
        needed: &mut Vec<TransactionId>,
        check: Check<'_>,
    ) -> BuilderResult<()> {
        // Consume the earliest alternative first without a full reversal pass.
        if let Some(rows) = self.held.get_mut(&edge) {
            while let Some(&(position, id)) = rows.front() {
                if position >= before {
                    break;
                }
                check()?;
                rows.pop_front();
                needed.push(id);
            }
        }
        Ok(())
    }

    pub(super) fn next_recovery_checked(
        self,
        body: &[Transaction],
        prior: Option<&Recovery>,
        attempt: u64,
        maximum: u64,
        check: Check<'_>,
    ) -> BuilderResult<Option<Recovery>> {
        let next = if !self.retry_checked(body, prior.is_some_and(Recovery::unfiltered), attempt, maximum, check)? {
            None
        } else if prior.is_some() || attempt.saturating_add(2) >= maximum {
            // Reserve a final standard unfiltered attempt for new children.
            Some(Recovery::default())
        } else {
            Some(self.recovery_checked(body, check)?)
        };
        check()?;
        Ok(next)
    }

    fn recovery_checked(self, body: &[Transaction], check: Check<'_>) -> BuilderResult<Recovery> {
        if self.input_count > MAX_INPUT_HINTS {
            return Ok(Recovery::default());
        }
        let mut known = BTreeMap::new();
        for (&id, parent) in &self.parents {
            check()?;
            known.insert(id, parent.signed);
        }
        let independent = self.remaining_after(body.iter().map(|tx| (tx, None)), check)?;
        Ok(Recovery { known, independent })
    }

    // A live batch provides the exact cutoff. A reconstructed body must
    // instead match the signed row seen by the original refill callback.
    fn remaining_after<'a>(
        mut self,
        body: impl IntoIterator<Item = (&'a Transaction, Option<usize>)>,
        check: Check<'_>,
    ) -> BuilderResult<BTreeSet<TransactionId>> {
        if self.input_count > MAX_INPUT_HINTS {
            return Ok(BTreeSet::new());
        }
        let mut needed = Vec::new();
        for (tx, cutoff) in body {
            check()?;
            for input in &tx.inputs {
                check()?;
                let id = input.previous_outpoint.transaction_id;
                if self.parents.contains_key(&id) {
                    needed.push(id);
                }
            }
            let Some(before) = cutoff.or_else(|| self.nonce_cutoff(tx)) else { continue };
            let Some((key, period)) = template_nonce_period_hint(tx) else { continue };
            let Some(previous) = key.previous() else { continue };
            self.take_earlier((previous, period), before, &mut needed, check)?;
        }
        // The same parent may be needed through both edges, and several
        // competing orders may share a nonce. Expand each row at most once.
        while let Some(id) = needed.pop() {
            check()?;
            let Some(parent) = self.parents.remove(&id) else { continue };
            for input in parent.inputs {
                check()?;
                needed.push(input);
            }
            if let Some(edge) = parent.previous {
                self.take_earlier(edge, parent.position, &mut needed, check)?;
            }
        }
        let mut remaining = BTreeSet::new();
        for id in self.parents.into_keys() {
            check()?;
            remaining.insert(id);
        }
        Ok(remaining)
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

    use super::super::{BlockRuleError, BuilderError};

    impl SplitOrders {
        fn deferred(&mut self, tx: &Transaction) {
            self.deferred_checked(tx, &|| Ok(())).unwrap();
        }

        fn retry(&self, body: &[Transaction], rebuilt: bool, attempt: u64, maximum: u64) -> bool {
            self.retry_checked(body, rebuilt, attempt, maximum, &|| Ok(())).unwrap()
        }

        fn next_recovery(self, body: &[Transaction], prior: Option<&Recovery>, attempt: u64, maximum: u64) -> Option<Recovery> {
            self.next_recovery_checked(body, prior, attempt, maximum, &|| Ok(())).unwrap()
        }

        fn recovery(self, body: &[Transaction]) -> Recovery {
            self.recovery_checked(body, &|| Ok(())).unwrap()
        }
    }

    impl Recovery {
        fn narrow(&self, batch: &[Transaction], holds: &mut BTreeSet<TransactionId>) {
            *holds = self.narrow_checked(batch, std::mem::take(holds), &|| Ok(())).unwrap();
        }
    }

    // A deterministic clock hits each checkpoint, including the last one.
    // Normal empty results and terminal unfiltered retries are successes.
    fn every_cut<T>(run: impl Fn(Check<'_>) -> BuilderResult<T>) -> T {
        let n = std::cell::Cell::new(0usize);
        let complete = run(&|| {
            n.set(n.get() + 1);
            Ok(())
        })
        .unwrap();
        assert!(n.get() > 0);
        for stop in 1..=n.get() {
            let calls = std::cell::Cell::new(0usize);
            let outcome = run(&|| {
                calls.set(calls.get() + 1);
                if calls.get() >= stop {
                    return Err(BlockRuleError::LocalExecTemplateExpired.into());
                }
                Ok(())
            });
            assert!(matches!(outcome, Err(BuilderError::ConsensusError(BlockRuleError::LocalExecTemplateExpired))));
            assert_eq!(calls.get(), stop);
        }
        complete
    }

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
    fn expiry_never_publishes_a_partial_refill_or_turns_a_retry_into_no_retry() {
        let first = order(1, 1);
        let second = order(2, 1);
        let parent = order(3, 1);
        let unrelated = limit(2, 1, 1);
        let child = order(4, 1);
        let body = std::slice::from_ref(&child);
        let batch = [first, second, parent, unrelated];
        let select = |check: Check<'_>| -> BuilderResult<SplitOrders> {
            let mut split = SplitOrders::default();
            for i in [2, 0, 1, 3] {
                split.deferred_checked(&batch[i], check)?;
            }
            split.kept_on_refill(&child);
            Ok(split)
        };
        let repair = every_cut(|check| select(check)?.next_recovery_checked(body, None, 1, 5, check)).unwrap();
        assert_eq!(repair.independent.len(), 3);
        let held = BTreeSet::from(batch.each_ref().map(Transaction::id));
        let result = every_cut(|check| repair.narrow_checked(&batch, held.clone(), check));
        assert_eq!(result, BTreeSet::from([batch[3].id()]));
        assert!(every_cut(|check| select(check)?.next_recovery_checked(&[], None, 1, 5, check)).is_none());
        assert!(every_cut(|check| select(check)?.next_recovery_checked(body, None, 3, 5, check)).unwrap().unfiltered());
    }

    #[test]
    fn expired_inputs_leave_no_partial_parent_and_recovery_still_follows_cross_batch_dependencies() {
        let parent = order(8, 1);
        let mut child = order(11, 3);
        child.inputs[0].previous_outpoint.transaction_id = parent.id();
        child.finalize();
        let separate = limit(7, 1, 1);
        every_cut(|check| {
            let mut split = SplitOrders::default();
            if let Err(e) = split.deferred_checked(&parent, check) {
                assert!(split.parents.is_empty() && split.held.is_empty() && split.input_count == 0);
                return Err(e);
            }
            split.deferred_checked(&separate, check)?;
            let repair = split.next_recovery_checked(std::slice::from_ref(&child), None, 1, 5, check)?.unwrap();
            assert_eq!(repair.independent, BTreeSet::from([separate.id()]));
            Ok(())
        });
    }

    #[test]
    fn only_an_actual_exec_hold_triggers_recovery_with_the_original_deadline() {
        use super::super::{ExecRefill, MiningCounters, MiningManager, MiningSelectorFactory, TemplateTransactionSelectorFactory};
        use std::{
            sync::Arc,
            time::{Duration, Instant},
        };
        let manager = MiningManager::new(1_000, false, 500_000, Some(u64::MAX), Arc::new(MiningCounters::default()));
        let parent = order(8, 1);
        let body = [order(9, 1)];
        let tip = Hash64::from_u64_word(12);
        let end = Instant::now() + Duration::from_secs(10);
        let unrelated = order(10, 2);
        let filter = |selected: Hash64, txs: &[Transaction]| -> BTreeSet<TransactionId> {
            txs.iter()
                .filter(|tx| selected == tip && (tx.id() == parent.id() || tx.id() == unrelated.id()))
                .map(Transaction::id)
                .collect()
        };
        let refill = ExecRefill { deadline: end, deferred: Default::default(), select: &filter };
        let mut factory = MiningSelectorFactory {
            exec_tx: true,
            manager: &manager,
            exec_refill: Some(&refill),
            scanned_elected_keys: Default::default(),
            split_orders: Default::default(),
            recovery: None,
        };
        let initial = std::slice::from_ref(&parent);
        assert!(factory.deferred_exec_limits(tip, initial).contains(&parent.id()));
        factory.note_exec_refill_kept(&body[0]);
        assert!(!factory.split_orders.borrow().retry(&body, false, 1, 5));
        factory.note_exec_held_order(&parent);
        factory.note_exec_held_order(&unrelated);
        factory.note_exec_refill_kept(&body[0]);
        assert!(refill.deferred.get());
        assert!(factory.split_orders.borrow().retry(&body, false, 1, 5));

        factory.recovery = Some(factory.split_orders.take().recovery(&body));
        assert!(factory.deferred_exec_limits(tip, initial).is_empty());
        let candidates = [parent.clone(), unrelated.clone()];
        assert_eq!(factory.deferred_exec_limits(tip, &candidates), BTreeSet::from([unrelated.id()]));
        assert!(factory.deferred_exec_limits(Hash64::from_u64_word(77), &candidates).is_empty());
        assert_eq!(factory.realtime_exec_deadline(), Some(end));
        let expired = ExecRefill { deadline: Instant::now(), deferred: Default::default(), select: &|_, _| panic!("late selection") };
        factory.exec_refill = Some(&expired);
        assert!(factory.deferred_exec_limits(tip, &candidates).is_empty());
        factory.note_exec_held_order(&parent);
        assert!(!expired.deferred.get());
        assert!(factory.split_orders.borrow().parents.is_empty());
        factory.exec_refill = None;
        factory.recovery = None;
        assert!(factory.deferred_exec_limits(tip, initial).is_empty());
        assert_eq!(factory.realtime_exec_deadline(), None);
        assert!(factory.is_exec_tx_template());
        factory.exec_tx = false;
        assert!(!factory.is_exec_tx_template());
    }

    #[test]
    fn recovery_releases_unrelated_repeat_capacity_but_keeps_all_matching_ancestors() {
        let first = limit(2, 1, 4);
        let left = limit(3, 1, 4);
        let right = action(30, 1, Side::Limit { buy: false, period: 4, tick: 2, lots: 1, max_fee: 1, expires_ms: 10000, nonce: 3 });
        let unrelated = limit(7, 2, 4);
        let other_period = limit(3, 1, 5);
        let child = limit(4, 1, 4);
        let orders = [first, left, right, unrelated, other_period];
        let mut split = SplitOrders::default();
        for tx in &orders {
            split.deferred(tx);
        }
        split.kept_on_refill(&child);
        assert!(split.retry(std::slice::from_ref(&child), false, 1, 5));
        let repair = split.recovery(&[child]);
        let ids = orders.each_ref().map(Transaction::id);
        let mut holds = BTreeSet::from(ids);
        repair.narrow(&orders, &mut holds);
        assert_eq!(holds, BTreeSet::from([ids[3], ids[4]]));
        let other_witness = limit(7, 3, 4);
        assert_eq!(other_witness.id(), ids[3]);
        repair.narrow(&[other_witness, orders[4].clone()], &mut holds);
        assert!(holds.is_empty());
    }

    #[test]
    fn position_recovery_covers_each_period_and_follows_both_kinds_of_input_edges() {
        let first = limit(6, 2, 1);
        let mut middle = limit(3, 1, 7);
        middle.inputs[0].previous_outpoint.transaction_id = first.id();
        middle.finalize();
        let alternative = limit(3, 1, 8);
        let unrelated = limit(10, 2, 1);
        let transfer = action(4, 1, Side::Transfer { recipient: Hash64::from_u64_word(10), atoms: 1, nonce: 4 });
        let mut by_input = order(5, 4);
        by_input.inputs[0].previous_outpoint.transaction_id = middle.id();
        by_input.finalize();
        let orders = [first, middle, alternative, unrelated];
        for (child, expected) in [(transfer, vec![3]), (by_input, vec![2, 3])] {
            let mut split = SplitOrders::default();
            for tx in &orders {
                split.deferred(tx);
            }
            split.kept_on_refill(&child);
            assert!(split.retry(std::slice::from_ref(&child), false, 1, 5));
            let repair = split.recovery(&[child]);
            let mut holds = BTreeSet::from(orders.each_ref().map(Transaction::id));
            repair.narrow(&orders, &mut holds);
            assert_eq!(holds, expected.into_iter().map(|i: usize| orders[i].id()).collect::<BTreeSet<_>>());
        }
    }

    #[test]
    fn a_split_chain_does_not_restore_nonce_predecessors_held_after_their_children() {
        let original = order(12, 2);
        let child = order(4, 1);
        let parent = order(3, 1);
        let grandparent = order(2, 1);
        let alternative =
            action(30, 1, Side::Limit { buy: false, period: 0, tick: 1, lots: 1, max_fee: 1, expires_ms: 10000, nonce: 3 });
        let late_for_original = order(11, 2);
        let mut split = SplitOrders::default();
        split.deferred(&parent);
        split.deferred(&grandparent); // Too late for parent.
        split.kept_on_refill(&child);
        split.deferred(&alternative); // Too late for child.
        split.deferred(&late_for_original);
        let repair = split.next_recovery(&[original, child], None, 1, 5).unwrap();
        let batch = [parent, grandparent, alternative, late_for_original];
        let ids = batch.each_ref().map(Transaction::id);
        let mut holds = BTreeSet::from(ids);
        repair.narrow(&batch, &mut holds);
        assert_eq!(holds, BTreeSet::from([ids[1], ids[2], ids[3]]));
    }

    #[test]
    fn only_a_later_live_position_child_restores_subsequent_periods() {
        let first = limit(5, 1, 1);
        let next = limit(5, 1, 2);
        let transfer = |input| action(input, 1, Side::Transfer { recipient: Hash64::from_u64_word(10), atoms: 1, nonce: 6 });
        for keep_last in [false, true] {
            let mut split = SplitOrders::default();
            let mut body = vec![transfer(6)];
            split.deferred(&first);
            split.kept_on_refill(&body[0]);
            split.deferred(&next);
            let last = transfer(7);
            split.kept_on_refill(&last);
            if keep_last {
                body.push(last);
            }
            let repair = split.next_recovery(&body, None, 1, 5).unwrap();
            assert!(!repair.independent.contains(&first.id()));
            assert_eq!(repair.independent.contains(&next.id()), !keep_last);
        }
    }

    #[test]
    fn input_dependencies_of_the_initial_batch_recover_even_without_a_refill_child() {
        let earlier = order(2, 1);
        let parent = order(3, 1);
        let independent = order(10, 2);
        let mut initial = order(7, 3);
        initial.inputs[0].previous_outpoint.transaction_id = parent.id();
        initial.finalize();
        let mut split = SplitOrders::default();
        split.deferred(&earlier);
        split.deferred(&parent);
        split.deferred(&independent);
        let body = std::slice::from_ref(&initial);
        assert!(!split.retry(body, false, 4, 5));
        assert!(!split.retry(body, true, 2, 5));
        assert!(!split.retry(&[], false, 1, 5));
        let repair = split.next_recovery(body, None, 1, 5).unwrap();
        assert_eq!(repair.independent, BTreeSet::from([independent.id()]));
    }

    #[test]
    fn reordered_initial_batch_restores_the_new_nonce_chain_and_all_competing_predecessors() {
        let first = order(1, 1);
        let left = order(2, 1);
        let right = action(20, 1, Side::Limit { buy: true, period: 0, tick: 2, lots: 1, max_fee: 1, expires_ms: 10000, nonce: 2 });
        let parent = order(3, 1);
        let later = order(4, 1);
        let other = limit(2, 1, 1);
        let mut original = SplitOrders::default();
        for tx in [&parent, &left, &right, &first, &other] {
            original.deferred(tx);
        }
        original.kept_on_refill(&later);
        let retry = original.next_recovery(&[later], None, 1, 5).unwrap();
        assert_eq!(retry.independent.len(), 4);

        // No child callback for the initial batch. Both nonce-2 choices
        // are now before nonce 3; only the other period is independent.
        let batch = [first, left, right, parent, other];
        let mut holds = BTreeSet::from(batch.each_ref().map(Transaction::id));
        retry.narrow(&batch, &mut holds);
        assert_eq!(holds, BTreeSet::from([batch[4].id()]));
        retry.narrow(&batch, &mut holds);
        assert_eq!(holds, BTreeSet::from([batch[4].id()]));
    }

    #[test]
    fn reordered_recovery_follows_a_new_nonce_edge_then_a_later_input_and_its_earlier_nonce() {
        let funding = order(7, 2);
        let earlier = order(6, 2);
        let mut middle = order(2, 1);
        middle.inputs[0].previous_outpoint.transaction_id = funding.id();
        middle.finalize();
        let parent = order(3, 1);
        let child = order(4, 1);
        let unrelated = order(9, 3);
        let mut original = SplitOrders::default();
        for tx in [&parent, &middle, &earlier, &funding, &unrelated] {
            original.deferred(tx);
        }
        original.kept_on_refill(&child);
        let retry = original.next_recovery(&[child], None, 1, 5).unwrap();
        let batch = [middle, parent, earlier, funding, unrelated];
        let mut holds = BTreeSet::from(batch.each_ref().map(Transaction::id));
        retry.narrow(&batch, &mut holds);
        assert_eq!(holds, BTreeSet::from([batch[4].id()]));
    }

    #[test]
    fn reordered_across_batches_uses_the_existing_final_selection_only_for_a_surviving_child() {
        let before = order(2, 1);
        let parent = order(3, 1);
        let child = order(4, 1);
        let mut original = SplitOrders::default();
        original.deferred(&parent);
        original.deferred(&before);
        original.kept_on_refill(&child);
        let retry = original.next_recovery(&[child], None, 1, 5).unwrap();
        let mut holds = BTreeSet::from([before.id()]);
        retry.narrow(std::slice::from_ref(&before), &mut holds);
        assert!(holds.contains(&before.id()));
        let mut next = BTreeSet::from([parent.id()]);
        retry.narrow(std::slice::from_ref(&parent), &mut next);
        assert!(next.is_empty());
        let mut second = SplitOrders::default();
        second.deferred(&before);
        second.kept_on_refill(&parent);
        assert!(!second.retry(&[], false, 2, 5));
        assert!(second.next_recovery(&[parent], Some(&retry), 2, 5).unwrap().unfiltered());
    }

    #[test]
    fn ambiguous_or_incomplete_reordered_batch_never_authorizes_a_hold() {
        let before = order(2, 1);
        let parent = order(3, 1);
        let child = order(4, 1);
        let mut original = SplitOrders::default();
        original.deferred(&parent);
        original.deferred(&before);
        original.kept_on_refill(&child);
        let retry = original.next_recovery(&[child], None, 1, 5).unwrap();
        for extra in [before.clone(), order(2, 9), order(5, 2)] {
            let batch = [before.clone(), parent.clone(), extra];
            let mut holds = BTreeSet::from(batch.each_ref().map(Transaction::id));
            retry.narrow(&batch, &mut holds);
            assert!(holds.is_empty());
        }
        let mut holds = BTreeSet::from([before.id(), parent.id()]);
        retry.narrow(&[before], &mut holds);
        assert!(holds.is_empty());
    }

    #[test]
    fn new_refill_child_during_recovery_can_only_request_one_final_standard_selection() {
        let parent = order(3, 1);
        let child = order(4, 1);
        let unrelated = order(10, 2);
        let later = order(11, 2);
        let first = || {
            let mut split = SplitOrders::default();
            split.deferred(&parent);
            split.deferred(&unrelated);
            split.kept_on_refill(&child);
            split
        };
        let first_body = std::slice::from_ref(&child);
        let repair = first().next_recovery(first_body, None, 1, 5).unwrap();
        let mut ids = BTreeSet::from([unrelated.id()]);
        repair.narrow(std::slice::from_ref(&unrelated), &mut ids);
        assert!(ids.contains(&unrelated.id()));

        // This new child was absent from the successful first body. Only
        // a child still in the returned second body can cause a third build.
        let second = || {
            let mut split = SplitOrders::default();
            split.deferred(&unrelated);
            split.kept_on_refill(&later);
            split
        };
        assert!(second().next_recovery(first_body, Some(&repair), 2, 5).is_none());
        let later_body = std::slice::from_ref(&later);
        let full = second().next_recovery(later_body, Some(&repair), 2, 5).unwrap();
        full.narrow(std::slice::from_ref(&unrelated), &mut ids);
        assert!(ids.is_empty());
        assert!(second().next_recovery(later_body, Some(&full), 3, 5).is_none());

        // With just one standard attempt left, skip partial filtering.
        assert!(first().next_recovery(first_body, None, 3, 5).unwrap().independent.is_empty());
        assert!(first().next_recovery(first_body, None, 4, 5).is_none());
    }

    #[test]
    fn incomplete_recovery_hints_revert_to_the_original_unfiltered_retry() {
        let parent = order(3, 1);
        let sibling = order(10, 2);
        let child = order(4, 1);
        for over_limit in [false, true] {
            let mut split = SplitOrders::default();
            split.deferred(&parent);
            split.deferred(&sibling);
            if over_limit {
                split.input_count = MAX_INPUT_HINTS + 1;
            } else {
                split.deferred(&parent);
            }
            split.kept_on_refill(&child);
            let repair = split.recovery(std::slice::from_ref(&child));
            let mut holds = BTreeSet::from([sibling.id()]);
            repair.narrow(std::slice::from_ref(&sibling), &mut holds);
            assert!(holds.is_empty());
        }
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
    fn listing_refill_keeps_signed_versions_distinct_and_never_chains_continuous_cancels() {
        use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::{CONTINUOUS, ROUND_BASE, signed_period};
        for internal in [ROUND_BASE, ROUND_BASE + 39, CONTINUOUS] {
            let current = signed_period(true, internal).unwrap();
            for (held, requested) in [(current, internal), (internal, current), (current, current)] {
                let mut split = SplitOrders::default();
                split.deferred(&limit(4, 1, held));
                let child = limit(5, 1, requested);
                split.kept_on_refill(&child);
                assert_eq!(split.retry(&[child], false, 1, 5), held == requested);
            }
            let cancel = action(6, 1, Side::Cancel { period: current, target: Hash64::from_u64_word(8), nonce: 5 });
            let mut split = SplitOrders::default();
            split.deferred(&limit(4, 1, current));
            split.kept_on_refill(&cancel);
            assert_eq!(split.retry(&[cancel], false, 1, 5), internal != CONTINUOUS);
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
