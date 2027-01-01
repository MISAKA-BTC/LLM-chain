use super::*;
use kaspa_consensus_core::acceptance_data::{AcceptanceData, AcceptedTxEntry, MergesetBlockAcceptanceData};
use std::sync::atomic::{AtomicU64, Ordering};

fn id(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn point(n: u64) -> Prefix {
    Prefix { block: id(n), root: id(n + 100) }
}

struct Ledger {
    p: Publication,
    reservation: Reservation,
    generation: AtomicU64,
    fault: bool,
    orphan: Option<Hash64>,
    missing: bool,
    missing_root: Option<Hash64>,
    disrupt_history: AtomicU64,
    fail_pin: bool,
    advance_on_receipt: Option<std::path::PathBuf>,
    require_journal_lock: bool,
}

impl Ledger {
    fn new() -> Self {
        let request = Request {
            network: id(1),
            genesis: id(2),
            owner: id(3),
            asset: id(4),
            amount: 12,
            destination: id(5),
            nonce: 3,
            source: id(6),
            policy: id(7),
        };
        Self {
            p: Publication {
                network: request.network,
                genesis: request.genesis,
                policy: request.policy,
                latest: point(50),
                settled: point(30),
                limits: HistoryLimits { max_merge_groups: 1, max_accepted_transactions: 1, max_parent_reads: 4, max_parent_edges: 4 },
                generation: 0,
            },
            reservation: Reservation {
                request,
                source: Accepted { block: id(10), transaction: id(1100) },
                intent: Accepted { block: id(20), transaction: id(1200) },
                mature: true,
                court_released: true,
                funds: Funds { latest: 12, settled: 12, ..Default::default() },
            },
            generation: AtomicU64::new(1),
            fault: false,
            orphan: None,
            missing: false,
            missing_root: None,
            disrupt_history: AtomicU64::new(0),
            fail_pin: false,
            advance_on_receipt: None,
            require_journal_lock: false,
        }
    }
}

impl ConsensusApi for Ledger {
    fn get_sink(&self) -> Hash64 {
        self.p.latest.block
    }
    fn palw_gc2_checked_ancestor_v1(&self, low: Hash64, high: Hash64) -> io::Result<bool> {
        Ok(Some(low) != self.orphan && low <= high)
    }
    fn palw_with_gc2_acceptance_v1(
        &self,
        accepting: Hash64,
        limits: HistoryLimits,
        visit: &mut dyn FnMut(&AcceptanceData) -> io::Result<()>,
    ) -> io::Result<()> {
        assert_eq!(limits, self.p.limits);
        if self.missing || self.disrupt_history.load(Ordering::SeqCst) == 1 {
            return Err(ErrorKind::WouldBlock.into());
        }
        let txid = if accepting == id(10) { id(1100) } else { id(1200) };
        visit(&vec![MergesetBlockAcceptanceData {
            block_hash: id(99),
            accepted_transactions: vec![AcceptedTxEntry { transaction_id: txid, index_within_block: 1 }],
        }])
    }
}

impl GuardedLedger for Ledger {
    fn with_publication(&self, p: Publication, action: &mut dyn FnMut() -> io::Result<()>) -> io::Result<()> {
        if self.fail_pin || self.publication()? != p {
            return Err(ErrorKind::WouldBlock.into());
        }
        action()
    }
    fn chain(&self) -> &dyn ConsensusApi {
        self
    }
    fn publication(&self) -> io::Result<Publication> {
        if self.fault {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut generation = self.generation.load(Ordering::SeqCst);
        if let Some(path) = &self.advance_on_receipt
            && super::super::read::<super::super::Entry>(path)?.is_some_and(|e| e.receipt.is_some())
        {
            if self.require_journal_lock {
                use std::os::fd::AsRawFd;
                let owner = std::fs::File::open(path.parent().unwrap())?;
                // SAFETY: the independent descriptor stays open throughout this probe.
                let result = unsafe { libc::flock(owner.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
                assert_ne!(result, 0, "journal unlocked before final publication check");
                assert_eq!(io::Error::last_os_error().kind(), ErrorKind::WouldBlock);
            }
            generation += 1;
        }
        Ok(Publication { generation, ..self.p })
    }
    fn retained_root(&self, block: Hash64) -> io::Result<Hash64> {
        if self.disrupt_history.load(Ordering::SeqCst) == 2 && block == self.p.settled.block {
            return Ok(id(959));
        }
        if self.missing_root == Some(block) { return Err(ErrorKind::WouldBlock.into()); }
        (1..=50).find(|&n| id(n) == block).map(|n| point(n).root).ok_or_else(|| ErrorKind::WouldBlock.into())
    }
    fn reservation(&self, _: Hash64) -> io::Result<Option<Reservation>> {
        Ok(Some(self.reservation))
    }
}

#[derive(Default)]
struct LocalService<'a> {
    sent: usize,
    lookups: usize,
    paid: Option<Receipt>,
    unknown: bool,
    lose_response: bool,
    change_after_lookup: Option<&'a AtomicU64>,
}

impl Delivery for LocalService<'_> {
    fn lookup(&mut self, _: Hash64) -> io::Result<Option<Receipt>> {
        self.lookups += 1;
        if let Some(generation) = self.change_after_lookup.take() {
            generation.fetch_add(1, Ordering::SeqCst);
        }
        if self.unknown {
            return Err(ErrorKind::TimedOut.into());
        }
        Ok(self.paid)
    }
    fn deliver_once(&mut self, key: Hash64, request: &Request) -> io::Result<()> {
        assert_eq!(key, request.id()?);
        assert!(self.paid.is_none());
        self.sent += 1;
        self.paid = Some(Receipt { request: key, external_reference: id(111) });
        if self.lose_response {
            return Err(ErrorKind::TimedOut.into());
        }
        Ok(())
    }
}

#[test]
fn tx07_native_requires_protected_request_and_source_in_the_same_publication() {
    let dir = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::new();
    let mut service = LocalService::default();
    let request = ledger.reservation.request;
    for settled in [5, 15] {
        ledger.p.settled = point(settled);
        assert_eq!(fulfill(dir.path(), request, &ledger, &mut service).unwrap(), Status::Held);
    }
    ledger.p.settled = point(30);
    ledger.missing = true;
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut service).unwrap(), Status::Held);
    ledger.missing = false;
    ledger.orphan = Some(id(10));
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut service).unwrap(), Status::Held);
    ledger.orphan = None;
    ledger.reservation.court_released = false;
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut service).unwrap(), Status::Held);
    assert_eq!(service.lookups, 0);
    ledger.reservation.court_released = true;
    ledger.reservation.intent.transaction = id(999);
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut service).unwrap(), Status::SafetyStop);
    assert_eq!(service.sent, 0);
}

