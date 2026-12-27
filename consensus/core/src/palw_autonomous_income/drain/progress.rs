//! Per-consensus hints for a bounded payout history walk. A checkpoint is
//! never evidence of payment. The drain must recheck selected ancestry and
//! queue state outside the lock. Eviction or restart simply costs a rescan.
use super::{Hash64, PALW_V2_MAX_PENDING_PAYOUTS, io};
use std::{collections::VecDeque, sync::Mutex};

const MAX_HINTS: usize = 128;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Key {
    pub(super) genesis: Hash64,
    pub(super) profile: Hash64,
    pub(super) allocation: Hash64,
    pub(super) recipient: Hash64,
    pub(super) amount: u64,
    pub(super) epoch: u64,
    pub(super) pruning_point: Hash64,
}

struct Hint {
    key: Key,
    checkpoint: Hash64,
    // Protect an advancing walk for at most one native queue's worth
    // of new insertions. Reads and stalled walks cannot renew this.
    pressure_left: usize,
}

/// Local continuation points. Only the native drain can read or set them.
#[derive(Default)]
pub struct ServiceDrainProgressV1 {
    // Coldest first. A single fallible allocation on the first insertion
    // holds at most 128 fixed-size hints (51 KiB on a 64-bit host).
    rows: Mutex<VecDeque<Hint>>,
}

impl ServiceDrainProgressV1 {
    pub(super) fn load(&self, key: Key) -> io::Result<Option<Hash64>> {
        let mut rows = self.rows.lock().map_err(|_| io::ErrorKind::Other)?;
        let Some(index) = rows.iter().position(|row| row.key == key) else {
            return Ok(None);
        };
        let row = rows.remove(index).ok_or(io::ErrorKind::Other)?;
        let checkpoint = row.checkpoint;
        rows.push_back(row);
        Ok(Some(checkpoint))
    }

