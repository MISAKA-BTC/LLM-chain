//! LMC payout under the adopted P2 policy. Provision a single private journal for the signing
//! authorities, outside node DB, snapshot and IBD trees. Never initialize it
//! during recovery. A missing, torn or stale generation requires reconciliation.
use super::save;
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    market_external_v2::{LockRow, PayoutPolicy, Prefix, Request},
    mldsa87_primitives::p2pkh_mldsa87_spk,
    tx::{Transaction, TransactionOutpoint as Point, UtxoEntry},
};
use kaspa_pq_validator_core::ValidatorKey;
use kaspa_rpc_core::market_payout::{Funding, Query, Response, Snapshot};
use std::{
    fs::File,
    io::{
        self, Read,
        ErrorKind::{InvalidData, InvalidInput},
    },
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};
mod envelope;
mod receipt;
use envelope::Envelope;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Plan {
    pub request: Request,
    pub funding: [Funding; 3],
}

#[derive(BorshSerialize, BorshDeserialize)]
struct Attempt {
    intent: Envelope,
    signed: Option<(Hash64, Vec<u8>)>,
    // Persisted before handing the transaction to the caller. This timestamp
    // does not prove that the RPC began, returned, or accepted the transaction.
    sent_ms: Option<u64>,
}

impl Attempt {
    fn dispatch_may_have_started(&self) -> bool {
        self.sent_ms.is_some()
    }

    fn checked_transaction(&self, policy: &PayoutPolicy, row: Option<LockRow>) -> io::Result<Transaction> {
        let (id, bytes) = self.signed.as_ref().ok_or(InvalidData)?;
        let tx: Transaction = borsh::from_slice(bytes)?;
        if tx.id() != *id || borsh::to_vec(&tx)? != *bytes {
            return Err(InvalidData.into());
        }
        self.intent.verify(&tx, policy, row)?;
        let change = tx.outputs.get(1).map_or(0, |o| o.value);
        if self.intent.entries[1].amount.checked_sub(change) != Some(self.intent.fee) {
            return Err(InvalidData.into());
        }
        Ok(tx)
    }
}

#[derive(BorshSerialize, BorshDeserialize)]
struct Record {
    plan: Plan,
    first_ms: u64,
    lock: Option<Attempt>,
    protected: Option<(u64, LockRow, Prefix)>,
    pay: Option<Attempt>,
    received: Option<(u64, LockRow)>,
    settled: Option<(u64, Prefix)>,
}

#[derive(BorshSerialize, BorshDeserialize)]
struct Book {
    policy: PayoutPolicy,
    records: Vec<Record>,
}

impl Record {
    // The non-coinbase transaction id excludes signatures. Even if signing
    // was interrupted, its escrow output must not fund another operation.
    fn escrow(&self) -> Option<Point> {
        self.lock.as_ref().map(|lock| Point::new(lock.intent.tx.id(), 0))
    }
}

impl Book {
    fn check_reservations(&self) -> io::Result<()> {
        use std::collections::HashSet;
        let mut nonces = HashSet::new();
        let mut points = HashSet::new();
        for row in &self.records {
            let plan = row.plan;
            if !self.policy.matches(&plan.request) || !nonces.insert(plan.request.nonce)
                || plan.funding.iter().any(|f| !points.insert(f.point))
                || row.escrow().is_some_and(|output| !points.insert(output))
                || row.lock.as_ref().is_some_and(|lock| !lock.intent.tx.id_is_current()
                    || lock.signed.as_ref().is_some_and(|(id, _)| *id != lock.intent.tx.id()))
            {
                return Err(InvalidData.into());
            }
            Query::decode(&Query { tip:self.policy.genesis, request:plan.request, funding:plan.funding, previous:None }.encode()?)?;
        }
        Ok(())
    }
}

/// Offline policy lookup only. A public Minimal contract can start later
/// than the transaction schedule. Each reader must also check its actual
/// selected and protected points before its snapshot can authorize signing.
pub fn configured_policy(params: &Params) -> Option<PayoutPolicy> {
    use kaspa_consensus_core::palw_state_v2::gc2_protocol_profile::MinimalContract;
    let contract = MinimalContract::configured(params.isolated_gc2_profile()?)?;
    let tx = params.palw_tx_profile?;
    let at = tx.activation_daa.max(contract.activation_daa);
    params.market_external_payout_policy(at).filter(|p| {
        p.valid()
            && p.genesis == params.genesis.hash
            && p.activation_daa == tx.activation_daa
            && p.network == contract.network
            && p.genesis == contract.genesis
            && tx.matches_schedule(&contract.schedule)
    })
}

pub struct Journal {
    dir: PathBuf,
    guard: File,
    book: Book,
    index: usize,
    // Only the invocation that durably created the row can emit the initial
    // monotonic request event. This is deliberately absent from Book.
    created_here: bool,
}

/// Local journal evidence. A durable handoff can precede the actual RPC.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Stage {
    Absent,
    Intent,
    Signed { id: Hash64, hash: Hash64, handed_off: bool },
}