#[test]
fn tx07_unknown_result_reopens_and_competing_destination_never_redelivers() {
    let dir = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::new();
    let mut service = LocalService { lose_response: true, ..Default::default() };
    let request = ledger.reservation.request;
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut service).unwrap_err().kind(), ErrorKind::TimedOut);
    assert_eq!(service.sent, 1);
    service.unknown = true;
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut service).unwrap_err().kind(), ErrorKind::TimedOut);
    service.unknown = false;
    ledger.p.settled = point(40);
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut service).unwrap(), Status::Fulfilled(service.paid.unwrap()));
    ledger.reservation.request.destination = id(998);
    assert_eq!(fulfill(dir.path(), ledger.reservation.request, &ledger, &mut service).unwrap(), Status::Held);
    ledger.reservation.request = request;
    ledger.p.settled = point(45);
    ledger.orphan = Some(id(40));
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut service).unwrap(), Status::SafetyStop);
    ledger.orphan = None;
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut service).unwrap(), Status::SafetyStop);
    assert_eq!(service.sent, 1);
}

#[test]
fn tx07_publication_change_during_lookup_and_safety_fault_never_deliver() {
    let dir = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::new();
    let request = ledger.reservation.request;
    let mut service = LocalService { change_after_lookup: Some(&ledger.generation), ..Default::default() };
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut service).unwrap_err().kind(), ErrorKind::WouldBlock);
    assert_eq!(service.sent, 0);
    ledger.fault = true;
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut service).unwrap(), Status::SafetyStop);
    ledger.fault = false;
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut service).unwrap(), Status::SafetyStop);
    assert_eq!(service.sent, 0);
}

