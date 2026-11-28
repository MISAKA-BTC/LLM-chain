//! Recently gathered rows from a single authenticated weight store.
use super::{RowKey, TirHeldBytesV1};
use std::{collections::VecDeque, sync::Arc};

type Entry = (RowKey, Arc<TirHeldBytesV1>);

// Bound the index scan even on a store with a large spare placement budget.
const MAX_ROWS: usize = 64;
const INDEX_BYTES: u64 = (MAX_ROWS * size_of::<Entry>()) as u64;

#[derive(Default)]
pub(super) struct GatheredRows {
    entries: VecDeque<Entry>,
    rows_charge: u64,
    pub hit_bytes: u64,
}

fn row_charge(row: &TirHeldBytesV1) -> u64 {
    (row.words.capacity() * size_of::<u64>() + size_of::<TirHeldBytesV1>() + 2 * size_of::<usize>()) as u64
}

impl GatheredRows {
    pub fn charge(&self) -> u64 {
        self.rows_charge + (self.entries.capacity() * size_of::<Entry>()) as u64
    }

    pub fn get(&mut self, key: RowKey) -> Option<Arc<TirHeldBytesV1>> {
        let i = self.entries.iter().position(|(k, _)| *k == key)?;
        let entry = self.entries.remove(i)?;
        let row = entry.1.clone();
        self.entries.push_back(entry);
        self.hit_bytes += row.len() as u64;
        Some(row)
    }

    fn evict(&mut self) {
        if let Some((_, row)) = self.entries.pop_front() {
            self.rows_charge -= row_charge(&row);
        }
    }

    pub fn trim(&mut self, capacity: u64) {
        // Return the index allocation as well if a composite needs its bytes.
        if capacity < (self.entries.capacity() * size_of::<Entry>()) as u64 {
            self.entries = VecDeque::new();
            self.rows_charge = 0;
            return;
        }
        while self.charge() > capacity {
            self.evict();
        }
    }

    pub fn insert(&mut self, key: RowKey, row: &Arc<TirHeldBytesV1>, capacity: u64) {
        let bytes = row_charge(row);
        if bytes.saturating_add(INDEX_BYTES) > capacity || self.entries.iter().any(|(k, _)| *k == key) {
            return;
        }
        if self.entries.capacity() == 0 && self.entries.try_reserve_exact(MAX_ROWS).is_err() {
            return;
        }
        self.trim(capacity - bytes);
        if self.entries.capacity() < MAX_ROWS {
            return;
        }
        if self.entries.len() == MAX_ROWS {
            self.evict();
        }
        self.rows_charge += bytes;
        self.entries.push_back((key, row.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gathered_rows_evict_the_least_recently_used_instance_within_the_charge() {
        let row = Arc::new(TirHeldBytesV1::zeroed(9));
        let capacity = INDEX_BYTES + 2 * row_charge(&row);
        let mut rows = GatheredRows::default();
        let a = (1, Some(0), 7);
        let b = (1, Some(1), 7);
        let c = (2, Some(0), 7);
        rows.insert(a, &row, capacity);
        rows.insert(b, &row, capacity);
        assert!(rows.get(a).is_some());
        rows.insert(c, &row, capacity);
        assert_eq!(rows.charge(), capacity);
        assert!(rows.get(b).is_none());
        assert!(rows.get(a).is_some() && rows.get(c).is_some());
        rows.trim(0);
        assert_eq!(rows.charge(), 0);
        rows.insert(c, &row, 0);
        assert!(rows.get(c).is_none());
    }
}
