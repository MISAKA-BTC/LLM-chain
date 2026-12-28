//! T13 producer policy. The selected-state permit view remains the authority.
//! No remote advertisement, template or rejected submission can suppress a tx.
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    blockstatus::BlockStatus,
    hashing,
    palw_execution_lane_v1::PALW_EXEC_ROUND_MS,
    palw_state_v2::moe3_order::{Order, POSITION_TAG, Side, batch, provisional::template_nonce_period_hint},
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

pub(super) mod clock;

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
pub(super) fn matches_plan(tip: Hash64, round: u64, expected_slot: Option<u64>, selected: Hash64, signed: u64, slot: u64) -> bool {
    tip == selected && round == signed && expected_slot == Some(slot)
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
    CandidateStatus,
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
    read: impl FnOnce(Publication) -> T,
) -> Result<(T, Publication), Interrupted> {
    let publication = Publication(checked_generation(&mut within_round, &mut check_view)?);
    let view = read(publication);
    publication.recheck(within_round, check_view)?;
    Ok((view, publication))
}

// Do not keep a retired consensus or its database alive between ticks.
type Owner = std::sync::Weak<dyn ConsensusApi>;

/// The old and newly sampled generation and whether their owners differ.
/// A hint for the local poll only. No address or database ID is exported.
pub(super) type PublicationChange = (u64, u64, bool);

#[derive(Default)]
pub(super) struct Dispatch {
    deadline: Option<std::time::Instant>,
    round: u64,
    observed: Option<(Hash64, u64)>,
    reads: u8,
    empty_at: Option<Arrivals>,
    empty_publication: Option<(Owner, Publication)>,
    status_checks: u8,
    publication_checks: u8,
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
    // No unsigned work or locally observed carrier survives a new
    // import. Only a previously empty/deferred result may wake again.
    pub(super) fn import_changed(&mut self, recent: &mut Recent) {
        *recent = Recent::default();
        self.empty_publication = None;
        if self.empty_at.take().is_some() {
            self.retry = Some("candidate-lost");
        }
    }

    /// Called only after poll accepts the observed round. A wall clock
    /// correction or new parent cannot extend this round's local budget.
    pub(super) fn limit_deadline(&mut self, sampled: std::time::Instant, elapsed_ms: u64) -> std::time::Instant {
        let left = PALW_EXEC_ROUND_MS - elapsed_ms % PALW_EXEC_ROUND_MS;
        let end = sampled + std::time::Duration::from_millis(left);
        let end = self.deadline.map_or(end, |previous| previous.min(end));
        self.deadline = Some(end);
        end
    }

    fn window_open(&self) -> bool {
        self.deadline.is_none_or(|end| std::time::Instant::now() < end)
    }

    /// Timer delays and wall-clock corrections must not spend the later
    /// probes early. Keep unused capacity, but never replay a missed round.
    pub(super) fn due(&self, round: u64, elapsed_ms: u64) -> bool {
        // Never let the previous round's deadline suppress a fresh slot.
        round > self.round
            || (round == self.round && u64::from(self.reads) * POLL_MS <= elapsed_ms % PALW_EXEC_ROUND_MS && self.window_open())
    }