#[test]
fn tx07_isolated_receiver_is_guarded_and_shared_across_reopened_journals() {
    use super::super::isolated::LocalReceiver;
    let journal = tempfile::tempdir().unwrap();
    let replica = tempfile::tempdir().unwrap();
    let receiver = tempfile::tempdir().unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(journal.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut ledger = Ledger::new();
    let request = ledger.reservation.request;
    let review = |ledger: &Ledger, target: &Path| super::super::isolated::review_receiver(
        ledger, journal.path(), target, request.genesis, request.policy, request.source, request.id().unwrap(),
    );
    assert_eq!(review(&ledger, journal.path()).unwrap_err().kind(), ErrorKind::InvalidInput);
    assert_eq!(review(&ledger, receiver.path()).unwrap(), ReceiptReview { status: Status::Held, checked: None });
    assert_eq!(std::fs::read_dir(receiver.path()).unwrap().count(), 0);
    let attempt = |path: &Path, ledger: &Ledger| {
        let mut target = LocalReceiver::open(receiver.path(), request).unwrap();
        fulfill(path, request, ledger, &mut target)
    };
    ledger.p.settled = point(15);
    assert_eq!(attempt(journal.path(), &ledger).unwrap(), Status::Held);
    ledger.p.settled = point(30);
    ledger.fail_pin = true;
    assert_eq!(attempt(journal.path(), &ledger).unwrap_err().kind(), ErrorKind::WouldBlock);
    assert_eq!(std::fs::read_dir(receiver.path()).unwrap().count(), 0);
    ledger.fail_pin = false;
    let Status::Fulfilled(receipt) = attempt(journal.path(), &ledger).unwrap() else { panic!("protected delivery missing") };
    assert_eq!(review(&ledger, receiver.path()).unwrap(), ReceiptReview {
        status: Status::Fulfilled(receipt), checked: Some((ledger.publication().unwrap(), ledger.reservation)),
    });
    assert_eq!(attempt(replica.path(), &ledger).unwrap(), Status::Fulfilled(receipt));
    assert_eq!(attempt(journal.path(), &ledger).unwrap(), Status::Fulfilled(receipt));
    assert_eq!(std::fs::read_dir(receiver.path()).unwrap().count(), 1);
    ledger.orphan = Some(id(30));
    ledger.p.settled = point(45);
    assert_eq!(review(&ledger, receiver.path()).unwrap(), ReceiptReview { status: Status::SafetyStop, checked: None });
    assert_eq!(attempt(journal.path(), &ledger).unwrap(), Status::SafetyStop);
    ledger.orphan = None;
    assert_eq!(attempt(journal.path(), &ledger).unwrap(), Status::SafetyStop);
    assert_eq!(std::fs::read_dir(receiver.path()).unwrap().count(), 1);
}

#[test]
fn tx07_saved_request_rechecks_the_original_without_replaying_delivery() {
    use super::super::recorded_delivery_by_source;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut ledger = Ledger::new();
    let req = ledger.reservation.request;
    let key = req.id().unwrap();
    let recover = |ledger: &Ledger, service: &mut LocalService<'_>, key| {
        reconcile_recorded_delivery(dir.path(), req.genesis, req.policy, req.source, key, ledger, service)
    };
    let history = || recorded_delivery_by_source(dir.path(), req.genesis, req.policy, req.source).unwrap();
    let mut service = LocalService { lose_response:true, ..Default::default() };
    assert_eq!(recover(&ledger, &mut service, key).unwrap(), Status::Held);
    assert_eq!(fulfill(dir.path(), req, &ledger, &mut service).unwrap_err().kind(), ErrorKind::TimedOut);
    let receipt = service.paid.unwrap();
    let pending = history();
    assert_eq!(pending["request"], key.to_string());
    assert_eq!(pending["journalEvidence"]["handoff"], "provider-outcome-unknown");
    let lookups = service.lookups;
    assert_eq!(recover(&ledger, &mut service, id(888)).unwrap_err().kind(), ErrorKind::InvalidInput);
    let wrong = reconcile_recorded_delivery(dir.path(), req.genesis, id(99), req.source, key, &ledger, &mut service);
    assert_eq!(wrong.unwrap_err().kind(), ErrorKind::InvalidInput);
    ledger.missing_root = Some(ledger.p.settled.block);
    assert_eq!(recover(&ledger, &mut service, key).unwrap(), Status::Held);
    assert_eq!(service.lookups, lookups);
    ledger.missing_root = None;
    service.unknown = true;
    assert_eq!(recover(&ledger, &mut service, key).unwrap_err().kind(), ErrorKind::TimedOut);
    assert_eq!(history(), pending);
    service.unknown = false;
    let current = review_recorded_delivery(dir.path(), req.genesis, req.policy, req.source, key, &ledger, &mut |requested| {
        assert_eq!(requested, key);
        Ok(Some(receipt))
    }).unwrap();
    assert_eq!(current.status, Status::Fulfilled(receipt));
    assert_eq!(current.checked, Some((ledger.publication().unwrap(), ledger.reservation)));
    assert_eq!(recover(&ledger, &mut service, key).unwrap(), Status::Fulfilled(receipt));
    let recorded = history();
    assert!(recorded["currentFulfillment"].is_null());
    assert_eq!(recorded["recordedReceipt"]["externalReference"], receipt.external_reference.to_string());
    service.paid = None;
    assert_eq!(recover(&ledger, &mut service, key).unwrap(), Status::SafetyStop);
    let stopped = history();
    let review = review_recorded_delivery(dir.path(), req.genesis, req.policy, req.source, key, &ledger,
        &mut |_| panic!("lookup after safety stop")).unwrap();
    assert_eq!(review, ReceiptReview { status: Status::SafetyStop, checked: None });
    assert_eq!(stopped["status"], "safety-stop");
    assert_eq!(stopped["recordedReceipt"], recorded["recordedReceipt"]);
    let lookups = service.lookups;
    assert_eq!(recover(&ledger, &mut service, key).unwrap(), Status::SafetyStop);
    assert_eq!(service.lookups, lookups);
    assert_eq!(service.sent, 1);
}