/// The signing marker is bound to the original unsigned transaction ID,
/// even when a crash left no signed transaction. No packet bytes escape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttemptEvidence {
    pub stages: [Stage; 2],
    pub intent_ids: [Option<Hash64>; 2],
}

/// Enrollment inspects the sealed book while holding the same exclusive
/// directory lock as the sender. It cannot export a signed transaction.
pub struct ReservationInventory {
    _guard: File,
    pub policy: PayoutPolicy,
    pub rows: Vec<(Plan, [Stage; 2])>,
    // The compatibility rows are publicly mutable. Keep the verified
    // identity and plan together, independent of sorting or filtering rows.
    attempts: Vec<(Plan, AttemptEvidence)>,
}

impl ReservationInventory {
    pub fn attempts(&self) -> impl Iterator<Item = (Plan, AttemptEvidence)> + '_ {
        self.attempts.iter().copied()
    }
}

pub enum Action {
    Held,
    Submit(Transaction),
    Received,
    Settled,
}

const RESERVE: u64 = 48 * 1024;
const MAX_BOOK: u64 = 64 * 1024 * 1024;
fn seal(bytes: &[u8]) -> Hash64 {
    let hash =
        blake2b_simd::Params::new().hash_length(64).to_state().update(b"MISAKA/market/payout/journal/v2").update(bytes).finalize();
    Hash64::from_bytes(*hash.as_array())
}
fn persist(dir: &Path, guard: &File, book: &Book) -> io::Result<()> {
    let bytes = borsh::to_vec(book)?;
    if bytes.len() as u64 > book.policy.max_bytes.min(MAX_BOOK) {
        return Err(InvalidData.into());
    }
    // Deliberately fail closed on interruption between these durable writes.
    save(guard, &dir.join("records"), book)?;
    save(guard, &dir.join("seal"), &seal(&bytes))
}
fn lock(dir: &Path) -> io::Result<File> {
    let guard = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY).open(dir)?;
    if guard.metadata()?.permissions().mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    // SAFETY: guard owns the descriptor for the lifetime of the session.
    if unsafe { libc::flock(guard.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(guard)
}

fn sealed_bytes(dir: &Path) -> io::Result<Vec<u8>> {
    fn bytes(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
        let file = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.permissions().mode() & 0o077 != 0 || meta.len() > limit {
            return Err(InvalidData.into());
        }
        let mut data = Vec::new();
        file.take(limit + 1).read_to_end(&mut data)?;
        if data.len() as u64 != meta.len() {
            return Err(InvalidData.into());
        }
        Ok(data)
    }
    let data = bytes(&dir.join("records"), MAX_BOOK)?;
    if borsh::from_slice::<Hash64>(&bytes(&dir.join("seal"), 128)?)? != seal(&data) {
        return Err(InvalidData.into());
    }
    Ok(data)
}

fn sealed_book(dir: &Path) -> io::Result<Book> {
    let data = sealed_bytes(dir)?;
    let book: Book = borsh::from_slice(&data)?;
    if !book.policy.valid() || book.records.len() > book.policy.max_rows as usize
        || data.len() as u64 > book.policy.max_bytes
        || (book.records.len() as u64) * RESERVE + 1024 > book.policy.max_bytes.min(MAX_BOOK)
    {
        return Err(InvalidData.into());
    }
    // Apply the same collision rules to status, resume and enrollment.
    book.check_reservations()?;
    Ok(book)
}

fn live_directory(dir: &Path, guard: &File) -> io::Result<()> {
    super::same_directory(guard, dir)?;
    if guard.metadata()?.permissions().mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    match dir.join("safety-stop").symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::new(InvalidData, "payout journal safety stop")),
    }
}

impl Journal {
    /// Explicit one-time provisioning. A pre-existing directory is never reused.
    pub fn initialize(dir: &Path, policy: PayoutPolicy) -> io::Result<()> {
        if !policy.valid() || policy.max_bytes < RESERVE + 1024 {
            return Err(InvalidInput.into());
        }
        std::fs::DirBuilder::new().mode(0o700).create(dir)?;
        let guard = lock(dir)?;
        persist(dir, &guard, &Book { policy, records: vec![] })?;
        File::open(dir.canonicalize()?.parent().ok_or(InvalidInput)?)?.sync_all()
    }
    fn load(dir: &Path, policy: PayoutPolicy) -> io::Result<(File, Book)> {
        if !policy.valid() {
            return Err(InvalidInput.into());
        }
        let guard = lock(dir)?;
        live_directory(dir, &guard)?;
        let book = sealed_book(dir).inspect_err(|_| {
            let _ = save(&guard, &dir.join("safety-stop"), &policy.id());
        })?;
        if book.policy != policy {
            return Err(InvalidInput.into());
        }
        Ok((guard, book))
    }