    /// The counters are hints that fresh transactions might exist. They
    /// never supply a permit or allow a previously signed round to reopen.
    pub(super) fn poll(&mut self, parent: Hash64, daa: u64, now: u64, last: u64, arrivals: Arrivals) -> bool {
        // Status and publication probes run between due() and poll().
        // Don't queue another history lookup if they exhausted the window.
        if now <= last || now < self.round || (now == self.round && !self.window_open()) {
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
        self.empty_publication = None;
        self.empty_at = None;
        self.reads += 1;
        true
    }

    /// Save the permit read's actual publication, not a later clock sample.
    /// Call only after finish. No refusal, ambiguous reservation, missing
    /// view or signed result can arm this wake.
    pub(super) fn remember_empty(&mut self, owner: Owner, publication: Publication) -> Option<u64> {
        // A carrier lost during refill also produced a deferred empty
        // template. Report its generation, but keep the higher priority
        // candidate-lost wake instead of arming a second one.
        if self.retry == Some("candidate-lost") {
            return Some(publication.0);
        }
        self.empty_at?;
        self.empty_publication = Some((owner, publication));
        Some(publication.0)
    }

    /// Same sink and DAA need not imply the same transaction eligibility.
    /// Probe only after the timer and candidate status checks. poll still
    /// owns the attempt cap, monotonic deadline and signing high-water mark.
    pub(super) fn refresh_empty(
        &mut self, parent: Hash64, daa: u64, round: u64,
        sample: impl FnOnce() -> (Owner, Option<u64>),
    ) -> Option<PublicationChange> {
        if self.observed != Some((parent, daa)) || self.round != round || self.retry.is_some()
            || self.empty_at.is_none() || self.reads >= MAX_READS || self.publication_checks >= MAX_READS || !self.window_open()
        {
            return None;
        }
        let (prior, old) = self.empty_publication.as_ref()?;
        // Even an unavailable or unchanged publication costs a read.
        // Status probes have no work when the carrier cache is empty.
        self.publication_checks += 1;
        let (owner, generation) = sample();
        if !self.window_open() { return None; }
        let generation = generation?;
        let replaced = !prior.ptr_eq(&owner);
        if !replaced && old.0 == generation {
            return None;
        }
        self.retry = Some("new-publication");
        Some((old.0, generation, replaced))
    }

    // A publication can change while both the selected branch and the
    // admission contract stay put. Only retain local observations in the
    // same instance at exactly the same candidate DAA. A weak reference
    // keeps neither an old consensus nor its backing database open.
    pub(super) fn observe_view(&mut self, parent: Hash64, daa: u64, owner: Owner, recent: &mut Recent) {
        let same = recent.scope.as_ref().is_some_and(|(prior, score)| prior.ptr_eq(&owner) && *score == daa);
        self.observe_parent(same.then_some(parent), recent);
        recent.scope = Some((owner, daa));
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
    pub(super) fn revalidate_empty(
        &mut self, now: u64, recent: &mut Recent,
        mut generation: impl FnMut() -> Result<u64, Interrupted>,
        status: impl FnMut(Hash64) -> StatusRead,
    ) {
        if now != self.round || self.empty_at.is_none() || self.reads >= MAX_READS || self.status_checks >= MAX_READS
            || recent.blocks.is_empty()
        {
            return;
        }
        self.status_checks += 1;
        // An inconclusive probe cannot wake an empty template or release
        // another carrier. Bracket this status-only read with its own view.
        let live = || self.window_open();
        let checked = checked_generation(live, &mut generation).and_then(|first| {
            recent.revalidate_checked(status, || Publication(first).recheck(live, &mut generation).err())
        });
        match checked {
            Ok(true) => {
                self.empty_at = None;
                self.retry = Some("candidate-lost");
            }
            // A branch or contract change invalidates the old scope even
            // when the next tick happens to sample the original pair.
            Err(Interrupted::Parent | Interrupted::Daa) => self.observe_parent(None, recent),
            _ => {}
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
                // A generation change invalidates this template. Keep
                // evidence from earlier accepted carriers until the next
                // view and status checks, without extending their deadline.
                if reason != Interrupted::Publication {
                    self.observe_parent(None, recent);
                }
                self.retry = Some("retry-changed");
                match reason {
                    Interrupted::Parent => "changed-parent",
                    Interrupted::Daa => "changed-daa",
                    _ => "changed-generation",
                }
            }
            Interrupted::MissingPermitView | Interrupted::CandidateStatus | Interrupted::Unavailable => {
                // Lock contention or missing metadata cannot establish a
                // reorg. Keep evidence, not authority: the next probe still
                // checks owner, parent, DAA, expiry and carrier statuses.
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

#[derive(Clone, Copy, Eq, PartialEq)]
struct HeldOrder {
    signed: Hash64,
    first_round: u64,
}

fn within_hold(round: u64, first: u64) -> bool {
    matches!(round.checked_sub(first), Some(1..=HOLD_ROUNDS))
}

#[derive(Clone)]
pub(super) struct Submitted {
    candidate: Hash64,
    parent: Hash64,
    round: u64,
    orders: std::sync::Arc<BTreeMap<Hash64, HeldOrder>>,
}

impl Submitted {
    pub(super) fn capture(candidate: Hash64, parent: Hash64, round: u64, body: &[Transaction]) -> Self {
        let orders = body
            .iter()
            .skip(1)
            .filter(|tx| limit(tx))
            .take(CACHE_LIMIT)
            .map(|tx| (tx.id(), HeldOrder { signed: hashing::tx::hash(tx), first_round: round }))
            .collect();
        Self { candidate, parent, round, orders: std::sync::Arc::new(orders) }
    }
}

#[derive(Clone, Default)]
pub(super) struct Recent {
    blocks: VecDeque<Submitted>,
    scope: Option<(Owner, u64)>,
}

type StatusRead = Result<Option<BlockStatus>, Interrupted>;

enum CarrierRead {
    Complete { lost: bool },
    // No persistent cache mutation on a partial read. Include confirmed
    // losses here too: release them only on a complete observation.
    Pending { unconfirmed: Vec<Hash64> },
}

// The optional store reader distinguishes an unknown block from an I/O
// error. Never promote a failed read to evidence of loss or validity.
pub(super) fn candidate_status(api: &dyn ConsensusApi, hash: Hash64) -> StatusRead {
    api.ibd_block_status_v1(hash).map_err(candidate_status_error)
}

fn candidate_status_error(error: kaspa_consensus_core::errors::consensus::ConsensusError) -> Interrupted {
    use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1 as H};
    match error {
        ConsensusError::History(H::Memory | H::Storage | H::Unavailable, _) => Interrupted::CandidateStatus,
        _ => Interrupted::Unavailable,
    }
}

impl Recent {
    pub(super) fn observe_parent(&mut self, parent: Option<Hash64>) -> bool {
        let before = self.blocks.len();
        self.blocks.retain(|b| Some(b.parent) == parent);
        self.blocks.len() != before
    }

    // Status reads can span a publication change. Discard all staged
    // observations if the view moved, including a successful "not found".
    fn inspect(
        &mut self,
        mut status: impl FnMut(Hash64) -> StatusRead,
        mut interrupted: impl FnMut() -> Option<Interrupted>,
    ) -> Result<CarrierRead, Interrupted> {
        let mut unconfirmed = Vec::new();
        let mut waiting = false;
        for block in &self.blocks {
            let result = status(block.candidate);
            if let Some(reason) = interrupted() { return Err(reason); }
            match result {
                Ok(Some(s)) if s.is_utxo_valid_or_pending() => continue,
                Ok(_) => {}
                // A temporary miss cannot hide a later bad read or a
                // generation change. At most two carriers, each read once.
                Err(Interrupted::CandidateStatus) => waiting = true,
                Err(reason) => return Err(reason),
            }
            unconfirmed.push(block.candidate);
        }
        if waiting {
            return Ok(CarrierRead::Pending { unconfirmed });
        }
        // Losing only a redundant carrier must not consume an unsigned retry.
        let lost = self.blocks.iter().filter(|b| unconfirmed.contains(&b.candidate)).any(|b| {
            b.orders.iter().any(|(id, held)| !self.blocks.iter().any(|other| {
                !unconfirmed.contains(&other.candidate) && other.orders.get(id) == Some(held)
            }))
        });
        self.blocks.retain(|b| !unconfirmed.contains(&b.candidate));
        Ok(CarrierRead::Complete { lost })
    }

    pub(super) fn revalidate_checked(
        &mut self,
        status: impl FnMut(Hash64) -> StatusRead,
        interrupted: impl FnMut() -> Option<Interrupted>,
    ) -> Result<bool, Interrupted> {
        match self.inspect(status, interrupted)? {
            CarrierRead::Complete { lost } => Ok(lost),
            CarrierRead::Pending { .. } => Err(Interrupted::CandidateStatus),
        }
    }

    // A partial read never authorizes refill exclusions, reopens an empty
    // slot or releases a hold. For an unfiltered, independent body the
    // ordinary dependency filter may still use positively checked carriers.
    pub(super) fn revalidate_for_body(
        &mut self,
        status: impl FnMut(Hash64) -> StatusRead,
        interrupted: impl FnMut() -> Option<Interrupted>,
        body: &[Transaction],
        refill_deferred: bool,
        mut open: impl FnMut() -> bool,
    ) -> Result<(bool, Option<Self>), Interrupted> {
        let unconfirmed = match self.inspect(status, interrupted)? {
            CarrierRead::Complete { lost } => return Ok((lost, None)),
            CarrierRead::Pending { unconfirmed } => unconfirmed,
        };
        if refill_deferred || body.len() <= 1 {
            return Err(Interrupted::CandidateStatus);
        }
        let blocks: VecDeque<_> = self.blocks.iter().filter(|b| !unconfirmed.contains(&b.candidate)).cloned().collect();
        // An unreadable carrier cannot veto another witness for the same ID.
        // A readable copy of the exact hold (including its first round) can
        // still defer that repeat. An outpoint alone has no witness, so keep
        // waiting on dependencies with unresolved carrier evidence.
        let unresolved = |id: &Hash64, tx: Option<&Transaction>| {
            let signed = std::cell::OnceCell::new();
            self.blocks.iter().any(|b| {
                if !unconfirmed.contains(&b.candidate) { return false; }
                let Some(held) = b.orders.get(id) else { return false };
                !blocks.iter().any(|live| live.orders.get(id) == Some(held))
                    && tx.is_none_or(|tx| *signed.get_or_init(|| hashing::tx::hash(tx)) == held.signed)
            })
        };
        for tx in &body[1..] {
            if !open() { return Err(Interrupted::Expired); }
            if unresolved(&tx.id(), Some(tx)) { return Err(Interrupted::CandidateStatus); }
            for input in &tx.inputs {
                if !open() { return Err(Interrupted::Expired); }
                if unresolved(&input.previous_outpoint.transaction_id, None) { return Err(Interrupted::CandidateStatus); }
            }
        }
        if !open() { return Err(Interrupted::Expired); }
        Ok((false, Some(Self { blocks, scope: None })))
    }

    pub(super) fn retain_live(&mut self, parent: Hash64, round: u64) {
        self.blocks.retain_mut(|b| {
            if b.parent != parent || !within_hold(round, b.round) {
                return false;
            }
            // A repeated ancestor can expire before the rest of its block.
            if b.orders.values().any(|held| !within_hold(round, held.first_round)) {
                std::sync::Arc::make_mut(&mut b.orders).retain(|_, held| within_hold(round, held.first_round));
            }
            !b.orders.is_empty()
        });
    }

    pub(super) fn submitted(&mut self, mut block: Submitted) {
        // Only a new local submission can open a hold. A replay or a parent
        // needed by a new child must not renew an existing deadline.
        if self.blocks.back().is_some_and(|b| b.parent == block.parent && b.round >= block.round) {
            return;
        }
        self.retain_live(block.parent, block.round);
        // A new child can require the same signed ancestor in a second block.
        // Keep independent evidence if either block disappears, sharing only
        // the original deadline. A different witness starts its own hold.
        for (id, held) in std::sync::Arc::make_mut(&mut block.orders) {
            if let Some(old) = self.blocks.iter().filter_map(|b| b.orders.get(id)).find(|old| old.signed == held.signed) {
                held.first_round = old.first_round;
            }
        }
        if !block.orders.is_empty() {
            while self.blocks.len() >= HOLD_ROUNDS as usize {
                self.blocks.pop_front();
            }
            self.blocks.push_back(block);
        }
    }

    /// Prune at the round boundary before sharing the immutable snapshot
    /// with the blocking builder. No live consensus or pool handle escapes.
    pub(super) fn refill_while<F: Fn() -> bool + Send + 'static>(
        &mut self,
        parent: Hash64,
        round: u64,
        open: F,
    ) -> impl Fn(Hash64, &[Transaction]) -> BTreeSet<Hash64> + Send + 'static + use<F> {
        self.retain_live(parent, round);
        let snapshot = Self { blocks: self.blocks.clone(), scope: None };
        move |selected: Hash64, batch: &[Transaction]| {
            if selected != parent || snapshot.blocks.is_empty() {
                return BTreeSet::new();
            }
            // The selector accepts only complete ID sets. Never publish a
            // partial exclusion on expiry. Its caller checks the same cut
            // before using this batch and discards the expired template.
            let Some(held) = snapshot.held_indices(batch, &open) else { return BTreeSet::new() };
            let mut ids = BTreeSet::new();
            for id in held.into_keys() {
                if !open() { return BTreeSet::new(); }
                ids.insert(id);
            }
            if open() { ids } else { BTreeSet::new() }
        }
    }

    // Batches supplied by the selector have no coinbase. Use exactly the
    // same dependency closure when the final template is checked again.
    fn held_indices(&self, body: &[Transaction], mut open: impl FnMut() -> bool) -> Option<BTreeMap<Hash64, usize>> {
        // Only index IDs already in the bounded cache. A second occurrence,
        // including a different witness, must go through normal validation.
        let mut seen = BTreeSet::new();
        let mut skip = BTreeMap::new();
        let mut position = false;
        for (i, tx) in body.iter().enumerate() {
            if !open() { return None; }
            position |= tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(POSITION_TAG);
            let id = tx.id();
            if !self.blocks.iter().any(|b| b.orders.contains_key(&id)) {
                continue;
            }
            if !seen.insert(id) {
                skip.remove(&id);
            } else if limit(tx) {
                let hash = hashing::tx::hash(tx);
                if self.blocks.iter().any(|b| b.orders.get(&id).is_some_and(|held| held.signed == hash)) {
                    skip.insert(id, i);
                }
            }
        }
        if skip.is_empty() {
            return open().then_some(skip);
        }
        // Limit the index to exact repeats in the local cache. Descending
        // vectors let us pop earlier alternatives once, without picking an
        // arbitrary winner when two orders compete for the same nonce.
        let mut predecessors = BTreeMap::<_, Vec<usize>>::new();
        for (i, tx) in body.iter().enumerate().rev() {
            if !open() { return None; }
            if skip.contains_key(&tx.id()) && let Some((key, Some(period))) = template_nonce_period_hint(tx) {
                predecessors.entry((key, Some(period))).or_default().push(i);
                // A POSITION child may use any period. Give it its own
                // cursor so each index is visited at most twice in total.
                if position {
                    predecessors.entry((key, None)).or_default().push(i);
                }
            }
        }
        // UTXO edges can point in either direction in the selector. Nonce
        // edges can only pull back *earlier* limits. Restoring either kind
        // of parent must also restore the other kind of dependency.
        let mut needed = Vec::new();
        for (i, tx) in body.iter().enumerate() {
            if !open() { return None; }
            if skip.contains_key(&tx.id()) {
                continue;
            }
            needed.push(i);
            while let Some(child) = needed.pop() {
                if !open() { return None; }
                for input in &body[child].inputs {
                    if !open() { return None; }
                    if let Some(parent) = skip.remove(&input.previous_outpoint.transaction_id) {
                        needed.push(parent);
                    }
                }
                if !predecessors.is_empty()
                    && let Some((key, period)) = template_nonce_period_hint(&body[child])
                    && let Some(previous) = key.previous()
                    && let Some(indices) = predecessors.get_mut(&(previous, period))
                {
                    while let Some(&parent) = indices.last().filter(|&&index| index < child) {
                        if !open() { return None; }
                        indices.pop();
                        if skip.remove(&body[parent].id()).is_some() {
                            needed.push(parent);
                        }
                    }
                }
            }
            if skip.is_empty() {
                return open().then_some(skip);
            }
        }
        open().then_some(skip)
    }

    // Stage the complete removal plan before touching either vector. The
    // only non-interruptible step is a linear compaction of both vectors.
    // None means the whole unsigned template expired, including when zero
    // transactions would otherwise remain after suppression.
    pub(super) fn filter_while(
        &mut self,
        parent: Hash64,
        round: u64,
        body: &mut Vec<Transaction>,
        fees: &mut Vec<u64>,
        mut open: impl FnMut() -> bool,
    ) -> Result<Option<usize>, &'static str> {
        if !open() { return Ok(None); }
        self.retain_live(parent, round);
        if body.len().checked_sub(1) != Some(fees.len()) || !body[0].is_coinbase() {
            return Err("invalid EXEC template coinbase or fee count");
        }
        if self.blocks.is_empty() {
            return Ok(open().then_some(0));
        }
        let Some(skip) = self.held_indices(&body[1..], &mut open) else { return Ok(None) };
        if skip.is_empty() { return Ok(open().then_some(0)); }
        // The cache bounds this list, even for a very large candidate.
        let mut slots: Vec<_> = skip.into_values().collect();
        slots.sort_unstable();
        if !open() { return Ok(None); }
        fn compact<T>(items: &mut Vec<T>, slots: &[usize], offset: usize) {
            let mut removal = slots.iter().copied().peekable();
            let mut index = 0usize;
            items.retain(|_| {
                let keep = index < offset || removal.next_if_eq(&(index - offset)).is_none();
                index += 1;
                keep
            });
        }
        compact(fees, &slots, 0);
        compact(body, &slots, 1);
        Ok(open().then_some(slots.len()))
    }
}

#[cfg(test)]
impl Recent {
    fn revalidate(&mut self, status: impl FnMut(Hash64) -> StatusRead) -> Result<bool, Interrupted> {
        self.revalidate_checked(status, || None)
    }

