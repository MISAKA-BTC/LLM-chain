//! Isolated paid P2 only. The receiver's sole effect is to persist a local
//! receipt. Neither directory is a consensus database or a recovery snapshot.
use super::*;
use kaspa_consensus_core::{
    api::ConsensusApi,
    config::params::Params,
    market_external_v1::{Funds, LockPolicy, LockRow},
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2},
    tx::TransactionOutpoint,
};

/// Untrusted lookup hint. The originating txid comes from the signed lock.
/// Its index and accepting block must match the source ID and GC2 history.
#[derive(Clone, Copy, Debug)]
pub struct SourceLocator {
    pub accepting_block: Hash64,
    pub output_index: u32,
}

pub struct IsolatedLedger<'a, G = ()> {
    pin: Option<&'a (dyn Fn() -> io::Result<G> + Sync)>,
    chain: &'a dyn ConsensusApi,
    params: &'a Params,
    locator: SourceLocator,
}

impl<'a> IsolatedLedger<'a> {
    pub fn new(chain: &'a dyn ConsensusApi, params: &'a Params, locator: SourceLocator) -> io::Result<Self> {
        if !params.is_paid_devnet() || params.palw_public_gc2.is_some() {
            return Err(ErrorKind::Unsupported.into());
        }
        Ok(Self { chain, params, locator, pin: None })
    }

    /// Bind the instance in the private service. Only the local receiver
    /// install holds the owner guard through an effect. Reads sample the
    /// identity before and after and never retain a lease during replay.
    pub fn guarded<G>(self, pin: &'a (dyn Fn() -> io::Result<G> + Sync)) -> IsolatedLedger<'a, G> {
        IsolatedLedger { chain: self.chain, params: self.params, locator: self.locator, pin: Some(pin) }
    }
}

impl<G> IsolatedLedger<'_, G> {
    fn owner(&self) -> io::Result<Option<G>> {
        self.pin.map(|pin| pin()).transpose()
    }

    fn read_at<T>(&self, tip: Hash64, block: Hash64, mut read: impl FnMut(&PalwChainStateV2) -> io::Result<T>) -> io::Result<T> {
        let mut result = None;
        self.chain.palw_tb1_read_schedule_state(tip, block, &mut |state| {
            if result.is_some() || state.last_point().map(|p| p.block) != Some(block) {
                return Err(ErrorKind::InvalidData.into());
            }
            result = Some(read(state)?);
            Ok(())
        })?;
        result.ok_or_else(|| ErrorKind::InvalidData.into())
    }

    fn active(&self, daa: u64) -> io::Result<LockPolicy> {
        let policy = self.params.market_lock_policy_at(daa).ok_or(ErrorKind::Unsupported)?;
        let profile = self.params.isolated_gc2_profile_at(daa).ok_or(ErrorKind::Unsupported)?;
        let manifest = profile.manifest();
        if !policy.valid()
            || daa < policy.activation_daa
            || self.params.palw_tx_profile_at(daa).is_none_or(|p| {
                p.base_id() != policy.tx_profile || p.id() != policy.profile_id() || p.external_lock != Some(policy)
            })
            || manifest.version != 2
            || (manifest.network, manifest.genesis) != (policy.network, policy.genesis)
            || policy.genesis != self.params.genesis.hash
        {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(policy)
    }

    fn stable<T>(&self, read: impl FnOnce(u64, Hash64, Hash64) -> io::Result<T>) -> io::Result<T> {
        drop(self.owner()?);
        let heads = self.chain.market_lock_publication_v1()?;
        let result = read(heads.0, heads.1, heads.2);
        drop(self.owner()?);
        if self.chain.market_lock_publication_v1()? != heads {
            return Err(ErrorKind::WouldBlock.into());
        }
        result
    }
}

impl<G> GuardedLedger for IsolatedLedger<'_, G> {
    fn chain(&self) -> &dyn ConsensusApi {
        self.chain
    }

