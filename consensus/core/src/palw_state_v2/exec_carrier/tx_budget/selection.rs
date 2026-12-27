//! A local projection for unsigned SCHEDULE drafts. No reservation or
//! authority survives a change of the selected state.
use super::*;

// The largest allocation currently admitted by tx_policy. A new policy
// cannot silently truncate the child set or expose the final padding bits.
const MAX_CHILDREN: usize = 600;
const WORDS: usize = MAX_CHILDREN.div_ceil(u64::BITS as usize);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReservablePermits {
    budget: Hash64,
    words: [u64; WORDS],
}

impl ReservablePermits {
    /// Compact a set of child identifiers. This checks representation and
    /// uniqueness only. Policy fanout and authority come from the ledger.
    pub fn from_ids(budget: Hash64, ids: impl IntoIterator<Item = Hash64>) -> io::Result<Self> {
        if permit_budget_id(budget) != budget {
            return Err(invalid());
        }
        let mut result = Self { budget, words: [0; WORDS] };
        for id in ids {
            let (word, mask) = result.location(id).ok_or_else(invalid)?;
            if result.words[word] & mask != 0 {
                return Err(invalid());
            }
            result.words[word] |= mask;
        }
        Ok(result)
    }

    fn location(&self, id: Hash64) -> Option<(usize, u64)> {
        if permit_budget_id(id) != self.budget {
            return None;
        }
        let index = usize::from(u16::from_be_bytes(id.as_byte_slice()[62..].try_into().ok()?));
        (index < MAX_CHILDREN).then_some((index / 64, 1u64 << (index % 64)))
    }

    pub fn contains(&self, id: Hash64) -> bool {
        self.location(id).is_some_and(|(word, mask)| self.words[word] & mask != 0)
    }

    pub fn len(&self) -> usize {
        self.words.iter().map(|word| word.count_ones() as usize).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.words.iter().all(|&word| word == 0)
    }

    pub fn iter(&self) -> impl Iterator<Item = Hash64> + '_ {
        self.words.iter().copied().enumerate().flat_map(move |(word, mut remaining)| {
            std::iter::from_fn(move || {
                if remaining == 0 {
                    return None;
                }
                let index = word * 64 + remaining.trailing_zeros() as usize;
                remaining &= remaining - 1;
                Some(child_id(self.budget, index as u16))
            })
        })
    }

    // budget.live and the producer's qualification were both checked
    // on this immutable state. Dispositions remain per child.
    fn selected(route: &PalwKernelRouteStateV1, budget: &Budget, id: Hash64, daa: u64, count: u16) -> io::Result<Self> {
        if count == 0 || usize::from(count) > MAX_CHILDREN {
            return Err(invalid());
        }
        let children = (0..count).map(|i| child_id(id, i)).filter(|&permit| budget.stage(route, permit, daa, true) == Stage::Active);
        Self::from_ids(id, children)
    }
}

impl PalwChainStateV2 {
    /// One pass over the pinned budget rows, sorted by expiry and budget
    /// identity. Individual windows must still check their intent, calendar,
    /// permanent reservation locks and live admission before handoff.
    pub fn reservable_exec_tx_permits(
        &self,
        policy: &SchedulePolicy,
        cut: Option<u64>,
    ) -> io::Result<Vec<(u64, Hash64, ReservablePermits)>> {
        let (count, _) = tx_policy(policy.allocation_policy).ok_or_else(invalid)?;
        let mut result = Vec::new();
        self.visit_live_tx_budgets(limit(policy), Some(policy), |route, daa, budget, id| {
            if budget.issued < policy.activation_daa || !budget.producer_active(self, daa, cut) {
                return Ok(());
            }
            let active = ReservablePermits::selected(route, budget, id, daa, count)?;
            if !active.is_empty() {
                result.try_reserve(1).map_err(io::Error::other)?;
                result.push((budget.expiry, id, active));
            }
            Ok(())
        })?;
        result.sort_unstable_by_key(|(expiry, id, _)| (*expiry, *id));
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_kernel_route_v1::palw_kernel_route_policy_v1,
        palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy_id, tx::TransactionOutpoint,
    };

