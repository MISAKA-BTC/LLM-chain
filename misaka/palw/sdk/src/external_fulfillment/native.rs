//! RFC-0015 local integration. The existing F002 withdrawal is immediate,
//! deposit locks fund EVM accounts, and Job/Court payments settle different
//! obligations. None authorizes an external transfer or model delivery.
//! The isolated V1 reader and receipt store are separate from any live provider.
//! The isolated chain projection has no provider or dispatch capability.
use super::{Observation, Receipt, Relayer, Request, Status};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    market_external_v1::{Funds, Prefix, ProtectedLock},
    palw_gc2::profile::HistoryLimits,
};
use std::{
    io::{self, ErrorKind},
    path::Path,
};

/// The acceptance block, not the carrier or its raw DAG height.
#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct Accepted {
    pub block: Hash64,
    pub transaction: Hash64,
}

/// Service reader's opening of the same signed reservation in a protected
/// snapshot and the latest spend/hold view. The request and the underlying
/// source must each be bound to their actual acceptance records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reservation {
    pub request: Request,
    pub source: Accepted,
    pub intent: Accepted,
    pub funds: Funds,
    pub mature: bool,
    pub court_released: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Publication {
    pub network: Hash64,
    pub genesis: Hash64,
    pub policy: Hash64,
    pub generation: u64,
    pub latest: Prefix,
    pub settled: Prefix,
    pub limits: HistoryLimits,
}

/// Implemented only by a service with an adopted lock contract. While this
/// guard is held the checked publication must remain pinned through delivery.
/// `publication` must verify the profile, authenticated set, Work/depth,
/// continuity and safety latch. `reservation` must authenticate owner, nonce,
/// exact asset/destination/source, exclusive unspent lock and original holds
/// against that publication. No untrusted RPC flags qualify as a guard.
/// Return WouldBlock for missing history, InvalidData for inconsistent history
/// or SafetyFault, and None for an absent/expired reservation.
pub trait GuardedLedger {
    fn chain(&self) -> &dyn ConsensusApi;
    fn publication(&self) -> io::Result<Publication>;
    fn retained_root(&self, block: Hash64) -> io::Result<Hash64>;
    fn reservation(&self, key: Hash64) -> io::Result<Option<Reservation>>;
    /// Recheck and pin publication while issuing the single irreversible effect.
    /// The action may not reenter the consensus reader.
    fn with_publication(&self, publication: Publication, action: &mut dyn FnMut() -> io::Result<()>) -> io::Result<()>;
}

/// Provider-wide atomic deduplication must cover both the key and the
/// underlying source reservation across replicas and transport aliases.
/// Lookup authenticates the receipt. None means definitely absent. Unknown
/// results (including timeouts) must return an error and block resubmission.
pub trait Delivery {
    fn lookup(&mut self, key: Hash64) -> io::Result<Option<Receipt>>;
    fn deliver_once(&mut self, key: Hash64, request: &Request) -> io::Result<()>;
}

enum Provider<'a> {
    Active(&'a mut dyn Delivery),
    Lookup(&'a mut dyn FnMut(Hash64) -> io::Result<Option<Receipt>>),
}

struct NativeRelayer<'a> {
    ledger: &'a dyn GuardedLedger,
    provider: Provider<'a>,
    observed: Option<(Publication, Reservation)>,
    history: (Option<Prefix>, Option<Prefix>),
}

