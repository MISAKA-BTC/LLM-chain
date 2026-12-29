//! Optional private paid P2 service. A startup inventory narrows the local
//! receiver to existing signed locks. It cannot authorize a lock, provide
//! a receipt, enable a policy or supply a destination, key or transport.
use crate::args::Args;
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::{Config, gc2_input, params::Params},
    market_external_v1::{LockPolicy, Request},
    tx::TransactionOutpoint,
};
use kaspa_consensusmanager::ConsensusManager;
use kaspa_core::{
    task::service::{AsyncService, AsyncServiceFuture},
    warn,
};
use kaspa_p2p_flows::flow_context::FlowContext;
use kaspa_utils::triggers::SingleTrigger;
use misaka_palw_sdk::external_fulfillment::{GuardedLedger, IsolatedLedger, SourceLocator, Status, recorded_delivery};
use serde::Deserialize;
use std::{
    collections::HashSet,
    fs::File,
    io::{self, ErrorKind, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Inventory {
    version: u16,
    genesis: Hash64,
    profile: Hash64,
    policy: Hash64,
    journal: Directory,
    receiver: Directory,
    requests: Vec<Slot>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Directory {
    path: PathBuf,
    device: u64,
    inode: u64,
}

impl Directory {
    fn check(&self) -> io::Result<()> {
        let m = self.path.symlink_metadata()?;
        // SAFETY: geteuid has no preconditions.
        if !m.is_dir()
            || (m.dev(), m.ino()) != (self.device, self.inode)
            || m.uid() != unsafe { libc::geteuid() }
            || m.mode() & 0o777 != 0o700
        {
            return Err(ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

#[derive(Deserialize, Clone, Copy)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Slot {
    request: Hash64,
    source_transaction: Hash64,
    source_block: Hash64,
    output_index: u32,
}

impl Slot {
    fn source(self) -> Hash64 {
        Request::source_id(&TransactionOutpoint::new(self.source_transaction, self.output_index))
    }
}

fn valid_slots(slots: &[Slot], limit: u32) -> bool {
    let mut requests = HashSet::new();
    let mut sources = HashSet::new();
    !slots.is_empty()
        && slots.len() <= limit as usize
        && slots.iter().all(|s| {
            ![s.request, s.source_transaction, s.source_block].contains(&Hash64::default())
                && requests.insert(s.request)
                && sources.insert(s.source())
        })
}

fn separate(a: &Path, b: &Path) -> bool {
    !a.starts_with(b) && !b.starts_with(a)
}

// The SHA256 pin is the authority. A cheap identity check closes the
// interval between its last read and receipt installation without reading
// the configuration body inside the consensus publication fence.
#[derive(PartialEq, Eq, Clone, Copy)]
struct Stamp(u64, u64, u64, i64, i64);

impl Stamp {
    fn read(path: &Path) -> io::Result<Self> {
        let m = path.symlink_metadata()?;
        if !m.is_file() {
            return Err(ErrorKind::InvalidInput.into());
        }
        Ok(Self(m.dev(), m.ino(), m.len(), m.ctime(), m.ctime_nsec()))
    }
}

pub(super) struct Setup {
    inventory: Inventory,
    policy: LockPolicy,
    path: PathBuf,
    pin: String,
    // Keep the provisioned directories alive even if renamed mid-turn.
    _roots: [File; 2],
}

impl Setup {
    fn read(path: &Path, pin: &str) -> io::Result<Vec<u8>> {
        const MAX: u64 = 128 << 10;
        gc2_input::parse_pin(path, pin)?;
        let file = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
        if !file.metadata()?.is_file() || path.canonicalize()? != path {
            return Err(ErrorKind::InvalidInput.into());
        }
        let mut bytes = Vec::new();
        file.take(MAX + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX || !gc2_input::sha256_reader(&bytes[..])?.eq_ignore_ascii_case(pin) {
            return Err(ErrorKind::PermissionDenied.into());
        }
        Ok(bytes)
    }

    pub(super) fn load(args: &Args, params: &Params, app: &Path, private: bool) -> io::Result<Option<Self>> {
        let Some((path, pin)) = &args.private_p2_receiver else { return Ok(None) };
        if !private
            || !args.paid_devnet_manifest_selected
            || !params.is_paid_devnet()
            || params.palw_public_gc2.is_some()
            || args.reset_db
            || !args.archival
            || args.node_profile.is_sync_only()
        {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let path = PathBuf::from(path);
        let inventory: Inventory = serde_json::from_slice(&Self::read(&path, pin)?).map_err(io::Error::other)?;
        let tx = params.palw_tx_profile.ok_or(ErrorKind::Unsupported)?;
        let policy = tx.external_lock.ok_or(ErrorKind::Unsupported)?;
        let profile = params.isolated_gc2_profile().ok_or(ErrorKind::Unsupported)?;
        let manifest = profile.manifest();
        if inventory.version != 1
            || !policy.valid()
            || !tx.valid()
            || params.market_lock_policy_at(policy.activation_daa) != Some(policy)
            || params.isolated_gc2_profile_at(policy.activation_daa).is_none_or(|at| at.id() != profile.id())
            || manifest.version != 2
            || inventory.genesis != params.genesis.hash
            || (manifest.genesis, manifest.network) != (policy.genesis, policy.network)
            || policy.genesis != inventory.genesis
            || tx.base_id() != policy.tx_profile
            || tx.id() != policy.profile_id()
            || profile.id() != inventory.profile
            || inventory.policy != policy.id()
            || !valid_slots(&inventory.requests, policy.max_rows)
        {
            return Err(ErrorKind::InvalidInput.into());
        }
        let (j, r) = (&inventory.journal, &inventory.receiver);
        if !separate(&j.path, &r.path) || (j.device, j.inode) == (r.device, r.inode) {
            return Err(ErrorKind::InvalidInput.into());
        }
        let app = app.canonicalize()?;
        let wal = args.rocksdb_wal_dir.as_deref().map(|p| Path::new(p).canonicalize()).transpose()?;
        let open = |d: &Directory| -> io::Result<File> {
            if d.path.canonicalize()? != d.path
                || !separate(&d.path, &app)
                || !separate(&d.path, &path)
                || wal.as_ref().is_some_and(|p| !separate(&d.path, p))
            {
                return Err(ErrorKind::InvalidInput.into());
            }
            let f = File::options().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(&d.path)?;
            let m = f.metadata()?;
            if (m.dev(), m.ino()) != (d.device, d.inode) {
                return Err(ErrorKind::PermissionDenied.into());
            }
            d.check()?;
            Ok(f)
        };
        let roots = [open(j)?, open(r)?];
        Ok(Some(Self { inventory, policy, path, pin: pin.clone(), _roots: roots }))
    }

    pub(super) fn worker(self, config: Arc<Config>, flow: Arc<FlowContext>, manager: Arc<ConsensusManager>) -> Worker {
        Worker { setup: self, config, flow, manager, shutdown: SingleTrigger::default() }
    }
}

pub(super) struct Worker {
    setup: Setup,
    config: Arc<Config>,
    flow: Arc<FlowContext>,
    manager: Arc<ConsensusManager>,
    shutdown: SingleTrigger,
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Hold,
    Review,
    Pending,
    Fresh,
}

fn action(doc: &serde_json::Value) -> Action {
    if doc["kind"] != "recorded-external-delivery-v1"
        || doc["safetyStop"] != false
        || doc["resendAuthorized"] != false
        || doc.get("recordedReceipt").is_none()
        || doc["journalEvidence"].get("handoff").is_none()
    {
        return Action::Hold;
    }
    match (doc.get("reservation"), doc["journalEvidence"]["handoff"].as_str()) {
        (None, None)
            if doc["status"] == "unobserved" && doc["recordedReceipt"].is_null() && doc["journalEvidence"]["handoff"].is_null() =>
        {
            Action::Fresh
        }
        (Some(r), Some("before-provider")) if r.is_object() && doc["recordedReceipt"].is_null() => Action::Pending,
        (Some(r), Some("provider-outcome-unknown" | "receipt-recorded")) if r.is_object() => Action::Review,
        _ => Action::Hold,
    }
}

impl Worker {
    fn turn(&self, api: &dyn ConsensusApi, slot: Slot) -> io::Result<Status> {
        let s = &self.setup;
        let i = &s.inventory;
        let (j, r) = (&i.journal.path, &i.receiver.path);
        let stamp = Stamp::read(&s.path)?;
        Setup::read(&s.path, &s.pin)?;
        let busy = ErrorKind::WouldBlock;
        let _permit = self.flow.palw_prefix_history().try_public_read_v1().ok_or(busy)?;
        if !self.flow.is_consensus_participation_allowed() || api.is_consensus_in_transitional_ibd_state() {
            return Ok(Status::Held);
        }
        let manager = self.manager.as_ref();
        let pin = || {
            // Also called inside the publication fence: no consensus reentry,
            // history walk, waiting for another writer or provider lookup.
            if self.shutdown.listener.is_triggered()
                || self.flow.is_ibd_running()
                || !self.flow.chain_participation().allows_participation()
                || !kaspa_utils::storage_budget::global_writable()
            {
                return Err(io::Error::from(busy));
            }
            if Stamp::read(&s.path)? != stamp {
                return Err(io::Error::from(busy));
            }
            i.journal.check()?;
            i.receiver.check()?;
            manager.try_isolated_market_receipt_v1(api).ok_or_else(|| io::Error::from(busy))
        };
        drop(pin()?);
        let locator = SourceLocator { accepting_block: slot.source_block, output_index: slot.output_index };
        let ledger = IsolatedLedger::new(api, &self.config.params, locator)?.guarded(&pin);
        let doc = recorded_delivery(j, i.genesis, i.policy, slot.source(), slot.request)?;
        let next = action(&doc);
        match next {
            Action::Hold => return Ok(if doc["safetyStop"] == true { Status::SafetyStop } else { Status::Held }),
            Action::Pending | Action::Review => {
                // Check even after reorg or loss of the lock, so a contradictory
                // protected history still enters the journal-wide safety stop.
                let result = ledger.review_recorded(j, r, i.policy, slot.source(), slot.request)?;
                if next == Action::Review || result.status != Status::AwaitingReceipt {
                    return Ok(result.status);
                }
            }
            Action::Fresh => {}
        }
        let at = ledger.publication()?;
        let Some(row) = ledger.reservation(slot.request)? else { return Ok(Status::Held) };
        if at.genesis != i.genesis
            || at.policy != i.policy
            || !s.policy.matches(&row.request)
            || row.request.source != slot.source()
            || row.request.id()? != slot.request
            || (row.source.transaction, row.source.block) != (slot.source_transaction, slot.source_block)
            || at != ledger.publication()?
        {
            return Ok(Status::Held);
        }
        Setup::read(&s.path, &s.pin)?;
        // SDK reopens the journal under exclusive ownership, reauthenticates
        // both acceptances, funds, Court and protected history, and obtains
        // the provider answer before consuming a still-unused right.
        ledger.fulfill_local(j, r, row.request)
    }
}

impl AsyncService for Worker {
    fn ident(self: Arc<Self>) -> &'static str {
        "isolated-p2-local-receipts"
    }
    fn start(self: Arc<Self>) -> AsyncServiceFuture {
        Box::pin(async move {
            let mut index = 0;
            let mut held = vec![false; self.setup.inventory.requests.len()];
            while !self.shutdown.listener.is_triggered() {
                let slot = self.setup.inventory.requests[index];
                let session = self.manager.consensus().unguarded_session();
                let blocked = if !self.flow.is_ibd_running() && self.flow.is_nearly_synced(&session).await {
                    let worker = self.clone();
                    // Never detach a turn during shutdown. An uncertain result
                    // returns to the recorded lookup path on the next wake.
                    !matches!(
                        tokio::task::spawn_blocking(move || session.with_consensus_api_v1(|api| worker.turn(api, slot))).await,
                        Ok(Ok(Status::Fulfilled(_)))
                    )
                } else {
                    true
                };
                if blocked && !held[index] {
                    warn!("[isolated-p2] receipt slot {} held; rechecking original reservation", index);
                }
                held[index] = blocked;
                index = (index + 1) % held.len();
                tokio::select! {
                    _=self.shutdown.listener.clone()=>break,
                    _=tokio::time::sleep(Duration::from_secs(2))=>{}
                }
            }
            Ok(())
        })
    }
    fn signal_exit(self: Arc<Self>) {
        self.shutdown.trigger.trigger();
    }
    fn stop(self: Arc<Self>) -> AsyncServiceFuture {
        Box::pin(async { Ok(()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bounded_inventory_excludes_aliases_replays_and_unpinned_sources() {
        let id = Hash64::from_u64_word;
        let first = Slot { request: id(1), source_transaction: id(2), source_block: id(3), output_index: 0 };
        let alias = Slot { request: id(4), ..first };
        let independent = Slot { output_index: 1, ..alias };
        assert!(valid_slots(&[first, independent], 2));
        assert!(!valid_slots(&[first, independent], 1));
        assert!(!valid_slots(&[first, alias], 2));
        assert!(!valid_slots(&[first, Slot { request: first.request, ..independent }], 2));
        assert!(!valid_slots(&[Slot { source_block: Hash64::default(), ..first }], 1));
        assert!(!valid_slots(&[], 2));
        assert!(!separate(Path::new("/node/p2"), Path::new("/node")));
        assert!(!separate(Path::new("/receiver"), Path::new("/receiver/journal")));
        assert!(separate(Path::new("/receiver"), Path::new("/journal")));
    }

    #[test]
    fn startup_reopens_unknown_and_received_handoffs_without_issuing_even_once() {
        let mut d = json!({"kind":"recorded-external-delivery-v1","safetyStop":false,
            "resendAuthorized":false,"status":"unobserved","recordedReceipt":null,
            "journalEvidence":{"handoff":null}});
        assert_eq!(action(&d), Action::Fresh);
        d["reservation"] = json!({});
        assert_eq!(action(&d), Action::Hold);
        d["journalEvidence"]["handoff"] = json!("before-provider");
        assert_eq!(action(&d), Action::Pending);
        d["journalEvidence"]["handoff"] = json!("provider-outcome-unknown");
        assert_eq!(action(&d), Action::Review);
        d["recordedReceipt"] = json!({});
        d["journalEvidence"]["handoff"] = json!("receipt-recorded");
        assert_eq!(action(&d), Action::Review);
        d["journalEvidence"]["handoff"] = json!("before-provider");
        assert_eq!(action(&d), Action::Hold);
        d["journalEvidence"]["handoff"] = json!("receipt-recorded");
        d["safetyStop"] = json!(true);
        assert_eq!(action(&d), Action::Hold);
        assert_eq!(action(&json!({"safetyStop":false})), Action::Hold);
    }
}