    fn publication(&self) -> io::Result<Publication> {
        self.stable(|generation, tip, confirmed| {
            let (policy, latest, limits) = self.read_at(tip, tip, |state| {
                let daa = state.last_point().ok_or(ErrorKind::InvalidData)?.daa_score;
                let policy = self.active(daa)?;
                let profile = self.params.isolated_gc2_profile_at(daa).ok_or(ErrorKind::Unsupported)?;
                state.check_gc2_protocol_profile(Some(profile))?;
                if state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
                    return Err(ErrorKind::InvalidData.into());
                }
                Ok((policy, Prefix { block: tip, root: state.state_root() }, profile.manifest().history))
            })?;
            let settled = self.read_at(tip, confirmed, |state| {
                // Confirmation can legitimately lag the lock activation.
                if state.last_point().ok_or(ErrorKind::InvalidData)?.daa_score < policy.activation_daa {
                    return Err(ErrorKind::WouldBlock.into());
                }
                Ok(Prefix { block: confirmed, root: state.state_root() })
            })?;
            Ok(Publication {
                generation,
                latest,
                settled,
                limits,
                network: policy.network,
                genesis: policy.genesis,
                policy: policy.id(),
            })
        })
    }

    fn retained_root(&self, block: Hash64) -> io::Result<Hash64> {
        self.stable(|_, tip, _| self.read_at(tip, block, |state| Ok(state.state_root())))
    }

    fn reservation(&self, key: Hash64) -> io::Result<Option<Reservation>> {
        self.stable(|_, tip, confirmed| {
            let Some(row) = self.read_at(tip, confirmed, |state| state.external_lock(key))? else { return Ok(None) };
            let policy = self.active(row.daa)?;
            let source = TransactionOutpoint::new(row.source_tx, self.locator.output_index);
            if Request::source_id(&source) != row.request.source
                || self.locator.accepting_block == Hash64::default()
                || self.locator.accepting_block == row.block
            {
                return Ok(None);
            }
            let accepted = Accepted { block: self.locator.accepting_block, transaction: row.source_tx };
            let profile = self.params.isolated_gc2_profile_at(row.daa).ok_or(ErrorKind::Unsupported)?;
            if !self.chain.palw_gc2_checked_ancestor_v1(accepted.block, row.block)?
                || !native::included(self.chain, profile.manifest().history, accepted)?
            {
                return Ok(None);
            }
            let outpoint = TransactionOutpoint::new(row.intent_tx, 0);
            let active = self.read_at(tip, tip, |state| {
                if state.external_lock(key)? != Some(row) || state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
                    return Err(ErrorKind::InvalidData.into());
                }
                // The dedicated, indivisible output must remain exclusive.
                let conflicts = |point: &TransactionOutpoint| *point == outpoint || *point == source;
                Ok(![outpoint, source]
                    .into_iter()
                    .any(|point| state.qf1_supplier_input_reserved(point) || state.bond(&PalwBondKeyV2(point)).is_some())
                    && !state
                        .funded_escrows_v1()
                        .values()
                        .any(|escrow| escrow.settled_by.is_none() && conflicts(&escrow.funding_outpoint))
                    && !state.gc2_native_locked_fee_outpoints()?.iter().any(conflicts)
                    && !state.fast_job_locked_fee_outpoints()?.iter().any(conflicts)
                    && !state.tb1_edge_locked_fee_outpoints()?.iter().any(conflicts)
                    && !state.minimal_review_fee_locked_outpoints()?.iter().any(conflicts))
            })?;
            if !active {
                return Ok(None);
            }
            if self.chain.get_virtual_utxo_entry(source).is_some() {
                return Err(ErrorKind::InvalidData.into());
            }
            let Some(entry) = self.chain.get_virtual_utxo_entry(outpoint) else { return Ok(None) };
            let reservation = checked_output(key, policy, row, accepted, entry)?;
            Ok(Some(reservation))
        })
    }

    fn with_publication(&self, p: Publication, action: &mut dyn FnMut() -> io::Result<()>) -> io::Result<()> {
        self.chain.with_market_lock_publication_v1(p.generation, p.latest.block, p.settled.block, &mut || {
            let _owner = self.owner()?;
            action()
        })
    }
}