    fn h(x: u64) -> Hash64 {
        Hash64::from_u64_word(x)
    }

    fn route() -> PalwKernelRouteStateV1 {
        PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default())
    }

    #[test]
    fn compact_inventory_keeps_canonical_order_at_word_boundaries() {
        let budget = permit_budget_id(Hash64::from_bytes([7; 64]));
        let allocation = tx_policy_id(600, false).unwrap();
        let child = |i| permit_id(budget, i, allocation).unwrap();
        let ids = [0, 1, 63, 64, 127, 128, 511, 575, 576, 599].map(child);
        let mask = ReservablePermits::from_ids(budget, ids.into_iter().rev()).unwrap();
        assert_eq!(mask.len(), ids.len());
        assert_eq!(mask.iter().collect::<Vec<_>>(), ids);
        for i in 0..600 {
            assert_eq!(mask.contains(child(i)), ids.contains(&child(i)));
            assert_eq!(permit_budget_id(child(i)), budget);
        }
        let all = ReservablePermits::from_ids(budget, (0..600).map(child)).unwrap();
        assert_eq!(all.iter().count(), 600);
        assert_eq!(all.len(), 600);
        assert!(!all.contains(budget));
    }

    #[test]
    fn invalid_budget_duplicate_foreign_child_and_padding_bits_are_rejected() {
        let id = permit_budget_id(Hash64::from_bytes([7; 64]));
        let other = permit_budget_id(Hash64::from_bytes([8; 64]));
        let child = child_id(id, 0);
        assert!(ReservablePermits::from_ids(child, []).is_err());
        assert!(ReservablePermits::from_ids(id, [child, child]).is_err());
        let set = ReservablePermits::from_ids(id, [child]).unwrap();
        for wrong in [child_id(other, 0), child_id(id, 600), child_id(id, 639), child_id(id, 640), id] {
            assert!(!set.contains(wrong));
            assert!(ReservablePermits::from_ids(id, [wrong]).is_err());
        }
    }

    #[test]
    fn child_selection_reopens_after_rollback_only_within_the_original_interval() {
        let mut route = route();
        let id = permit_budget_id(h(7));
        let b = Budget {
            claim: h(1),
            final_id: h(2),
            model: h(3),
            miner: PalwBondKeyV2(TransactionOutpoint::new(h(4), 0)),
            profile: h(5),
            allocation: tx_policy_id(100, true).unwrap(),
            safety: 1,
            pause: 0,
            issued: 7,
            expiry: 19,
        };
        let child = |i| permit_id(id, i, b.allocation).unwrap();
        let read = |route: &PalwKernelRouteStateV1, daa| ReservablePermits::selected(route, &b, id, daa, 100).unwrap();
        assert!(read(&route, 6).is_empty());
        assert_eq!(read(&route, 7).len(), 100);
        // Selection checks presence even if a disposition cannot decode.
        for (prefix, i) in [(HELD, 2), (USED, 3), (VOID, 4)] {
            route.aux.insert((TABLE, key(prefix, child(i))), Vec::new());
        }
        let prior = read(&route, 19);
        assert_eq!(prior.len(), 97);
        route.aux.remove(&(TABLE, key(HELD, child(2))));
        let restored = read(&route, 19);
        assert_eq!(restored.len(), 98);
        assert!(restored.contains(child(2)));
        assert!(!prior.contains(child(2)));
        assert!(!restored.contains(child(3)));
        assert!(!restored.contains(child(4)));
        assert!(read(&route, 20).is_empty());
        assert!(ReservablePermits::selected(&route, &b, id, 7, 601).is_err());
    }

    #[test]
    fn missing_counter_never_reports_a_nonempty_table_as_exhausted() {
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route());
        assert!(state.exec_tx_budget_claims_bounded(0).unwrap().is_empty());
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, row(permit_budget_id(h(7)))), Vec::new());
        assert!(state.exec_tx_budget_claims_bounded(0).is_err());
        assert!(state.exec_tx_budget_claims().is_err());
    }
}
