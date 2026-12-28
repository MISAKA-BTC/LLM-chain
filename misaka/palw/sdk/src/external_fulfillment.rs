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
    os::fd::AsRawFd,
    path::Path,
};
use tempfile::NamedTempFile;

mod evidence;
pub use evidence::recorded_delivery;
mod isolated;
mod native;
pub use isolated::{IsolatedLedger, SourceLocator, fulfill_isolated};
pub use native::{Accepted, Delivery, GuardedLedger, Publication, ReceiptReview, Reservation, fulfill, reconcile_delivery, review_delivery};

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
    Protected(ProtectedLock),
}

/// Implementations hold a single publication guard across the operation.
/// The provider must atomically deduplicate the key, including after timeout.
/// Lookup returns None only for authoritative absence. An ambiguous response
/// must return an error. Receipts must be authenticated by the provider.
trait Relayer {
    fn observe(&mut self, previous: Option<Prefix>, original: Option<Prefix>, request: &Request) -> io::Result<Observation>;
    fn lookup(&mut self, key: Hash64) -> io::Result<Option<Receipt>>;
    fn deliver_once(&mut self, key: Hash64, request: &Request) -> io::Result<()>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Held,
    AwaitingReceipt,
    Fulfilled(Receipt),
    SafetyStop,
}

#[derive(BorshSerialize, BorshDeserialize)]
struct Entry {
    key: Hash64,
    protected_at: Prefix,
    request: Request,
    receipt: Option<Receipt>,
}

fn read<T: BorshDeserialize>(path: &Path) -> io::Result<Option<T>> {
    match File::open(path) {
        Ok(mut file) => borsh::from_reader(&mut file).map(Some),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn save(dir: &File, path: &Path, value: &impl BorshSerialize) -> io::Result<()> {
    let mut tmp = NamedTempFile::new_in(path.parent().ok_or(ErrorKind::InvalidInput)?)?;
    tmp.write_all(&borsh::to_vec(value)?)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|error| error.error)?;
    dir.sync_all()
}

/// Serialized with all other deliveries and safety checks. Durable ordering
/// is prefix -> source reservation -> provider -> verified receipt. A crash
/// before the last write leaves the provider lookup mandatory on restart.
fn run_journal(dir: &Path, request: Request, relayer: &mut impl Relayer) -> io::Result<Status> {
    run_journal_with(dir, request, relayer, false)
}

fn run_journal_with(dir: &Path, request: Request, relayer: &mut impl Relayer, lookup_only: bool) -> io::Result<Status> {
    let key = request.id()?;
    let owner = File::open(dir)?;
    // SAFETY: the descriptor is live until this function returns, including
    // across atomic replacement of individual files within this directory.
    if unsafe { libc::flock(owner.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let stop = dir.join("safety-stop-v1");
    let frontier = dir.join("protected-v1");
    let source = dir.join(format!("source-{}", request.source));
    let halt = || {
        save(&owner, &stop, &key)?;
        Ok(Status::SafetyStop)
    };
    if stop.try_exists()? {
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
        if existing.is_some() && previous.is_none() {
            return halt();
        }
        if (lookup_only && existing.is_none()) || existing.as_ref().is_some_and(|row| row.request != request) {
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
        let original = existing.as_ref().map(|row| row.protected_at);
        let lock = match relayer.observe(previous, original, &request)? {
            Observation::Fault => return halt(),
            Observation::Pending => return Ok(Status::Held),
            Observation::Protected(lock) if lock.permits(&request) => lock,
            Observation::Protected(_) => return Ok(Status::Held),
        };
        let mut row = existing.unwrap_or(Entry { key, protected_at: lock.prefix, request, receipt: None });
        let mut found = relayer.lookup(key)?;
        if let Some(receipt) = row.receipt {
            if found != Some(receipt) {
                return halt();
            }
        } else {
            if lookup_only && found.is_none() {
                return Ok(Status::AwaitingReceipt);
            }
            if pinned.is_none() {
                save(&owner, &namespace, &scope)?;
            }
            save(&owner, &frontier, &lock.prefix)?;
            save(&owner, &source, &row)?;
            if !lookup_only && found.is_none() {
                relayer.deliver_once(key, &request)?;
                found = relayer.lookup(key)?;
            }
        }
        let Some(receipt) = found else { return Ok(Status::AwaitingReceipt) };
        if receipt.request != key || receipt.external_reference == Hash64::default() {
            return halt();
        }
        if row.receipt.is_none() {
            row.receipt = Some(receipt);
            save(&owner, &source, &row)?;
        }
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
        fn observe(&mut self, previous: Option<Prefix>, original: Option<Prefix>, _: &Request) -> io::Result<Observation> {
            if self.fault || previous.is_some_and(|p| p != self.lock.prefix) || original.is_some_and(|p| p != self.lock.prefix) {
                return Ok(Observation::Fault);
            }
            Ok(Observation::Protected(self.lock))
        }
        fn lookup(&mut self, _: Hash64) -> io::Result<Option<Receipt>> {
            Ok(self.receipt)
        }
        fn deliver_once(&mut self, key: Hash64, _: &Request) -> io::Result<()> {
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
        let attempt = |service: &mut TestService| run_journal(dir.path(), request, service);
        assert_eq!(attempt(&mut service).unwrap(), Status::Held);
        service.lock.mature = true;
        service.lock.funds.debits = 1;
        assert_eq!(attempt(&mut service).unwrap(), Status::Held);
        assert_eq!(service.sent, 0);
        service.lock.funds.debits = 0;
        assert_eq!(attempt(&mut service).unwrap_err().kind(), ErrorKind::TimedOut);
        let pending=saved(key).unwrap();
        assert_eq!(pending["status"],"awaiting-provider-lookup");
        assert!(pending["recordedReceipt"].is_null());
        assert_eq!(pending["journalEvidence"]["resumeCondition"], "lookup-original-request");
        assert_eq!(pending["journalEvidence"]["frontier"]["block"], lock.prefix.block.to_string());
        assert!(recorded_delivery(dir.path(), request.genesis, id(70), id(71), key).is_err());
        assert!(saved(id(54)).is_err());
        for _ in 0..2 {
            assert_eq!(attempt(&mut service).unwrap(), Status::Fulfilled(service.receipt.unwrap()));
        }
        let observed=saved(key).unwrap();
        assert_eq!(observed["status"],"receipt-recorded");
        assert_eq!(observed["recordedReceipt"]["externalReference"],id(11).to_string());
        assert!(observed["currentFulfillment"].is_null());
        assert_eq!(observed["journalEvidence"]["resumeCondition"], "recheck-recorded-receipt");
        service.lock.request.destination = id(12);
        assert_eq!(run_journal(dir.path(), service.lock.request, &mut service).unwrap(), Status::Held);
        service.lock = lock;
        service.lock.prefix.block = id(15);
        assert_eq!(attempt(&mut service).unwrap(), Status::SafetyStop);
        service.lock = lock;
        assert_eq!(attempt(&mut service).unwrap(), Status::SafetyStop);
        assert_eq!(service.sent, 1);
        let stopped=saved(key).unwrap();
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