#[test]
fn tx07_receipt_reconciliation_never_delivers_or_rebinds_a_lost_response() {
    let dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::new();
    let request = ledger.reservation.request;
    let reconcile = |service: &mut LocalService<'_>| reconcile_delivery(dir.path(), request, &ledger, service);
    let mut original = LocalService { lose_response: true, ..Default::default() };
    assert_eq!(reconcile(&mut original).unwrap(), Status::Held);
    assert_eq!(original.lookups, 0);
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut original).unwrap_err().kind(), ErrorKind::TimedOut);
    let mut absent = LocalService::default();
    assert_eq!(reconcile(&mut absent).unwrap(), Status::AwaitingReceipt);
    assert_eq!(absent.sent, 0);
    original.unknown = true;
    original.change_after_lookup = Some(&ledger.generation);
    assert_eq!(reconcile(&mut original).unwrap_err().kind(), ErrorKind::WouldBlock);
    assert_eq!(reconcile(&mut original).unwrap_err().kind(), ErrorKind::TimedOut);
    original.unknown = false;
    let receipt = original.paid.unwrap();
    assert_eq!(reconcile(&mut original).unwrap(), Status::Fulfilled(receipt));
    original.paid = Some(Receipt { external_reference: id(112), ..receipt });
    assert_eq!(reconcile(&mut original).unwrap(), Status::SafetyStop);
    original.paid = Some(receipt);
    assert_eq!(reconcile(&mut original).unwrap(), Status::SafetyStop);
    assert_eq!(original.sent, 1);
}

