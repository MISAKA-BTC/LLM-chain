//! RFC-0015 local integration. The existing F002 withdrawal is immediate,
//! deposit locks fund EVM accounts, and Job/Court payments settle different
//! obligations. None authorizes an external transfer or model delivery.
//! The isolated V1 reader and receipt store are separate from any live provider.
//! These SDK types have no consensus encoding, RPC method or activation.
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

struct NativeRelayer<'a> {
    ledger: &'a dyn GuardedLedger,
    delivery: &'a mut dyn Delivery,
    observed: Option<(Publication, Reservation)>,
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

impl NativeRelayer<'_> {
    fn check(&mut self, previous: Option<Prefix>, request: &Request, p: Publication) -> io::Result<Observation> {
        self.observed = None;
        let chain = self.ledger.chain();
        if (p.network, p.genesis, p.policy) != (request.network, request.genesis, request.policy) {
            return Ok(Observation::Pending);
        }
        if chain.get_sink() != p.latest.block {
            return Ok(Observation::Pending);
        }
        if !chain.palw_gc2_checked_ancestor_v1(p.settled.block, p.latest.block)? {
            return Ok(Observation::Fault);
        }
        for point in [Some(p.latest), Some(p.settled), previous].into_iter().flatten() {
            if point.block == Hash64::default()
                || point.root == Hash64::default()
                || self.ledger.retained_root(point.block)? != point.root
            {
                return Ok(Observation::Fault);
            }
        }
        if let Some(old) = previous
            && !chain.palw_gc2_checked_ancestor_v1(old.block, p.settled.block)?
        {
            return Ok(Observation::Fault);
        }
        let Some(row) = self.ledger.reservation(request.id()?)? else { return Ok(Observation::Pending) };
        if row.request != *request {
            return Ok(Observation::Fault);
        }
        // A protected source alone is insufficient. The signed request may
        // still be provisional, or have disappeared from the selected branch.
        if !chain.palw_gc2_checked_ancestor_v1(row.intent.block, p.settled.block)?
            || !chain.palw_gc2_checked_ancestor_v1(row.source.block, row.intent.block)?
        {
            return Ok(Observation::Pending);
        }
        if !included(chain, p.limits, row.source)? || !included(chain, p.limits, row.intent)? {
            return Ok(Observation::Fault);
        }
        if self.ledger.publication()? != p || chain.get_sink() != p.latest.block {
            return Ok(Observation::Pending);
        }
        let lock = ProtectedLock {
            prefix: p.settled,
            request: row.request,
            funds: row.funds,
            mature: row.mature,
            court_released: row.court_released,
        };
        if !lock.permits(request) {
            return Ok(Observation::Pending);
        }
        self.observed = Some((p, row));
        Ok(Observation::Protected(lock))
    }

    fn recheck(&self, key: Hash64) -> io::Result<()> {
        let (p, row) = self.observed.ok_or(ErrorKind::PermissionDenied)?;
        if row.request.id()? != key
            || self.ledger.chain().get_sink() != p.latest.block
            || self.ledger.reservation(key)? != Some(row)
            || self.ledger.publication()? != p
        {
            return Err(ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

impl Relayer for NativeRelayer<'_> {
    fn observe(&mut self, previous: Option<Prefix>, request: &Request) -> io::Result<Observation> {
        // A publication can change while looking up a historical block. A
        // contradiction from that abandoned view cannot latch a safety stop.
        let unavailable = |e: &io::Error| matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::NotFound | ErrorKind::Unsupported);
        let initial = match self.ledger.publication() {
            Err(e) if unavailable(&e) => return Ok(Observation::Pending),
            other => other?,
        };
        let result = self.check(previous, request, initial);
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
        let found = self.delivery.lookup(key);
        // An error from an obsolete view cannot stop the current publication.
        self.recheck(key)?;
        found
    }
    fn deliver_once(&mut self, key: Hash64, request: &Request) -> io::Result<()> {
        self.recheck(key)?;
        if request.id()? != key {
            return Err(ErrorKind::InvalidData.into());
        }
        let (publication, _) = self.observed.ok_or(ErrorKind::PermissionDenied)?;
        let mut invoked = false;
        self.ledger.with_publication(publication, &mut || {
            if std::mem::replace(&mut invoked, true) {
                return Err(ErrorKind::InvalidData.into());
            }
            self.delivery.deliver_once(key, request)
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
    super::run_journal(dir, request, &mut NativeRelayer { ledger, delivery, observed: None })
}

/// Reconcile an existing reservation after a crash or ambiguous response.
/// This may record an authenticated receipt or a safety stop. It never creates
/// a reservation or calls the provider's delivery method.
pub fn reconcile_delivery(dir: &Path, request: Request, ledger: &dyn GuardedLedger, delivery: &mut dyn Delivery) -> io::Result<Status> {
    super::run_journal_with(dir, request, &mut NativeRelayer { ledger, delivery, observed: None }, true)
}

#[cfg(test)]
mod tests;
