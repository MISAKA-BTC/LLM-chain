//! Producer and health queries only. The retained frontier can include EXEC
//! blocks already attached by a GC2 importer (an annex is not a DAG edge).
use kaspa_consensus_core::BlockHash;
use std::{cmp::Reverse, collections::BinaryHeap};

/// Keep the newest `limit` candidates in the original (timestamp, hash)
/// descending order. Apply the selected-state exclusion before counting a
/// candidate. The body tip store supplies distinct keys.
pub(super) fn newest(
    tips: impl Iterator<Item = BlockHash>,
    limit: usize,
    mut excluded: impl FnMut(BlockHash) -> bool,
    mut timestamp: impl FnMut(BlockHash) -> Option<u64>,
) -> Vec<BlockHash> {
    if limit == 0 {
        return Vec::new();
    }
    let mut picked = BinaryHeap::with_capacity(limit);
    for tip in tips {
        if excluded(tip) {
            continue;
        }
        let Some(time) = timestamp(tip) else { continue };
        let item = Reverse((time, tip));
        if picked.len() < limit {
            picked.push(item);
        } else if let Some(mut oldest) = picked.peek_mut() {
            if item < *oldest {
                *oldest = item;
            }
        }
    }
    picked.into_sorted_vec().into_iter().map(|Reverse((_, hash))| hash).collect()
}

/// A local ranking hint only. Empty, mixed or unrecognised groups, cancellations,
/// replacements and controls are never deferred. Include the signed anchor and
/// the full hash (the txid alone omits signature scripts and mass).
pub(super) struct LimitKey {
    anchor: BlockHash,
    signed: Vec<(BlockHash, BlockHash)>,
    _owner: Option<kaspa_consensus_core::palw_native_resource_v1::NativeDemandLeaseV1>,
}

impl LimitKey {
    // The smaller batch must already occur in this order within ONE admitted
    // candidate. Never stitch coverage across branches, or suppress a group
    // carrying even one fresh order. No hint survives this template attempt.
    fn covers(&self, candidate: &Self) -> bool {
        if self.anchor != candidate.anchor || self.signed.len() < candidate.signed.len() {
            return false;
        }
        let mut prior = self.signed.iter();
        candidate.signed.iter().all(|order| prior.any(|item| item == order))
    }
}

pub(super) fn limit_batch(
    anchor: BlockHash,
    txs: &[kaspa_consensus_core::tx::Transaction],
    max_transactions: u32,
) -> Option<LimitKey> {
    use kaspa_consensus_core::{
        hashing,
        palw_native_resource_v1::reserve_native_pending_requests_v1,
        palw_state_v2::moe3_order::{Order, Side, batch},
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    };
    let (coinbase, orders) = txs.split_first()?;
    if !coinbase.is_coinbase()
        || !coinbase.inputs.is_empty()
        || !coinbase.id_is_current()
        || orders.is_empty()
        || txs.len() > max_transactions as usize
    {
        return None;
    }
    // A local hint cannot borrow unbounded scratch from the annex fold. On
    // pressure fall back to normal candidate evaluation, never to exclusion.
    let bytes = orders.len().checked_mul(size_of::<(BlockHash, BlockHash, BlockHash)>())?;
    let owner = reserve_native_pending_requests_v1(u64::try_from(bytes).ok()?).ok()?;
    let mut signed = Vec::new();
    let mut ids = Vec::new();
    signed.try_reserve_exact(orders.len()).ok()?;
    ids.try_reserve_exact(orders.len()).ok()?;
    for tx in orders {
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
            return None;
        }
        let order = borsh::from_slice::<Order>(tx.payload.strip_prefix(batch::TAG)?).ok()?;
        if !matches!(order.side, Side::Limit { .. }) || !tx.id_is_current() {
            return None;
        }
        ids.push(tx.id());
        signed.push((tx.id(), hashing::tx::hash(tx)));
    }
    // A second witness for the same id is not evidence of which one won.
    ids.sort_unstable();
    if ids.windows(2).any(|pair| pair[0] == pair[1]) {
        return None;
    }
    if let Some(ticket) = &owner {
        ticket.materialized_v1();
    }
    Some(LimitKey { anchor, signed, _owner: owner })
}

/// Match annex_permitted at the producer boundary. The canonical closure
/// has distinct heads, while the schedule may be in slot order.
pub(super) fn scheduled_heads(
    heads: &[BlockHash],
    scheduled: impl ExactSizeIterator<Item = BlockHash> + Clone,
    permitted: impl Fn(&BlockHash) -> bool,
) -> bool {
    scheduled.len() == heads.len() && heads.iter().all(|id| permitted(id) && scheduled.clone().any(|block| block == *id))
}