#[test]
fn a_newer_frontier_does_not_replace_the_original_protected_delivery() {
    use super::super::{Entry, read, save};
    let dir = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::new();
    let request = ledger.reservation.request;
    let key = request.id().unwrap();
    let path = dir.path().join(format!("source-{}", request.source));
    let mut provider = LocalService { lose_response: true, ..Default::default() };
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut provider).unwrap_err().kind(), ErrorKind::TimedOut);
    let paid = provider.paid.unwrap();
    // The journal can advance independently while the first provider's
    // reply is lost. Only the shared high-water mark moves.
    let owner = std::fs::File::open(dir.path()).unwrap();
    save(&owner, &dir.path().join("protected-v1"), &point(40)).unwrap();
    ledger.p.settled = point(45);
    ledger.missing_root = Some(id(30));
    let offline = review_delivery(dir.path(), request, &ledger, &mut |_| panic!("history missing")).unwrap();
    assert_eq!(offline, ReceiptReview { status: Status::Held, checked: None });
    assert!(read::<Entry>(&path).unwrap().unwrap().receipt.is_none());
    ledger.missing_root = None;
    let review = review_delivery(dir.path(), request, &ledger, &mut |lookup| {
        assert_eq!(lookup, key);
        Ok(Some(paid))
    }).unwrap();
    assert_eq!(review.status, Status::Fulfilled(paid));
    assert_eq!(review.checked, Some((ledger.publication().unwrap(), ledger.reservation)));
    let saved: Entry = read(&path).unwrap().unwrap();
    assert_eq!(saved.protected_at, point(30));
    assert_eq!(saved.receipt, Some(paid));
    ledger.orphan = Some(id(30));
    let stopped = review_delivery(dir.path(), request, &ledger, &mut |_| panic!("detached origin")).unwrap();
    assert_eq!(stopped, ReceiptReview { status: Status::SafetyStop, checked: None });
    assert_eq!(read::<Entry>(&path).unwrap().unwrap().receipt, Some(paid));
    assert_eq!(provider.sent, 1);
}

#[test]
fn a_later_intent_or_a_different_original_root_cannot_confirm_a_saved_receipt() {
    use super::super::{Entry, read, save};
    for changed_root in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut ledger = Ledger::new();
        let request = ledger.reservation.request;
        let mut service = LocalService::default();
        fulfill(dir.path(), request, &ledger, &mut service).unwrap();
        ledger.p.settled = point(45);
        let owner = std::fs::File::open(dir.path()).unwrap();
        save(&owner, &dir.path().join("protected-v1"), &point(40)).unwrap();
        let path = dir.path().join(format!("source-{}", request.source));
        if changed_root {
            let mut entry = read::<Entry>(&path).unwrap().unwrap();
            entry.protected_at.root = id(812);
            save(&owner, &path, &entry).unwrap();
        } else {
            ledger.reservation.intent.block = id(35);
        }
        let lookups = service.lookups;
        assert_eq!(reconcile_delivery(dir.path(), request, &ledger, &mut service).unwrap(), Status::SafetyStop);
        assert_eq!(service.lookups, lookups);
        assert_eq!(read::<Entry>(&path).unwrap().unwrap().receipt, service.paid);
        assert_eq!(service.sent, 1);
    }
}

#[test]
fn tx07_active_reopen_cannot_repeat_an_unknown_or_legacy_handoff() {
    for legacy in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::new();
        let request = ledger.reservation.request;
        let mut provider = LocalService { lose_response: true, ..Default::default() };
        let call = |provider: &mut LocalService<'_>| fulfill(dir.path(), request, &ledger, provider);
        assert_eq!(call(&mut provider).unwrap_err().kind(), ErrorKind::TimedOut);
        let paid = provider.paid.take().unwrap();
        let path = dir.path().join(format!("handoff-v1-{}", request.source));
        if legacy {
            std::fs::remove_file(&path).unwrap();
        }
        let prior = provider.lookups;
        assert_eq!(call(&mut provider).unwrap(), if legacy { Status::Held } else { Status::AwaitingReceipt });
        assert_eq!(provider.sent, 1);
        provider.paid = Some(paid);
        assert_eq!(call(&mut provider).unwrap(), if legacy { Status::Held } else { Status::Fulfilled(paid) });
        if legacy { assert_eq!(provider.lookups, prior); }
        assert_eq!(path.exists(), !legacy);
        if legacy {
            let review = review_delivery(dir.path(), request, &ledger, &mut |_| panic!("missing acceptance pair")).unwrap();
            assert_eq!(review, ReceiptReview { status: Status::Held, checked: None });
        }
        assert_eq!(provider.sent, 1);
    }
}