    fn refill(&mut self, parent: Hash64, round: u64) -> impl Fn(Hash64, &[Transaction]) -> BTreeSet<Hash64> + Send + 'static + use<> {
        self.refill_while(parent, round, || true)
    }

    fn filter(&mut self, parent: Hash64, round: u64, body: &mut Vec<Transaction>, fees: &mut Vec<u64>) -> Result<usize, &'static str> {
        self.filter_while(parent, round, body, fees, || true).map(|count| count.unwrap())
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

    fn two_carriers() -> Recent {
        let mut recent = Recent::default();
        for n in [1u8, 2] {
            recent.submitted(Submitted::capture(hash(n), hash(9), 9 + u64::from(n), &[coinbase(), order(n, false)]));
        }
        recent
    }

    // Canonical input layout for local dependency hints only. These bytes
    // are never submitted or used as evidence of a valid signature.
    fn market_op(input: u8, key: u8, side: Side) -> Transaction {
        use kaspa_consensus_core::mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN};
        let mut tx = order(input, false);
        let mut script = Vec::new();
        for (len, byte) in [(MLDSA87_SIGNATURE_LEN + 1, 0), (MLDSA87_PUBKEY_LEN, key)] {
            script.extend([0x4d, len as u8, (len >> 8) as u8]);
            script.resize(script.len() + len, byte);
        }
        tx.inputs[0].signature_script = script;
        tx.payload = Order { genesis: hash(1), model: hash(2), bond: None, deadline: 100, side }.payload();
        tx.finalize();
        tx
    }

    fn ask(nonce: u64) -> Side {
        Side::Limit { buy: false, period: 0, tick: 1, lots: 1, max_fee: 1, expires_ms: 10000, nonce }
    }

    #[test]
    fn expiry_never_publishes_a_partial_refill_exclusion() {
        use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
        let parent = hash(9);
        let mut recent = Recent::default();
        let mut body = vec![coinbase(), order(1, false), order(2, false), order(3, false)];
        recent.submitted(Submitted::capture(hash(7), parent, 10, &body));
        body.push(order(4, true));
        let scan = |cache: &mut Recent, budget: usize| {
            let calls = Arc::new(AtomicUsize::new(0));
            let clock = calls.clone();
            let refill = cache.refill_while(parent, 11, move || clock.fetch_add(1, Ordering::Relaxed) < budget);
            (refill(parent, &body[1..]), calls.load(Ordering::Relaxed))
        };
        let (full, probes) = scan(&mut recent, usize::MAX);
        assert_eq!(full, BTreeSet::from([body[1].id(), body[2].id(), body[3].id()]));
        assert!(probes > body.len());
        for budget in 0..probes {
            let (ids, calls) = scan(&mut recent, budget);
            assert!(ids.is_empty());
            assert_eq!(calls, budget + 1);
        }
        assert_eq!(scan(&mut recent, usize::MAX).0, full);
    }

    #[test]
    fn final_filter_preserves_fee_pairs_at_every_dependency_deadline() {
        let parent = hash(9);
        let a = market_op(10, 1, ask(0));
        let b = market_op(11, 1, ask(1));
        let first_drop = market_op(12, 2, ask(1));
        let last_drop = market_op(13, 3, ask(2));
        let mut original = vec![coinbase(), first_drop, a.clone(), b.clone(), last_drop];
        let mut recent = Recent::default();
        recent.submitted(Submitted::capture(hash(7), parent, 10, &original));
        let child = market_op(14, 1, Side::Approve { spender: hash(8), atoms: 1, nonce: 2 });
        original.insert(4, child.clone());
        let expected = vec![coinbase(), a, b, child];
        let filter = |cache: &mut Recent, budget: usize| {
            let mut body = original.clone();
            let mut fees = vec![10, 20, 30, 40, 50];
            let mut calls = 0;
            let outcome = cache.filter_while(parent, 11, &mut body, &mut fees, || {
                calls += 1;
                calls <= budget
            }).unwrap();
            (outcome, body, fees, calls)
        };
        let (full, body, fees, probes) = filter(&mut recent, usize::MAX);
        assert_eq!(full, Some(2));
        assert_eq!(body, expected);
        assert_eq!(fees, [20, 30, 40]);
        assert!(probes > original.len());
        for budget in 0..probes {
            let (result, body, fees, calls) = filter(&mut recent, budget);
            assert_eq!(result, None);
            assert_eq!(calls, budget + 1);
            if calls == probes {
                // Expiry detected after compaction rejects both completed
                // vectors and cannot be reported as an empty candidate.
                assert_eq!(body, expected);
                assert_eq!(fees, [20, 30, 40]);
            } else {
                assert_eq!(body, original);
                assert_eq!(fees, [10, 20, 30, 40, 50]);
            }
        }
    }

    #[test]
    fn independent_inputs_retain_nonce_chain_in_refill_and_final_fee_order() {
        let first = market_op(10, 1, ask(0));
        let second = market_op(11, 1, ask(1));
        let unrelated = market_op(12, 2, ask(1));
        let mut body = vec![coinbase(), first.clone(), unrelated.clone(), second.clone()];
        let mut recent = Recent::default();
        recent.submitted(Submitted::capture(hash(10), hash(1), 10, &body));
        let child = market_op(13, 1, Side::TransferFrom { owner: hash(7), recipient: hash(8), atoms: 1, nonce: 2 });
        body.push(child.clone());
        let refill = recent.refill(hash(1), 11);
        assert_eq!(refill(hash(1), &body[1..]), BTreeSet::from([unrelated.id()]));
        let mut fees = vec![4, 5, 6, 7];
        assert_eq!(recent.filter(hash(1), 11, &mut body, &mut fees), Ok(1));
        assert_eq!(body, [coinbase(), first, second, child]);
        assert_eq!(fees, [4, 6, 7]);
    }

    #[test]
    fn nonce_hints_respect_branch_market_signer_operation_order_and_continuous_cancels() {
        let first = market_op(10, 1, ask(4));
        let mut recent = Recent::default();
        recent.submitted(Submitted::capture(hash(10), hash(1), 10, &[coinbase(), first.clone()]));
        let refill = recent.refill(hash(1), 11);
        let held = BTreeSet::from([first.id()]);
        let child = market_op(11, 1, ask(5));
        assert_eq!(refill(hash(1), &[child.clone(), first.clone()]), held);
        assert!(refill(hash(2), &[first.clone(), child.clone()]).is_empty());
        let cancel = |period| market_op(12, 1, Side::Cancel { period, target: hash(23), nonce: 5 });
        assert!(refill(hash(1), &[first.clone(), cancel(0)]).is_empty());
        for other in [
            cancel(batch::venue::CONTINUOUS), market_op(13, 1, ask(0)), market_op(14, 1, ask(6)), market_op(15, 2, ask(5)),
        ] {
            assert_eq!(refill(hash(1), &[first.clone(), other]), held);
        }
        for (genesis, model) in [(hash(1), hash(8)), (hash(8), hash(2))] {
            let mut other = child.clone();
            other.payload = Order { genesis, model, bond: None, deadline: 100, side: ask(5) }.payload();
            other.finalize();
            assert_eq!(refill(hash(1), &[first.clone(), other]), held);
        }
        let mut malformed = child;
        malformed.inputs[0].signature_script.push(0);
        malformed.finalize();
        assert_eq!(refill(hash(1), &[first, malformed]), held);
    }

    #[test]
    fn only_the_signed_period_can_supply_a_market_nonce_but_position_and_inputs_still_pull_parents() {
        let limit = |input, period, nonce| {
            market_op(input, 1, Side::Limit { buy: false, period, tick: 1, lots: 1, max_fee: 1, expires_ms: 10000, nonce })
        };
        let older = limit(10, 1, 4);
        let current = limit(11, 2, 4);
        let continuous = limit(12, batch::venue::CONTINUOUS, 4);
        let mut body = vec![coinbase(), older.clone(), current.clone(), continuous.clone()];
        let mut recent = Recent::default();
        recent.submitted(Submitted::capture(hash(10), hash(1), 10, &body));
        let refill = recent.refill(hash(1), 11);
        body.push(limit(13, 2, 5));
        assert_eq!(refill(hash(1), &body[1..]), BTreeSet::from([older.id(), continuous.id()]));
        body.push(limit(14, batch::venue::CONTINUOUS, 5));
        assert_eq!(refill(hash(1), &body[1..]), BTreeSet::from([older.id()]));
        let mut filtered = body.clone();
        let mut fees = vec![10, 11, 12, 13, 14];
        assert_eq!(recent.filter(hash(1), 11, &mut filtered, &mut fees).unwrap(), 1);
        assert_eq!(fees, [11, 12, 13, 14]);
        body.push(market_op(15, 1, Side::Approve { spender: hash(7), atoms: 1, nonce: 5 }));
        assert!(refill(hash(1), &body[1..]).is_empty());
        body.pop();
        body.push(spends(16, &older, true));
        assert!(refill(hash(1), &body[1..]).is_empty());
    }

    #[test]
    fn competing_nonce_parents_and_mixed_utxo_chains_return_to_normal_selection() {
        let ancestor = market_op(10, 3, ask(2));
        let mut parent = market_op(11, 1, ask(4));
        parent.inputs[0].previous_outpoint.transaction_id = ancestor.id();
        parent.finalize();
        let alternative = market_op(12, 1, ask(4));
        let next = market_op(13, 1, ask(5));
        let mut batch = vec![coinbase(), ancestor, parent, alternative, next.clone()];
        let mut recent = Recent::default();
        recent.submitted(Submitted::capture(hash(10), hash(1), 10, &batch));
        let refill = recent.refill(hash(1), 11);
        assert_eq!(refill(hash(1), &batch[1..]).len(), 4);
        batch.push(spends(14, &next, true));
        assert!(refill(hash(1), &batch[1..]).is_empty());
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
            let stale = read_current(|| true, || checks.next().unwrap(), |_| "stale");
            assert_eq!(stale, Err(reason));
            assert_eq!(dispatch.interrupted(stale.unwrap_err(), &mut recent, &mut last), outcome);
            assert_eq!(last, 7);
            assert!(!dispatch.due(8, 8199));
            assert!(dispatch.due(8, 8200));
            assert!(poll(&mut dispatch, last));
            assert_eq!(dispatch.wake(), "retry-changed");
            // A valid reader with no permit never reopens on demand.
            assert_eq!(read_current(|| true, || Ok(11), |_| false), Ok((false, Publication(11))));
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
            let (_, publication) = read_current(|| true, || Ok(20), |_| ()).unwrap();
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
        let (_, publication) = read_current(|| true, || Ok(7), |_| ()).unwrap();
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
            assert_eq!(recent.blocks.len(), 1);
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
            || clock.next().unwrap(), || Ok(0), |_| panic!("started a late permit lookup"),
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
        assert!(matches_plan(hash(1), 7, Some(4), hash(1), 7, 4));
        assert!(!matches_plan(hash(2), 7, Some(4), hash(1), 7, 4));
        assert!(!matches_plan(hash(1), 8, Some(4), hash(1), 7, 4));
    }

    #[test]
    fn a_valid_round_cannot_reserve_the_wrong_global_slot() {
        assert!(matches_plan(hash(1), 7, Some(0), hash(1), 7, 0));
        assert!(!matches_plan(hash(1), 7, Some(0), hash(1), 7, 7));
        assert!(!matches_plan(hash(1), 7, None, hash(1), 7, 0));
    }

    fn owner() -> std::sync::Arc<dyn ConsensusApi> {
        struct Local;
        impl ConsensusApi for Local {}
        std::sync::Arc::new(Local)
    }

    #[test]
    fn publication_retry_keeps_live_suppression_without_renewing_the_order_or_the_round() {
        let parent = hash(1);
        let instance = owner();
        let mut d = Dispatch::default();
        let mut recent = Recent::default();
        let body = vec![coinbase(), order(1, false)];
        let mut last = 10;
        let arrivals = (0, 1, 0);
        d.observe_view(parent, 30, std::sync::Arc::downgrade(&instance), &mut recent);
        recent.submitted(Submitted::capture(hash(2), parent, 10, &body));
        assert!(d.poll(parent, 30, 11, last, arrivals));
        let end = d.limit_deadline(std::time::Instant::now(), 11000);
        assert_eq!(d.interrupted(Interrupted::Publication, &mut recent, &mut last), "changed-generation");
        d.observe_view(parent, 30, std::sync::Arc::downgrade(&instance), &mut recent);
        assert!(d.poll(parent, 30, 11, last, arrivals));
        assert_eq!(d.wake(), "retry-changed");
        assert_eq!(d.limit_deadline(end, 11200), end);
        assert_eq!(last, 10);
        for round in [11, 12, 13] {
            assert_eq!(recent.revalidate(|_| Ok(Some(BlockStatus::StatusUTXOValid))), Ok(false));
            let refill = recent.refill(parent, round);
            assert_eq!(refill(parent, &body[1..]).is_empty(), round == 13);
            assert_eq!(recent.filter(parent, round, &mut body.clone(), &mut vec![4]), Ok(usize::from(round != 13)));
        }
    }

    #[test]
    fn view_change_invalidates_local_holds_even_at_the_same_sink() {
        let old = owner();
        let new = owner();
        for (instance, daa) in [(&old, 31), (&new, 30)] {
            let mut d = Dispatch::default();
            let mut recent = Recent::default();
            let parent = hash(1);
            d.observe_view(parent, 30, std::sync::Arc::downgrade(&old), &mut recent);
            recent.submitted(Submitted::capture(hash(2), parent, 10, &[coinbase(), order(1, false)]));
            assert!(d.poll(parent, 30, 11, 10, (0, 1, 0)));
            let mut last = 10;
            d.finish(&Ok(Production::DeferredUnsigned), (0, 1, 0), &mut recent, &mut last);
            d.observe_view(parent, daa, std::sync::Arc::downgrade(instance), &mut recent);
            assert!(recent.blocks.is_empty());
            assert!(d.poll(parent, daa, 11, last, (0, 1, 0)));
            assert_eq!(d.wake(), if daa == 30 { "candidate-lost" } else { "new-view" });
        }
    }

    #[test]
    fn offline_round_trip_to_the_same_sink_does_not_restore_a_retired_hold() {
        let old = owner();
        let replacement = owner();
        for (instance, daa) in [(&old, 8), (&replacement, 7)] {
            let mut d = Dispatch::default();
            let mut recent = Recent::default();
            let body = vec![coinbase(), order(1, false)];
            d.observe_view(hash(9), 7, std::sync::Arc::downgrade(&old), &mut recent);
            recent.submitted(Submitted::capture(hash(10), hash(9), 10, &body));
            d.observe_view(hash(9), daa, std::sync::Arc::downgrade(instance), &mut recent);
            d.observe_view(hash(9), 7, std::sync::Arc::downgrade(&old), &mut recent);
            assert_eq!(d.reads(), 0);
            assert!(recent.refill(hash(9), 11)(hash(9), &body[1..]).is_empty());
        }
    }

    #[test]
    fn unavailable_view_keeps_only_reconfirmed_orders_until_the_original_deadline() {
        let instance = owner();
        let parent = hash(9);
        let arrivals = (1, 0, 0);
        let body = vec![coinbase(), order(1, false)];
        for status in [None, Some(BlockStatus::StatusUTXOPendingVerification), Some(BlockStatus::StatusUTXOValid)] {
            let mut recent = Recent::default();
            let mut d = Dispatch::default();
            let mut last = 10;
            d.observe_view(parent, 7, std::sync::Arc::downgrade(&instance), &mut recent);
            recent.submitted(Submitted::capture(hash(10), parent, 10, &body));
            assert!(d.poll(parent, 7, 11, last, arrivals));
            assert_eq!(d.interrupted(Interrupted::Unavailable, &mut recent, &mut last), "view-unavailable");
            d.observe_view(parent, 7, std::sync::Arc::downgrade(&instance), &mut recent);
            assert!(d.poll(parent, 7, 11, last, arrivals));
            assert_eq!(d.wake(), "retry-view");
            assert_eq!(recent.revalidate_checked(|_| Ok(status), || None), Ok(status.is_none()));
            for round in [11, 12, 13] {
                let hold = status.is_some() && round <= 12;
                assert_eq!(!recent.refill(parent, round)(parent, &body[1..]).is_empty(), hold);
                assert_eq!(recent.filter(parent, round, &mut body.clone(), &mut vec![5]), Ok(usize::from(hold)));
            }
            assert_eq!(last, 10);
        }
    }

    #[test]
    fn a_changed_publication_during_the_second_status_read_releases_neither_order() {
        let mut recent = Recent::default();
        let mut d = Dispatch::default();
        let mut last = 11;
        for n in [1u8, 2] {
            recent.submitted(Submitted::capture(hash(n), hash(9), 9 + u64::from(n), &[coinbase(), order(n, false)]));
        }
        assert!(d.poll(hash(9), 7, 12, last, (0, 0, 0)));
        d.finish(&Ok(Production::DeferredUnsigned), (0, 0, 0), &mut recent, &mut last);
        let mut generations = [7, 7, 8].into_iter();
        d.revalidate_empty(12, &mut recent, || Ok(generations.next().unwrap()), |_| Ok(None));
        assert_eq!(recent.blocks.len(), 2);
        assert!(!d.poll(hash(9), 7, 12, last, (0, 0, 0)));
        for reason in [Interrupted::Expired, Interrupted::Unavailable, Interrupted::Publication] {
            let mut checks = [None, Some(reason)].into_iter();
            assert_eq!(recent.revalidate_checked(|_| Ok(None), || checks.next().unwrap()), Err(reason));
            assert_eq!(recent.blocks.len(), 2);
        }
        d.revalidate_empty(12, &mut recent, || Ok(8), |id| Ok((id == hash(2)).then_some(BlockStatus::StatusUTXOValid)));
        assert!(d.poll(hash(9), 7, 12, last, (0, 0, 0)));
        assert_eq!(d.wake(), "candidate-lost");
        assert_eq!(recent.blocks.len(), 1);
    }

    #[test]
    fn transient_branch_change_during_empty_poll_invalidates_the_old_scope_but_not_on_timeout() {
        for reason in [Interrupted::Parent, Interrupted::Daa, Interrupted::Unavailable, Interrupted::Expired] {
            let mut recent = Recent::default();
            let mut d = Dispatch::default();
            let mut last = 10;
            recent.submitted(Submitted::capture(hash(1), hash(9), 10, &[coinbase(), order(1, false)]));
            assert!(d.poll(hash(9), 7, 11, last, (0, 0, 0)));
            d.finish(&Ok(Production::DeferredUnsigned), (0, 0, 0), &mut recent, &mut last);
            d.revalidate_empty(11, &mut recent, || Err(reason), |_| panic!("no status read without a stable view"));
            let moved = matches!(reason, Interrupted::Parent | Interrupted::Daa);
            assert_eq!(recent.blocks.is_empty(), moved);
            assert_eq!(d.poll(hash(9), 7, 11, last, (0, 0, 0)), moved);
        }
    }

    #[test]
    fn transient_carrier_read_allows_only_an_independent_unfiltered_body() {
        let mut recent = two_carriers();
        for first in [Ok(None), Err(Interrupted::CandidateStatus)] {
            let status = |id| if id == hash(1) { first } else { Err(Interrupted::CandidateStatus) };
            assert_eq!(recent.revalidate_checked(status, || None), Err(Interrupted::CandidateStatus));
            let mut check = |body: &[Transaction], refill, open| {
                recent.revalidate_for_body(status, || None, body, refill, || open).map(|(lost, _)| lost)
            };
            let fresh = [coinbase(), order(4, false), order(5, true)];
            let wait = Err(Interrupted::CandidateStatus);
            assert_eq!(check(&fresh, false, true), Ok(false));
            assert_eq!(check(&fresh, true, true), wait);
            assert_eq!(check(&fresh[..1], false, true), wait);
            assert_eq!(check(&fresh, false, false), Err(Interrupted::Expired));
            for n in [1u8, 2] {
                let old = order(n, false);
                assert_eq!(check(&[coinbase(), spends(6, &old, false)], false, true), wait);
                assert_eq!(check(&[coinbase(), old], false, true), wait);
            }
        }
        assert_eq!(recent.blocks.len(), 2);
        recent.retain_live(hash(9), 13);
        assert_eq!(recent.blocks.len(), 1);
        recent.retain_live(hash(9), 14);
        assert!(recent.blocks.is_empty());
    }

    #[test]
    fn unreadable_carrier_does_not_block_another_witness_or_reinstate_a_withdrawn_hold() {
        let mut recent = two_carriers();
        let old = order(1, false);
        let mut changed = old.clone();
        changed.inputs[0].signature_script = vec![9];
        changed.finalize();
        assert_eq!(old.id(), changed.id());
        let read = |id| if id == hash(1) { Err(Interrupted::CandidateStatus) } else { Ok(Some(BlockStatus::StatusUTXOValid)) };
        let mut body = vec![coinbase(), order(2, false), changed.clone()];
        let mut fees = vec![11, 13];
        let (lost, snapshot) = recent.revalidate_for_body(read, || None, &body, false, || true).unwrap();
        assert!(!lost);
        assert_eq!(snapshot.unwrap().filter(hash(9), 12, &mut body, &mut fees), Ok(1));
        assert_eq!(body, [coinbase(), changed]);
        assert_eq!(fees, [13]);
        let mut original = vec![coinbase(), old];
        assert_eq!(recent.revalidate_for_body(read, || None, &original, false, || true).err(), Some(Interrupted::CandidateStatus));
        assert!(recent.observe_parent(Some(hash(8))));
        assert_eq!(recent.filter(hash(9), 12, &mut original, &mut vec![7]), Ok(0));
    }

    #[test]
    fn verified_alternate_witness_cannot_clear_an_unreadable_original() {
        let original = order(1, false);
        let mut alternate = original.clone();
        alternate.inputs[0].signature_script = vec![8];
        alternate.finalize();
        assert_eq!(original.id(), alternate.id());
        let mut recent = Recent::default();
        let mut first = vec![coinbase(), original];
        let mut second = vec![coinbase(), alternate];
        recent.submitted(Submitted::capture(hash(10), hash(9), 10, &first));
        recent.submitted(Submitted::capture(hash(11), hash(9), 11, &second));
        let read = |id| if id == hash(10) { Err(Interrupted::CandidateStatus) } else { Ok(Some(BlockStatus::StatusUTXOValid)) };
        assert_eq!(recent.revalidate_for_body(read, || None, &first, false, || true).err(), Some(Interrupted::CandidateStatus));
        let (_, snapshot) = recent.revalidate_for_body(read, || None, &second, false, || true).unwrap();
        assert_eq!(snapshot.unwrap().filter(hash(9), 12, &mut second, &mut vec![5]), Ok(1));
        assert!(recent.revalidate(|id| Ok((id == hash(11)).then_some(BlockStatus::StatusUTXOValid))).unwrap());
        assert_eq!(recent.filter(hash(9), 12, &mut first, &mut vec![3]), Ok(0));
    }

    #[test]
    fn unreadable_redundant_carrier_keeps_the_original_deadline_and_required_parent() {
        let old = order(1, false);
        let original = vec![coinbase(), old.clone()];
        let child = spends(5, &old, true);
        for pending in [hash(10), hash(11)] {
            let mut recent = Recent::default();
            for n in [10u8, 11] {
                recent.submitted(Submitted::capture(hash(n), hash(9), u64::from(n), &original));
            }
            let read = |id| if id == pending { Err(Interrupted::CandidateStatus) } else { Ok(Some(BlockStatus::StatusUTXOValid)) };
            let mut body = vec![coinbase(), old.clone(), order(7, false)];
            let mut fees = vec![3, 4];
            let (_, snapshot) = recent.revalidate_for_body(read, || None, &body, false, || true).unwrap();
            let mut verified = snapshot.unwrap();
            assert_eq!(verified.filter(hash(9), 12, &mut body, &mut fees), Ok(1));
            assert_eq!(fees, [4]);
            let mut package = vec![coinbase(), old.clone(), child.clone()];
            let (_, snapshot) = recent.revalidate_for_body(read, || None, &package, false, || true).unwrap();
            assert_eq!(snapshot.unwrap().filter(hash(9), 12, &mut package, &mut vec![3, 5]), Ok(0));
            assert_eq!(recent.blocks.len(), 2);
            assert_eq!(recent.filter(hash(9), 13, &mut original.clone(), &mut vec![3]), Ok(0));
        }
    }

    #[test]
    fn unrelated_read_wait_keeps_only_verified_repeat_out_of_a_mixed_template() {
        for pending in [1u8, 2] {
            let mut recent = two_carriers();
            let valid = 3 - pending;
            let read = |id| if id == hash(pending) {
                Err(Interrupted::CandidateStatus)
            } else {
                Ok(Some(BlockStatus::StatusUTXOValid))
            };
            let repeat = order(valid, false);
            let fresh = order(7, false);
            let mut body = vec![coinbase(), repeat.clone(), fresh.clone()];
            let mut fees = vec![11, 13];
            let mut seen = Vec::new();
            let (lost, snapshot) = recent.revalidate_for_body(
                |id| { seen.push(id); read(id) }, || None, &body, false, || true,
            ).unwrap();
            assert_eq!(seen, [hash(1), hash(2)]);
            assert!(!lost);
            let mut filter = snapshot.unwrap();
            assert_eq!(filter.filter(hash(9), 12, &mut body, &mut fees), Ok(1));
            assert_eq!(body, vec![coinbase(), fresh]);
            assert_eq!(fees, vec![13]);
            let child = spends(7, &repeat, true);
            let mut package = vec![coinbase(), repeat, child];
            assert_eq!(filter.filter(hash(9), 12, &mut package, &mut vec![11, 13]), Ok(0));
            for blocked in [order(pending, false), spends(8, &order(pending, false), true)] {
                let mixed = [coinbase(), order(valid, false), blocked];
                assert_eq!(recent.revalidate_for_body(read, || None, &mixed, false, || true).err(), Some(Interrupted::CandidateStatus));
            }
            assert_eq!(recent.revalidate_for_body(read, || None, &body, true, || true).err(), Some(Interrupted::CandidateStatus));
            assert_eq!(recent.blocks.len(), 2);
            assert_eq!(recent.blocks[0].round, 10);
            assert_eq!(recent.blocks[1].round, 11);
        }
    }

    #[test]
    fn temporary_first_read_never_masks_a_later_error_or_publication_change() {
        let mut recent = two_carriers();
        let body = [coinbase(), order(8, false)];
        for reason in [Interrupted::Unavailable, Interrupted::Publication, Interrupted::Expired, Interrupted::Parent, Interrupted::Daa] {
            let mut checks = [None, Some(reason)].into_iter();
            let outcome = recent.revalidate_for_body(
                |id| if id == hash(1) { Err(Interrupted::CandidateStatus) } else { Ok(None) },
                || checks.next().unwrap(), &body, false, || true,
            );
            assert_eq!(outcome.err(), Some(reason));
            assert_eq!(recent.blocks.len(), 2);
        }
        let read = |id| if id == hash(1) { Err(Interrupted::CandidateStatus) } else { Err(Interrupted::Unavailable) };
        assert_eq!(recent.revalidate_checked(read, || None), Err(Interrupted::Unavailable));
        assert_eq!(recent.revalidate_for_body(read, || None, &body, false, || true).err(), Some(Interrupted::Unavailable));
        assert_eq!(recent.blocks.len(), 2);
    }

    #[test]
    fn carrier_fallback_never_covers_authority_expiry_or_invalid_history() {
        use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1 as H};
        for kind in [H::Memory, H::Storage, H::Unavailable] {
            assert_eq!(candidate_status_error(ConsensusError::History(kind, String::new())), Interrupted::CandidateStatus);
        }
        for kind in [H::InvalidData, H::GenerationChanged, H::Interrupted, H::Source] {
            assert_eq!(candidate_status_error(ConsensusError::History(kind, String::new())), Interrupted::Unavailable);
        }
        let mut recent = two_carriers();
        for reason in [Interrupted::Parent, Interrupted::Daa, Interrupted::Publication, Interrupted::MissingPermitView,
            Interrupted::Unavailable, Interrupted::Expired] {
            let result = recent.revalidate_for_body(|_| Err(reason), || None, &[coinbase(), order(7, false)], false, || true);
            assert_eq!(result.err(), Some(reason));
        }
    }

    #[test]
    fn failed_status_read_neither_forgets_a_hold_nor_reopens_an_empty_template() {
        let mut recent = Recent::default();
        let mut d = Dispatch::default();
        let mut last = 11;
        for n in [1u8, 2] {
            recent.submitted(Submitted::capture(hash(n), hash(9), 9 + u64::from(n), &[coinbase(), order(n, false)]));
        }
        assert!(d.poll(hash(9), 7, 12, last, (0, 0, 0)));
        d.finish(&Ok(Production::DeferredUnsigned), (0, 0, 0), &mut recent, &mut last);
        let partial = |id| if id == hash(1) { Ok(None) } else { Err(Interrupted::MissingPermitView) };
        d.revalidate_empty(12, &mut recent, || Ok(1), partial);
        assert!(!d.poll(hash(9), 7, 12, last, (0, 0, 0)));
        assert_eq!(recent.revalidate(partial), Err(Interrupted::MissingPermitView));
        assert_eq!(recent.blocks.len(), 2);
        d.revalidate_empty(12, &mut recent, || Ok(1), |id| Ok((id == hash(2)).then_some(BlockStatus::StatusUTXOValid)));
        assert!(d.poll(hash(9), 7, 12, last, (0, 0, 0)));
        assert_eq!(d.wake(), "candidate-lost");
        assert_eq!(recent.blocks.len(), 1);
        recent.retain_live(hash(9), 14);
        assert_eq!(recent.revalidate(|_| panic!("expired carriers do not require I/O")), Ok(false));
    }

    #[test]
    fn empty_template_rechecks_new_publication_even_when_arrivals_and_parent_are_unchanged() {
        let mut d = Dispatch::default();
        let mut last = 3;
        let old = owner();
        let same = || std::sync::Arc::downgrade(&old);
        let mut recent = Recent::default();
        let arrivals = (4, 2, 8);
        assert!(d.poll(hash(1), 11, 4, last, arrivals));
        let end = d.limit_deadline(std::time::Instant::now(), 4000);
        d.finish(&Ok(Production::EmptyUnsigned), arrivals, &mut recent, &mut last);
        assert_eq!(d.remember_empty(same(), Publication(7)), Some(7));
        assert_eq!(d.refresh_empty(hash(1), 11, 4, || (same(), None)), None);
        assert_eq!(d.refresh_empty(hash(1), 11, 4, || (same(), Some(7))), None);
        assert!(!d.poll(hash(1), 11, 4, last, arrivals));
        assert_eq!(d.refresh_empty(hash(1), 11, 4, || (same(), Some(9))), Some((7, 9, false)));
        assert_eq!(d.refresh_empty(hash(1), 11, 4, || panic!("hint already armed")), None);
        assert!(d.poll(hash(1), 11, 4, last, arrivals));
        assert_eq!(d.wake(), "new-publication");
        assert_eq!(d.limit_deadline(end, 4200), end);
        assert_eq!(d.refresh_empty(hash(1), 11, 4, || panic!("permit refused")), None);
        assert!(!d.poll(hash(1), 11, 4, last, (5, 2, 8)));
    }

    #[test]
    fn expired_empty_window_skips_snapshot_work_but_not_the_next_slot() {
        let active = owner();
        let mut d = Dispatch::default();
        let mut recent = Recent::default();
        let mut last = 3;
        let arrivals = (1, 2, 3);
        assert!(d.poll(hash(1), 9, 4, last, arrivals));
        d.finish(&Ok(Production::EmptyUnsigned), arrivals, &mut recent, &mut last);
        assert_eq!(d.remember_empty(std::sync::Arc::downgrade(&active), Publication(7)), Some(7));
        assert!(d.due(4, 4800));
        // Delayed inspection reaches the monotonic boundary while the
        // wall clock remains in the same eligible phase.
        d.deadline = Some(std::time::Instant::now());
        assert_eq!(d.refresh_empty(hash(1), 9, 4, || panic!("expired publication read")), None);
        assert!(!d.poll(hash(2), 10, 4, last, (2, 2, 4)));
        assert!(!d.due(4, 4800));
        assert_eq!(d.reads(), 1);
        assert!(!d.due(3, 3999));
        assert!(d.due(5, 5000));
        assert!(d.poll(hash(1), 9, 5, last, arrivals));
        assert_eq!((d.wake(), d.reads(), d.deadline), ("initial", 1, None));
    }

    #[test]
    fn unchanged_and_unavailable_publications_share_a_bounded_probe_budget_without_carriers() {
        let active = owner();
        let weak = || std::sync::Arc::downgrade(&active);
        let mut d = Dispatch::default();
        let mut recent = Recent::default();
        let mut last = 3;
        let arrivals = (1, 2, 3);
        assert!(d.poll(hash(1), 9, 4, last, arrivals));
        d.finish(&Ok(Production::EmptyUnsigned), arrivals, &mut recent, &mut last);
        assert_eq!(d.remember_empty(weak(), Publication(7)), Some(7));
        let mut samples = 0;
        for _ in 0..20 {
            assert_eq!(d.refresh_empty(hash(1), 9, 4, || {
                samples += 1;
                (weak(), (samples % 2 == 0).then_some(7))
            }), None);
            assert!(!d.poll(hash(1), 9, 4, last, arrivals));
        }
        assert_eq!(samples, MAX_READS);
        assert_eq!(d.reads(), 1);
        assert!(d.poll(hash(1), 9, 4, last, (1, 2, 4)));
        assert_eq!(d.wake(), "demand");
        assert!(d.poll(hash(1), 9, 5, last, arrivals));
        d.finish(&Ok(Production::EmptyUnsigned), arrivals, &mut recent, &mut last);
        assert_eq!(d.remember_empty(weak(), Publication(7)), Some(7));
        assert_eq!(d.refresh_empty(hash(1), 9, 5, || (weak(), Some(8))), Some((7, 8, false)));
        assert!(d.poll(hash(1), 9, 5, last, arrivals));
        assert_eq!(d.wake(), "new-publication");
    }

    #[test]
    fn replacement_owner_can_reuse_the_number_but_not_reset_the_retry_budget() {
        let mut d = Dispatch::default();
        let mut last = 1;
        let mut recent = Recent::default();
        let arrivals = (1, 2, 3);
        let mut active = owner();
        for n in 1..=MAX_READS {
            assert!(d.poll(hash(1), 9, 2, last, arrivals));
            assert_eq!(d.reads(), n);
            d.finish(&Ok(Production::DeferredUnsigned), arrivals, &mut recent, &mut last);
            let previous = std::sync::Arc::downgrade(&active);
            assert_eq!(d.remember_empty(previous.clone(), Publication(7)), Some(7));
            active = owner();
            assert!(previous.upgrade().is_none());
            let hint = d.refresh_empty(hash(1), 9, 2, || (std::sync::Arc::downgrade(&active), Some(7)));
            assert_eq!(hint, (n < MAX_READS).then_some((7, 7, true)));
        }
        assert!(!d.poll(hash(1), 9, 2, last, arrivals));
        assert!(d.poll(hash(1), 9, 3, last, arrivals));
        assert_eq!(d.wake(), "initial");
    }

    #[test]
    fn lost_candidate_during_refill_has_evidence_and_exactly_one_wake() {
        let old = owner();
        let mut d = Dispatch::default();
        let mut last = 1;
        let arrivals = (0, 0, 1);
        assert!(d.poll(hash(1), 9, 2, last, arrivals));
        let outcome = d.finish(&Ok(Production::CandidateLostUnsigned), arrivals, &mut Recent::default(), &mut last);
        assert_eq!(outcome, "deferred-unsigned");
        assert_eq!(d.remember_empty(std::sync::Arc::downgrade(&old), Publication(9)), Some(9));
        assert_eq!(d.refresh_empty(hash(1), 9, 2, || panic!("already armed")), None);
        assert!(d.poll(hash(1), 9, 2, last, arrivals));
        assert_eq!(d.wake(), "candidate-lost");
        assert!(!d.poll(hash(1), 9, 2, last, arrivals));
    }

    #[test]
    fn publication_change_never_reopens_a_signed_or_ambiguous_slot() {
        let old = owner();
        for outcome in [Ok(Production::Submitted(hash(2))), Err(String::from("ambiguous"))] {
            let mut d = Dispatch::default();
            let mut last = 3;
            let arrivals = (1, 2, 3);
            assert!(d.poll(hash(1), 9, 4, last, arrivals));
            d.finish(&outcome, arrivals, &mut Recent::default(), &mut last);
            assert_eq!(d.remember_empty(std::sync::Arc::downgrade(&old), Publication(4)), None);
            assert_eq!(d.refresh_empty(hash(1), 9, 4, || panic!("sealed slot")), None);
            assert!(!d.poll(hash(1), 9, 4, last, arrivals));
        }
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
    fn submitted_hold_uses_the_id_normalized_at_handoff_and_expires_from_the_signed_round() {
        use kaspa_consensus_core::{block::Block, header::Header};
        let mut edited = order(1, false);
        let stale = edited.clone();
        edited.lock_time += 1;
        assert!(!edited.id_is_current());
        let block = Block::new(Header::from_precomputed_hash(hash(10), vec![]), vec![coinbase(), edited]);
        let (normalized, corrections) = block.with_current_tx_ids().unwrap();
        assert_eq!(corrections, 1);
        let mut cache = Recent::default();
        cache.submitted(Submitted::capture(normalized.hash(), hash(1), 10, &normalized.transactions));
        for (round, expected) in [(11, 1), (12, 1), (13, 0)] {
            let mut body = vec![coinbase(), stale.clone(), normalized.transactions[1].clone()];
            let mut fees = vec![4, 5];
            assert_eq!(cache.filter(hash(1), round, &mut body, &mut fees), Ok(expected));
            assert_eq!(body[1], stale);
            assert_eq!(fees[0], 4);
        }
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
            d.revalidate_empty(12, &mut cache, || Ok(1), |_| Ok(Some(StatusUTXOPendingVerification)));
            assert!(!d.poll(hash(9), 7, 12, last, (0, 0, 0)));
            d.revalidate_empty(12, &mut cache, || Ok(1), |id| Ok(if id == hash(1) { lost } else { Some(StatusUTXOValid) }));
            assert!(d.poll(hash(9), 7, 12, last, (0, 0, 0)));
            assert_eq!(d.reads(), 2);
            let (mut body, mut fees) = (original.clone(), vec![4, 5]);
            assert_eq!(cache.filter(hash(9), 12, &mut body, &mut fees), Ok(1));
            assert_eq!((body, fees), (vec![coinbase(), original[1].clone()], vec![4]));
            d.finish(&Ok(Production::Submitted(hash(12))), (0, 0, 0), &mut cache, &mut last);
            d.revalidate_empty(12, &mut cache, || Ok(1), |_| panic!("a signed round is sealed"));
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
        d.revalidate_empty(11, &mut cache, || Ok(1), |_| panic!("only an empty template may wake"));
        d.finish(&Ok(Production::EmptyUnsigned), (0, 0, 0), &mut cache, &mut last);
        let mut checks = 0;
        for _ in 0..20 {
            d.revalidate_empty(11, &mut cache, || Ok(1), |_| {
                checks += 1;
                Ok(Some(BlockStatus::StatusUTXOValid))
            });
            assert!(!d.poll(hash(9), 7, 11, last, (0, 0, 0)));
        }
        assert_eq!(checks, MAX_READS);
        assert!(d.poll(hash(9), 7, 12, last, (0, 0, 0)));
        d.finish(&Ok(Production::EmptyUnsigned), (0, 0, 0), &mut cache, &mut last);
        d.revalidate_empty(12, &mut cache, || Ok(1), |_| Ok(None));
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
    fn repeated_parent_survives_either_carrier_loss_without_renewing_or_waking() {
        let parent = order(1, false);
        let cancel = spends(2, &parent, true);
        let original = vec![coinbase(), parent.clone()];
        let package = vec![coinbase(), parent.clone(), cancel];
        for lost in [hash(10), hash(11)] {
            let mut cache = Recent::default();
            cache.submitted(Submitted::capture(hash(10), hash(1), 10, &original));
            cache.submitted(Submitted::capture(hash(11), hash(1), 11, &package));
            assert!(!cache.revalidate(|id| Ok((id != lost).then_some(BlockStatus::StatusUTXOValid))).unwrap());
            let refill = cache.refill(hash(1), 12);
            assert_eq!(refill(hash(1), &original[1..]), BTreeSet::from([parent.id()]));
            assert!(refill(hash(1), &package[1..]).is_empty());
            assert!(refill(hash(2), &original[1..]).is_empty());
            assert_eq!(cache.filter(hash(1), 12, &mut original.clone(), &mut vec![7]), Ok(1));
            let mut orphaned = cache.clone();
            assert!(orphaned.revalidate(|_| Ok(None)).unwrap());
            assert_eq!(orphaned.filter(hash(1), 12, &mut original.clone(), &mut vec![7]), Ok(0));
            cache.submitted(Submitted::capture(hash(12), hash(1), 12, &package));
            assert_eq!(cache.filter(hash(1), 13, &mut original.clone(), &mut vec![7]), Ok(0));
        }
    }

    #[test]
    fn repeated_parent_and_new_witness_have_independent_deadlines_and_release_on_reorg() {
        let parent = order(1, false);
        let mut changed = parent.clone();
        changed.inputs[0].signature_script = vec![9];
        changed.finalize();
        assert_eq!(parent.id(), changed.id());
        let mut cache = Recent::default();
        let original = vec![coinbase(), parent];
        let alternate = vec![coinbase(), changed];
        cache.submitted(Submitted::capture(hash(10), hash(1), 10, &original));
        cache.submitted(Submitted::capture(hash(11), hash(1), 11, &alternate));
        assert!(cache.revalidate(|id| Ok((id == hash(11)).then_some(BlockStatus::StatusUTXOValid))).unwrap());
        assert_eq!(cache.filter(hash(1), 12, &mut original.clone(), &mut vec![7]), Ok(0));
        assert_eq!(cache.filter(hash(1), 13, &mut alternate.clone(), &mut vec![8]), Ok(1));
        assert!(cache.observe_parent(Some(hash(2))));
        assert_eq!(cache.filter(hash(1), 13, &mut alternate.clone(), &mut vec![8]), Ok(0));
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
            cache.revalidate(|id| Ok(if id == hash(10) { lost } else { Some(StatusUTXOPendingVerification) })).unwrap();
            let mut body = vec![coinbase(), order(1, false), order(2, false)];
            let mut fees = vec![7, 8];
            assert_eq!(cache.filter(hash(1), 12, &mut body, &mut fees), Ok(1));
            assert_eq!(body, original);
            assert_eq!(fees, vec![7]);
            cache.observe_parent(None);
            cache.observe_parent(Some(hash(1)));
            cache.revalidate(|_| Ok(Some(StatusUTXOValid))).unwrap();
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
