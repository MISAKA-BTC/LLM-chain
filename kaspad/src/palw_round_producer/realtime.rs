//! T13 producer policy. The selected-state permit view remains the authority.
//! No remote advertisement, template or rejected submission can suppress a tx.
use kaspa_consensus_core::{
    Hash64,
    blockstatus::BlockStatus,
    hashing,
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

/// Only work before journal reservation can return an unsigned outcome.
/// Every error remains terminal for this local round.
pub(super) enum Production {
    InterruptedUnsigned(Interrupted),
    EmptyUnsigned,
    DeferredUnsigned,
    CandidateLostUnsigned,
    Submitted(Hash64),
}

// Only the adapted template can authenticate the plan's signing anchor.
pub(super) fn matches_plan(tip: Hash64, round: u64, selected: Hash64, signed: u64) -> bool {
    tip == selected && round == signed
}

/// Cumulative high/low admissions and the revision of template-ready work.
/// A child can become ready after its parent settles without a new admission.
pub(super) type Arrivals = (u64, u64, u64);

/// Phase-align wakeups once. Use monotonic intervals thereafter. Only the
/// authenticated schedule, never this delay, can authorize a slot.
pub(super) const fn first_delay(now_ms: u64, genesis_ms: u64) -> u64 {
    let phase = now_ms.saturating_sub(genesis_ms) % POLL_MS;
    if phase == 0 { 0 } else { POLL_MS - phase }
}


/// Also cap the work if the wall clock stalls or the parent oscillates.
/// The outer worker sleeps between polls, including after an empty result.
const MAX_READS: u8 = 5;
pub(super) const POLL_MS: u64 = PALW_EXEC_ROUND_MS / MAX_READS as u64;
const _: () = assert!(POLL_MS == 200 && POLL_MS * MAX_READS as u64 == PALW_EXEC_ROUND_MS);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Interrupted {
    Parent,
    Daa,
    Publication,
    MissingPermitView,
    Unavailable,
    Expired,
}

// Check both sides of a possibly delayed read. Expiry seals the round
// even when a changed view would otherwise justify another probe.
fn checked_generation(
    mut within_round: impl FnMut() -> bool,
    check_view: impl FnOnce() -> Result<u64, Interrupted>,
) -> Result<u64, Interrupted> {
    if !within_round() { return Err(Interrupted::Expired); }
    let result = check_view();
    if !within_round() { return Err(Interrupted::Expired); }
    result
}

/// A successful lookup pins this publication for unsigned work only.
/// Signing and submission still make their own live checks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Publication(u64);

impl Publication {
    pub(super) fn recheck(
        self,
        within_round: impl FnMut() -> bool,
        check_view: impl FnOnce() -> Result<u64, Interrupted>,
    ) -> Result<(), Interrupted> {
        if checked_generation(within_round, check_view)? != self.0 {
            return Err(Interrupted::Publication);
        }
        Ok(())
    }
}

pub(super) fn read_current<T>(
    mut within_round: impl FnMut() -> bool,
    mut check_view: impl FnMut() -> Result<u64, Interrupted>,
    read: impl FnOnce() -> T,
) -> Result<(T, Publication), Interrupted> {
    let publication = Publication(checked_generation(&mut within_round, &mut check_view)?);
    let view = read();
    publication.recheck(within_round, check_view)?;
    Ok((view, publication))
}

#[derive(Default)]
pub(super) struct Dispatch {
    deadline: Option<std::time::Instant>,
    round: u64,
    observed: Option<(Hash64, u64)>,
    reads: u8,
    empty_at: Option<Arrivals>,
    status_checks: u8,
    retried_view: bool,
    wake: &'static str,
    retry: Option<&'static str>,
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
        Some((high, low, revision)) => high != arrivals.0 || low != arrivals.1 || revision != arrivals.2,
        None => false,
    }
}

const _: () = {
    assert!(allow_read(0, false, None, (0, 0, 0)));
    assert!(!allow_read(1, true, None, (1, 0, 0)));
    assert!(!allow_read(1, true, Some((1, 2, 0)), (1, 2, 0)));
    assert!(allow_read(3, true, Some((1, 2, 0)), (2, 2, 0)));
    assert!(allow_read(4, true, Some((1, 2, 0)), (1, 3, 0)));
    assert!(!allow_read(5, false, Some((1, 2, 0)), (2, 2, 0)));
};

impl Dispatch {
    /// Called only after poll accepts the observed round. A wall clock
    /// correction or new parent cannot extend this round's local budget.
    pub(super) fn limit_deadline(&mut self, sampled: std::time::Instant, elapsed_ms: u64) -> std::time::Instant {
        let left = PALW_EXEC_ROUND_MS - elapsed_ms % PALW_EXEC_ROUND_MS;
        let end = sampled + std::time::Duration::from_millis(left);
        let end = self.deadline.map_or(end, |previous| previous.min(end));
        self.deadline = Some(end);
        end
    }