    // Never overwrite or clear a newer checkpoint after an unlocked read.
    // Equality is by value, not a lease across eviction and reinsertion.
    pub(super) fn replace(&self, key: Key, expected: Option<Hash64>, next: Option<Hash64>, incomplete: bool) -> io::Result<()> {
        let mut rows = self.rows.lock().map_err(|_| io::ErrorKind::Other)?;
        let index = rows.iter().position(|row| row.key == key);
        if index.map(|i| rows[i].checkpoint) != expected {
            return Ok(());
        }
        if next == expected {
            if !incomplete && let Some(i) = index {
                rows[i].pressure_left = 0;
            }
            return Ok(());
        }
        if let Some(i) = index {
            rows.remove(i);
        }
        if let Some(checkpoint) = next {
            if rows.capacity() == 0 {
                rows.try_reserve_exact(MAX_HINTS).map_err(|_| io::ErrorKind::OutOfMemory)?;
            }
            if rows.len() == MAX_HINTS {
                // A cyclic scan of 129 long queues defeated plain LRU:
                // each recipient lost page one just before its next turn.
                // Bypass admission if every slot is making progress. Even
                // then age the slots so an abandoned walk cannot pin one.
                // An import increments the epoch. Never keep a newer
                // reader waiting behind unreachable pre-import hints or
                // let a late insertion from the old epoch displace it.
                if rows.iter().any(|row| row.key.genesis == key.genesis && row.key.epoch > key.epoch) {
                    return Ok(());
                }
                for row in &mut *rows {
                    row.pressure_left = row.pressure_left.saturating_sub(1);
                }
                let retired = rows.iter().position(|row| row.key.genesis == key.genesis && row.key.epoch < key.epoch);
                let Some(cold) = retired.or_else(|| rows.iter().position(|row| row.pressure_left == 0)) else { return Ok(()) };
                rows.remove(cold);
            }
            let pressure_left = if incomplete { PALW_V2_MAX_PENDING_PAYOUTS } else { 0 };
            rows.push_back(Hint { key, checkpoint, pressure_left });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn key(n: u64) -> Key {
        Key { genesis: h(1), profile: h(2), allocation: h(n), recipient: h(4), amount: 5, epoch: 6, pruning_point: h(7) }
    }

    #[test]
    fn checkpoint_is_local_to_one_consensus_and_one_exact_payout_view() -> io::Result<()> {
        let cache = ServiceDrainProgressV1::default();
        let k = key(3);
        cache.replace(k, None, Some(h(10)), false)?;
        for other in [
            Key { genesis: h(9), ..k },
            Key { profile: h(9), ..k },
            Key { allocation: h(9), ..k },
            Key { recipient: h(9), ..k },
            Key { amount: 9, ..k },
            Key { epoch: 9, ..k },
            Key { pruning_point: h(9), ..k },
        ] {
            assert_eq!(cache.load(other)?, None);
            cache.replace(other, None, Some(h(11)), false)?;
            assert_eq!(cache.load(other)?, Some(h(11)));
        }
        assert_eq!(cache.load(k)?, Some(h(10)));
        assert_eq!(ServiceDrainProgressV1::default().load(k)?, None);
        Ok(())
    }

    #[test]
    fn stale_walk_cannot_overwrite_clear_or_restore_a_changed_checkpoint() -> io::Result<()> {
        let cache = ServiceDrainProgressV1::default();
        let k = key(3);
        let empty = cache.load(k)?;
        cache.replace(k, empty, Some(h(10)), false)?;
        cache.replace(k, empty, Some(h(11)), false)?;
        let old = cache.load(k)?;
        assert_eq!(old, Some(h(10)));
        cache.replace(k, old, Some(h(12)), false)?;
        cache.replace(k, old, Some(h(13)), false)?;
        cache.replace(k, old, None, false)?;
        assert_eq!(cache.load(k)?, Some(h(12)));
        cache.replace(k, Some(h(12)), None, false)?;
        cache.replace(k, Some(h(12)), Some(h(14)), false)?;
        assert_eq!(cache.load(k)?, None);
        Ok(())
    }

    #[test]
    fn full_unfinished_book_ages_even_on_bypass_and_stalled_reads_do_not_pin_it() -> io::Result<()> {
        let cache = ServiceDrainProgressV1::default();
        for i in 1..=MAX_HINTS as u64 {
            cache.replace(key(i), None, Some(h(i)), true)?;
        }
        let waiting = key(500);
        // A stale completion may not demote another reader's newer prefix.
        cache.replace(key(1), Some(h(500)), Some(h(500)), false)?;
        for _ in 1..PALW_V2_MAX_PENDING_PAYOUTS {
            cache.replace(waiting, None, Some(h(600)), true)?;
            assert_eq!(cache.load(waiting)?, None);
            // Reopening the same checkpoint and failing before progress
            // cannot renew its protection.
            let prior = cache.load(key(1))?;
            cache.replace(key(1), prior, prior, true)?;
        }
        cache.replace(waiting, None, Some(h(600)), true)?;
        assert_eq!(cache.load(waiting)?, Some(h(600)));
        let rows = cache.rows.lock().unwrap();
        assert_eq!(rows.len(), MAX_HINTS);
        assert_eq!(rows.iter().find(|row| row.key == key(1)).unwrap().pressure_left, 0);
        Ok(())
    }

    #[test]
    fn a_new_import_reclaims_protected_slots_without_reusing_a_previous_prefix() -> io::Result<()> {
        let cache = ServiceDrainProgressV1::default();
        for i in 1..=MAX_HINTS as u64 {
            cache.replace(key(i), None, Some(h(i)), true)?;
        }
        let fresh = Key { epoch: 7, ..key(1) };
        assert_eq!(cache.load(fresh)?, None);
        cache.replace(fresh, None, Some(h(400)), true)?;
        assert_eq!(cache.load(key(1))?, None);
        assert_eq!(cache.load(fresh)?, Some(h(400)));
        cache.replace(key(1), None, Some(h(500)), true)?;
        assert_eq!(cache.load(key(1))?, None);
        assert_eq!(cache.load(fresh)?, Some(h(400)));
        Ok(())
    }

    #[test]
    fn terminal_lookup_releases_a_slot_even_without_moving_the_cursor() -> io::Result<()> {
        let cache = ServiceDrainProgressV1::default();
        for i in 1..=MAX_HINTS as u64 {
            cache.replace(key(i), None, Some(h(i)), true)?;
        }
        let old = cache.load(key(17))?;
        cache.replace(key(17), old, old, false)?;
        cache.replace(key(999), None, Some(h(777)), true)?;
        assert_eq!(cache.load(key(17))?, None);
        assert_eq!(cache.load(key(999))?, Some(h(777)));
        assert_eq!(cache.load(key(1))?, Some(h(1)));
        Ok(())
    }

    #[test]
    fn full_cache_keeps_hot_reads_and_updates_but_stale_writes_do_not_promote() -> io::Result<()> {
        let cache = ServiceDrainProgressV1::default();
        for i in 1..=128 {
            cache.replace(key(i), None, Some(h(i)), false)?;
        }
        assert_eq!(cache.load(key(1))?, Some(h(1)));
        cache.replace(key(2), Some(h(2)), Some(h(200)), false)?;
        cache.replace(key(3), None, Some(h(300)), false)?;
        cache.replace(key(129), None, Some(h(129)), false)?;
        assert_eq!(cache.load(key(3))?, None);
        assert_eq!(cache.load(key(4))?, Some(h(4)));
        assert_eq!(cache.load(key(1))?, Some(h(1)));
        assert_eq!(cache.load(key(2))?, Some(h(200)));
        assert_eq!(cache.load(key(129))?, Some(h(129)));
        assert_eq!(cache.rows.lock().unwrap().len(), 128);
        Ok(())
    }
}
