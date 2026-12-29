//! External relayer boundary, separate from reversible consensus storage.
//! One pre-provisioned directory per network/genesis/policy and one provider
//! idempotency namespace across replicas. Never restore this directory from IBD.
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64,
    market_external_v1::{Prefix, ProtectedLock, Request},
};
use std::{
    fs::File,
    io::{self, ErrorKind, Write},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::Path,
};
use tempfile::NamedTempFile;

mod evidence;
pub use evidence::{recorded_delivery, recorded_delivery_by_source};
mod isolated;
mod native;
#[cfg(feature = "native-rpc")]
mod observation;
#[cfg(feature = "native-rpc")]
pub use observation::review_isolated_receiver;
pub use isolated::{IsolatedLedger, SourceLocator, fulfill_isolated};
pub use native::{Accepted, Delivery, GuardedLedger, Publication, ReceiptReview, Reservation, fulfill, reconcile_delivery, reconcile_recorded_delivery,
    review_delivery, review_recorded_delivery, review_protected_input};

/// Reopen a local journal using the original independent coordinates.
/// This only compares two historical observations. It never opens a
/// provider connection or grants permission to replay a missing request.
#[cfg(feature = "native-rpc")]
pub fn compare_recorded_delivery(
    dir: &Path, genesis: Hash64, policy: Hash64, source: Hash64, request: Hash64, saved: &str,
) -> io::Result<serde_json::Value> {
    let scope = kaspa_rpc_core::delivery_record::DeliveryScope { genesis, policy, source, request };
    let lookup = recorded_delivery(dir, genesis, policy, source, request)?;
    scope.review(saved, &lookup.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Receipt {
    pub request: Hash64,
    pub external_reference: Hash64,
}

enum Observation {
    /// Temporary unavailability, missing original lock or pending confirmation.
    Pending,
    /// Divergent history, SafetyFault or inconsistent authenticated state.
    Fault,
    /// The previous high-water mark is a protected ancestor in this publication.
    Protected(ProtectedLock, [Accepted; 2]),
}

/// Implementations hold a single publication guard across the operation.
/// The provider must atomically deduplicate the key, including after timeout.
/// Lookup returns None only for authoritative absence. An ambiguous response
/// must return an error. Receipts must be authenticated by the provider.
trait Relayer {
    fn observe(&mut self, previous: Option<Prefix>, original: Option<Prefix>, request: &Request) -> io::Result<Observation>;
    fn lookup(&mut self, key: Hash64) -> io::Result<Option<Receipt>>;
    fn check_after_persist(&self, key: Hash64) -> io::Result<()>;
    fn deliver_once(&mut self, key: Hash64, request: &Request, claim: &mut dyn FnMut() -> io::Result<()>) -> io::Result<()>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Held,
    AwaitingReceipt,
    Fulfilled(Receipt),
    SafetyStop,
}

#[derive(PartialEq, BorshSerialize, BorshDeserialize)]
struct Entry {
    key: Hash64,
    protected_at: Prefix,
    request: Request,
    receipt: Option<Receipt>,
}

// Preserve the original Entry wire format. The separate handoff binds
// both accepted transactions and is created only alongside a new request.
// Its absence on an older reservation never creates permission to deliver.
#[derive(Clone, Copy, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
enum Phase {
    Ready,
    Attempted,
    Received(Receipt),
}

#[derive(Clone, Copy, PartialEq, BorshSerialize, BorshDeserialize)]
struct Handoff {
    key: Hash64,
    origin: Prefix,
    accepted: [Accepted; 2],
    phase: Phase,
}

impl Handoff {
    fn matches(&self, entry: &Entry) -> bool {
        self.key == entry.key && self.origin == entry.protected_at
            && self.accepted.iter().all(|a| a.block != Hash64::default() && a.transaction != Hash64::default())
            && match self.phase {
                Phase::Received(r) => r.request == self.key && r.external_reference != Hash64::default()
                    && entry.receipt.is_none_or(|stored| stored == r),
                _ => entry.receipt.is_none(),
            }
    }
}

use evidence::read;

// A directory lock remains attached to the opened inode, not to a replacement
// carrying the same name. Never persist a result or a stop into another journal.
fn same_directory(owner: &File, path: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let held = owner.metadata()?;
    let named = path.symlink_metadata()?;
    if !named.is_dir() || held.dev() != named.dev() || held.ino() != named.ino() {
        return Err(ErrorKind::WouldBlock.into());
    }
    Ok(())
}

fn save(dir: &File, path: &Path, value: &impl BorshSerialize) -> io::Result<()> {
    let parent = path.parent().ok_or(ErrorKind::InvalidInput)?;
    same_directory(dir, parent)?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(&borsh::to_vec(value)?)?;
    tmp.as_file().sync_all()?;
    same_directory(dir, parent)?;
    tmp.persist(path).map_err(|error| error.error)?;
    dir.sync_all()?;
    same_directory(dir, parent)
}

/// Serialized with all other deliveries and safety checks. Durable ordering
/// is prefix -> source reservation -> provider -> verified receipt. A crash
/// before the last write leaves the provider lookup mandatory on restart.
fn run_journal(dir: &Path, request: Request, relayer: &mut impl Relayer) -> io::Result<Status> {
    run_journal_with(dir, request, relayer, false)
}

fn run_journal_with(dir: &Path, request: Request, relayer: &mut impl Relayer, lookup_only: bool) -> io::Result<Status> {
    let key = request.id()?;
    let owner = File::options().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(dir)?;
    // SAFETY: the descriptor is live until this function returns, including
    // across atomic replacement of individual files within this directory.
    if unsafe { libc::flock(owner.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    same_directory(&owner, dir)?;
    let stop = dir.join("safety-stop-v1");
    let frontier = dir.join("protected-v1");
    let source = dir.join(format!("source-{}", request.source));
    let halt = || {
        same_directory(&owner, dir)?;
        if stop.symlink_metadata().is_err_and(|e| e.kind() == ErrorKind::NotFound) {
            save(&owner, &stop, &key)?;
        }
        Ok(Status::SafetyStop)
    };
    if !stop.symlink_metadata().is_err_and(|e| e.kind() == ErrorKind::NotFound) {
        return Ok(Status::SafetyStop);
    }
    let result = (|| -> io::Result<Status> {
        let previous: Option<Prefix> = read(&frontier)?;
        let namespace = dir.join("namespace-v1");
        let scope = (request.network, request.genesis, request.policy);
        let pinned: Option<(Hash64, Hash64, Hash64)> = read(&namespace)?;
        if pinned.is_some_and(|existing| existing != scope) {
            return Ok(Status::Held);
        }
        if previous.is_some() && pinned.is_none() {
            return halt();
        }
        let existing: Option<Entry> = read(&source)?;
        let handoff = dir.join(format!("handoff-v1-{}", request.source));
        let mut saved = read::<Handoff>(&handoff)?;
        if existing.is_some() && previous.is_none()
            || saved.is_some_and(|h| existing.as_ref().is_none_or(|entry| !h.matches(entry)))
        {
            return halt();
        }
        if existing.as_ref().is_some_and(|row| row.request != request) {
            return Ok(Status::Held);
        }
        // The original point belongs to this request. A newer frontier
        // written by another request cannot replace the original evidence.
        if existing.as_ref().is_some_and(|row| row.key != key
            || row.protected_at.block == Hash64::default() || row.protected_at.root == Hash64::default()
            || row.receipt.is_some_and(|r| r.request != key || r.external_reference == Hash64::default()))
        {
            return halt();
        }
        // A legacy reservation preserves the payment, but cannot attest
        // to the two original acceptance positions on a new publication.
        if (lookup_only || existing.is_some()) && saved.is_none() {
            return Ok(Status::Held);
        }
        // The provider is outside the wallet lock domain. A reconnect or
        // restored journal may not substitute a different original, phase
        // or frontier while the authenticated result is in flight.
        let current = |binding, point, entry: Option<&Entry>, proof: Option<Handoff>| -> io::Result<()> {
            same_directory(&owner, dir)?;
            if !stop.symlink_metadata().is_err_and(|e| e.kind() == ErrorKind::NotFound)
                || read::<(Hash64,Hash64,Hash64)>(&namespace)? != binding
                || read::<Prefix>(&frontier)? != point
                || read::<Entry>(&source)?.as_ref() != entry
                || read::<Handoff>(&handoff)? != proof
            {
                return Err(ErrorKind::InvalidData.into());
            }
            same_directory(&owner, dir)
        };
        let original = existing.as_ref().map(|row| row.protected_at);
        let (lock, accepted) = match relayer.observe(previous, original, &request)? {
            Observation::Fault => return halt(),
            Observation::Pending => return Ok(Status::Held),
            Observation::Protected(lock, pair) if lock.permits(&request) => (lock, pair),
            Observation::Protected(..) => return Ok(Status::Held),
        };
        if saved.is_some_and(|h| h.accepted != accepted) {
            return halt();
        }
        let fresh = existing.is_none();
        current(pinned, previous, existing.as_ref(), saved)?;
        let result = relayer.lookup(key);
        current(pinned, previous, existing.as_ref(), saved)?;
        let mut found = result?;
        let mut row = existing.unwrap_or(Entry { key, protected_at: lock.prefix, request, receipt: None });
        if found.is_some_and(|r| r.request != key || r.external_reference == Hash64::default()) {
            return halt();
        }
        let prior = match saved.map(|h| h.phase) {
            Some(Phase::Received(receipt)) => Some(receipt),
            _ => row.receipt,
        };
        if prior.is_some() && found != prior {
            return halt();
        }
        let mut last = previous;
        if row.receipt.is_none() {
            if found.is_none() && (lookup_only || !fresh && saved.is_none_or(|h| h.phase != Phase::Ready)) {
                relayer.check_after_persist(key)?;
                current(pinned, previous, Some(&row), saved)?;
                return Ok(Status::AwaitingReceipt);
            }
            // Retire an unconsumed right at the first durable write when
            // another replica already delivered this request.
            if let (Some(proof), Some(receipt)) = (saved.as_mut(), found) {
                if proof.phase == Phase::Ready {
                    proof.phase = Phase::Received(receipt);
                    save(&owner, &handoff, proof)?;
                }
            }
            if pinned.is_none() {
                save(&owner, &namespace, &scope)?;
            }
            save(&owner, &frontier, &lock.prefix)?;
            last = Some(lock.prefix);
            if fresh {
                save(&owner, &source, &row)?;
                let proof = Handoff { key, origin: row.protected_at, accepted, phase: Phase::Ready };
                if !proof.matches(&row) {
                    return halt();
                }
                saved = Some(proof);
                // Never publish an unused right for an existing provider receipt.
                if found.is_none() {
                    save(&owner, &handoff, &proof)?;
                }
            }
            if found.is_none() {
                // Enter the provider only after the ledger successfully
                // pinned this publication and the journal consumed Ready.
                let proof = saved.as_mut().ok_or(ErrorKind::InvalidData)?;
                relayer.deliver_once(key, &request, &mut || {
                    current(Some(scope), Some(lock.prefix), Some(&row), Some(*proof))?;
                    if proof.phase != Phase::Ready {
                        return Err(ErrorKind::InvalidData.into());
                    }
                    proof.phase = Phase::Attempted;
                    save(&owner, &handoff, proof)?;
                    current(Some(scope), Some(lock.prefix), Some(&row), Some(*proof))
                })?;
                current(Some(scope), Some(lock.prefix), Some(&row), saved)?;
                let result = relayer.lookup(key);
                current(Some(scope), Some(lock.prefix), Some(&row), saved)?;
                found = result?;
            }
        }
        let Some(receipt) = found else {
            relayer.check_after_persist(key)?;
            current(Some(scope), last, Some(&row), saved)?;
            return Ok(Status::AwaitingReceipt);
        };
        if receipt.request != key || receipt.external_reference == Hash64::default() {
            return halt();
        }
        if row.receipt.is_none() {
            // On an interrupted second write the retained reference must
            // still agree with the authenticated lookup before completion.
            if let Some(proof) = saved.as_mut() && proof.phase != Phase::Received(receipt) {
                proof.phase = Phase::Received(receipt);
                save(&owner, &handoff, proof)?;
            }
            row.receipt = Some(receipt);
            save(&owner, &source, &row)?;
        }
        // The provider lookup is provisional until both the publication and
        // the exact durable receipt are re-read under this journal owner.
        relayer.check_after_persist(key)?;
        current(Some(scope), last, Some(&row), saved)?;
        Ok(Status::Fulfilled(receipt))
    })();
    match result {
        Err(e) if matches!(e.kind(), ErrorKind::InvalidData | ErrorKind::UnexpectedEof) => halt(),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::market_external_v1::Funds;

    struct TestService {
        lock: ProtectedLock,
        fault: bool,
        sent: usize,
        receipt: Option<Receipt>,
    }
    impl Relayer for TestService {
        fn check_after_persist(&self, _: Hash64) -> io::Result<()> { Ok(()) }
        fn observe(&mut self, previous: Option<Prefix>, original: Option<Prefix>, _: &Request) -> io::Result<Observation> {
            if self.fault || previous.is_some_and(|p| p != self.lock.prefix) || original.is_some_and(|p| p != self.lock.prefix) {
                return Ok(Observation::Fault);
            }
            let id = Hash64::from_u64_word;
            Ok(Observation::Protected(self.lock, [
                Accepted { block:id(21), transaction:id(22) }, Accepted { block:id(23), transaction:id(24) },
            ]))
        }
        fn lookup(&mut self, _: Hash64) -> io::Result<Option<Receipt>> {
            Ok(self.receipt)
        }
        fn deliver_once(&mut self, key: Hash64, _: &Request, claim: &mut dyn FnMut() -> io::Result<()>) -> io::Result<()> {
            claim()?;
            self.sent += 1;
            self.receipt = Some(Receipt { request: key, external_reference: Hash64::from_u64_word(11) });
            Err(ErrorKind::TimedOut.into())
        }
    }

    #[test]
    fn tx07_reopen_after_unknown_delivery_and_preserve_receipt_on_conflict() {
        let id = Hash64::from_u64_word;
        let request = Request {
            network: id(1),
            genesis: id(2),
            owner: id(3),
            asset: id(4),
            amount: 12,
            destination: id(5),
            nonce: 1,
            source: id(6),
            policy: id(7),
        };
        let lock = ProtectedLock {
            prefix: Prefix { block: id(8), root: id(9) },
            request,
            mature: false,
            court_released: true,
            funds: Funds { settled: 12, latest: 12, ..Default::default() },
        };
        let mut service = TestService { lock, fault: false, sent: 0, receipt: None };
        let dir = tempfile::tempdir().unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(),std::fs::Permissions::from_mode(0o700)).unwrap();
        let saved = |key| recorded_delivery(dir.path(),request.genesis,request.policy,request.source,key);
        let key = request.id().unwrap();
        assert_eq!(saved(key).unwrap()["status"],"unobserved");
        let recover = || recorded_delivery_by_source(dir.path(), request.genesis, request.policy, request.source);
        assert_eq!(recover().unwrap_err().kind(), ErrorKind::NotFound);
        let attempt = |service: &mut TestService| run_journal(dir.path(), request, service);
        assert_eq!(attempt(&mut service).unwrap(), Status::Held);
        service.lock.mature = true;
        service.lock.funds.debits = 1;
        assert_eq!(attempt(&mut service).unwrap(), Status::Held);
        assert_eq!(service.sent, 0);
        service.lock.funds.debits = 0;
        assert_eq!(attempt(&mut service).unwrap_err().kind(), ErrorKind::TimedOut);
        let pending=saved(key).unwrap();
        assert_eq!(recover().unwrap(), pending);
        assert!(recorded_delivery_by_source(dir.path(), request.genesis, id(71), request.source).is_err());
        assert_eq!(pending["status"],"awaiting-provider-lookup");
        assert!(pending["recordedReceipt"].is_null());
        assert_eq!(pending["journalEvidence"]["handoff"], "provider-outcome-unknown");
        assert_eq!(pending["journalEvidence"]["originalAcceptance"]["source"]["block"], id(21).to_string());
        assert_eq!(pending["journalEvidence"]["originalAcceptance"]["intent"]["transaction"], id(24).to_string());
        assert_eq!(pending["journalEvidence"]["resumeCondition"], "lookup-original-request");
        assert_eq!(pending["journalEvidence"]["frontier"]["block"], lock.prefix.block.to_string());
        assert!(recorded_delivery(dir.path(), request.genesis, id(70), id(71), key).is_err());
        assert!(saved(id(54)).is_err());
        for _ in 0..2 {
            assert_eq!(attempt(&mut service).unwrap(), Status::Fulfilled(service.receipt.unwrap()));
        }
        let observed=saved(key).unwrap();
        assert_eq!(recover().unwrap(), observed);
        assert_eq!(observed["status"],"receipt-recorded");
        assert_eq!(observed["journalEvidence"]["handoff"], "receipt-recorded");
        assert_eq!(observed["recordedReceipt"]["externalReference"],id(11).to_string());
        assert!(observed["currentFulfillment"].is_null());
        assert_eq!(observed["journalEvidence"]["resumeCondition"], "recheck-recorded-receipt");
        #[cfg(feature = "native-rpc")]
        {
            let compare = |path: &Path, raw: &str| {
                compare_recorded_delivery(path, request.genesis, request.policy, request.source, key, raw)
            };
            let retained = observed.to_string();
            let fresh = compare(dir.path(), &pending.to_string()).unwrap();
            assert_eq!(fresh["comparison"]["recordedReceipt"], "right-only");
            assert_eq!(fresh["resumeCondition"], "recheck-recorded-receipt");
            assert!(fresh["currentFulfillment"].is_null());
            let empty = tempfile::tempdir().unwrap();
            std::fs::set_permissions(empty.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
            let lost = compare(empty.path(), &retained).unwrap();
            assert_eq!(lost["resumeCondition"], "restore-original-reservation");
            assert_eq!(lost["saved"]["recordedReceipt"], observed["recordedReceipt"]);
            assert_eq!(lost["resendAuthorized"], false);
            assert_eq!(std::fs::read_dir(empty.path()).unwrap().count(), 0);
            assert_eq!(saved(key).unwrap(), observed);
            assert_eq!(service.sent, 1);
        }
        service.lock.request.destination = id(12);
        assert_eq!(run_journal(dir.path(), service.lock.request, &mut service).unwrap(), Status::Held);
        service.lock = lock;
        service.lock.prefix.block = id(15);
        assert_eq!(attempt(&mut service).unwrap(), Status::SafetyStop);
        service.lock = lock;
        assert_eq!(attempt(&mut service).unwrap(), Status::SafetyStop);
        assert_eq!(service.sent, 1);
        let stopped=saved(key).unwrap();
        assert_eq!(recover().unwrap(), stopped);
        assert_eq!(stopped["status"],"safety-stop");
        assert_eq!(stopped["recordedReceipt"],observed["recordedReceipt"]);
        let unrelated = recorded_delivery(dir.path(), request.genesis, request.policy, id(42), id(43)).unwrap();
        assert_eq!(unrelated["journalEvidence"]["stopRequest"], key.to_string());
        assert_eq!(unrelated["journalEvidence"]["resumeCondition"], "reconcile-safety-stop");
        assert!(unrelated["recordedReceipt"].is_null());
        let entry: Entry = read(&dir.path().join(format!("source-{}", request.source))).unwrap().unwrap();
        assert_eq!(entry.receipt, service.receipt);
    }
}

#[cfg(feature = "native-rpc")]
pub mod payout;