fn checked_output(
    key: Hash64,
    policy: LockPolicy,
    row: LockRow,
    source: Accepted,
    entry: kaspa_consensus_core::tx::UtxoEntry,
) -> io::Result<Reservation> {
    let request = row.request;
    if request.id()? != key
        || request.policy != policy.id()
        || request.genesis != policy.genesis
        || request.network != policy.network
        || request.asset != policy.asset
        || request.destination != policy.destination
        || row.daa < policy.activation_daa
        || entry.block_daa_score != row.daa
        || entry.is_coinbase
        || u128::from(entry.amount) != request.amount
        || entry.amount > policy.max_amount
        || entry.script_public_key != policy.escrow_script()
        || row.source_tx != source.transaction
        || row.intent_tx == row.source_tx
        || row.intent_tx == Hash64::default()
    {
        return Err(ErrorKind::InvalidData.into());
    }
    // V1 locks a whole, already spendable input. Consensus checked its
    // maturity and original obligations before consuming it. The lock row
    // survived into the protected state and its dedicated unspent output
    // remains identical in latest. Count that reservation exactly once.
    Ok(Reservation {
        request,
        source,
        intent: Accepted { block: row.block, transaction: row.intent_tx },
        funds: Funds { settled: request.amount, latest: u128::from(entry.amount), ..Funds::default() },
        mature: true,
        court_released: true,
    })
}

/// An isolated receiver records the receipt itself as its one durable effect.
/// Source is part of the key preimage. A single immutable slot per source
/// therefore deduplicates both the key and an alias with a different key.
/// Separate journal directories can race for this same receiver safely.
pub(super) struct LocalReceiver<'a> {
    dir: &'a Path,
    request: Request,
    owner: File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Record {
    version: u16,
    request: Request,
    receipt: Receipt,
}

impl<'a> LocalReceiver<'a> {
    pub(super) fn open(dir: &'a Path, request: Request) -> io::Result<Self> {
        let owner = File::options().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(dir)?;
        same_directory(&owner, dir)?;
        Ok(Self { dir, request, owner })
    }

    fn path(&self) -> std::path::PathBuf {
        self.dir.join(format!("received-v1-{}", self.request.source))
    }

    fn record(&self, key: Hash64) -> io::Result<Record> {
        if self.request.id()? != key {
            return Err(ErrorKind::InvalidData.into());
        }
        let external_reference = kaspa_consensus_core::market_external_v1::isolated_receipt_reference(key);
        Ok(Record { version: 1, request: self.request, receipt: Receipt { request: key, external_reference } })
    }

    pub(super) fn lookup_record(&self, key: Hash64) -> io::Result<Option<Receipt>> {
        same_directory(&self.owner, self.dir)?;
        let expected = self.record(key)?;
        let result = read::<Record>(&self.path());
        same_directory(&self.owner, self.dir)?;
        let Some(row) = result? else { return Ok(None) };
        if row != expected {
            return Err(ErrorKind::InvalidData.into());
        }
        // Also closes the crash window between a competing writer's atomic
        // install and its directory sync.
        self.owner.sync_all()?;
        same_directory(&self.owner, self.dir)?;
        Ok(Some(row.receipt))
    }
}

impl Delivery for LocalReceiver<'_> {
    fn lookup(&mut self, key: Hash64) -> io::Result<Option<Receipt>> {
        self.lookup_record(key)
    }

    fn deliver_once(&mut self, key: Hash64, request: &Request) -> io::Result<()> {
        if request != &self.request {
            return Err(ErrorKind::InvalidData.into());
        }
        let record = self.record(key)?;
        same_directory(&self.owner, self.dir)?;
        let mut tmp = NamedTempFile::new_in(self.dir)?;
        tmp.write_all(&borsh::to_vec(&record)?)?;
        tmp.as_file().sync_all()?;
        same_directory(&self.owner, self.dir)?;
        match tmp.persist_noclobber(self.path()) {
            Ok(_) => self.owner.sync_all()?,
            Err(e) if e.error.kind() == ErrorKind::AlreadyExists => {
                if self.lookup(key)? != Some(record.receipt) {
                    return Err(ErrorKind::InvalidData.into());
                }
            }
            Err(e) => return Err(e.error),
        }
        same_directory(&self.owner, self.dir)
    }
}

