//! Explicit public transfer node for separate KEY06 worker and Bond owner.
//! No private journal, signing, funding, transaction or peer interface.
mod authority;
mod directory;
mod selected;
mod wire;

use super::*;
use authority::Authority;
use directory::Directory;
use kaspa_consensus_core::{palw_state_v2::palw_operator_id_v2, palw_tb1::common_role::intent};
use kaspa_consensusmanager::ConsensusManager;
use kaspa_core::task::service::{AsyncService, AsyncServiceFuture};
use kaspa_utils::triggers::SingleTrigger;
use misaka_palw_remote::tb1_exposure::resident_authority::enrollment::Mandate;
use selected::Target;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) struct DutyTransfer {
    authority: Authority,
    worker: Directory,
    owner: Directory,
}

struct Batch {
    target: Target,
    binding: Option<(Intent, Vec<u8>)>,
    name: String,
    request: Vec<u8>,
    response: String,
    reply: Option<Vec<u8>>,
}

fn matches_file(dir: &Directory, name: &str, bytes: &[u8]) -> io::Result<bool> {
    match dir.read(name, bytes.len())? {
        None => Ok(false),
        Some(row) if row == bytes => Ok(true),
        Some(_) => Err(invalid("conflicting split duty transfer record")),
    }
}

fn require(dir: &Directory, name: &str, bytes: &[u8]) -> io::Result<()> {
    if matches_file(dir, name, bytes)? { Ok(()) } else { Err(io::ErrorKind::WouldBlock.into()) }
}

impl DutyTransfer {
    pub(crate) fn open(params: &Params, path: &Path) -> io::Result<Self> {
        let authority = Authority::open(params, path)?;
        let worker = Directory::open(&authority.config.worker_exchange, authority.worker.id)?;
        let owner = Directory::open(&authority.config.owner_exchange, authority.worker.id)?;
        worker.distinct(&owner)?;
        Ok(Self { authority, worker, owner })
    }

    pub(crate) fn protected_paths(&self) -> [PathBuf; 3] {
        [
            self.authority.worker.root.clone(),
            self.authority.config.worker_exchange.clone(),
            self.authority.config.owner_exchange.clone(),
        ]
    }

    pub(crate) fn service(self, manager: Arc<ConsensusManager>) -> Service {
        Service { transfer: Arc::new(self), manager, shutdown: SingleTrigger::default() }
    }

    fn check(&self) -> io::Result<()> {
        self.authority.check()?;
        self.worker.distinct(&self.owner)
    }

    fn read(&self, target: Target) -> io::Result<Option<Batch>> {
        self.check()?;
        let (binding, name, response, max, answer_max) = match &target {
            Target::Enrollment(generation, _) => {
                let label = format!("enroll-{}-{generation}", self.authority.config.approval);
                (None, format!("{label}.proof"), format!("{label}.packet"), intent::REQUEST_LEN, intent::JOIN_LEN)
            }
            Target::Elected(seat) => {
                let name = Intent::schedule_locator(seat.authority);
                let Some(bytes) = self.worker.read(&name, 2048)? else { return Ok(None) };
                let item = wire::schedule(seat.authority, &bytes)?;
                if !seat.matches(&item) {
                    return Err(invalid("schedule differs from selected transfer seat"));
                }
                let action = item.action()?;
                (
                    Some((item, bytes)),
                    format!("{action}.request"),
                    format!("{action}.packet"),
                    local_keys::SCHEDULE_ROLE_KEY_PROOF_BYTES,
                    common_keys::SCHEDULE_PAYLOAD_LEN,
                )
            }
        };
        let Some(request) = self.worker.read(&name, max)? else { return Ok(None) };
        let reply = self.owner.read(&response, answer_max)?;
        let mut delivered = matches_file(&self.owner, &name, &request)?;
        if let Some((item, bytes)) = &binding {
            delivered &= matches_file(&self.owner, &Intent::schedule_locator(item.parent_authority), bytes)?;
        }
        // Only endpoints may create responses. Never reconstruct an owner's
        // missing record from a worker copy, nor infer a successful signature.
        let answered = match reply.as_deref() {
            Some(packet) => matches_file(&self.worker, &response, packet)?,
            None => false,
        };
        if delivered && (reply.is_none() || answered) {
            return Ok(None);
        }
        let worker = &self.authority.worker;
        let grant = &self.authority.grant;
        if let Some((item, _)) = &binding {
            wire::binding(item, &request, reply.as_deref(), grant, &worker.terms, &worker.keys)?;
        } else if let Target::Enrollment(_, statement) = &target {
            wire::enrollment(&request, reply.as_deref(), grant, &worker.terms, &worker.keys)?;
            let message = statement.message(false);
            if grant.operator == palw_operator_id_v2(&worker.keys[0]) {
                statement.check_workers(&message, &request)?;
            } else if !request.starts_with(&message) {
                return Err(invalid("enrollment request belongs to another selected round"));
            }
            if reply.as_ref().is_some_and(|p| !p.starts_with(&message)) {
                return Err(invalid("enrollment response belongs to another selected round"));
            }
        } else {
            return Err(invalid("missing selected duty route"));
        }
        Ok(Some(Batch { target, binding, name, request, response, reply }))
    }
}

