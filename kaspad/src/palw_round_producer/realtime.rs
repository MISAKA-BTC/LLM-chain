//! T13 producer policy. The selected-state permit view remains the authority.
//! No remote advertisement, template or rejected submission can suppress a tx.
use kaspa_consensus_core::{
    Hash64, hashing,
    palw_execution_lane_v1::PALW_EXEC_ROUND_MS,
    palw_state_v2::moe3_order::{Order, Side, batch},
    palw_unified_carrier_and_eligibility_v1::{UAI1_CARRIER_SLOT_MS_V1, schedule::SchedulePolicy},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const CACHE_LIMIT: usize = 4096;
const HOLD_ROUNDS: u64 = 2;

/// Optimistic bounds before assignments, other duties and physical capacity.
/// SCHEDULE repeats the same 64-bit calendar. A full mask is invalid.
pub(super) const fn calendar(mask: u64) -> Option<(u32, u32)> {
    if mask == 0 || mask == u64::MAX {
        return None;
    }
    let mut longest = 0;
    let mut start = 0;
    while start < 64 {
        let run = mask.rotate_right(start).trailing_ones();
        if run > longest {
            longest = run;
        }
        start += 1;
    }
    Some((mask.count_ones(), longest))
}

// Evaluated even during metadata-only checks. Include a run across slot 63.
const _: () = {
    assert!(calendar(0).is_none() && calendar(u64::MAX).is_none());
    assert!(matches!(calendar(0x8000000000000003), Some((3, 3))));
    assert!(matches!(calendar(0x5555555555555555), Some((32, 1))));
    assert!(matches!(calendar(!1), Some((63, 63))));
};

// Diagnostic only. The native template/permit reader still owns both
// eligibility and admission, including the physical control slot.
pub(super) fn clock_sample(policy: &SchedulePolicy, genesis_ms: u64, round: u64, elapsed: Option<u64>) -> (Option<u64>, &'static str) {
    // Same signed-coordinate conversion as NativeHistory::coords. Global
    // slots need not share the round origin.
    let slot = round
        .checked_mul(PALW_EXEC_ROUND_MS)
        .and_then(|offset| genesis_ms.checked_add(offset))
        .and_then(|timestamp| policy.rate_clock.elapsed_ms(timestamp))
        .map(|ms| ms / UAI1_CARRIER_SLOT_MS_V1);
    let Some(slot) = slot else { return (None, "outside-origin") };
    let reason = if !policy.exec_slot(slot) {
        "protected"
    } else if let Some(ms) = elapsed {
        let current = ms / UAI1_CARRIER_SLOT_MS_V1;
        if slot > current {
            "ahead-of-clock"
        } else if current - slot > policy.permit_lifetime_slots {
            "expired"
        } else if policy.control_slot(ms).is_none() {
            "no-control"
        } else {
            "within-clock"
        }
    } else {
        "unavailable"
    };
    (Some(slot), reason)
}

/// No action that can reserve a slot or move a signing journal may
/// report EmptyUnsigned. Every error is terminal for this local round.
pub(super) enum Production {
    EmptyUnsigned,
    Submitted(Hash64),
}

pub(super) type Arrivals = (u64, u64);

/// Also cap the work if the wall clock stalls or the parent oscillates.
/// The outer worker sleeps between polls, including after an empty result.
const MAX_READS: u8 = 5;

#[derive(Default)]
pub(super) struct Dispatch {
    round: u64,
    observed: Option<(Hash64, u64)>,
    reads: u8,
    empty_at: Option<Arrivals>,
    retried_view: bool,
}

// Equality of (parent, candidate DAA) is checked by the caller. A fresh
// view still shares the same per-round limit.
const fn allow_read(reads: u8, same_view: bool, empty_at: Option<Arrivals>, arrivals: Arrivals) -> bool {
    if reads >= MAX_READS {
        return false;
    }
    if !same_view {
        return true;
    }
    match empty_at {
        Some((high, low)) => high != arrivals.0 || low != arrivals.1,
        None => false,
    }
}

const _: () = {
    assert!(allow_read(0, false, None, (0, 0)));
    assert!(!allow_read(1, true, None, (1, 0)));
    assert!(!allow_read(1, true, Some((1, 2)), (1, 2)));
    assert!(allow_read(3, true, Some((1, 2)), (2, 2)));
    assert!(allow_read(4, true, Some((1, 2)), (1, 3)));
    assert!(!allow_read(5, false, Some((1, 2)), (2, 2)));
};

impl Dispatch {
    /// The counters are hints that fresh transactions might exist. They
    /// never supply a permit or allow a previously signed round to reopen.
    pub(super) fn poll(&mut self, parent: Hash64, daa: u64, now: u64, last: u64, arrivals: Arrivals) -> bool {
        if now <= last || now < self.round {
            return false;
        }
        if now != self.round {
            *self = Self { round: now, ..Self::default() };
        }
        if !allow_read(self.reads, self.observed == Some((parent, daa)), self.empty_at, arrivals) {
            return false;
        }
        self.observed = Some((parent, daa));
        self.empty_at = None;
        self.reads += 1;
        true
    }

    pub(super) fn reads(&self) -> u8 {
        self.reads
    }

    /// A temporary absence of the native reader is not a refusal of a
    /// permit. Retry it once at the next tick, never in a tight loop.
    pub(super) fn unavailable(&mut self) {
        if !self.retried_view {
            self.retried_view = true;
            self.observed = None;
        }
    }

    pub(super) fn finish(&mut self, outcome: &Result<Production, String>, arrivals: Arrivals, last: &mut u64) {
        if matches!(outcome, Ok(Production::EmptyUnsigned)) {
            self.empty_at = Some(arrivals);
        } else {
            *last = (*last).max(self.round);
        }
    }
}

// Only repeat limit submissions. Cancellation, replacement and protocol
// messages always retain their original opportunity for inclusion.
fn limit(tx: &Transaction) -> bool {
    tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
        && tx
            .payload
            .strip_prefix(batch::TAG)
            .and_then(|raw| borsh::from_slice::<Order>(raw).ok())
            .is_some_and(|order| matches!(order.side, Side::Limit { .. }))
}

pub(super) struct Submitted {
    parent: Hash64,
    round: u64,
    orders: BTreeMap<Hash64, Hash64>,
}

impl Submitted {
    pub(super) fn capture(parent: Hash64, round: u64, body: &[Transaction]) -> Self {
        let orders = body.iter().skip(1).filter(|tx| limit(tx)).take(CACHE_LIMIT).map(|tx| (tx.id(), hashing::tx::hash(tx))).collect();
        Self { parent, round, orders }
    }
}

#[derive(Default)]
pub(super) struct Recent(VecDeque<Submitted>);

impl Recent {
    pub(super) fn observe_parent(&mut self, parent: Hash64) {
        self.0.retain(|b| b.parent == parent);
    }

    pub(super) fn submitted(&mut self, block: Submitted) {
        if !block.orders.is_empty() {
            while self.0.len() >= HOLD_ROUNDS as usize {
                self.0.pop_front();
            }
            self.0.push_back(block);
        }
    }

    // Keep the original order, coinbase and fee alignment. If the block
    // depends on a candidate, leave the whole package to normal validation.
    pub(super) fn filter(
        &mut self,
        parent: Hash64,
        round: u64,
        body: &mut Vec<Transaction>,
        fees: &mut Vec<u64>,
    ) -> Result<usize, &'static str> {
        self.0.retain(|b| b.parent == parent && matches!(round.checked_sub(b.round), Some(1..=HOLD_ROUNDS)));
        if body.len().checked_sub(1) != Some(fees.len()) || !body[0].is_coinbase() {
            return Err("invalid EXEC template coinbase or fee count");
        }
        if self.0.is_empty() {
            return Ok(0);
        }
        let skip: BTreeSet<_> = body
            .iter()
            .skip(1)
            .filter(|tx| {
                limit(tx) && self.0.iter().any(|b| b.orders.get(&tx.id()).is_some_and(|previous| *previous == hashing::tx::hash(tx)))
            })
            .map(Transaction::id)
            .collect();
        if skip.is_empty() {
            return Ok(0);
        }
        // Ambiguous duplicate IDs (including alternate witnesses) are never
        // repaired by local filtering. Preserve the original validation path.
        if body.iter().skip(1).filter(|tx| skip.contains(&tx.id())).count() != skip.len()
            || body.iter().skip(1).any(|tx| tx.inputs.iter().any(|i| skip.contains(&i.previous_outpoint.transaction_id)))
        {
            return Ok(0);
        }
        let mut i = 0;
        fees.retain(|_| {
            i += 1;
            !skip.contains(&body[i].id())
        });
        let mut coinbase = true;
        body.retain(|tx| std::mem::take(&mut coinbase) || !skip.contains(&tx.id()));
        Ok(skip.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        subnets::SUBNETWORK_ID_COINBASE,
        tx::{TransactionInput, TransactionOutpoint},
    };

    fn hash(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }

    fn coinbase() -> Transaction {
        Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_COINBASE, 0, vec![])
    }

    fn order(n: u8, cancel: bool) -> Transaction {
        let side = if cancel {
            Side::Cancel { period: 0, target: hash(3), nonce: n.into() }
        } else {
            Side::Limit { buy: false, period: 0, tick: 1, lots: 1, max_fee: 1, expires_ms: 10000, nonce: n.into() }
        };
        let data = Order { genesis: hash(1), model: hash(2), bond: None, deadline: 100, side };
        let input = TransactionInput::new(TransactionOutpoint::new(hash(n), 0), vec![1], 0, 1);
        Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, data.payload())
    }

    #[test]
    fn same_second_retry_requires_fresh_demand_or_a_new_selected_view() {
        let mut d = Dispatch::default();
        let mut last = 58;
        let empty = Ok(Production::EmptyUnsigned);
        assert!(d.poll(hash(1), 9, 60, last, (0, 0)));
        d.finish(&empty, (0, 0), &mut last);
        assert_eq!(last, 58);
        assert!(!d.poll(hash(1), 9, 60, last, (0, 0)));
        assert!(d.poll(hash(1), 9, 60, last, (1, 0)));
        d.finish(&empty, (1, 0), &mut last);
        assert!(d.poll(hash(1), 9, 60, last, (1, 1)));
        assert!(!d.poll(hash(1), 9, 60, last, (2, 1))); // no empty result
        assert!(d.poll(hash(2), 9, 60, last, (2, 1)));
        assert!(d.poll(hash(2), 10, 60, last, (2, 1)));
        assert!(!d.poll(hash(3), 11, 60, last, (2, 2)));
        assert!(d.poll(hash(3), 11, 61, last, (2, 2)));
        assert!(!d.poll(hash(3), 11, 60, last, (3, 3)));
    }

    #[test]
    fn submitted_or_ambiguous_outcome_seals_the_round_across_parent_changes() {
        for outcome in [Ok(Production::Submitted(hash(7))), Err("ambiguous after reservation".to_owned())] {
            let mut d = Dispatch::default();
            let mut last = 58;
            assert!(d.poll(hash(1), 9, 60, last, (1, 1)));
            d.finish(&outcome, (1, 1), &mut last);
            assert_eq!(last, 60);
            assert!(!d.poll(hash(2), 10, 60, last, (2, 2)));
            assert!(!Dispatch::default().poll(hash(3), 10, 60, last, (3, 3)));
            assert!(d.poll(hash(2), 10, 61, last, (2, 2)));
        }
    }

    #[test]
    fn no_grant_is_not_repolled_on_mempool_churn_and_transient_retry_is_bounded() {
        let mut d = Dispatch::default();
        assert!(d.poll(hash(1), 9, 60, 58, (0, 0)));
        d.unavailable();
        assert!(d.poll(hash(1), 9, 60, 58, (0, 0)));
        d.unavailable();
        assert!(!d.poll(hash(1), 9, 60, 58, (1, 1)));
        assert!(d.poll(hash(1), 9, 61, 58, (1, 1)));
        assert!(!d.poll(hash(1), 9, 61, 58, (1, 2)));
    }

    #[test]
    fn only_successful_submission_defers_limit_and_keeps_fee_positions() {
        let mut cache = Recent::default();
        let original = vec![coinbase(), order(1, false), order(2, true), order(3, false)];
        let mut submitted = original.clone();
        submitted.pop();
        let entry = Submitted::capture(hash(1), 10, &submitted);
        assert_eq!(cache.filter(hash(1), 11, &mut original.clone(), &mut vec![4, 5, 6]), Ok(0));
        cache.submitted(entry);
        for round in [11, 12, 13] {
            let (mut body, mut fees) = (original.clone(), vec![4, 5, 6]);
            let n = cache.filter(hash(1), round, &mut body, &mut fees).unwrap();
            if round == 13 {
                assert_eq!((n, body, fees), (0, original.clone(), vec![4, 5, 6]));
            } else {
                assert_eq!((n, body, fees), (1, vec![coinbase(), order(2, true), order(3, false)], vec![5, 6]));
            }
        }
    }

    #[test]
    fn reorg_dependency_and_witness_changes_keep_candidates() {
        let mut cache = Recent::default();
        let original = vec![coinbase(), order(1, false)];
        cache.submitted(Submitted::capture(hash(1), 10, &original));
        let mut changed = original.clone();
        changed[1].inputs[0].signature_script = vec![2];
        changed[1].finalize();
        assert_eq!(changed[1].id(), original[1].id());
        assert_eq!(cache.filter(hash(1), 11, &mut changed, &mut vec![1]), Ok(0));
        let mut child = order(2, false);
        child.inputs[0].previous_outpoint.transaction_id = original[1].id();
        child.finalize();
        let mut package = original.clone();
        package.push(child);
        assert_eq!(cache.filter(hash(1), 11, &mut package, &mut vec![1, 2]), Ok(0));
        cache.observe_parent(hash(2));
        assert_eq!(cache.filter(hash(1), 11, &mut original.clone(), &mut vec![1]), Ok(0));
    }

    #[test]
    fn cannot_drop_coinbase_or_repair_broken_fee_vectors() {
        let mut cache = Recent::default();
        let mut body = vec![coinbase(), order(1, false)];
        cache.submitted(Submitted::capture(hash(1), 10, &body));
        assert!(cache.filter(hash(1), 11, &mut body, &mut vec![]).is_err());
        assert_eq!(body.len(), 2);
        assert!(cache.filter(hash(1), 11, &mut vec![], &mut vec![]).is_err());
        let mut fees = vec![100];
        assert_eq!(cache.filter(hash(1), 11, &mut body, &mut fees), Ok(1));
        assert_eq!(body, vec![coinbase()]);
        assert!(fees.is_empty());
    }
}