/// Both directories must be provisioned independently of node storage. All
/// replicas of one receiver use the same receipt directory. No provider,
/// wallet, transfer, key operation or model delivery is performed.
pub fn fulfill_isolated(
    journal: &Path,
    receiver: &Path,
    chain: &dyn ConsensusApi,
    params: &Params,
    request: Request,
    locator: SourceLocator,
) -> io::Result<Status> {
    let ledger = IsolatedLedger::new(chain, params, locator)?;
    ledger.fulfill_local(journal, receiver, request)
}

pub(super) fn independent_directories(journal: &Path, receiver: &Path) -> io::Result<(std::path::PathBuf, std::path::PathBuf)> {
    let journal = journal.canonicalize()?;
    let receiver = receiver.canonicalize()?;
    if !journal.is_dir() || !receiver.is_dir() || journal.starts_with(&receiver) || receiver.starts_with(&journal) {
        return Err(ErrorKind::InvalidInput.into());
    }
    Ok((journal, receiver))
}

impl<G> IsolatedLedger<'_, G> {
    /// The sole effect is the durable deduplicated local P2 record.
    pub fn fulfill_local(&self, journal: &Path, receiver: &Path, request: Request) -> io::Result<Status> {
        let (journal, receiver) = independent_directories(journal, receiver)?;
        fulfill(&journal, request, self, &mut LocalReceiver::open(&receiver, request)?)
    }

    /// Reopen only the independently provisioned P2 receiver and the
    /// selected reservation. This never creates or delivers a request.
    /// Neither a directory nor a receipt supplied by a remote RPC client
    /// is a public provider. The service owns both paths.
    pub fn review_recorded(
        &self, journal: &Path, receiver: &Path, policy: Hash64, source: Hash64, request: Hash64,
    ) -> io::Result<ReceiptReview> {
        review_receiver(self, journal, receiver, self.params.genesis.hash, policy, source, request)
    }
}

