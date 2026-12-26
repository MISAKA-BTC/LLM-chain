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
pub(super) type LimitKey = (BlockHash, BlockHash);

pub(super) fn single_limit(anchor: BlockHash, txs: &[kaspa_consensus_core::tx::Transaction]) -> Option<LimitKey> {
    use kaspa_consensus_core::{
        hashing,
        palw_state_v2::moe3_order::{Order, Side, batch},
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    };
    let [coinbase, tx] = txs else { return None };
    if !coinbase.is_coinbase() || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return None;
    }
    let order = borsh::from_slice::<Order>(tx.payload.strip_prefix(batch::TAG)?).ok()?;
    matches!(order.side, Side::Limit { .. }).then(|| (anchor, hashing::tx::hash(tx)))
}

/// A key only gains priority after its whole trial has passed the ordinary
/// producer checks. Visit each candidate at most once for admission. Keep
/// duplicates eligible when there is spare capacity.
pub(super) fn prioritize<T>(
    mut candidates: impl Iterator<Item = (T, Option<LimitKey>)>,
    capacity: usize,
    mut admit: impl FnMut(T) -> bool,
) {
    let mut keys = std::collections::BTreeSet::new();
    let mut later = std::collections::VecDeque::new();
    let mut remaining = capacity;
    while remaining != 0 {
        if let Some((candidate, key)) = candidates.next() {
            if key.is_some_and(|k| keys.contains(&k)) {
                later.push_back(candidate);
            } else if admit(candidate) {
                remaining -= 1;
                if let Some(k) = key {
                    keys.insert(k);
                }
            }
        } else {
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
    #[test]
    fn defer_after_admission_and_recheck_spare_candidates() {
        let k = Some((hash(1), hash(2)));
        let other = Some((hash(3), hash(2)));
        let candidates = [(0, k), (1, k), (2, k), (3, None), (4, other), (5, k)];
        for (cap, expected) in [(0, vec![]), (2, vec![0, 1, 3]), (3, vec![0, 1, 3, 4]), (4, vec![0, 1, 3, 4, 2, 5])] {
            let mut visited = Vec::new();
            prioritize(candidates.into_iter(), cap, |n| {
                visited.push(n);
                n != 0 && n != 2
            });
            assert_eq!(visited, expected);
        }
    }

    #[test]
    fn only_exact_single_signed_limits_share_priority() {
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
        let key = single_limit(hash(4), &[coinbase.clone(), tx.clone()]).unwrap();
        assert_eq!(single_limit(hash(4), &[coinbase.clone(), tx.clone()]), Some(key));
        assert_eq!(single_limit(hash(4), &[coinbase.clone(), tx.clone(), tx.clone()]), None);
        assert_ne!(single_limit(hash(3), &[coinbase.clone(), tx.clone()]), Some(key));
        let prior_id = tx.id();
        tx.inputs[0].signature_script = vec![2];
        tx.finalize();
        assert_eq!(prior_id, tx.id());
        assert_ne!(single_limit(hash(4), &[coinbase.clone(), tx.clone()]), Some(key));
        tx.payload = Order { side: Side::Cancel { period: 1, target: hash(7), nonce: 2 }, ..order }.payload();
        tx.finalize();
        assert_eq!(single_limit(hash(4), &[coinbase, tx]), None);
    }
}