// A completed copy is only a transport fact. The holder still determines
// admission and restores any signed original under its own custody lock.
fn publish(worker: &Directory, owner: &Directory, batch: &Batch, active: impl Fn() -> io::Result<()>) -> io::Result<()> {
    let recheck = || {
        active()?;
        worker.distinct(owner)?;
        require(worker, &batch.name, &batch.request)?;
        if let Some((item, bytes)) = &batch.binding {
            require(worker, &Intent::schedule_locator(item.parent_authority), bytes)?;
        }
        Ok(())
    };
    let request_ready = || {
        recheck()?;
        if let Some((item, bytes)) = &batch.binding {
            require(owner, &Intent::schedule_locator(item.parent_authority), bytes)?;
        }
        Ok(())
    };
    // The owner cannot discover a KEY06 request without its schedule.
    // Replaying a prefix compares every previously published byte.
    if let Some((item, bytes)) = &batch.binding {
        owner.publish(&Intent::schedule_locator(item.parent_authority), bytes, &recheck)?;
    }
    owner.publish(&batch.name, &batch.request, &request_ready)?;
    if let Some(reply) = &batch.reply {
        worker.publish(&batch.response, reply, || {
            request_ready()?;
            require(owner, &batch.name, &batch.request)?;
            require(owner, &batch.response, reply)
        })?;
    }
    Ok(())
}

pub(crate) struct Service {
    transfer: Arc<DutyTransfer>,
    manager: Arc<ConsensusManager>,
    shutdown: SingleTrigger,
}

impl Service {
    async fn selected(&self, check: Option<Arc<Batch>>) -> io::Result<Option<Target>> {
        let instance = self.manager.consensus();
        let session = instance.session().await;
        let transfer = self.transfer.clone();
        session.spawn_blocking(move |api| transfer.authority.view(api, check.as_deref())).await
    }