pub(super) fn review_receiver(
    ledger: &dyn GuardedLedger, journal: &Path, receiver: &Path, genesis: Hash64,
    policy: Hash64, source: Hash64, request: Hash64,
) -> io::Result<ReceiptReview> {
    let (journal, receiver) = independent_directories(journal, receiver)?;
    let (_, original, stopped) = evidence::inspect(&journal, genesis, policy, source, Some(request))?;
    if stopped {
        return Ok(ReceiptReview { status: Status::SafetyStop, checked: None });
    }
    let Some(original) = original else {
        return Ok(ReceiptReview { status: Status::Held, checked: None });
    };
    let reader = LocalReceiver::open(&receiver, original)?;
    review_delivery(&journal, original, ledger, &mut |key| reader.lookup_record(key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::tx::UtxoEntry;

    #[test]
    fn local_install_reopens_owner_inside_publication_and_never_claims_on_retirement() {
        use kaspa_consensus_core::{config::params::DEVNET_PARAMS, palw_gc2::profile::HistoryLimits};
        use std::sync::atomic::{AtomicBool, Ordering};
        struct Retired;
        impl ConsensusApi for Retired {
            fn with_market_lock_publication_v1(
                &self, _: u64, _: Hash64, _: Hash64, action: &mut dyn FnMut() -> io::Result<()>,
            ) -> io::Result<()> {
                action()
            }
        }
        let id = Hash64::from_u64_word;
        let point = Prefix { block: id(1), root: id(2) };
        let at = Publication {
            generation: 3, latest: point, settled: point, network: id(4), genesis: id(5), policy: id(6),
            limits: HistoryLimits { max_merge_groups: 1, max_accepted_transactions: 1, max_parent_reads: 4, max_parent_edges: 4 },
        };
        let owner = AtomicBool::new(true);
        let check = || owner.load(Ordering::SeqCst).then_some(()).ok_or_else(|| io::Error::from(ErrorKind::WouldBlock));
        let params = DEVNET_PARAMS;
        // A mock only exercises the guard. No paid profile is installed.
        let ledger = IsolatedLedger {
            chain: &Retired, params: &params, locator: SourceLocator { accepting_block: id(7), output_index: 0 }, pin: None,
        }.guarded(&check);
        let mut calls = 0;
        let mut claim = || { calls += 1; Ok(()) };
        ledger.with_publication(at, &mut claim).unwrap();
        owner.store(false, Ordering::SeqCst);
        assert_eq!(ledger.with_publication(at, &mut claim).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(calls, 1);
    }

    fn fixture() -> (LockPolicy, LockRow, Accepted, UtxoEntry) {
        let id = Hash64::from_u64_word;
        let policy = LockPolicy {
            network: id(1),
            genesis: id(2),
            tx_profile: id(3),
            activation_daa: 10,
            service: id(4),
            asset: id(5),
            destination: id(6),
            escrow: id(7),
            max_amount: 100,
            max_pending: 3,
            max_rows: 5,
            max_bytes: 65536,
        };
        let source = Accepted { block: id(11), transaction: id(12) };
        let request = Request {
            network: policy.network,
            genesis: policy.genesis,
            owner: id(13),
            asset: policy.asset,
            amount: 17,
            destination: policy.destination,
            nonce: 9,
            policy: policy.id(),
            source: Request::source_id(&TransactionOutpoint::new(source.transaction, 3)),
        };
        let row = LockRow { request, source_tx: source.transaction, intent_tx: id(14), block: id(15), daa: 20 };
        (policy, row, source, UtxoEntry::new(17, policy.escrow_script(), 20, false))
    }

    #[test]
    fn tx07_locked_output_is_exact_and_accounted_once() {
        let (policy, row, source, entry) = fixture();
        let key = row.request.id().unwrap();
        let opened = checked_output(key, policy, row, source, entry.clone()).unwrap();
        assert_eq!(opened.funds.available(), row.request.amount);
        assert_eq!(opened.intent.transaction, row.intent_tx);
        for wrong in [
            UtxoEntry { is_coinbase: true, ..entry.clone() },
            UtxoEntry { amount: entry.amount + 1, ..entry.clone() },
            UtxoEntry { block_daa_score: entry.block_daa_score + 1, ..entry.clone() },
            UtxoEntry { script_public_key: Default::default(), ..entry.clone() },
        ] {
            assert!(checked_output(key, policy, row, source, wrong).is_err());
        }
    }

    #[test]
    fn tx07_isolated_receiver_reopens_after_crash_and_rejects_source_alias() {
        let dir = tempfile::tempdir().unwrap();
        let request = fixture().1.request;
        let key = request.id().unwrap();
        let mut receiver = LocalReceiver::open(dir.path(), request).unwrap();
        assert_eq!(receiver.lookup(key).unwrap(), None);
        receiver.deliver_once(key, &request).unwrap();
        let mut reopened = LocalReceiver::open(dir.path(), request).unwrap();
        let receipt = reopened.lookup(key).unwrap().unwrap();
        reopened.deliver_once(key, &request).unwrap();
        let other = Request { nonce: 11, ..request };
        let mut alias = LocalReceiver::open(dir.path(), other).unwrap();
        assert_eq!(alias.deliver_once(other.id().unwrap(), &other).unwrap_err().kind(), ErrorKind::InvalidData);
        assert_eq!(receiver.lookup(key).unwrap(), Some(receipt));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        std::fs::write(receiver.path(), b"truncated").unwrap();
        assert!(reopened.lookup(key).is_err());
        assert!(reopened.deliver_once(key, &request).is_err());
        assert_eq!(std::fs::read(receiver.path()).unwrap(), b"truncated");
    }
}