#[test]
fn tx07_same_protected_prefix_rejects_substituted_intent_before_provider_lookup() {
    let dir = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::new();
    let request = ledger.reservation.request;
    let mut provider = LocalService::default();
    fulfill(dir.path(), request, &ledger, &mut provider).unwrap();
    let checks = provider.lookups;
    // The fixture reports the same transaction under both old and new
    // accepting blocks. Both precede the unchanged protected prefix.
    ledger.reservation.intent.block = id(21);
    assert_eq!(reconcile_delivery(dir.path(), request, &ledger, &mut provider).unwrap(), Status::SafetyStop);
    assert_eq!(provider.lookups, checks);
    assert_eq!(provider.sent, 1);
}

#[test]
fn tx07_interrupted_receipt_persistence_requires_the_original_provider_reference() {
    use super::super::{Entry, read, save};
    for changed in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::new();
        let request = ledger.reservation.request;
        let mut provider = LocalService::default();
        fulfill(dir.path(), request, &ledger, &mut provider).unwrap();
        let paid = provider.paid.unwrap();
        let entry = dir.path().join(format!("source-{}", request.source));
        let mut row = read::<Entry>(&entry).unwrap().unwrap();
        row.receipt = None;
        save(&std::fs::File::open(dir.path()).unwrap(), &entry, &row).unwrap();
        if changed {
            provider.paid = Some(Receipt { external_reference:id(999), ..paid });
        }
        let result = reconcile_delivery(dir.path(), request, &ledger, &mut provider).unwrap();
        assert_eq!(result, if changed { Status::SafetyStop } else { Status::Fulfilled(paid) });
        assert_eq!(read::<Entry>(&entry).unwrap().unwrap().receipt, (!changed).then_some(paid));
        assert_eq!(provider.sent, 1);
    }
}

#[test]
fn tx07_active_fulfillment_rechecks_generation_after_receipt_flush() {
    let dir = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::new();
    let request = ledger.reservation.request;
    ledger.advance_on_receipt = Some(dir.path().join(format!("source-{}", request.source)));
    ledger.require_journal_lock = true;
    let mut provider = LocalService::default();
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut provider).unwrap_err().kind(), ErrorKind::WouldBlock);
    let paid = provider.paid.unwrap();
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut provider).unwrap(), Status::Fulfilled(paid));
    assert_eq!(provider.sent, 1);
}

#[test]
fn guarded_input_checks_original_acceptance_without_opening_a_provider() {
    let mut ledger = Ledger::new();
    let row = ledger.reservation;
    let req = row.request;
    let check = |ledger: &Ledger, original, source| {
        review_protected_input(ledger, req.id().unwrap(), req.source, req.policy, [source,row.intent], point(29), original)
    };
    assert_eq!(check(&ledger, point(25), row.source).unwrap(), Some(ledger.publication().unwrap()));
    let replaced = Accepted { block: id(9), ..row.source };
    assert_eq!(check(&ledger, point(25), replaced).unwrap_err().kind(), ErrorKind::InvalidData);
    ledger.missing_root = Some(id(25));
    assert_eq!(check(&ledger, point(25), row.source).unwrap_err().kind(), ErrorKind::WouldBlock);
    ledger.missing_root = None;
    ledger.orphan = Some(id(25));
    assert_eq!(check(&ledger, point(25), row.source).unwrap_err().kind(), ErrorKind::InvalidData);
    ledger.orphan = None;
    ledger.reservation.court_released = false;
    assert_eq!(check(&ledger, point(25), row.source).unwrap(), None);
}