/// A key only gains priority after its whole trial has passed the ordinary
/// producer checks. Visit each candidate at most once for admission. Keep
/// duplicates eligible when there is spare capacity.
pub(super) fn prioritize<T>(
    mut candidates: impl Iterator<Item = (T, Option<LimitKey>)>,
    capacity: usize,
    mut admit: impl FnMut(T) -> bool,
) {
    let mut keys: Vec<LimitKey> = Vec::new();
    let mut later = std::collections::VecDeque::new();
    let mut remaining = capacity;
    while remaining != 0 {
        if let Some((candidate, key)) = candidates.next() {
            if key.as_ref().is_some_and(|k| keys.iter().any(|prior| prior.covers(k))) {
                later.push_back(candidate);
            } else if admit(candidate) {
                remaining -= 1;
                if let Some(k) = key {
                    keys.push(k);
                }
            }
        } else {
            // No remaining comparisons. Release the hints and their native
            // tickets before retrying spare candidates under the same rules.
            drop(keys);
            for candidate in later {
                if admit(candidate) {
                    remaining -= 1;
                    if remaining == 0 {
                        break;
                    }
                }
            }
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_exec_v2_anchor::PALW_EXEC_V2_MAX_HEADS;
    fn hash(n: u8) -> BlockHash {
        BlockHash::from_bytes([n; 64])
    }

    #[test]
    fn imported_prefix_cannot_hide_the_next_usable_tip() {
        let width = 4 * PALW_EXEC_V2_MAX_HEADS;
        let tips = (1..=width as u8 + 1).rev().map(hash);
        let mut reads = 0;
        let pending = newest(
            tips.clone(),
            width,
            |id| id != hash(1),
            |id| {
                reads += 1;
                Some(id.as_bytes()[0] as u64)
            },
        );
        assert_eq!(pending, vec![hash(1)]);
        assert_eq!(reads, 1);
        // No process-wide exclusion survives a change of the selected state.
        let reopened = newest(tips, width, |_| false, |id| Some(id.as_bytes()[0] as u64));
        assert_eq!(reopened.len(), width);
        assert_eq!(reopened[0], hash(width as u8 + 1));
        assert!(!reopened.contains(&hash(1)));
    }

    #[test]
    fn same_result_as_full_sort_across_permutations_ties_and_missing_headers() {
        let mut tips: Vec<_> = (0..=100).map(hash).collect();
        let timestamp = |h: BlockHash| {
            let v = h.as_bytes()[0];
            (v % 9 != 0).then_some((v % 7) as u64)
        };
        for n in [0, 1, 8, 32, 128] {
            let mut reference: Vec<_> = tips.iter().copied().filter_map(|h| timestamp(h).map(|t| (t, h))).collect();
            reference.sort_unstable_by_key(|pair| Reverse(*pair));
            let expected: Vec<_> = reference.into_iter().take(n).map(|(_, h)| h).collect();
            for _ in 0..12 {
                assert_eq!(newest(tips.iter().copied(), n, |_| false, timestamp), expected);
                tips.rotate_left(13);
                tips.reverse();
            }
        }
    }
    fn limits(anchor: u8, orders: &[u8]) -> Option<LimitKey> {
        Some(LimitKey { anchor: hash(anchor), signed: orders.iter().map(|&i| (hash(i), hash(i))).collect(), _owner: None })
    }

    #[test]
    fn defer_after_admission_and_recheck_spare_candidates() {
        for (cap, expected) in [(0, vec![]), (2, vec![0, 1, 3]), (3, vec![0, 1, 3, 4]), (4, vec![0, 1, 3, 4, 2, 5])] {
            let k = || limits(1, &[2]);
            let candidates = [(0, k()), (1, k()), (2, k()), (3, None), (4, limits(3, &[2])), (5, k())];
            let mut visited = Vec::new();
            prioritize(candidates.into_iter(), cap, |n| {
                visited.push(n);
                n != 0 && n != 2
            });
            assert_eq!(visited, expected);
        }
    }

    #[test]
    fn equal_schedule_count_cannot_certify_other_reserved_heads() {
        let heads = [hash(1), hash(2)];
        assert!(scheduled_heads(&heads, heads.into_iter().rev(), |_| true));
        assert!(!scheduled_heads(&heads, [hash(1), hash(3)].into_iter(), |_| true));
        assert!(!scheduled_heads(&heads, [hash(1), hash(1)].into_iter(), |_| true));
        assert!(!scheduled_heads(&heads, heads.into_iter(), |id| *id != hash(2)));
        assert!(!scheduled_heads(&heads, [hash(1)].into_iter(), |_| true));
    }

    #[test]
    fn ordered_subsets_yield_only_on_the_current_successful_trial() {
        let candidates = || {
            [
                (0, limits(1, &[1, 2, 3])),
                (1, limits(1, &[1, 3])),
                (2, limits(1, &[3, 1])),
                (3, limits(1, &[2, 4])),
                (4, limits(2, &[1])),
                (5, None),
                (6, limits(1, &[1, 4])),
                (7, limits(1, &[2])),
            ]
        };
        for (capacity, expected) in [(6, vec![0, 2, 3, 4, 5, 6]), (8, vec![0, 2, 3, 4, 5, 6, 1, 7])] {
            let mut seen = Vec::new();
            prioritize(candidates().into_iter(), capacity, |id| {
                seen.push(id);
                true
            });
            assert_eq!(seen, expected);
        }
        // A rejected trial or a new selection cannot suppress an old subset.
        let mut seen = Vec::new();
        prioritize(candidates().into_iter(), 1, |id| {
            seen.push(id);
            id != 0
        });
        assert_eq!(seen, [0, 1]);
    }

    #[test]
    fn only_exact_ordered_signed_limit_batches_share_priority() {
        use kaspa_consensus_core::{
            palw_state_v2::moe3_order::{Order, Side},
            subnets::{SUBNETWORK_ID_COINBASE, SUBNETWORK_ID_PALW_LIFECYCLE},
            tx::{Transaction, TransactionInput, TransactionOutpoint},
        };
        let coinbase = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_COINBASE, 0, vec![]);
        let order = Order {
            genesis: hash(1),
            model: hash(2),
            bond: None,
            deadline: 100,
            side: Side::Limit { buy: true, period: 1, tick: 1, lots: 2, max_fee: 1, expires_ms: 9000, nonce: 1 },
        };
        let input = TransactionInput::new(TransactionOutpoint::new(hash(9), 0), vec![1], 0, 1);
        let mut tx = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, order.payload());
        let batch = |anchor, txs: &[Transaction]| limit_batch(hash(anchor), txs, 3);
        let key = batch(4, &[coinbase.clone(), tx.clone()]).unwrap();
        assert!(key.covers(&batch(4, &[coinbase.clone(), tx.clone()]).unwrap()));
        assert!(batch(4, &[coinbase.clone()]).is_none());
        let mut second = tx.clone();
        second.inputs[0].previous_outpoint.index = 1;
        second.finalize();
        let pair = [coinbase.clone(), tx.clone(), second.clone()];
        assert!(limit_batch(hash(4), &pair, 2).is_none());
        let pair_key = batch(4, &pair).unwrap();
        assert!(pair_key.covers(&key));
        assert!(!key.covers(&pair_key));
        assert!(pair_key.covers(&batch(4, &pair).unwrap()));
        assert!(!pair_key.covers(&batch(4, &[coinbase.clone(), second.clone(), tx.clone()]).unwrap()));
        assert!(!key.covers(&batch(3, &[coinbase.clone(), tx.clone()]).unwrap()));
        let changed_mass = tx.clone();
        changed_mass.set_mass(1);
        assert!(!key.covers(&batch(4, &[coinbase.clone(), changed_mass]).unwrap()));
        let prior_id = tx.id();
        tx.inputs[0].signature_script = vec![2];
        tx.finalize();
        assert_eq!(prior_id, tx.id());
        assert!(!key.covers(&batch(4, &[coinbase.clone(), tx.clone()]).unwrap()));
        assert!(batch(4, &[coinbase.clone(), pair[1].clone(), tx.clone()]).is_none());
        tx.payload = Order {
            side: Side::Replace { target: hash(7), buy: true, period: 1, tick: 1, lots: 2, max_fee: 1, expires_ms: 9000, nonce: 2 },
            ..order
        }
        .payload();
        tx.finalize();
        assert!(batch(4, &[coinbase.clone(), tx.clone()]).is_none());
        tx.payload = Order { side: Side::Cancel { period: 1, target: hash(7), nonce: 2 }, ..order }.payload();
        tx.finalize();
        assert!(batch(4, &[coinbase.clone(), second, tx.clone()]).is_none());
        assert!(batch(4, &[coinbase, tx]).is_none());
    }
}