    /// Timer delays and wall-clock corrections must not spend the later
    /// probes early. Keep unused capacity, but never replay a missed round.
    pub(super) fn due(&self, round: u64, elapsed_ms: u64) -> bool {
        round > self.round || (round == self.round && u64::from(self.reads) * POLL_MS <= elapsed_ms % PALW_EXEC_ROUND_MS)
    }

    /// The counters are hints that fresh transactions might exist. They
    /// never supply a permit or allow a previously signed round to reopen.
    pub(super) fn poll(&mut self, parent: Hash64, daa: u64, now: u64, last: u64, arrivals: Arrivals) -> bool {
        if now <= last || now < self.round {
            return false;
        }
        if now != self.round {
            *self = Self { round: now, ..Self::default() };
        }
        let same = self.observed == Some((parent, daa));
        if !allow_read(self.reads, same && self.retry.is_none(), self.empty_at, arrivals) {
            return false;
        }
        self.wake = match self.retry.take() {
            _ if self.reads == 0 => "initial",
            _ if !same => "new-view",
            Some(reason) => reason,
            None => "demand",
        };
        self.observed = Some((parent, daa));
        self.empty_at = None;
        self.reads += 1;
        true
    }

    // A transient branch change may release a held order without another
    // mempool admission. Retry only an empty unsigned template, preserving
    // the round's read count, permit refusals and signing high-water mark.
    pub(super) fn observe_parent(&mut self, parent: Option<Hash64>, recent: &mut Recent) {
        if recent.observe_parent(parent) && self.empty_at.take().is_some() {
            self.retry = Some("candidate-lost");
        }
    }

    // The same sink can lose a locally accepted candidate without a
    // mempool admission (e.g. disqualification or an IBD handover). A
    // deferred order may then be the only demand in this second. Cap even
    // these status-only probes if the wall clock stalls.
    pub(super) fn revalidate_empty(&mut self, now: u64, recent: &mut Recent, status: impl FnMut(Hash64) -> Option<BlockStatus>) {
        if now != self.round || self.empty_at.is_none() || self.reads >= MAX_READS || self.status_checks >= MAX_READS {
            return;
        }
        self.status_checks += 1;
        if recent.revalidate(status) {
            self.empty_at = None;
            self.retry = Some("candidate-lost");
        }
    }