#[test]
fn lookup_reopens_acceptance_and_prefix_even_without_a_generation_change() {
    let dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::new();
    let request = ledger.reservation.request;
    let mut service = LocalService::default();
    let receipt = fulfill(dir.path(), request, &ledger, &mut service).unwrap();
    assert_eq!(service.sent, 1);
    let response = service.paid;
    let check = |mode| review_delivery(dir.path(), request, &ledger, &mut |_| {
        ledger.disrupt_history.store(mode, Ordering::SeqCst);
        Ok(response)
    });
    assert_eq!(check(1).unwrap_err().kind(), ErrorKind::WouldBlock);
    ledger.disrupt_history.store(0, Ordering::SeqCst);
    let cut = review_delivery(dir.path(), request, &ledger, &mut |_| Err(ErrorKind::UnexpectedEof.into()));
    assert_eq!(cut.unwrap_err().kind(), ErrorKind::WouldBlock);
    assert_eq!(check(0).unwrap().status, receipt);
    assert_eq!(check(2).unwrap().status, Status::SafetyStop);
    ledger.disrupt_history.store(0, Ordering::SeqCst);
    assert_eq!(fulfill(dir.path(), request, &ledger, &mut service).unwrap(), Status::SafetyStop);
    assert_eq!(service.sent, 1);
}

#[test]
fn a_replaced_journal_cannot_receive_a_result_or_stop_for_the_old_directory() {
    let dir = tempfile::tempdir().unwrap();
    let book = dir.path().join("book");
    let prior = dir.path().join("prior");
    std::fs::create_dir(&book).unwrap();
    let ledger = Ledger::new();
    let request = ledger.reservation.request;
    let mut service = LocalService::default();
    let paid = fulfill(&book, request, &ledger, &mut service).unwrap();
    let review = review_delivery(&book, request, &ledger, &mut |_| {
        std::fs::rename(&book, &prior)?;
        std::fs::create_dir(&book)?;
        Ok(None)
    });
    assert_eq!(review.unwrap_err().kind(), ErrorKind::WouldBlock);
    assert_eq!(std::fs::read_dir(book).unwrap().count(), 0);
    assert_eq!(fulfill(&prior, request, &ledger, &mut service).unwrap(), paid);
    assert_eq!(service.sent, 1);
}

#[test]
fn a_verified_deep_reorg_stops_even_when_the_displaced_frontier_cannot_be_opened() {
    let dir = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::new();
    let req = ledger.reservation.request;
    let mut provider = LocalService::default();
    assert!(matches!(fulfill(dir.path(), req, &ledger, &mut provider).unwrap(), Status::Fulfilled(_)));
    let path = dir.path().join(format!("source-{}", req.source));
    let prior = std::fs::read(&path).unwrap();
    ledger.missing_root = Some(ledger.p.settled.block);
    ledger.p.settled = point(40);
    let lookup = &mut |_: Hash64| -> io::Result<Option<Receipt>> {
        panic!("no provider call without uninterrupted history")
    };
    assert_eq!(review_delivery(dir.path(), req, &ledger, lookup).unwrap().status, Status::Held);
    ledger.orphan = ledger.missing_root;
    assert_eq!(review_delivery(dir.path(), req, &ledger, lookup).unwrap().status, Status::SafetyStop);
    ledger.orphan = None;
    ledger.missing_root = None;
    assert_eq!(review_delivery(dir.path(), req, &ledger, lookup).unwrap().status, Status::SafetyStop);
    assert_eq!(std::fs::read(path).unwrap(), prior);
}

#[test]
fn tx07_issuer_loss_blocks_the_effect_without_inventing_a_payment_fault() {
    use std::cell::Cell;
    let busy = Cell::new(false);
    struct Lease<'a>(&'a Cell<bool>);
    impl Drop for Lease<'_> {
        fn drop(&mut self) {
            assert!(self.0.replace(false));
        }
    }
    for lost_at in [0, 1, 2] {
        let attempts = Cell::new(0);
        let claimed = Cell::new(false);
        let delivered = Cell::new(false);
        let result = guarded_handoff(
            || {
                let attempt = attempts.get();
                attempts.set(attempt + 1);
                assert!(!busy.get(), "a stop must be able to drain the previous reader");
                if attempt == lost_at {
                    return Err(ErrorKind::InvalidData.into());
                }
                busy.set(true);
                Ok(Some(Lease(&busy)))
            },
            &mut || {
                assert!(busy.get());
                assert!(!claimed.replace(true));
                Ok(())
            },
            || {
                assert!(busy.get() && claimed.get());
                assert!(!delivered.replace(true));
                Ok(())
            },
        );
        assert!(!busy.get());
        assert_eq!(claimed.get(), lost_at != 0);
        assert_eq!(delivered.get(), lost_at == 2);
        if lost_at < 2 {
            assert_eq!(result.unwrap_err().kind(), ErrorKind::WouldBlock);
        } else {
            result.unwrap();
        }
    }
}