pub(super) fn included(chain: &dyn ConsensusApi, limits: HistoryLimits, item: Accepted) -> io::Result<bool> {
    if item.block == Hash64::default() || item.transaction == Hash64::default() {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut seen = None;
    chain.palw_with_gc2_acceptance_v1(item.block, limits, &mut |groups| {
        if seen.is_some() || groups.len() > limits.max_merge_groups as usize {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut count = 0usize;
        let mut found = false;
        for group in groups {
            count = count.checked_add(group.accepted_transactions.len()).ok_or(ErrorKind::InvalidData)?;
            if count > limits.max_accepted_transactions as usize {
                return Err(ErrorKind::InvalidData.into());
            }
            for tx in &group.accepted_transactions {
                if tx.transaction_id == item.transaction {
                    if found {
                        return Err(ErrorKind::InvalidData.into());
                    }
                    found = true;
                }
            }
        }
        seen = Some(found);
        Ok(())
    })?;
    seen.ok_or_else(|| ErrorKind::InvalidData.into())
}

fn history_matches(
    ledger: &dyn GuardedLedger,
    p: Publication,
    previous: Option<Prefix>,
    original: Option<Prefix>,
) -> io::Result<bool> {
    let chain = ledger.chain();
    if !chain.palw_gc2_checked_ancestor_v1(p.settled.block, p.latest.block)? {
        return Ok(false);
    }
    // A selected-only reader cannot open the state of an orphaned
    // frontier. A checked negative ancestry answer is already decisive,
    // even if the old root can no longer be reconstructed on this tip.
    if let Some(old) = previous
        && !chain.palw_gc2_checked_ancestor_v1(old.block, p.settled.block)?
    {
        return Ok(false);
    }
    if let Some(origin) = original {
        let frontier = previous.ok_or(ErrorKind::InvalidData)?;
        if origin != frontier && !chain.palw_gc2_checked_ancestor_v1(origin.block, frontier.block)? {
            return Ok(false);
        }
    }
    for point in [Some(p.latest), Some(p.settled), previous, original.filter(|point| Some(*point) != previous)]
        .into_iter().flatten()
    {
        if point.block == Hash64::default() || point.root == Hash64::default() || ledger.retained_root(point.block)? != point.root {
            return Ok(false);
        }
    }
    Ok(true)
}

fn guarded_observation(
    ledger: &dyn GuardedLedger,
    p: Publication,
    row: Reservation,
    original: Option<Prefix>,
) -> io::Result<Observation> {
    let chain = ledger.chain();
    // Before the first reservation, an intent can be provisional.
    // On reopen it must already have been included when we first
    // protected the request. A later reacceptance is insufficient.
    let bound = original.unwrap_or(p.settled);
    if !chain.palw_gc2_checked_ancestor_v1(row.intent.block, bound.block)?
        || !chain.palw_gc2_checked_ancestor_v1(row.source.block, row.intent.block)?
    {
        return Ok(if original.is_some() { Observation::Fault } else { Observation::Pending });
    }
    if !included(chain, p.limits, row.source)? || !included(chain, p.limits, row.intent)? {
        return Ok(Observation::Fault);
    }
    if ledger.publication()? != p || chain.get_sink() != p.latest.block {
        return Ok(Observation::Pending);
    }
    let lock = ProtectedLock {
        prefix: p.settled,
        request: row.request,
        funds: row.funds,
        mature: row.mature,
        court_released: row.court_released,
    };
    if !lock.permits(&row.request) {
        return Ok(Observation::Pending);
    }
    Ok(Observation::Protected(lock, [row.source, row.intent]))
}

fn recheck_reservation(ledger: &dyn GuardedLedger, p: Publication, row: Reservation, key: Hash64) -> io::Result<()> {
    if row.request.id()? != key || ledger.publication()? != p {
        return Err(ErrorKind::WouldBlock.into());
    }
    // A stale reservation error must not stop a replacement publication.
    let current = ledger.reservation(key);
    if ledger.publication()? != p || ledger.chain().get_sink() != p.latest.block || current? != Some(row) {
        return Err(ErrorKind::WouldBlock.into());
    }
    Ok(())
}

/// A chain observation for the isolated P2 reader. No journal, receipt,
/// private request fields, provider operation or callback can be supplied.
pub fn review_protected_input(
    ledger: &dyn GuardedLedger,
    key: Hash64,
    source: Hash64,
    policy: Hash64,
    accepted: [Accepted; 2],
    previous: Prefix,
    original: Prefix,
) -> io::Result<Option<Publication>> {
    let p = ledger.publication()?;
    if p.policy != policy {
        return Err(ErrorKind::InvalidInput.into());
    }
    let result = (|| {
        // Check the saved prefix even when a deep reorg removed the lock.
        if !history_matches(ledger, p, Some(previous), Some(original))? {
            return Err(io::Error::from(ErrorKind::InvalidData));
        }
        let Some(row) = ledger.reservation(key)? else { return Ok(None) };
        if row.request.id()? != key
            || row.request.source != source
            || (row.request.network, row.request.genesis, row.request.policy) != (p.network, p.genesis, p.policy)
        {
            return Err(ErrorKind::InvalidData.into());
        }
        match guarded_observation(ledger, p, row, Some(original))? {
            Observation::Protected(_, pair) if pair == accepted => {
                recheck_reservation(ledger, p, row, key)?;
                Ok(Some(p))
            }
            Observation::Pending => Ok(None),
            _ => Err(ErrorKind::InvalidData.into()),
        }
    })();
    if ledger.publication()? != p || ledger.chain().get_sink() != p.latest.block {
        return Err(ErrorKind::WouldBlock.into());
    }
    result
}

impl NativeRelayer<'_> {
    fn check(
        &mut self,
        previous: Option<Prefix>,
        original: Option<Prefix>,
        request: &Request,
        p: Publication,
    ) -> io::Result<Observation> {
        self.observed = None;
        let chain = self.ledger.chain();
        if (p.network, p.genesis, p.policy) != (request.network, request.genesis, request.policy) {
            return Ok(Observation::Pending);
        }
        if chain.get_sink() != p.latest.block {
            return Ok(Observation::Pending);
        }
        if !history_matches(self.ledger, p, previous, original)? {
            return Ok(Observation::Fault);
        }
        let Some(row) = self.ledger.reservation(request.id()?)? else { return Ok(Observation::Pending) };
        if row.request != *request {
            return Ok(Observation::Fault);
        }
        let result = guarded_observation(self.ledger, p, row, original)?;
        if matches!(result, Observation::Protected(..)) {
            self.observed = Some((p, row));
            self.history = (previous, original);
        }
        Ok(result)
    }

    fn recheck(&self, key: Hash64) -> io::Result<()> {
        let (p, row) = self.observed.ok_or(ErrorKind::PermissionDenied)?;
        recheck_reservation(self.ledger, p, row, key)?;
        let (previous, original) = self.history;
        // A consumer can still see the same sink after import, a lost
        // acceptance archive or a replaced prefix. Reopen both originals,
        // then fence the result (including errors) on the very same cut.
        let checked = (|| -> io::Result<()> {
            if !history_matches(self.ledger, p, previous, original)? {
                return Err(ErrorKind::InvalidData.into());
            }
            match guarded_observation(self.ledger, p, row, original)? {
                Observation::Protected(_, pair) if pair == [row.source, row.intent] => Ok(()),
                Observation::Pending => Err(ErrorKind::WouldBlock.into()),
                _ => Err(ErrorKind::InvalidData.into()),
            }
        })();
        recheck_reservation(self.ledger, p, row, key)?;
        checked
    }
}

// A truncated response is not authoritative absence or a verified conflict.
// Preserve the handoff and require a new lookup. Malformed durable journal
// bytes are handled separately as local custody faults.
fn provider_error(error: io::Error) -> io::Error {
    if error.kind() == ErrorKind::UnexpectedEof {
        io::Error::new(ErrorKind::WouldBlock, error)
    } else {
        error
    }
}

// The ledger publication stays pinned across both calls. A local issuer
// failure blocks the effect. Reserve the journal-wide stop for actual
// journal, ledger and authenticated provider contradictions.
fn guarded_handoff<P>(
    mut acquire: impl FnMut() -> io::Result<Option<P>>,
    claim: &mut dyn FnMut() -> io::Result<()>,
    deliver: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let mut permit = || {
        acquire().map_err(|error| match error.kind() {
            ErrorKind::InvalidData | ErrorKind::UnexpectedEof => io::Error::new(ErrorKind::WouldBlock, error),
            _ => error,
        })
    };
    let guarded = {
        let initial = permit()?;
        claim()?;
        initial.is_some()
    };
    // Do not reacquire a node read guard recursively. A stop waiting on
    // the old reader must be able to drain after the durable claim. Once
    // consumed, a missing permit leaves only reconciliation on restart.
    let active = permit()?;
    if active.is_some() != guarded {
        return Err(ErrorKind::WouldBlock.into());
    }
    deliver()
}

impl Relayer for NativeRelayer<'_> {
    fn check_after_persist(&self, key: Hash64) -> io::Result<()> {
        self.recheck(key)
    }

    fn observe(&mut self, previous: Option<Prefix>, original: Option<Prefix>, request: &Request) -> io::Result<Observation> {
        // A publication can change while looking up a historical block. A
        // contradiction from that abandoned view cannot latch a safety stop.
        let unavailable = |e: &io::Error| matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::NotFound | ErrorKind::Unsupported);
        let initial = match self.ledger.publication() {
            Err(e) if unavailable(&e) => return Ok(Observation::Pending),
            other => other?,
        };
        let result = self.check(previous, original, request, initial);
        let current = match self.ledger.publication() {
            Err(e) if unavailable(&e) => None,
            other => Some(other?),
        };
        if current != Some(initial) || self.ledger.chain().get_sink() != initial.latest.block {
            self.observed = None;
            return Ok(Observation::Pending);
        }
        match result {
            Err(e) if e.kind() == ErrorKind::InvalidData => Ok(Observation::Fault),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::NotFound | ErrorKind::Unsupported) => {
                Ok(Observation::Pending)
            }
            other => other,
        }
    }
    fn lookup(&mut self, key: Hash64) -> io::Result<Option<Receipt>> {
        self.recheck(key)?;
        let found = match &mut self.provider {
            Provider::Active(service) => service.lookup(key),
            Provider::Lookup(lookup) => lookup(key),
        };
        // An error from an obsolete view cannot stop the current publication.
        self.recheck(key)?;
        found.map_err(provider_error)
    }
    fn deliver_once(&mut self, key: Hash64, request: &Request, claim: &mut dyn FnMut() -> io::Result<()>) -> io::Result<()> {
        self.recheck(key)?;
        if request.id()? != key {
            return Err(ErrorKind::InvalidData.into());
        }
        let (publication, _) = self.observed.ok_or(ErrorKind::PermissionDenied)?;
        let Provider::Active(service) = &mut self.provider else { return Err(ErrorKind::PermissionDenied.into()) };
        let mut invoked = false;
        self.ledger.with_publication(publication, &mut || {
            if std::mem::replace(&mut invoked, true) {
                return Err(ErrorKind::InvalidData.into());
            }
            guarded_handoff(
                || kaspa_consensus_core::pq_accounts::trust_anchor::signing_permit_for(request.genesis),
                claim,
                || service.deliver_once(key, request).map_err(provider_error),
            )
        })?;
        if !invoked {
            return Err(ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

/// Service-specific delivery entry point. The trusted ledger guard and
/// provider are deliberately supplied by the adopting service, never by
/// remote request data or by a default live adapter.
pub fn fulfill(dir: &Path, request: Request, ledger: &dyn GuardedLedger, delivery: &mut dyn Delivery) -> io::Result<Status> {
    let mut relayer = NativeRelayer { ledger, provider: Provider::Active(delivery), observed: None, history: (None, None) };
    super::run_journal(dir, request, &mut relayer)
}

/// Reconcile an existing reservation after a crash or ambiguous response.
/// This may record an authenticated receipt or a safety stop. It never creates
/// a reservation or calls the provider's delivery method.
pub fn reconcile_delivery(dir: &Path, request: Request, ledger: &dyn GuardedLedger, delivery: &mut dyn Delivery) -> io::Result<Status> {
    let mut lookup = |key| delivery.lookup(key);
    Ok(review_delivery(dir, request, ledger, &mut lookup)?.status)
}

/// Service restart with only the original identities, never a reconstructed
/// request or caller-provided receipt. Reconciliation reacquires the writer
/// lock and reopens the exact reservation before any authenticated lookup.
/// A missing reservation or changed scope cannot create a delivery right.
pub fn reconcile_recorded_delivery(
    dir: &Path, genesis: Hash64, policy: Hash64, source: Hash64, request: Hash64,
    ledger: &dyn GuardedLedger, delivery: &mut dyn Delivery,
) -> io::Result<Status> {
    let mut lookup = |key| delivery.lookup(key);
    Ok(review_recorded_delivery(dir, genesis, policy, source, request, ledger, &mut lookup)?.status)
}

/// An observer may have only the authenticated lookup capability. Keep the
/// checked publication and reservation in its reply so a caller can discard
/// a stale result on reconnect without reconstructing any payment fields.
pub fn review_recorded_delivery(
    dir: &Path, genesis: Hash64, policy: Hash64, source: Hash64, request: Hash64,
    ledger: &dyn GuardedLedger, lookup: &mut dyn FnMut(Hash64) -> io::Result<Option<Receipt>>,
) -> io::Result<ReceiptReview> {
    let (_, original, stopped) = super::evidence::inspect(dir, genesis, policy, source, Some(request))?;
    match (stopped, original) {
        (true, _) => Ok(ReceiptReview { status: Status::SafetyStop, checked: None }),
        (false, None) => Ok(ReceiptReview { status: Status::Held, checked: None }),
        (false, Some(original)) => review_delivery(dir, original, ledger, lookup),
    }
}

/// A point-in-time observation. Only Fulfilled carries a verified receipt.
/// Recheck on reconnect. These local coordinates confer no spending rights.
#[derive(Debug, PartialEq, Eq)]
pub struct ReceiptReview {
    pub status: Status,
    pub checked: Option<(Publication, Reservation)>,
}

/// Reopen an existing request with only an authenticated provider lookup.
/// As with Delivery::lookup, absence must be definitive and an ambiguous
/// response must be an error. The journal may persist a receipt or safety
/// stop. No delivery function or signing capability is accepted here.
pub fn review_delivery(
    dir: &Path,
    request: Request,
    ledger: &dyn GuardedLedger,
    lookup: &mut dyn FnMut(Hash64) -> io::Result<Option<Receipt>>,
) -> io::Result<ReceiptReview> {
    let mut relayer = NativeRelayer { ledger, provider: Provider::Lookup(lookup), observed: None, history: (None, None) };
    let status = super::run_journal_with(dir, request, &mut relayer, true)?;
    let checked = match &status {
        Status::Fulfilled(_) | Status::AwaitingReceipt => {
            // run_journal_with validated this exact pair after persistence
            // and before releasing the journal owner.
            Some(relayer.observed.ok_or(ErrorKind::WouldBlock)?)
        }
        Status::Held | Status::SafetyStop => None,
    };
    Ok(ReceiptReview { status, checked })
}

#[cfg(test)]
mod tests;