    /// The embedded policy is evidence for local conflict detection only.
    /// Publishing a new payment still requires configured_policy and the
    /// live selected-state checks. This scan never creates or signs a row.
    pub fn reservation_inventory(dir: &Path) -> io::Result<ReservationInventory> {
        let guard = lock(dir)?;
        match dir.join("safety-stop").symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            _ => return Err(InvalidData.into()),
        }
        let book = sealed_book(dir)?;
        let mut journal = Self { dir:dir.into(), guard, book, index:0, created_here:false };
        let policy = journal.book.policy;
        let mut rows = Vec::new();
        let mut attempts = Vec::new();
        for i in 0..journal.book.records.len() {
            journal.index = i;
            let plan = journal.row().plan;
            let evidence = journal.attempt_evidence()?;
            journal.inspect_receipt()?;
            rows.push((plan, evidence.stages));
            attempts.push((plan, evidence));
        }
        Ok(ReservationInventory { _guard:journal.guard, policy, rows, attempts })
    }

    /// Reopen one pinned request without creating or rebinding a plan. The
    /// ordinary exclusive guard and durable safety-stop rules still apply.
    pub fn existing(dir: &Path, policy: PayoutPolicy, request_id: Hash64) -> io::Result<Self> {
        let (guard, book) = Self::load(dir, policy)?;
        let mut found = None;
        for (i, r) in book.records.iter().enumerate() {
            if r.plan.request.id()? != request_id {
                continue;
            }
            if found.replace(i).is_some() || !policy.matches(&r.plan.request) {
                return Err(InvalidData.into());
            }
            Query::decode(&Query { tip: policy.genesis, request: r.plan.request, funding: r.plan.funding, previous: None }.encode()?)?;
        }
        let index = found.ok_or(io::ErrorKind::NotFound)?;
        Ok(Self { dir: dir.into(), guard, book, index, created_here: false })
    }

    pub fn open(dir: &Path, policy: PayoutPolicy, plan: Plan, now: u64) -> io::Result<Self> {
        Self::open_guarded(dir, policy, plan, now, |_| Ok(()))
    }

    /// Check the caller's independent reservation catalog and dispatch
    /// evidence under the sender lock, before a restored book can grow.
    pub fn open_guarded(
        dir: &Path, policy: PayoutPolicy, plan: Plan, now: u64,
        check_members: impl FnOnce(&[Hash64]) -> io::Result<()>,
    ) -> io::Result<Self> {
        if !policy.matches(&plan.request) || now == 0 {
            return Err(InvalidInput.into());
        }
        Query::decode(&Query { tip: policy.genesis, request: plan.request, funding: plan.funding, previous: None }.encode()?)?;
        let (guard, mut book) = Self::load(dir, policy)?;
        let ids = book.records.iter().map(|r| r.plan.request.id()).collect::<io::Result<Vec<_>>>()?;
        check_members(&ids)?;
        let previous_len = book.records.len();
        let index = if let Some(i) = book.records.iter().position(|r| r.plan.request == plan.request) {
            let previous = &mut book.records[i];
            if previous.plan != plan {
                // A reorg can move a deposit to another accepting block.
                // Only its observation coordinates may be corrected, before
                // the very first durable intent. The next dispatch persists
                // them only after the usual four-reader funding checks.
                if previous.plan.funding.map(|f| f.point) != plan.funding.map(|f| f.point)
                    || previous.lock.is_some()
                    || previous.protected.is_some()
                    || previous.pay.is_some()
                    || previous.received.is_some()
                    || previous.settled.is_some()
                {
                    return Err(io::Error::new(InvalidInput, "payout plan already bound to its original funding"));
                }
                previous.plan = plan;
            }
            i
        } else {
            if book.records.len() >= policy.max_rows as usize
                || (book.records.len() as u64 + 1) * RESERVE + 1024 > policy.max_bytes.min(MAX_BOOK)
                || book.records.iter().filter(|r| r.settled.is_none()).count() >= policy.max_pending as usize
                || book.records.iter().any(|r| {
                    r.plan.request.nonce == plan.request.nonce
                        || r.plan.request.source == plan.request.source
                        || plan.funding.iter().any(|f| r.escrow() == Some(f.point) || r.plan.funding.iter().any(|old| old.point == f.point))
                })
            {
                return Err(io::Error::new(InvalidInput, "journal capacity, nonce or input conflict"));
            }
            book.records.push(Record { plan, first_ms: now, lock: None, protected: None, pay: None, received: None, settled: None });
            persist(dir, &guard, &book)?;
            book.records.len() - 1
        };
        Ok(Self { dir: dir.into(), guard, book, index, created_here: index == previous_len })
    }
    /// The lock authority and the payout authority share a private book.
    /// Expose only verified identities, never a second copy of dispatchable bytes.
    pub fn attempt_evidence(&self) -> io::Result<AttemptEvidence> {
        let stages = self.stages()?;
        let row = self.row();
        let intent_ids = [&row.lock, &row.pay].map(|a| a.as_ref().map(|saved| saved.intent.tx.id()));
        Ok(AttemptEvidence { stages, intent_ids })
    }

    pub fn stages(&self) -> io::Result<[Stage; 2]> {
        let record=self.row();
        let stage=|attempt:&Option<Attempt>, pay:bool| -> io::Result<Stage> {
            let Some(attempt)=attempt else {return Ok(Stage::Absent)};
            let lock=if pay {Some(record.protected.ok_or(InvalidData)?.1)} else {None};
            attempt.intent.check_original(&self.book.policy, &record.plan, lock)?;
            if attempt.signed.is_none() {
                return if attempt.sent_ms.is_none() {Ok(Stage::Intent)} else {Err(InvalidData.into())};
            }
            let tx=attempt.checked_transaction(&self.book.policy,lock)?;
            Ok(Stage::Signed{id:tx.id(),hash:kaspa_consensus_core::hashing::tx::hash(&tx),
                handed_off:attempt.dispatch_may_have_started()})
        };
        let stages = [stage(&record.lock, false)?, stage(&record.pay, true)?];
        let [source, lock_fee, pay_fee] = record.plan.funding.map(|f| f.point);
        if let Some(a) = &record.lock {
            use kaspa_consensus_core::market_external_v2::LOCK_TAG;
            let tx = &a.intent.tx;
            let request: Request = borsh::from_slice(tx.payload.strip_prefix(LOCK_TAG).ok_or(InvalidData)?)?;
            if request != record.plan.request || tx.inputs.len() != 2
                || tx.inputs[0].previous_outpoint != source || tx.inputs[1].previous_outpoint != lock_fee
            {
                return Err(InvalidData.into());
            }
        }
        if let Some((_, row, prefix)) = record.protected {
            if row.paid.is_some() || [prefix.block, prefix.root].contains(&Hash64::default()) {
                return Err(InvalidData.into());
            }
            self.verify_lock(row)?;
        }
        if let Some(a) = &record.pay {
            let (_, row, prefix) = record.protected.ok_or(InvalidData)?;
            let tx = &a.intent.tx;
            if a.intent.prefix != prefix || tx.inputs.len() != 2
                || tx.inputs[0].previous_outpoint != Point::new(row.intent_tx, 0) || tx.inputs[1].previous_outpoint != pay_fee
            {
                return Err(InvalidData.into());
            }
        }
        if let Some((_, row)) = record.received {
            self.verify_payment(row)?;
        }
        if let Some((_, prefix)) = record.settled {
            if !matches!(stages[1], Stage::Signed { handed_off:true, .. })
                || [prefix.block, prefix.root].contains(&Hash64::default())
            {
                return Err(InvalidData.into());
            }
        }
        Ok(stages)
    }

    /// Recheck the locked journal after waiting for external observations.
    /// A valid older seal cannot authorize this session's newer payment.
    /// No repair, reinitialization or new dispatch is performed.
    pub fn check_current(&self) -> io::Result<()> {
        live_directory(&self.dir, &self.guard)?;
        if sealed_bytes(&self.dir)? != borsh::to_vec(&self.book)? {
            return Err(io::Error::new(InvalidData, "payout journal changed since review"));
        }
        live_directory(&self.dir, &self.guard)
    }

    pub fn created_here(&self) -> bool {
        self.created_here
    }
    fn row(&self) -> &Record {
        &self.book.records[self.index]
    }
    fn commit(&self) -> io::Result<()> {
        persist(&self.dir, &self.guard, &self.book)
    }
    fn latest_settlement(&self) -> Option<(u64, Prefix)> {
        self.book.records.iter().filter_map(|r| r.settled).max_by_key(|v| v.0)
    }

    pub fn query(&self, tip: Hash64) -> Query {
        let r = self.row();
        Query {
            tip,
            request: r.plan.request,
            funding: r.plan.funding,
            previous: r
                .settled
                .map(|v| v.1)
                .or(r.protected.map(|v| v.2))
                .or_else(|| r.lock.as_ref().map(|v| v.intent.prefix))
                .or_else(|| self.latest_settlement().map(|v| v.1)),
        }
    }
    /// Concurrently prepared requests can have an older signed opening.
    /// Check the most recent completed payout too, using the same bounded
    /// single-anchor query. Never replace the original request's opening.
    pub fn settlement_check(&self, tip: Hash64) -> Option<Query> {
        let mut query = self.query(tip);
        let (_, prior) = self.latest_settlement()?;
        if query.previous == Some(prior) {
            return None;
        }
        query.previous = Some(prior);
        Some(query)
    }

    pub fn stop<T>(&self) -> io::Result<T> {
        save(&self.guard, &self.dir.join("safety-stop"), &self.row().plan.request.id()?)?;
        Err(io::Error::new(InvalidData, "payout history contradiction or SafetyFault, manual reconciliation required"))
    }
    pub fn report(&self) -> io::Result<serde_json::Value> {
        let r = self.row();
        let tx = |a: &Option<Attempt>| a.as_ref().and_then(|s| s.signed.as_ref().map(|v| v.0));
        let sent = |a: &Option<Attempt>| a.as_ref().and_then(|s| s.sent_ms);
        let elapsed = r.received.map(|v| v.0.checked_sub(r.first_ms).ok_or(InvalidData)).transpose()?;
        Ok(serde_json::json!({"requestId":r.plan.request.id()?,"sourceId":r.plan.request.source,"policy":self.book.policy.id(),
            "destination":r.plan.request.destination,"owner":r.plan.request.owner,"asset":r.plan.request.asset,
            "nonce":r.plan.request.nonce.to_string(),"genesis":r.plan.request.genesis,
            "amountSompi":r.plan.request.amount.to_string(),"firstRequestMs":r.first_ms,"lockTx":tx(&r.lock),"lockDispatchMs":sent(&r.lock),
            "lockFee":r.lock.as_ref().map(|a|a.intent.fee),"protectedAllMs":r.protected.map(|v|v.0),
            "protectedBlock":r.protected.map(|v|v.2.block),"protectedRoot":r.protected.map(|v|v.2.root),
            "payoutTx":tx(&r.pay),"payoutDispatchMs":sent(&r.pay),"payoutFee":r.pay.as_ref().map(|a|a.intent.fee),
            "payoutDispatchUnconfirmed":r.received.is_none() && r.settled.is_none() && r.pay.as_ref().is_some_and(Attempt::dispatch_may_have_started),
            "protectedWithoutLiveRecipientObservation":r.settled.is_some() && r.received.is_none(),
            "recipientAllMs":r.received.map(|v|v.0),"elapsedMs":elapsed,"payoutProtectedAllMs":r.settled.map(|v|v.0),
            "recipientBlock":r.received.map(|v|v.1.paid.map(|p|p.block)),
            "settlementBlock":r.settled.map(|v|v.1.block),"settlementRoot":r.settled.map(|v|v.1.root),
            "rememberedPaymentReceipt":self.prior_receipt()?,
            "externalUseAuthorized":false}))
    }
    /// Reconcile four independently pinned publications without dispatching,
    /// changing a plan, or treating a missing recipient UTXO as a live receipt.
    /// A durable contradiction is handled just as in advance().
    pub fn inspection(&self, readings: &[Response; 4]) -> io::Result<serde_json::Value> {
        use serde_json::json;
        if self.dir.join("safety-stop").try_exists()? {
            return Err(InvalidData.into());
        }
        let plan = self.row().plan;
        let pins = plan.funding.map(|f| {
            json!({"transactionId":f.point.transaction_id,"index":f.point.index,
            "acceptingBlock":f.accepting_block})
        });
        let mut doc = json!({"requestId":plan.request.id()?,"network":plan.request.network,"genesis":plan.request.genesis,
            "policy":plan.request.policy,"sourceId":plan.request.source,"asset":plan.request.asset,"owner":plan.request.owner,
            "escrow":self.book.policy.escrow,"destination":plan.request.destination,"amountSompi":plan.request.amount.to_string(),
            "nonce":plan.request.nonce.to_string(),"source":pins[0],"lockFeeInput":pins[1],"payoutFeeInput":pins[2],
            "protectedPaymentReceipt":null,"externalProviderReceipt":null,
            "externalUseAuthorized":false,"fourReaderAgreement":false,"status":"pending"});
        let Some(s) = self.agreement(readings)? else { return Ok(doc) };
        doc["fourReaderAgreement"] = json!(true);
        doc["prefix"] = json!({"block":s.prefix.block,"root":s.prefix.root});
        if let Some(row) = s.row {
            if row.paid.is_none() && self.verify_lock(row).is_err() {
                return self.stop();
            }
            doc["lock"] = json!({"transactionId":row.intent_tx,"index":0,"feeSompi":row.fee.to_string(),
                "acceptingBlock":row.block,"acceptingDaa":row.daa.to_string(),"protected":s.lock_protected,
                "escrowLive":s.escrow.is_some()});
            doc["status"] = json!(if s.lock_protected { "lockProtected" } else { "lockObserved" });
            if let Some(paid) = row.paid {
                if self.verify_payment(row).is_err() {
                    return self.stop();
                }
                doc["payment"] = json!({"transactionId":paid.tx,"index":0,"feeSompi":paid.fee.to_string(),
                    "acceptingBlock":paid.block,"acceptingDaa":paid.daa.to_string(),"protected":s.payment_protected,
                    "signedPrefix":{"block":paid.prefix.block,"root":paid.prefix.root},"recipientLive":s.recipient.is_some()});
                if s.payment_protected {
                    doc["protectedPaymentReceipt"] = self.receipt_view(row, s.prefix)?;
                }
                doc["status"] = json!(if s.payment_protected {
                    "payoutProtected"
                } else if s.recipient.is_some() {
                    "recipientObserved"
                } else {
                    "awaitingPayoutProtection"
                });
            }
        } else {
            doc["status"] = json!("lockNotObserved");
        }
        Ok(doc)
    }

    /// Only pass responses from four distinct pinned local readers, after
    /// checking query echoes, mempool conflicts, profile and import generation.
    pub fn advance(&mut self, params: &Params, readings: &[Response; 4], keys: [&ValidatorKey; 2], now: u64) -> io::Result<Action> {
        self.advance_with_escrow(params, readings, keys, now, |_, _| Ok(()))
    }

    /// Register output zero of this exact signed lock before any possible
    /// handoff. Only the ID and full signed hash are exposed to the hook.
    /// Failure preserves the signature, without a dispatch marker or bytes.
    pub fn advance_with_escrow(
        &mut self, params: &Params, readings: &[Response; 4], keys: [&ValidatorKey; 2], now: u64,
        reserve: impl FnOnce(Hash64, Hash64) -> io::Result<()>,
    ) -> io::Result<Action> {
        self.advance_guarded(params, readings, keys, now, |_, _| Ok(()), reserve)
    }

    /// The local sender consumes a single signing slot after intent persistence
    /// and before key use. It sees the payout phase and unsigned transaction ID.
    /// Reopening a signed original never invokes this hook a second time.
    pub fn advance_guarded(
        &mut self, params: &Params, readings: &[Response; 4], keys: [&ValidatorKey; 2], now: u64,
        begin: impl FnOnce(bool, Hash64) -> io::Result<()>,
        reserve: impl FnOnce(Hash64, Hash64) -> io::Result<()>,
    ) -> io::Result<Action> {
        self.check_current()?;
        let policy = self.book.policy;
        if configured_policy(params) != Some(policy)
            || keys.map(|k| kaspa_hashes::blake2b_512_address_payload(k.public_key())) != [policy.owner, policy.escrow]
        {
            return Err(InvalidInput.into());
        }
        let Some(s) = self.agreement(readings)? else { return Ok(Action::Held) };
        let r = self.row();
        if [
            Some(r.first_ms),
            self.latest_settlement().map(|v| v.0),
            r.lock.as_ref().and_then(|a| a.sent_ms),
            r.protected.map(|v| v.0),
            r.pay.as_ref().and_then(|a| a.sent_ms),
            r.received.map(|v| v.0),
            r.settled.map(|v| v.0),
        ]
        .into_iter()
        .flatten()
        .any(|t| now < t)
            || s.prefix.block == Hash64::default()
            || s.prefix.root == Hash64::default()
        {
            return self.stop();
        }
        if let Some(row) = s.row
            && row.paid.is_some()
        {
            return self.record_payment(s, row, now);
        }
        if !s.available {
            return Ok(Action::Held);
        }
        let Some(fee) = s.funding[2].clone() else { return Ok(Action::Held) };
        let plan = r.plan;
        let intent = if let Some(row) = s.row {
            if !s.lock_protected {
                return Ok(Action::Held);
            }
            if self.verify_lock(row).is_err() {
                return self.stop();
            }
            let Some(locked) = s.escrow.clone() else { return Ok(Action::Held) };
            let prefix = r.protected.map_or(s.prefix, |v| v.2);
            let intent = Envelope::prepare(params, &policy, &plan, prefix, Some(row), [locked, fee])?;
            self.book.records[self.index].protected.get_or_insert((now, row, prefix));
            intent
        } else {
            let [Some(source), Some(lock_fee), _] = s.funding.clone() else { return Ok(Action::Held) };
            let prefix = r.lock.as_ref().map_or(s.prefix, |a| a.intent.prefix);
            let intent = Envelope::prepare(params, &policy, &plan, prefix, None, [source, lock_fee])?;
            // Size and fund both stages before committing the first signature.
            // The real lock outpoint and DAA are read again after protection.
            let [src, lf, _] = plan.funding.map(|f| f.point);
            let preview = LockRow {
                request: plan.request,
                source_tx: src.transaction_id,
                source_index: src.index,
                fee_tx: lf.transaction_id,
                fee_index: lf.index,
                fee: intent.fee,
                paid: None,
                intent_tx: intent.tx.id(),
                block: prefix.block,
                daa: policy.activation_daa,
            };
            Envelope::prepare(
                params,
                &policy,
                &plan,
                prefix,
                Some(preview),
                [UtxoEntry::new(intent.entries[0].amount, policy.escrow_script(), preview.daa, false), fee],
            )?;
            intent
        };
        self.dispatch_guarded(intent, s.row, keys[usize::from(s.row.is_some())], now, begin, reserve)
    }
    // Called only after four matching observations and reconciliation.
    // A recipient may spend output zero before the first poll. The protected
    // native payment and the persisted, verified transaction then establish
    // delivery without inventing a live UTXO observation or authorizing use.
    fn record_payment(&mut self, s: &Snapshot, row: LockRow, now: u64) -> io::Result<Action> {
        let r = self.row();
        if !s.payment_protected && s.recipient.is_none() && r.received.is_none() {
            return Ok(Action::Held);
        }
        if s.row != Some(row) || !s.lock_protected || self.verify_payment(row).is_err() {
            return self.stop();
        }
        if s.payment_protected {
            self.retain_payment(s,row)?;
        }
        if r.settled.is_some() {
            if !s.payment_protected { return self.stop(); }
            return Ok(Action::Settled);
        }
        if r.received.is_some() && !s.payment_protected {
            return Ok(Action::Received);
        }
        let r = &mut self.book.records[self.index];
        if s.recipient.is_some() {
            r.received.get_or_insert((now, row));
        }
        if s.payment_protected {
            r.settled = Some((now, s.prefix));
        }
        self.commit()?;
        Ok(if s.payment_protected { Action::Settled } else { Action::Received })
    }

    fn verify_lock(&self, row: LockRow) -> io::Result<()> {
        use kaspa_consensus_core::market_external_v2::LOCK_TAG;
        let r = self.row();
        let lock = r.lock.as_ref().ok_or(InvalidData)?;
        if !lock.dispatch_may_have_started()
            || row.block == Hash64::default()
            || row.daa < self.book.policy.activation_daa
            || row.request != r.plan.request
            || row.fee != lock.intent.fee
        {
            return Err(InvalidData.into());
        }
        let intent = lock.checked_transaction(&self.book.policy, None)?;
        let request: Request = borsh::from_slice(intent.payload.strip_prefix(LOCK_TAG).ok_or(InvalidData)?)?;
        let [source, fee, _] = r.plan.funding.map(|f| f.point);
        if request != r.plan.request
            || intent.id() != row.intent_tx
            || Point::new(row.source_tx, row.source_index) != source
            || Point::new(row.fee_tx, row.fee_index) != fee
            || intent.inputs[0].previous_outpoint != source
            || intent.inputs[1].previous_outpoint != fee
        {
            return Err(InvalidData.into());
        }
        Ok(())
    }

    fn verify_payment(&self, row: LockRow) -> io::Result<()> {
        use kaspa_consensus_core::market_external_v2::Payout;
        self.verify_lock(row)?;
        let r = self.row();
        let (_, locked, prefix) = r.protected.ok_or(InvalidData)?;
        let payment = row.paid.ok_or(InvalidData)?;
        let pay = r.pay.as_ref().ok_or(InvalidData)?;
        if !pay.dispatch_may_have_started()
            || locked != (LockRow { paid: None, ..row })
            || payment.prefix != prefix
            || pay.intent.prefix != prefix
            || payment.daa <= row.daa
            || payment.block == row.block
            || payment.block == Hash64::default()
            || [row.block, payment.block].contains(&prefix.block)
        {
            return Err(InvalidData.into());
        }
        let sent = pay.checked_transaction(&self.book.policy, Some(locked))?;
        if sent.id() != payment.tx
            || payment.fee != pay.intent.fee
            || Point::new(payment.fee_tx, payment.fee_index) != r.plan.funding[2].point
            || Payout::parse(&sent.payload)?.prefix != prefix
            || sent.inputs[1].previous_outpoint != r.plan.funding[2].point
        {
            return Err(InvalidData.into());
        }
        Ok(())
    }

    fn agreement<'a>(&self, readings: &'a [Response; 4]) -> io::Result<Option<&'a Snapshot>> {
        if readings.contains(&Response::SafetyStop) {
            return self.stop();
        }
        for response in readings {
            if let Response::Observed(s) = response {
                self.reconcile(s)?;
            }
        }
        let Response::Observed(s) = &readings[0] else { return Ok(None) };
        Ok(readings[1..].iter().all(|v| v == &readings[0]).then_some(s))
    }
    fn reconcile(&self, s: &Snapshot) -> io::Result<()> {
        self.check_receipt(s)?;
        let r = self.row();
        if s.prefix.block == Hash64::default()
            || s.prefix.root == Hash64::default()
            || ((s.lock_protected || s.escrow.is_some()) && s.row.is_none())
            || (s.available && s.row.is_some_and(|row| !s.lock_protected || row.paid.is_some()))
            || [r.protected.map(|v| v.2), r.settled.map(|v| v.1), r.lock.as_ref().map(|a| a.intent.prefix)]
                .into_iter()
                .flatten()
                .any(|p| p.block == s.prefix.block && p.root != s.prefix.root)
            || (s.payment_protected && (!s.lock_protected || s.row.and_then(|v| v.paid).is_none()))
            || (s.recipient.is_some() && s.row.and_then(|v| v.paid).is_none())
        {
            return self.stop();
        }
        if let Some((_, protected, _)) = r.protected {
            if !s.lock_protected
                || s.row.map(|mut v| {
                    v.paid = None;
                    v
                }) != Some(protected)
            {
                return self.stop();
            }
        }
        if r.received.is_some_and(|(_, row)| s.row != Some(row)) || (r.settled.is_some() && !s.payment_protected) {
            return self.stop();
        }
        if let Some(row) = s.row {
            let [source, fee, pay] = r.plan.funding.map(|a| a.point);
            let matches = |a: &Option<Attempt>, tx, fee| {
                a.as_ref().is_some_and(|v| v.intent.fee == fee && v.signed.as_ref().is_some_and(|b| b.0 == tx))
            };
            if row.request != r.plan.request
                || row.block == Hash64::default()
                || row.daa < self.book.policy.activation_daa
                || !r.lock.as_ref().is_some_and(Attempt::dispatch_may_have_started)
                || s.escrow.as_ref().is_some_and(|e| {
                    e.is_coinbase
                        || e.block_daa_score != row.daa
                        || u128::from(e.amount) != row.request.amount
                        || e.script_public_key != self.book.policy.escrow_script()
                })
                || Point::new(row.source_tx, row.source_index) != source
                || Point::new(row.fee_tx, row.fee_index) != fee
                || !matches(&r.lock, row.intent_tx, row.fee)
                || s.funding[0].is_some()
                || s.funding[1].is_some()
            {
                return self.stop();
            }
            if let Some(p) = row.paid {
                if !matches(&r.pay, p.tx, p.fee)
                    || !r.pay.as_ref().is_some_and(Attempt::dispatch_may_have_started)
                    || p.daa <= row.daa
                    || p.block == row.block
                    || [row.block, p.block].contains(&p.prefix.block)
                    || !s.lock_protected
                    || r.protected.map(|v| v.2) != Some(p.prefix)
                    || Point::new(p.fee_tx, p.fee_index) != pay
                    || s.escrow.is_some()
                    || s.funding[2].is_some()
                    || s.recipient.as_ref().is_some_and(|e| {
                        e.is_coinbase
                            || e.block_daa_score != p.daa
                            || u128::from(e.amount) != row.request.amount
                            || e.script_public_key != p2pkh_mldsa87_spk(&row.request.destination.as_bytes())
                    })
                {
                    return self.stop();
                }
            }
        }
        Ok(())
    }
    #[cfg(test)]
    fn dispatch(&mut self, intent: Envelope, row: Option<LockRow>, key: &ValidatorKey, now: u64) -> io::Result<Action> {
        self.dispatch_with_escrow(intent, row, key, now, |_, _| Ok(()))
    }

    #[cfg(test)]
    fn dispatch_with_escrow(
        &mut self, intent: Envelope, row: Option<LockRow>, key: &ValidatorKey, now: u64,
        reserve: impl FnOnce(Hash64, Hash64) -> io::Result<()>,
    ) -> io::Result<Action> {
        self.dispatch_guarded(intent, row, key, now, |_, _| Ok(()), reserve)
    }

    fn dispatch_guarded(
        &mut self, intent: Envelope, row: Option<LockRow>, key: &ValidatorKey, now: u64,
        begin: impl FnOnce(bool, Hash64) -> io::Result<()>,
        reserve: impl FnOnce(Hash64, Hash64) -> io::Result<()>,
    ) -> io::Result<Action> {
        let policy = self.book.policy;
        fn slot(r: &mut Record, pay: bool) -> &mut Option<Attempt> {
            if pay { &mut r.pay } else { &mut r.lock }
        }
        // A plan may have been reserved before this lock had a known id.
        // Reject the reverse collision before even storing a signing intent.
        if row.is_none() {
            let output = Point::new(intent.tx.id(), 0);
            if self.book.records.iter().enumerate().any(|(i, other)| {
                other.plan.funding.iter().any(|f| f.point == output) || i != self.index && other.escrow() == Some(output)
            }) {
                return Err(io::Error::new(InvalidInput, "payout escrow already reserved by another input"));
            }
        }
        let a = slot(&mut self.book.records[self.index], row.is_some());
        let tx = if let Some(old) = a {
            if old.intent != intent {
                return self.stop();
            }
            // An interruption between signing intent and the durable original
            // is inconclusive. Keep it inspectable and do not sign again.
            if old.signed.is_none() && !old.dispatch_may_have_started() {
                return Ok(Action::Held);
            }
            let Ok(tx) = old.checked_transaction(&policy, row) else { return self.stop() };
            // The same marker survives both a crash before RPC and a lost
            // submission response. Current UTXOs and an empty local mempool
            // cannot distinguish them. Keep polling without another submit.
            if old.dispatch_may_have_started() {
                return Ok(Action::Held);
            }
            tx
        } else {
            // A stop already known at entry must not strand a fresh intent.
            drop(kaspa_consensus_core::pq_accounts::trust_anchor::signing_permit_for(policy.genesis)?);
            *a = Some(Attempt { intent: intent.clone(), signed: None, sent_ms: None });
            self.commit()?;
            begin(row.is_some(), intent.tx.id())?;
            self.check_current()?;
            let tx = {
                let _permit = kaspa_consensus_core::pq_accounts::trust_anchor::signing_permit_for(policy.genesis)?;
                intent.sign(key)?
            };
            intent.verify(&tx, &policy, row)?;
            slot(&mut self.book.records[self.index], row.is_some()).as_mut().ok_or(InvalidData)?.signed =
                Some((tx.id(), borsh::to_vec(&tx)?));
            self.commit()?;
            tx
        };
        if row.is_none() {
            reserve(tx.id(), kaspa_consensus_core::hashing::tx::hash(&tx))?;
        }
        self.check_current()?;
        // Replays of a previously signed original also need live custody.
        // Refusal must not create a dispatch marker or discard its signature.
        let _permit = kaspa_consensus_core::pq_accounts::trust_anchor::signing_permit_for(policy.genesis)?;
        slot(&mut self.book.records[self.index], row.is_some()).as_mut().ok_or(InvalidData)?.sent_ms = Some(now);
        self.commit()?;
        Ok(Action::Submit(tx))
    }
}

#[cfg(test)]
mod tests;