#[test]
fn tx07_claim_cannot_switch_issuer_scope_or_mask_an_actual_journal_conflict() {
    for initial in [None, Some(())] {
        let mut scopes = [initial, initial.is_none().then_some(())].into_iter();
        let result = guarded_handoff(|| Ok(scopes.next().unwrap()), &mut || Ok(()), || panic!("changed binding"));
        assert_eq!(result.unwrap_err().kind(), ErrorKind::WouldBlock);
    }
    let failure = guarded_handoff(|| Ok(None::<()>), &mut || Err(ErrorKind::InvalidData.into()), || panic!("bad claim"));
    assert_eq!(failure.unwrap_err().kind(), ErrorKind::InvalidData);
    let failure = guarded_handoff(|| Ok(Some(())), &mut || Ok(()), || Err(ErrorKind::InvalidData.into()));
    assert_eq!(failure.unwrap_err().kind(), ErrorKind::InvalidData);
}

#[test]
fn tx07_recovery_reopens_only_the_ready_handoff_and_never_reissues_an_attempt() {
    use super::super::{Handoff, Phase, read, run_journal};

    // Drive the real journal and native history reader, pausing the issuer
    // on either side of its durable claim. No mutable process issuer fixture.
    struct Paused<'a>(NativeRelayer<'a>, bool);
    impl Relayer for Paused<'_> {
        fn observe(&mut self, previous: Option<Prefix>, original: Option<Prefix>, request: &Request) -> io::Result<Observation> {
            self.0.observe(previous, original, request)
        }
        fn lookup(&mut self, key: Hash64) -> io::Result<Option<Receipt>> {
            self.0.lookup(key)
        }
        fn check_after_persist(&self, key: Hash64) -> io::Result<()> {
            self.0.check_after_persist(key)
        }
        fn deliver_once(&mut self, _: Hash64, _: &Request, claim: &mut dyn FnMut() -> io::Result<()>) -> io::Result<()> {
            guarded_handoff(
                || {
                    if std::mem::take(&mut self.1) { Ok(Some(())) } else { Err(ErrorKind::UnexpectedEof.into()) }
                },
                claim,
                || panic!("stopped issuer reached provider"),
            )
        }
    }

    for consumed in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::new();
        let req = ledger.reservation.request;
        let mut provider = LocalService::default();
        let relay =
            NativeRelayer { ledger: &ledger, provider: Provider::Active(&mut provider), observed: None, history: (None, None) };
        let result = run_journal(dir.path(), req, &mut Paused(relay, consumed));
        assert_eq!(result.unwrap_err().kind(), ErrorKind::WouldBlock);
        assert!(!dir.path().join("safety-stop-v1").exists());
        let path = dir.path().join(format!("handoff-v1-{}", req.source));
        let original = read::<Handoff>(&path).unwrap().unwrap();
        assert!(original.phase == if consumed { Phase::Attempted } else { Phase::Ready });
        assert_eq!(provider.sent, 0);
        // An ordinary restart first reconciles the retained provider record.
        assert_eq!(reconcile_delivery(dir.path(), req, &ledger, &mut provider).unwrap(), Status::AwaitingReceipt);
        assert_eq!(provider.sent, 0);
        let resumed = fulfill(dir.path(), req, &ledger, &mut provider).unwrap();
        if consumed {
            assert_eq!(resumed, Status::AwaitingReceipt);
            assert_eq!(provider.sent, 0);
            assert!(read::<Handoff>(&path).unwrap() == Some(original));
        } else {
            assert!(matches!(resumed, Status::Fulfilled(_)));
            assert_eq!(provider.sent, 1);
        }
    }
}
