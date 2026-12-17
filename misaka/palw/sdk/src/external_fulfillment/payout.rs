//! Isolated paid-P2 LMC. Provision a single private journal for the signing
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
        self,
        ErrorKind::{InvalidData, InvalidInput},
    },
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};
mod envelope;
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

pub struct Journal {
    dir: PathBuf,
    guard: File,
    book: Book,
    index: usize,
    // Only the invocation that durably created the row can emit the initial
    // monotonic request event. This is deliberately absent from Book.
    created_here: bool,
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
    pub fn open(dir: &Path, policy: PayoutPolicy, plan: Plan, now: u64) -> io::Result<Self> {
        if !policy.matches(&plan.request) || now == 0 {
            return Err(InvalidInput.into());
        }
        Query::decode(&Query { tip: policy.genesis, request: plan.request, funding: plan.funding, previous: None }.encode()?)?;
        let guard = lock(dir)?;
        if dir.join("safety-stop").try_exists()? {
            return Err(io::Error::new(InvalidData, "payout journal safety stop"));
        }
        let load = || -> io::Result<Book> {
            let path = dir.join("records");
            if path.metadata()?.len() > MAX_BOOK {
                return Err(InvalidData.into());
            }
            let bytes = std::fs::read(path)?;
            if super::read::<Hash64>(&dir.join("seal"))? != Some(seal(&bytes)) {
                return Err(InvalidData.into());
            }
            borsh::from_slice(&bytes)
        };
        let mut book = load().inspect_err(|_| {
            let _ = save(&guard, &dir.join("safety-stop"), &policy.id());
        })?;
        if book.policy != policy {
            return Err(InvalidInput.into());
        }
        let previous_len = book.records.len();
        let index = if let Some(i) = book.records.iter().position(|r| r.plan == plan) {
            i
        } else {
            if book.records.len() >= policy.max_rows as usize
                || (book.records.len() as u64 + 1) * RESERVE + 1024 > policy.max_bytes.min(MAX_BOOK)
                || book.records.iter().filter(|r| r.settled.is_none()).count() >= policy.max_pending as usize
                || book.records.iter().any(|r| {
                    r.plan.request.nonce == plan.request.nonce
                        || r.plan.request.source == plan.request.source
                        || r.plan.funding.iter().any(|old| plan.funding.iter().any(|new| old.point == new.point))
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
    pub fn created_here(&self) -> bool {
        self.created_here
    }
    fn row(&self) -> &Record {
        &self.book.records[self.index]
    }
    fn commit(&self) -> io::Result<()> {
        persist(&self.dir, &self.guard, &self.book)
    }
    pub fn query(&self, tip: Hash64) -> Query {
        let r = self.row();
        Query {
            tip,
            request: r.plan.request,
            funding: r.plan.funding,
            previous: r.settled.map(|v| v.1).or(r.protected.map(|v| v.2)).or_else(|| r.lock.as_ref().map(|v| v.intent.prefix)),
        }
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
            "amountSompi":r.plan.request.amount.to_string(),"firstRequestMs":r.first_ms,"lockTx":tx(&r.lock),"lockDispatchMs":sent(&r.lock),
            "lockFee":r.lock.as_ref().map(|a|a.intent.fee),"protectedAllMs":r.protected.map(|v|v.0),
            "protectedBlock":r.protected.map(|v|v.2.block),"protectedRoot":r.protected.map(|v|v.2.root),
            "payoutTx":tx(&r.pay),"payoutDispatchMs":sent(&r.pay),"payoutFee":r.pay.as_ref().map(|a|a.intent.fee),
            "payoutDispatchUnconfirmed":r.received.is_none() && r.pay.as_ref().is_some_and(Attempt::dispatch_may_have_started),
            "recipientAllMs":r.received.map(|v|v.0),"elapsedMs":elapsed,"payoutProtectedAllMs":r.settled.map(|v|v.0),
            "recipientBlock":r.received.map(|v|v.1.paid.map(|p|p.block)),
            "settlementBlock":r.settled.map(|v|v.1.block),"settlementRoot":r.settled.map(|v|v.1.root),
            "externalUseAuthorized":false}))
    }
    /// Only pass responses from four distinct pinned local readers, after
    /// checking query echoes, mempool conflicts, profile and import generation.
    pub fn advance(&mut self, params: &Params, readings: &[Response; 4], keys: [&ValidatorKey; 2], now: u64) -> io::Result<Action> {
        if self.dir.join("safety-stop").try_exists()? {
            return Err(InvalidData.into());
        }
        let policy = self.book.policy;
        if !params.is_paid_devnet()
            || params.market_external_payout_policy(policy.activation_daa) != Some(policy)
            || keys.map(|k| kaspa_hashes::blake2b_512_address_payload(k.public_key())) != [policy.owner, policy.escrow]
        {
            return Err(InvalidInput.into());
        }
        let Some(s) = self.agreement(readings)? else { return Ok(Action::Held) };
        let r = self.row();
        if [
            Some(r.first_ms),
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
            let r = &mut self.book.records[self.index];
            if s.recipient.is_none() && r.received.is_none() {
                return Ok(Action::Held);
            }
            if r.settled.is_some() {
                return Ok(Action::Settled);
            }
            if r.received.is_some() && !s.payment_protected {
                return Ok(Action::Received);
            }
            r.received.get_or_insert((now, row));
            if s.payment_protected {
                r.settled.get_or_insert((now, s.prefix));
            }
            self.commit()?;
            return Ok(if s.payment_protected { Action::Settled } else { Action::Received });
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
        self.dispatch(intent, s.row, keys[usize::from(s.row.is_some())], now)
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
        let r = self.row();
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
    fn dispatch(&mut self, intent: Envelope, row: Option<LockRow>, key: &ValidatorKey, now: u64) -> io::Result<Action> {
        let policy = self.book.policy;
        fn slot(r: &mut Record, pay: bool) -> &mut Option<Attempt> {
            if pay { &mut r.pay } else { &mut r.lock }
        }
        let a = slot(&mut self.book.records[self.index], row.is_some());
        let tx = if let Some(old) = a {
            if old.intent != intent {
                return self.stop();
            }
            let Some((id, bytes)) = &old.signed else { return self.stop() };
            let tx: Transaction = borsh::from_slice(bytes)?;
            if tx.id() != *id || borsh::to_vec(&tx)? != *bytes || intent.verify(&tx, &policy, row).is_err() {
                return self.stop();
            }
            // The same marker survives both a crash before RPC and a lost
            // submission response. Current UTXOs and an empty local mempool
            // cannot distinguish them. Keep polling without another submit.
            if old.dispatch_may_have_started() {
                return Ok(Action::Held);
            }
            tx
        } else {
            *a = Some(Attempt { intent: intent.clone(), signed: None, sent_ms: None });
            self.commit()?;
            let tx = intent.sign(key)?;
            intent.verify(&tx, &policy, row)?;
            slot(&mut self.book.records[self.index], row.is_some()).as_mut().ok_or(InvalidData)?.signed =
                Some((tx.id(), borsh::to_vec(&tx)?));
            self.commit()?;
            tx
        };
        slot(&mut self.book.records[self.index], row.is_some()).as_mut().ok_or(InvalidData)?.sent_ms = Some(now);
        self.commit()?;
        Ok(Action::Submit(tx))
    }
}

#[cfg(test)]
mod tests;