    pub(super) fn wake(&self) -> &'static str {
        self.wake
    }

    pub(super) fn reads(&self) -> u8 {
        self.reads
    }

    /// A moved view can return to the sampled pair before the next
    /// tick. Preserve that pair, the deadline and the read count. Never
    /// invoke this once journal reservation has begun.
    pub(super) fn interrupted(&mut self, reason: Interrupted, recent: &mut Recent, last: &mut u64) -> &'static str {
        match reason {
            Interrupted::Parent | Interrupted::Daa | Interrupted::Publication => {
                self.observe_parent(None, recent);
                self.retry = Some("retry-changed");
                match reason {
                    Interrupted::Parent => "changed-parent",
                    Interrupted::Daa => "changed-daa",
                    _ => "changed-generation",
                }
            }
            Interrupted::MissingPermitView => {
                // The selected view stayed stable. Keep the same recent
                // orders as on an unavailable initial permit lookup.
                self.unavailable();
                "view-unavailable"
            }
            Interrupted::Unavailable => {
                self.observe_parent(None, recent);
                self.unavailable();
                "view-unavailable"
            }
            Interrupted::Expired => {
                *last = (*last).max(self.round);
                "past-clock"
            }
        }
    }

    /// A temporary absence of the native reader is not a refusal of a
    /// permit. Retry it once at the next tick, never in a tight loop.
    pub(super) fn unavailable(&mut self) {
        if !self.retried_view {
            self.retried_view = true;
            self.retry = Some("retry-view");
        }
    }

    pub(super) fn finish(
        &mut self,
        outcome: &Result<Production, String>,
        arrivals: Arrivals,
        recent: &mut Recent,
        last: &mut u64,
    ) -> &'static str {
        match outcome {
            Ok(Production::InterruptedUnsigned(reason)) => self.interrupted(*reason, recent, last),
            Ok(Production::CandidateLostUnsigned) => {
                self.retry = Some("candidate-lost");
                "deferred-unsigned"
            }
            Ok(Production::EmptyUnsigned | Production::DeferredUnsigned) => {
                self.empty_at = Some(arrivals);
                if matches!(outcome, Ok(Production::EmptyUnsigned)) { "empty-unsigned" } else { "deferred-unsigned" }
            }
            Ok(Production::Submitted(_)) | Err(_) => {
                *last = (*last).max(self.round);
                match outcome {
                    Ok(_) => "submitted",
                    Err(err) if err.starts_with(super::ROUND_PAST_THE_CLOCK_FLOOR) => "past-clock",
                    Err(_) => "production-error",
                }
            }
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

#[derive(Clone)]
pub(super) struct Submitted {
    candidate: Hash64,
    parent: Hash64,
    round: u64,
    orders: std::sync::Arc<BTreeMap<Hash64, Hash64>>,
}

impl Submitted {
    pub(super) fn capture(candidate: Hash64, parent: Hash64, round: u64, body: &[Transaction]) -> Self {
        let orders = body.iter().skip(1).filter(|tx| limit(tx)).take(CACHE_LIMIT).map(|tx| (tx.id(), hashing::tx::hash(tx))).collect();
        Self { candidate, parent, round, orders: std::sync::Arc::new(orders) }
    }
}

#[derive(Clone, Default)]
pub(super) struct Recent(VecDeque<Submitted>);

impl Recent {
    pub(super) fn observe_parent(&mut self, parent: Option<Hash64>) -> bool {
        let before = self.0.len();
        self.0.retain(|b| Some(b.parent) == parent);
        self.0.len() != before
    }

    // Local acceptance is provisional. Recheck at most two local candidates
    // before deferring anything, including after a same-sink IBD handover.
    pub(super) fn revalidate(&mut self, mut status: impl FnMut(Hash64) -> Option<BlockStatus>) -> bool {
        let before = self.0.len();
        self.0.retain(|b| status(b.candidate).is_some_and(BlockStatus::is_utxo_valid_or_pending));
        self.0.len() != before
    }

    pub(super) fn submitted(&mut self, mut block: Submitted) {
        // Only a new local submission can open a hold. A replay or a parent
        // needed by a new child must not renew an existing deadline.
        if self.0.back().is_some_and(|b| b.parent == block.parent && b.round >= block.round) {
            return;
        }
        self.0.retain(|b| b.parent == block.parent && matches!(block.round.checked_sub(b.round), Some(1..=HOLD_ROUNDS)));
        std::sync::Arc::make_mut(&mut block.orders).retain(|id, hash| !self.0.iter().any(|b| b.orders.get(id) == Some(&*hash)));
        if !block.orders.is_empty() {
            while self.0.len() >= HOLD_ROUNDS as usize {
                self.0.pop_front();
            }
            self.0.push_back(block);
        }
    }

    /// Prune at the round boundary before sharing the immutable snapshot
    /// with the blocking builder. No live consensus or pool handle escapes.
    pub(super) fn refill(
        &mut self,
        parent: Hash64,
        round: u64,
    ) -> impl Fn(Hash64, &[Transaction]) -> BTreeSet<Hash64> + Send + 'static + use<> {
        self.0.retain(|b| b.parent == parent && matches!(round.checked_sub(b.round), Some(1..=HOLD_ROUNDS)));
        let snapshot = self.clone();
        move |selected: Hash64, batch: &[Transaction]| {
            if selected != parent || snapshot.0.is_empty() {
                return BTreeSet::new();
            }
            snapshot.held_ids(batch)
        }
    }

    // Batches supplied by the selector have no coinbase. Use exactly the
    // same dependency closure when the final template is checked again.
    fn held_ids(&self, body: &[Transaction]) -> BTreeSet<Hash64> {
        // Only index IDs already in the bounded cache. A second occurrence,
        // including a different witness, must go through normal validation.
        let mut seen = BTreeSet::new();
        let mut skip = BTreeMap::new();
        for (i, tx) in body.iter().enumerate() {
            let id = tx.id();
            if !self.0.iter().any(|b| b.orders.contains_key(&id)) {
                continue;
            }
            if !seen.insert(id) {
                skip.remove(&id);
            } else if limit(tx) {
                let hash = hashing::tx::hash(tx);
                if self.0.iter().any(|b| b.orders.get(&id) == Some(&hash)) {
                    skip.insert(id, i);
                }
            }
        }
        if skip.is_empty() {
            return BTreeSet::new();
        }
        // Keep all ancestors needed by retained children, regardless of
        // template order. Each cached parent enters the worklist at most
        // once. Unrelated repeats and complete duplicate packages can wait.
        let mut needed = Vec::new();
        for (i, tx) in body.iter().enumerate() {
            if skip.contains_key(&tx.id()) {
                continue;
            }
            needed.push(i);
            while let Some(child) = needed.pop() {
                for input in &body[child].inputs {
                    if let Some(parent) = skip.remove(&input.previous_outpoint.transaction_id) {
                        needed.push(parent);
                    }
                }
            }
            if skip.is_empty() {
                return BTreeSet::new();
            }
        }
        skip.into_keys().collect()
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
        let skip = self.held_ids(&body[1..]);
        if skip.is_empty() { return Ok(0); }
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
    fn interrupted_read_reopens_the_original_view_once_without_granting_a_permit() {
        for (reason, outcome) in [
            (Interrupted::Parent, "changed-parent"),
            (Interrupted::Daa, "changed-daa"),
            (Interrupted::Publication, "changed-generation"),
        ] {
            let mut dispatch = Dispatch::default();
            let mut recent = Recent::default();
            let mut last = 7;
            let poll = |d: &mut Dispatch, last| d.poll(hash(1), 90, 8, last, (1, 2, 3));
            assert!(poll(&mut dispatch, last));
            let second = if reason == Interrupted::Publication { Ok(10) } else { Err(reason) };
            let mut checks = [Ok(9), second].into_iter();
            let stale = read_current(|| true, || checks.next().unwrap(), || "stale");
            assert_eq!(stale, Err(reason));
            assert_eq!(dispatch.interrupted(stale.unwrap_err(), &mut recent, &mut last), outcome);
            assert_eq!(last, 7);
            assert!(!dispatch.due(8, 8199));
            assert!(dispatch.due(8, 8200));
            assert!(poll(&mut dispatch, last));
            assert_eq!(dispatch.wake(), "retry-changed");
            // A valid reader with no permit never reopens on demand.
            assert_eq!(read_current(|| true, || Ok(11), || false), Ok((false, Publication(11))));
            assert!(!dispatch.poll(hash(1), 90, 8, last, (2, 3, 4)));
            assert_eq!(dispatch.reads(), 2);
        }
    }

    #[test]
    fn stale_unsigned_template_is_discarded_even_when_the_selected_parent_returns() {
        for (observed, reason, outcome) in [
            (Ok(22), Interrupted::Publication, "changed-generation"),
            (Err(Interrupted::Daa), Interrupted::Daa, "changed-daa"),
            (Err(Interrupted::Parent), Interrupted::Parent, "changed-parent"),
        ] {
            let mut dispatch = Dispatch::default();
            let mut recent = Recent::default();
            let mut last = 7;
            let arrivals = (1, 2, 3);
            assert!(dispatch.poll(hash(1), 90, 8, last, arrivals));
            let (_, publication) = read_current(|| true, || Ok(20), || ()).unwrap();
            assert_eq!(publication.recheck(|| true, || Ok(20)), Ok(()));
            let changed = publication.recheck(|| true, || observed).unwrap_err();
            assert_eq!(changed, reason);
            let result = Ok(Production::InterruptedUnsigned(changed));
            assert_eq!(dispatch.finish(&result, arrivals, &mut recent, &mut last), outcome);
            assert_eq!(last, 7);
            assert!(!dispatch.due(8, 8199));
            assert!(dispatch.poll(hash(1), 90, 8, last, arrivals));
            assert_eq!(dispatch.wake(), "retry-changed");
            assert_eq!(dispatch.finish(&Ok(Production::EmptyUnsigned), arrivals, &mut recent, &mut last), "empty-unsigned");
            assert!(!dispatch.poll(hash(1), 90, 8, last, arrivals));
            assert!(dispatch.poll(hash(1), 90, 8, last, (1, 2, 4)));
            assert_eq!(dispatch.wake(), "demand");
        }
    }

    #[test]
    fn late_recheck_seals_the_slot_even_if_the_publication_changed() {
        let mut dispatch = Dispatch::default();
        let mut recent = Recent::default();
        let mut last = 3;
        assert!(dispatch.poll(hash(1), 90, 4, last, (0, 1, 2)));
        let (_, publication) = read_current(|| true, || Ok(7), || ()).unwrap();
        let mut clock = [true, false].into_iter();
        let reason = publication.recheck(|| clock.next().unwrap(), || Ok(8)).unwrap_err();
        assert_eq!(reason, Interrupted::Expired);
        assert_eq!(dispatch.finish(&Ok(Production::InterruptedUnsigned(reason)), (0, 1, 2), &mut recent, &mut last), "past-clock");
        assert_eq!(last, 4);
        assert!(!dispatch.poll(hash(2), 91, 4, last, (1, 1, 3)));
    }

    #[test]
    fn initial_and_last_permit_reads_share_one_retry_and_keep_live_order_holds() {
        for initial in [false, true] {
            let mut dispatch = Dispatch::default();
            let mut recent = Recent::default();
            let mut last = 7;
            let arrivals = (1, 2, 3);
            recent.submitted(Submitted::capture(hash(9), hash(1), 7, &[coinbase(), order(1, false)]));
            let missing = Ok(Production::InterruptedUnsigned(Interrupted::MissingPermitView));
            assert!(dispatch.poll(hash(1), 90, 8, last, arrivals));
            if initial {
                dispatch.unavailable();
            } else {
                assert_eq!(dispatch.finish(&missing, arrivals, &mut recent, &mut last), "view-unavailable");
            }
            assert!(!dispatch.due(8, 8199));
            assert!(dispatch.due(8, 8200));
            assert!(dispatch.poll(hash(1), 90, 8, last, arrivals));
            assert_eq!(dispatch.wake(), "retry-view");
            assert_eq!(dispatch.finish(&missing, arrivals, &mut recent, &mut last), "view-unavailable");
            assert_eq!(last, 7);
            assert!(!dispatch.poll(hash(1), 90, 8, last, (2, 3, 4)));
            assert_eq!(dispatch.reads(), 2);
            assert_eq!(recent.0.len(), 1);
        }
    }

    #[test]
    fn unsigned_retries_share_the_single_unavailable_retry_and_total_read_limit() {
        let mut dispatch = Dispatch::default();
        let mut recent = Recent::default();
        let mut last = 3;
        let unavailable = Ok(Production::InterruptedUnsigned(Interrupted::Unavailable));
        let arrivals = (0, 1, 2);
        for n in 1..=MAX_READS {
            let parent = hash(n.saturating_sub(1).max(1));
            assert!(dispatch.poll(parent, 90, 4, last, arrivals));
            assert_eq!(dispatch.reads(), n);
            if n >= 3 { assert_eq!(dispatch.wake(), "new-view"); }
            if n == 2 { assert_eq!(dispatch.wake(), "retry-view"); }
            assert_eq!(dispatch.finish(&unavailable, arrivals, &mut recent, &mut last), "view-unavailable");
            if n >= 2 { assert!(!dispatch.poll(parent, 90, 4, last, arrivals)); }
        }
        assert!(!dispatch.poll(hash(9), 99, 4, last, arrivals));
    }

    #[test]
    fn interrupted_probes_share_the_deadline_and_the_read_cap() {
        use std::time::{Duration, Instant};
        let mut d = Dispatch::default();
        let mut recent = Recent::default();
        let mut last = 3;
        let start = Instant::now();
        for i in 0..MAX_READS {
            assert!(d.poll(hash(1), 9, 4, last, (1, 1, 1)));
            let elapsed = if i == 0 { 4_500 } else { 4_300 };
            let now = start + Duration::from_millis(u64::from(i));
            assert_eq!(d.limit_deadline(now, elapsed), start + Duration::from_millis(500));
            assert_eq!(d.interrupted(Interrupted::Parent, &mut recent, &mut last), "changed-parent");
        }
        assert!(!d.poll(hash(1), 9, 4, last, (1, 1, 1)));
        assert!(!d.poll(hash(2), 10, 4, last, (2, 2, 2)));
        assert!(d.poll(hash(2), 10, 5, last, (2, 2, 2)));
        assert_eq!(d.wake(), "initial");
    }

    #[test]
    fn expiry_or_reader_failure_while_rechecking_cannot_renew_a_round() {
        let mut clock = [true, false].into_iter();
        let expired: Result<((), Publication), _> = read_current(
            || clock.next().unwrap(), || Ok(0), || panic!("started a late permit lookup"),
        );
        assert_eq!(expired, Err(Interrupted::Expired));
        let mut d = Dispatch::default();
        let mut recent = Recent::default();
        let mut last = 0;
        assert!(d.poll(hash(1), 90, 1, last, (0, 0, 0)));
        d.interrupted(Interrupted::Unavailable, &mut recent, &mut last);
        assert!(d.poll(hash(1), 90, 1, last, (0, 0, 0)));
        assert_eq!(d.wake(), "retry-view");
        d.interrupted(Interrupted::Daa, &mut recent, &mut last);
        assert!(d.poll(hash(1), 90, 1, last, (0, 0, 0)));
        d.interrupted(Interrupted::Unavailable, &mut recent, &mut last);
        assert!(!d.poll(hash(1), 90, 1, last, (0, 0, 0)));
        assert!(d.poll(hash(2), 91, 1, last, (0, 0, 0)));
        assert_eq!(d.interrupted(expired.unwrap_err(), &mut recent, &mut last), "past-clock");
        assert_eq!(last, 1);
        assert!(!d.poll(hash(3), 92, 1, last, (1, 2, 3)));
    }

    #[test]
    fn retry_and_wall_rollback_cannot_renew_the_unsigned_deadline() {
        use std::time::{Duration, Instant};
        let mut dispatch = Dispatch::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert!(dispatch.poll(hash(1), 2, 7, 6, (0, 0, 0)));
        assert_eq!(dispatch.limit_deadline(start, 7_500), at(500));
        assert!(dispatch.poll(hash(2), 2, 7, 6, (0, 0, 0)));
        assert_eq!(dispatch.limit_deadline(at(200), 7_300), at(500));
        assert!(dispatch.poll(hash(3), 2, 7, 6, (0, 0, 0)));
        assert_eq!(dispatch.limit_deadline(at(300), 7_900), at(400));
        assert!(dispatch.poll(hash(3), 2, 8, 6, (0, 0, 0)));
        assert_eq!(dispatch.limit_deadline(at(400), 8_000), at(1400));
    }

    #[test]
    fn wake_phase_tracks_the_genesis_offset_without_issuing_a_round() {
        assert_eq!(first_delay(7, 7), 0);
        assert_eq!(first_delay(8, 7), 199);
        assert_eq!(first_delay(1006, 7), 1);
        assert_eq!(first_delay(1007, 7), 0);
        assert_eq!(first_delay(0, 7), 0);
        for now in 1234..=3234 {
            let wait = first_delay(now, 1234);
            assert!(wait < 200);
            assert_eq!((now + wait - 1234) % 200, 0);
        }
    }

    #[test]
    fn retries_do_not_consume_future_phases_after_a_clock_correction() {
        let mut d = Dispatch::default();
        let mut last = 2;
        for read in 0..5 {
            let at = 3000 + read * 200;
            if read > 0 { assert!(!d.due(3, at - 1)); }
            assert!(d.due(3, at));
            let arrivals = (read, 0, 0);
            assert!(d.poll(hash(1), 3, 3, last, arrivals));
            d.finish(&Ok(Production::EmptyUnsigned), arrivals, &mut Recent::default(), &mut last);
            assert!(!d.due(3, at));
            assert!(!d.due(3, 3000));
        }
        assert!(!d.due(3, 3999));
        assert!(!d.due(2, 2999));
        assert!(d.due(4, 4000));
        assert!(d.poll(hash(1), 3, 4, last, (7, 0, 0)));
        assert_eq!(d.reads(), 1);
    }

    #[test]
    fn parent_acceptance_can_unlock_a_cancel_without_new_mempool_admissions() {
        let mut d = Dispatch::default();
        let mut last = 7;
        for revision in 10..15 {
            let snapshot = (4, 9, revision);
            assert!(d.poll(hash(1), 7, 8, last, snapshot));
            assert_eq!(d.wake(), if revision == 10 { "initial" } else { "demand" });
            d.finish(&Ok(Production::EmptyUnsigned), snapshot, &mut Recent::default(), &mut last);
            assert!(!d.poll(hash(1), 7, 8, last, snapshot));
        }
        assert_eq!(d.reads(), MAX_READS);
        assert!(!d.poll(hash(1), 7, 8, last, (4, 9, 15)));
        assert!(d.poll(hash(1), 7, 9, last, (4, 9, 15)));
        assert!(!d.poll(hash(1), 7, 9, last, (4, 9, 16))); // no permit
        assert!(d.poll(hash(2), 7, 9, last, (4, 9, 16)));
        assert_eq!(d.wake(), "new-view");
        d.unavailable();
        assert!(d.poll(hash(2), 7, 9, last, (4, 9, 17)));
        assert_eq!(d.wake(), "retry-view");
        d.finish(&Ok(Production::Submitted(hash(3))), (4, 9, 17), &mut Recent::default(), &mut last);
        assert!(!d.poll(hash(3), 8, 9, last, (4, 9, 18)));
    }

    #[test]
    fn plan_is_bound_to_the_live_sink_and_round() {
        assert!(matches_plan(hash(1), 7, hash(1), 7));
        assert!(!matches_plan(hash(2), 7, hash(1), 7));
        assert!(!matches_plan(hash(1), 8, hash(1), 7));
    }

    #[test]
    fn same_second_retry_requires_fresh_demand_or_a_new_selected_view() {
        let mut d = Dispatch::default();
        let mut last = 58;
        let empty = Ok(Production::EmptyUnsigned);
        assert!(d.poll(hash(1), 9, 60, last, (0, 0, 0)));
        d.finish(&empty, (0, 0, 0), &mut Recent::default(), &mut last);
        assert_eq!(last, 58);
        assert!(!d.poll(hash(1), 9, 60, last, (0, 0, 0)));
        assert!(d.poll(hash(1), 9, 60, last, (1, 0, 0)));
        d.finish(&empty, (1, 0, 0), &mut Recent::default(), &mut last);
        assert!(d.poll(hash(1), 9, 60, last, (1, 1, 0)));
        assert!(!d.poll(hash(1), 9, 60, last, (2, 1, 0))); // no empty result
        assert!(d.poll(hash(2), 9, 60, last, (2, 1, 0)));
        assert!(d.poll(hash(2), 10, 60, last, (2, 1, 0)));
        assert!(!d.poll(hash(3), 11, 60, last, (2, 2, 0)));
        assert!(d.poll(hash(3), 11, 61, last, (2, 2, 0)));
        assert!(!d.poll(hash(3), 11, 60, last, (3, 3, 0)));
    }

    #[test]
    fn submitted_or_ambiguous_outcome_seals_the_round_across_parent_changes() {
        for outcome in [Ok(Production::Submitted(hash(7))), Err("ambiguous after reservation".to_owned())] {
            let mut d = Dispatch::default();
            let mut last = 58;
            assert!(d.poll(hash(1), 9, 60, last, (1, 1, 0)));
            d.finish(&outcome, (1, 1, 0), &mut Recent::default(), &mut last);
            assert_eq!(last, 60);
            assert!(!d.poll(hash(2), 10, 60, last, (2, 2, 0)));
            assert!(!Dispatch::default().poll(hash(3), 10, 60, last, (3, 3, 0)));
            assert!(d.poll(hash(2), 10, 61, last, (2, 2, 0)));
        }
    }

    #[test]
    fn no_grant_is_not_repolled_on_mempool_churn_and_transient_retry_is_bounded() {
        let mut d = Dispatch::default();
        assert!(d.poll(hash(1), 9, 60, 58, (0, 0, 0)));
        d.unavailable();
        assert!(d.poll(hash(1), 9, 60, 58, (0, 0, 0)));
        d.unavailable();
        assert!(!d.poll(hash(1), 9, 60, 58, (1, 1, 0)));
        assert!(d.poll(hash(1), 9, 61, 58, (1, 1, 0)));
        assert!(!d.poll(hash(1), 9, 61, 58, (1, 2, 0)));
    }

    #[test]
    fn only_successful_submission_defers_limit_and_keeps_fee_positions() {
        let mut cache = Recent::default();
        let original = vec![coinbase(), order(1, false), order(2, true), order(3, false)];
        let mut submitted = original.clone();
        submitted.pop();
        let entry = Submitted::capture(hash(10), hash(1), 10, &submitted);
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
        cache.submitted(Submitted::capture(hash(10), hash(1), 10, &original));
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
        cache.observe_parent(Some(hash(2)));
        assert_eq!(cache.filter(hash(1), 11, &mut original.clone(), &mut vec![1]), Ok(0));
    }

    fn spends(n: u8, parent: &Transaction, cancel: bool) -> Transaction {
        let mut child = order(n, cancel);
        child.inputs[0].previous_outpoint.transaction_id = parent.id();
        child.finalize();
        child
    }

    #[test]
    fn brief_parent_loss_retries_empty_held_demand_without_reopening_the_round() {
        for lost in [Some(hash(2)), None] {
            let mut cache = Recent::default();
            let original = vec![coinbase(), order(1, false)];
            cache.submitted(Submitted::capture(hash(10), hash(1), 10, &original));
            let mut d = Dispatch::default();
            let mut last = 10;
            assert!(d.poll(hash(1), 9, 11, last, (1, 0, 0)));
            assert_eq!(cache.filter(hash(1), 11, &mut original.clone(), &mut vec![7]), Ok(1));
            d.finish(&Ok(Production::DeferredUnsigned), (1, 0, 0), &mut cache, &mut last);
            d.observe_parent(Some(hash(1)), &mut cache);
            assert!(!d.poll(hash(1), 9, 11, last, (1, 0, 0)));
            d.observe_parent(lost, &mut cache);
            d.observe_parent(Some(hash(1)), &mut cache);
            assert!(d.poll(hash(1), 9, 11, last, (1, 0, 0)));
            assert_eq!(d.reads(), 2);
            assert_eq!(cache.filter(hash(1), 11, &mut original.clone(), &mut vec![7]), Ok(0));
            d.finish(&Ok(Production::Submitted(hash(11))), (1, 0, 0), &mut cache, &mut last);
            cache.submitted(Submitted::capture(hash(11), hash(1), 11, &original));
            d.observe_parent(lost, &mut cache);
            assert!(!d.poll(hash(1), 9, 11, last, (2, 0, 0)));
        }
    }

    #[test]
    fn same_sink_loss_releases_only_disqualified_orders_within_the_unsigned_round() {
        use BlockStatus::*;
        for lost in [None, Some(StatusHeaderOnly), Some(StatusInvalid), Some(StatusDisqualifiedFromChain)] {
            let mut cache = Recent::default();
            let original = vec![coinbase(), order(1, false), order(2, false)];
            for i in 1..=2 {
                cache.submitted(Submitted::capture(hash(i), hash(9), 9 + u64::from(i), &[coinbase(), original[i as usize].clone()]));
            }
            let mut d = Dispatch::default();
            let mut last = 11;
            assert!(d.poll(hash(9), 7, 12, last, (0, 0, 0)));
            assert_eq!(cache.filter(hash(9), 12, &mut original.clone(), &mut vec![4, 5]), Ok(2));
            d.finish(&Ok(Production::EmptyUnsigned), (0, 0, 0), &mut cache, &mut last);
            d.revalidate_empty(12, &mut cache, |_| Some(StatusUTXOPendingVerification));
            assert!(!d.poll(hash(9), 7, 12, last, (0, 0, 0)));
            d.revalidate_empty(12, &mut cache, |id| if id == hash(1) { lost } else { Some(StatusUTXOValid) });
            assert!(d.poll(hash(9), 7, 12, last, (0, 0, 0)));
            assert_eq!(d.reads(), 2);
            let (mut body, mut fees) = (original.clone(), vec![4, 5]);
            assert_eq!(cache.filter(hash(9), 12, &mut body, &mut fees), Ok(1));
            assert_eq!((body, fees), (vec![coinbase(), original[1].clone()], vec![4]));
            d.finish(&Ok(Production::Submitted(hash(12))), (0, 0, 0), &mut cache, &mut last);
            d.revalidate_empty(12, &mut cache, |_| panic!("a signed round is sealed"));
            assert!(!d.poll(hash(9), 7, 12, last, (1, 0, 0)));
        }
    }

    #[test]
    fn stalled_clock_bounds_status_probes_and_keeps_permit_refusals_closed() {
        let mut cache = Recent::default();
        cache.submitted(Submitted::capture(hash(1), hash(9), 10, &[coinbase(), order(1, false)]));
        let mut d = Dispatch::default();
        let mut last = 10;
        assert!(d.poll(hash(9), 7, 11, last, (0, 0, 0)));
        d.revalidate_empty(11, &mut cache, |_| panic!("only an empty template may wake"));
        d.finish(&Ok(Production::EmptyUnsigned), (0, 0, 0), &mut cache, &mut last);
        let mut checks = 0;
        for _ in 0..20 {
            d.revalidate_empty(11, &mut cache, |_| {
                checks += 1;
                Some(BlockStatus::StatusUTXOValid)
            });
            assert!(!d.poll(hash(9), 7, 11, last, (0, 0, 0)));
        }
        assert_eq!(checks, MAX_READS);
        assert!(d.poll(hash(9), 7, 12, last, (0, 0, 0)));
        d.finish(&Ok(Production::EmptyUnsigned), (0, 0, 0), &mut cache, &mut last);
        d.revalidate_empty(12, &mut cache, |_| None);
        assert!(d.poll(hash(9), 7, 12, last, (0, 0, 0)));
    }

    #[test]
    fn new_child_preserves_only_its_own_ancestors_and_does_not_extend_their_hold() {
        let mut cache = Recent::default();
        let first = order(1, false);
        let second = spends(2, &first, false);
        let other = order(3, false);
        let original = vec![coinbase(), first.clone(), other, second.clone()];
        cache.submitted(Submitted::capture(hash(10), hash(1), 10, &original));
        let mut body = original.clone();
        let cancel = spends(4, &second, true);
        body.push(cancel.clone());
        let mut fees = vec![5, 6, 7, 8];
        assert_eq!(cache.filter(hash(1), 11, &mut body, &mut fees), Ok(1));
        assert_eq!(body, vec![coinbase(), first.clone(), second.clone(), cancel]);
        assert_eq!(fees, vec![5, 7, 8]);

        let fresh = order(5, false);
        body.push(fresh.clone());
        cache.submitted(Submitted::capture(hash(11), hash(1), 11, &body));
        let mut repeated = original.clone();
        assert_eq!(cache.filter(hash(1), 12, &mut repeated, &mut vec![5, 6, 7]), Ok(3));
        assert_eq!(repeated, vec![coinbase()]);
        let mut later = vec![coinbase(), first, second, fresh];
        let mut fees = vec![5, 7, 9];
        assert_eq!(cache.filter(hash(1), 13, &mut later, &mut fees), Ok(1));
        assert_eq!(later, vec![coinbase(), original[1].clone(), original[3].clone()]);
        assert_eq!(fees, vec![5, 7]);
    }

    #[test]
    fn ambiguous_witness_keeps_both_versions_without_repeating_unrelated_orders() {
        let mut cache = Recent::default();
        let limit = order(1, false);
        let mut changed = limit.clone();
        changed.inputs[0].signature_script = vec![9];
        changed.finalize();
        let original = vec![coinbase(), limit.clone(), order(2, false)];
        cache.submitted(Submitted::capture(hash(10), hash(1), 10, &original));
        for (a, b) in [(limit.clone(), changed.clone()), (changed, limit)] {
            let mut body = vec![coinbase(), a.clone(), original[2].clone(), b.clone()];
            let mut fees = vec![11, 12, 13];
            assert_eq!(cache.filter(hash(1), 11, &mut body, &mut fees), Ok(1));
            assert_eq!(body, vec![coinbase(), a, b]);
            assert_eq!(fees, vec![11, 13]);
        }
    }

    #[test]
    fn unavailable_or_disqualified_candidates_cannot_hold_orders_at_the_same_sink() {
        use BlockStatus::*;
        let original = vec![coinbase(), order(1, false)];
        for lost in [None, Some(StatusHeaderOnly), Some(StatusInvalid), Some(StatusDisqualifiedFromChain)] {
            let mut cache = Recent::default();
            cache.submitted(Submitted::capture(hash(10), hash(1), 10, &original));
            cache.submitted(Submitted::capture(hash(11), hash(1), 11, &[coinbase(), order(2, false)]));
            cache.revalidate(|id| if id == hash(10) { lost } else { Some(StatusUTXOPendingVerification) });
            let mut body = vec![coinbase(), order(1, false), order(2, false)];
            let mut fees = vec![7, 8];
            assert_eq!(cache.filter(hash(1), 12, &mut body, &mut fees), Ok(1));
            assert_eq!(body, original);
            assert_eq!(fees, vec![7]);
            cache.observe_parent(None);
            cache.observe_parent(Some(hash(1)));
            cache.revalidate(|_| Some(StatusUTXOValid));
            assert_eq!(cache.filter(hash(1), 12, &mut vec![coinbase(), order(2, false)], &mut vec![8]), Ok(0));
        }
    }

    #[test]
    fn cannot_drop_coinbase_or_repair_broken_fee_vectors() {
        let mut cache = Recent::default();
        let mut body = vec![coinbase(), order(1, false)];
        cache.submitted(Submitted::capture(hash(10), hash(1), 10, &body));
        assert!(cache.filter(hash(1), 11, &mut body, &mut vec![]).is_err());
        assert_eq!(body.len(), 2);
        assert!(cache.filter(hash(1), 11, &mut vec![], &mut vec![]).is_err());
        let mut fees = vec![100];
        assert_eq!(cache.filter(hash(1), 11, &mut body, &mut fees), Ok(1));
        assert_eq!(body, vec![coinbase()]);
        assert!(fees.is_empty());
    }
}
