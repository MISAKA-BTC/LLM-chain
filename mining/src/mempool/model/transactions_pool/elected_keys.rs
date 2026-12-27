//! Ready-pool discovery for elected KEY02/KEY06 rows. The template owns
//! the active profile, selected key lock, payment and signature checks.
use super::{
    FeerateTransactionKey, NativeCarriageSnapshotV22, SequenceSelectorTransaction, TemplateTransactionSelector, Transaction,
    TransactionId, TransactionsPool,
};
use kaspa_consensus_core::{Hash64, palw_tb1::common_role::funded};
use parking_lot::Mutex;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Bound::{Excluded, Unbounded},
    sync::Arc,
};

const MAX_RETURNED: usize = 2;
const MAX_VISITED: usize = 4 * MAX_RETURNED;

fn route(tx: &Transaction) -> Option<(Hash64, u8)> {
    let key = funded::elected_key_hint(tx)?;
    Some((key.assignment, key.seat))
}

#[derive(Default)]
struct Seat {
    ids: BTreeSet<TransactionId>,
    // Independent per seat. Rotating the last visited id survives removal
    // and does not impose a linear skip on large queues.
    last: Mutex<Option<TransactionId>>,
}

#[derive(Default)]
pub(super) struct Index(BTreeMap<(Hash64, u8), Seat>);

impl Index {
    pub(super) fn insert(&mut self, tx: &Transaction) {
        if let Some(key) = route(tx) {
            self.0.entry(key).or_default().ids.insert(tx.id());
        }
    }

    pub(super) fn remove(&mut self, tx: &Transaction) {
        if let Some(key) = route(tx)
            && let Some(seat) = self.0.get_mut(&key)
        {
            seat.ids.remove(&tx.id());
            if seat.ids.is_empty() {
                self.0.remove(&key);
            }
        }
    }
}

impl TransactionsPool {
    pub(crate) fn has_elected_key_rows(&self, assignment: Hash64, seat: u8) -> bool {
        self.elected_keys.0.contains_key(&(assignment, seat))
    }

    pub(crate) fn elected_key_candidates(&self, assignment: Hash64, seat: u8) -> Vec<Arc<Transaction>> {
        let Some(queue) = self.elected_keys.0.get(&(assignment, seat)) else { return Vec::new() };
        let mut last = queue.last.lock();
        let lower = (*last).map_or(Unbounded, Excluded);
        let mut rows = Vec::with_capacity(MAX_RETURNED);
        for id in queue.ids.range((lower, Unbounded)).chain(&queue.ids).take(queue.ids.len().min(MAX_VISITED)) {
            *last = Some(*id);
            if let Some(row) = self.ready_funded_original_row(id) {
                // Transaction::mass has interior mutability. Capture an
                // independent image, not a second Arc to the pooled row.
                rows.push(Arc::new(row.mtx.tx.as_ref().clone()));
                if rows.len() == MAX_RETURNED {
                    break;
                }
            }
        }
        rows
    }

    pub(crate) fn build_selector_with_elected_key(
        &self,
        latest_ready_epoch: Option<u64>,
        native: Option<&NativeCarriageSnapshotV22>,
        key: &Transaction,
    ) -> Option<Box<dyn TemplateTransactionSelector>> {
        // A KEY needs the single lifecycle position. Preserve native
        // service turns and existing H1 carriers rather than preempt them.
        if native.and_then(|snapshot| self.ready_native_carrier(snapshot)).is_some() || !self.build_palw_carrier_lane().is_empty() {
            return None;
        }
        let id = key.id();
        let seat = self.elected_keys.0.get(&route(key)?)?;
        if !seat.ids.contains(&id) {
            return None;
        }
        let row = self.ready_funded_original_row(&id)?;
        // The transaction id alone omits the signatures and storage mass.
        if row.mtx.tx.as_ref() != key || !key.id_is_current() {
            return None;
        }
        let mass = FeerateTransactionKey::from(row).mass;
        if mass > self.config.maximum_mass_per_block {
            return None;
        }
        let lane = vec![SequenceSelectorTransaction::new(Arc::new(key.clone()), mass)];
        Some(self.build_shared_priority_selector(latest_ready_epoch, lane, [id].into_iter().collect()))
    }
}