    async fn poll(&self) -> io::Result<()> {
        // Reconcile an interrupted publication even if election has moved
        // on or the current pair is already visible in both directories.
        let transfer = self.transfer.clone();
        tokio::task::spawn_blocking(move || {
            transfer.worker.sync_pending()?;
            transfer.owner.sync_pending()
        })
        .await
        .map_err(io::Error::other)??;
        let Some(target) = self.selected(None).await? else { return Ok(()) };
        let transfer = self.transfer.clone();
        let Some(batch) = tokio::task::spawn_blocking(move || transfer.read(target)).await.map_err(io::Error::other)?? else {
            return Ok(());
        };
        let batch = Arc::new(batch);
        // Re-read native state after both remote reads. No mount operation
        // retains a consensus session. Each endpoint checks again on use.
        self.selected(Some(batch.clone())).await?.ok_or(io::ErrorKind::WouldBlock)?;
        let transfer = self.transfer.clone();
        let stop = self.shutdown.listener.clone();
        tokio::task::spawn_blocking(move || {
            publish(&transfer.worker, &transfer.owner, &batch, || {
                if stop.is_triggered() {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                transfer.authority.check()
            })
        })
        .await
        .map_err(io::Error::other)?
    }
}

impl AsyncService for Service {
    fn ident(self: Arc<Self>) -> &'static str {
        "palw-tb1-duty-transfer"
    }
    fn start(self: Arc<Self>) -> AsyncServiceFuture {
        Box::pin(async move {
            let mut last_warning = None;
            loop {
                tokio::select! {biased;
                    _=self.shutdown.listener.clone()=>return Ok(()),
                    _=tokio::time::sleep(Duration::from_secs(1))=>{}
                }
                if let Err(error) = self.poll().await
                    && error.kind() != io::ErrorKind::WouldBlock
                    && last_warning.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(30))
                {
                    kaspa_core::warn!("[palw-tb1-duty-transfer] transfer deferred: {error}");
                    last_warning = Some(Instant::now());
                }
            }
        })
    }
    fn signal_exit(self: Arc<Self>) {
        self.shutdown.trigger.trigger();
    }
    fn stop(self: Arc<Self>) -> AsyncServiceFuture {
        Box::pin(async { Ok(()) })
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use std::{cell::Cell, fs};
    fn exchange(root: &Path, role: &str) -> Directory {
        let path = root.join(role).join("exchange");
        fs::create_dir_all(&path).unwrap();
        let id = Hash64::from_u64_word(10);
        fs::write(path.join("policy-id"), id.as_byte_slice()).unwrap();
        Directory::open(&path, id).unwrap()
    }

    #[test]
    fn interrupted_schedule_handoff_replays_the_exact_prefix_and_rejects_changed_sources() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let worker = exchange(&root, "worker");
        let owner = exchange(&root, "owner");
        let h = Hash64::from_u64_word;
        let item = Intent {
            parent_assignment: h(1),
            parent_authority: h(2),
            assignment: h(3),
            generation: 1,
            seat: 2,
            terms: h(4),
            proposal: vec![42],
        };
        let action = item.action().unwrap();
        let name = Intent::schedule_locator(item.parent_authority);
        let bytes = borsh::to_vec(&item).unwrap();
        let mut batch = Batch {
            target: Target::Elected(selected::Seat::fixture(&item)),
            binding: Some((item, bytes.clone())),
            name: format!("{action}.request"),
            request: vec![9; 8],
            response: format!("{action}.packet"),
            reply: None,
        };
        worker.publish(&name, &bytes, || Ok(())).unwrap();
        worker.publish(&batch.name, &batch.request, || Ok(())).unwrap();
        let first = Cell::new(true);
        assert!(
            publish(&worker, &owner, &batch, || {
                if first.replace(false) { Ok(()) } else { Err(io::ErrorKind::Interrupted.into()) }
            })
            .is_err()
        );
        require(&owner, &name, &bytes).unwrap();
        assert!(owner.read(&batch.name, 8).unwrap().is_none());
        publish(&worker, &owner, &batch, || Ok(())).unwrap();
        require(&owner, &batch.name, &batch.request).unwrap();
        let reply = vec![17; 8];
        owner.publish(&batch.response, &reply, || Ok(())).unwrap();
        batch.reply = Some(reply.clone());
        fs::write(root.join("worker/exchange").join(&batch.name), [8; 8]).unwrap();
        assert!(publish(&worker, &owner, &batch, || Ok(())).is_err());
        assert!(worker.read(&batch.response, 8).unwrap().is_none());
        fs::write(root.join("worker/exchange").join(&batch.name), &batch.request).unwrap();
        publish(&worker, &owner, &batch, || Ok(())).unwrap();
        require(&worker, &batch.response, &reply).unwrap();
    }
}
