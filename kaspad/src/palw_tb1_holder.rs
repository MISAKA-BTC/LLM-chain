//! Release and material holders for the configured bootstrap plan.
use kaspa_consensus_core::{
    api::ConsensusApi,
    config::params::Params,
    palw_tb1::bootstrap::{Tb1BootstrapPlan, holder_panel_policy_at, holder_plan_at},
};
use kaspa_consensusmanager::ConsensusManager;
use kaspa_core::{
    task::service::{AsyncService, AsyncServiceFuture},
    warn,
};
use kaspa_utils::triggers::SingleTrigger;
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87KeyPair};
use misaka_palw_remote::tb1_exposure::worker::{BootstrapReleaseDuty, ReleaseOutbox, panel_close_due};
use std::{
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[cfg(feature = "private-integration-config")]
pub use misaka_palw_remote::tb1_exposure::common_keys::{prepare_common_role_keys, sign_common_role_keys};
use misaka_palw_remote::tb1_exposure::holder_key;
#[cfg(feature = "private-integration-config")]
pub use misaka_palw_remote::tb1_exposure::recovery_authorization::sign_common_recovery;
#[cfg(feature = "private-integration-config")]
pub use misaka_palw_remote::tb1_exposure::recovery_review::review_common_recovery_funding;
mod gateway_delivery;
mod minimal_wire;
mod material_lane;
mod evaluation;
mod gc2_panel_gateway;
mod minimal_review_gateway;
mod minimal_miner_gateway;
mod managed_gc;
mod carriage_signing;
mod carriage_producer;
mod direct_gateway;
mod direct_pending;
mod claim_scan;
mod fee_scope;

pub(crate) fn dedicated_role_key_input(
    genesis: kaspa_consensus_core::Hash64,
    point: kaspa_consensus_core::tx::TransactionOutpoint,
) -> bool {
    fee_scope::key_in_use(genesis, point)
}

/// This guard owns only an exclusion against new KEY plans. It never
/// replaces the panel's selected-ledger or mempool checks.
pub(crate) struct PanelInputLease {
    _lease: fee_scope::Lease,
}

pub(crate) fn hold_panel_inputs(
    genesis: kaspa_consensus_core::Hash64,
    points: impl IntoIterator<Item = kaspa_consensus_core::tx::TransactionOutpoint>,
) -> io::Result<PanelInputLease> {
    Ok(PanelInputLease { _lease: fee_scope::Lease::ordinary(genesis, points)? })
}

pub(crate) fn exclusive_fee_inputs(
    genesis: kaspa_consensus_core::Hash64,
) -> io::Result<Vec<kaspa_consensus_core::tx::TransactionOutpoint>> {
    fee_scope::exclusive(genesis)
}

#[cfg(test)]
pub(crate) fn fixture_key_input(
    genesis: kaspa_consensus_core::Hash64,
    point: kaspa_consensus_core::tx::TransactionOutpoint,
) -> io::Result<impl Send + Sync> {
    fee_scope::Lease::open(genesis, [point], [point])
}

pub(crate) fn hold_rpc_inputs(
    genesis: kaspa_consensus_core::Hash64,
    tx: &kaspa_consensus_core::tx::Transaction,
) -> io::Result<Box<dyn Send + Sync>> {
    let inputs = tx.inputs.iter().map(|input| input.previous_outpoint);
    Ok(Box::new(fee_scope::Lease::ordinary(genesis, inputs)?))
}

mod operation;
mod ready_fees;
mod reconnect;
mod relay_submission;
pub(crate) mod resident_preflight;
pub(super) mod conditional_vote;
mod successor_exchange;
pub(crate) use successor_exchange::DutyTransfer;
mod standby;
pub(super) use standby::Standby;
mod vss_exchange;
mod worker_authority;
use kaspa_consensus_core::config::Config;
use kaspa_p2p_flows::flow_context::FlowContext;
use ready_fees::{MaterialTask, ReadyFees};
use vss_exchange::VssExchange;

pub(super) struct Holder {
    exchange: Option<VssExchange>,
    last_exchange_warning: Option<Instant>,
    duties: [BootstrapReleaseDuty; 2],
    key: MLDSA87KeyPair,
    storage: [u8; 32],
    plan: Tb1BootstrapPlan,
    outbox: ReleaseOutbox,
    errors: [Option<String>; 2],
}

use misaka_palw_remote::tb1_exposure::common_keys::read_key;

/// Sign one explicitly chosen model ballot and keep its reservation in the seat's own directory.
pub fn sign_testnet_model_vote(
    directory: &Path,
    keys: &[[u8; 2592]; 4],
    ballot: &misaka_palw_remote::tb1_exposure::mad2_ballot::OpenProposal<'_>,
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    slot: u32,
    vote: misaka_palw_remote::tb1_exposure::mad2_ballot::Vote,
    randomness: [u8; 32],
) -> io::Result<ml_dsa_87::MLDSA87Signature> {
    let key = holder_key::load(directory, keys)?;
    ballot.sign_common_carriage(state, directory, slot, &key, vote, randomness)
}

fn read_configuration<T: borsh::BorshDeserialize>(path: &Path) -> io::Result<T> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > 16384 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid TB1 configuration file"));
    }
    let mut bytes = Vec::new();
    file.take(16385).read_to_end(&mut bytes)?;
    borsh::from_slice(&bytes)
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuccessorCrossChecks {
    matches: usize,
    missing: Vec<(usize, usize)>,
    mismatches: Vec<(usize, usize)>,
}

/// Inspect the retained rows of the original dedicated lease at a verified state commitment.
pub fn successor_dealer_custody(
    root: &Path,
    receipt: &kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryReceipt,
) -> io::Result<(usize, [Vec<usize>; 3], [SuccessorCrossChecks; 3])> {
    use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose;
    use misaka_palw_remote::tb1_exposure::successor_dealer;
    let (slot, storage) = successor_seat(root, receipt)?;
    successor_dealer::check(root, receipt, slot, &storage)?;
    let mut available: [Vec<usize>; 3] = Default::default();
    let mut checks: [SuccessorCrossChecks; 3] = Default::default();
    for ((purpose, slots), report) in RecoveryPurpose::ORDERED.into_iter().zip(&mut available).zip(&mut checks) {
        for dealer in 0..receipt.holders.len() {
            match successor_dealer::received_pair(root, receipt, purpose, dealer, slot, &storage) {
                Ok(_) => slots.push(dealer),
                Err(e) if dealer != slot && e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
            for peer in (0..receipt.holders.len()).filter(|&p| p != slot) {
                match successor_dealer::cross_check_matches(root, receipt, purpose, dealer, slot, peer, &storage) {
                    Ok(true) => report.matches += 1,
                    Ok(false) => report.mismatches.push((dealer, peer)),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => report.missing.push((dealer, peer)),
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Ok((slot, available, checks))
}

/// Authenticate every column this seat would need in an EXEC or PANEL
/// release. Report only dealer slots, never decrypted field elements.
pub fn check_successor_joint_custody(
    root: &Path,
    recovery: &kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryReceipt,
    joint: &kaspa_consensus_core::palw_tb1::vss_public::successor_ready::JointReadyReceipt,
) -> io::Result<(usize, [Vec<usize>; 2])> {
    use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose;
    if !joint.matches_recovery(recovery) {
        return Err(io::Error::other("joint Ready differs from the authorized successor"));
    }
    let (holder, storage) = successor_seat(root, recovery)?;
    let mut columns: [Vec<usize>; 2] = Default::default();
    for ((cut, slots), purpose) in joint.rounds.iter().zip(&mut columns).zip([RecoveryPurpose::Exec, RecoveryPurpose::Panel]) {
        for (dealer, end) in cut.qualified_ends() {
            misaka_palw_remote::tb1_exposure::successor_dealer::check_ready_custody(
                root, recovery, purpose, dealer, holder, end, &storage,
            )
            .map_err(|e| io::Error::new(e.kind(), format!("{} dealer {dealer} at holder {holder}: {e}", purpose.name())))?;
            slots.push(dealer);
        }
    }
    Ok((holder, columns))
}

// Operators rotating the operational key can keep the original seed in the
// original assignment directory. Signing still verifies the selected public key.
fn common_mining_signer(root: &Path, directory: &Path) -> io::Result<libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair> {
    let seed = match read_key(&directory.join("operational-signing-87.seed")) {
        Ok(seed) => seed,
        Err(e) if e.kind() == io::ErrorKind::NotFound => read_key(&root.join("common-87-keys/common-signing-87.seed"))?,
        Err(e) => return Err(e),
    };
    Ok(libcrux_ml_dsa::ml_dsa_87::generate_key_pair(seed))
}

/// Queue a selected common-duty close in the assignment's own custody directory.
pub fn request_common_release(
    root: &Path,
    epoch: &kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch,
    purpose: kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose,
    close: kaspa_consensus_core::Hash64,
) -> io::Result<()> {
    use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose;
    if matches!(purpose, RecoveryPurpose::Role) {
        return Err(io::Error::other("expected EXEC or PANEL"));
    }
    let directory = misaka_palw_remote::tb1_exposure::successor_dealer::common::directory(root, epoch);
    let signer = common_mining_signer(root, &directory)?;
    if !epoch.keys.iter().any(|key| key.as_slice() == signer.verification_key.as_slice()) {
        return Err(io::Error::other("signer has no seat in this common assignment"));
    }
    let round = epoch.round_ref(purpose);
    successor_exchange::retain_once(&directory, &format!("release-request-{round}"), &borsh::to_vec(&close)?)
}

fn successor_seat(
    root: &Path,
    receipt: &kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryReceipt,
) -> io::Result<(usize, [u8; 32])> {
    let seed = read_key(&root.join("successor-signing.seed"))?;
    let storage = read_key(&root.join("storage.key"))?;
    if seed == storage {
        return Err(io::Error::other("successor signing and storage keys must differ"));
    }
    let key = libcrux_ml_dsa::ml_dsa_65::generate_key_pair(seed);
    let slot = receipt
        .holders
        .iter()
        .position(|h| h.key.as_slice() == key.verification_key.as_slice())
        .ok_or_else(|| io::Error::other("successor signer is outside the authorized roster"))?;
    Ok((slot, storage))
}

pub fn successor_complaints(
    root: &Path,
    receipt: &kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryReceipt,
    purpose: kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose,
    dealer: usize,
    cut: kaspa_consensus_core::Hash64,
) -> io::Result<Vec<Vec<u8>>> {
    let (slot, storage) = successor_seat(root, receipt)?;
    misaka_palw_remote::tb1_exposure::successor_dealer::complaint_messages(root, receipt, purpose, dealer, slot, &storage, cut)
}

pub fn enroll_tb1_holder(params: &Params, root: &Path) -> io::Result<()> {
    use kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for;
    use misaka_palw_remote::tb1_exposure::{
        Tb1ExposureJournal,
        vss_link::{BootstrapVssLink, Phase},
    };
    let plan = resident_preflight::enrollment_plan(params, root)?;
    let key = holder_key::load(root, &plan.holder_keys)?;
    let storage = read_key(&root.join("storage.key"))?;
    ReleaseOutbox::open(&root.join("outbox"))?;
    let slot = plan
        .holder_keys
        .iter()
        .position(|k| k.as_slice() == key.verification_key.as_slice())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "signing key outside bootstrap roster"))?;
    let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let rounds = plan.rounds(domain.as_bytes())?;
    // Publish both complete journals together. An existing enrollment is nonempty
    // and cannot be replaced by a racing directory rename.
    let destination = root.join("custody");
    match std::fs::symlink_metadata(&destination) {
        Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, "custody already exists")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    let tmp = tempfile::tempdir_in(root)?;
    let recipient = (slot + 1) % plan.holder_keys.len();
    let slot = slot as u32;
    for round in rounds {
        Tb1ExposureJournal::provision(tmp.path(), &round.id(), &key.verification_key, slot)?;
        let mut journal = Tb1ExposureJournal::resume(tmp.path(), &round.id(), &key.verification_key, slot)?;
        // The polynomial belongs to the dealer and round. Every outgoing
        // dealer link derives its recipient's pair from this same record.
        let dealer = BootstrapVssLink::new(params, &plan, round.purpose, slot, slot, recipient as u32, Phase::Dealer)?;
        dealer.provision_dealer(&mut journal, &key, &storage)?;
    }
    std::fs::rename(tmp.path(), destination)?;
    std::fs::File::open(root)?.sync_all()
}

impl Holder {
    fn poll(&mut self, native: &dyn ConsensusApi) {
        if native.is_consensus_in_transitional_ibd_state() {
            return;
        }
        for (i, duty) in self.duties.iter_mut().enumerate() {
            let ready = self.exchange.as_ref().map_or(Ok(()), |exchange| {
                duty.poll_ready(native, &self.plan, &exchange.params, &self.key, &self.storage, |round, slot, dealer, packet| {
                    self.outbox.publish_ready(round, slot, dealer, &self.key.verification_key, packet)
                })
            });
            let release = duty.poll(native, &self.plan, &self.key, &self.storage, |round, slot, _close, packet| {
                self.outbox.publish_signed_release(&round.id(), slot, &self.key.verification_key, packet)
            });
            // Pending finality is a normal condition on every new close.
            let error = release.and(ready).err().filter(|e| e.kind() != io::ErrorKind::WouldBlock).map(|e| e.to_string());
            if self.errors[i] != error {
                if let Some(reason) = &error {
                    warn!("[palw-tb1-holder] round {i}: {reason}");
                }
                self.errors[i] = error;
            }
        }
    }
}

pub(super) struct HolderService {
    name: &'static str,
    manager: Arc<ConsensusManager>,
    config: Arc<Config>,
    flow: Arc<FlowContext>,
    holder: Arc<Mutex<ConfiguredHolder>>,
    managed_gc: Option<Arc<Mutex<managed_gc::Controller>>>,
    shutdown: SingleTrigger,
}
impl Holder {
    #[cfg(test)]
    fn open(params: &Params, root: &Path) -> io::Result<Self> {
        match ConfiguredHolder::open(params, root)?.worker {
            Worker::Bootstrap { release, .. } => Ok(Arc::into_inner(release).unwrap().into_inner().unwrap()),
            _ => Err(io::ErrorKind::InvalidInput.into()),
        }
    }

    fn open_bootstrap(params: &Params, root: &Path, fees: &Option<ReadyFees>) -> io::Result<Self> {
        let plan: Tb1BootstrapPlan = read_configuration(&root.join("plan.borsh"))?;
        if holder_plan_at(params, u64::MAX) != Some(plan.id()) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "TB1 holder plan differs from configured schedule"));
        }
        let key = holder_key::load(root, &plan.holder_keys)?;
        let storage = read_key(&root.join("storage.key"))?;
        let mut duties = BootstrapReleaseDuty::resume(params, &plan, &root.join("custody"), &key)?;
        let outbox = ReleaseOutbox::open(&root.join("outbox"))?;
        for duty in &mut duties {
            duty.recover_originals(&outbox, &storage, params.max_block_mass as usize)?;
        }
        let exchange = VssExchange::open(root, params, &plan, &key)?;
        if let Some(panel) = fees.as_ref().and_then(|f| f.panel_close.as_ref())
            && holder_panel_policy_at(params, plan.rounds[0][1]) != Some(panel.policy.id())
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "PANEL publisher policy differs from genesis"));
        }
        if fees.as_ref().is_some_and(ReadyFees::requires_exchange) && exchange.is_none() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Ready fee publication requires VSS peers"));
        }
        Ok(Self { duties, key, storage, plan, outbox, exchange, last_exchange_warning: None, errors: [None, None] })
    }
}

pub(super) struct ConfiguredHolder {
    service_name: &'static str,
    worker: Worker,
    managed_gc: Option<managed_gc::Controller>,
    _directory_lease: Option<std::fs::File>,
}

enum Worker {
    WaitingGateway(Box<direct_gateway::Waiting>),
    WaitingDirect(Box<direct_pending::Waiting>),
    KeyRelay(Box<successor_exchange::KeyRelay>),
    Successor(Box<successor_exchange::Exchange>),
    Panel(gc2_panel_gateway::Gateway),
    Minimal(minimal_review_gateway::Gateway),
    MinimalMiner(minimal_miner_gateway::Gateway),
    Bootstrap { release: Arc<Mutex<Holder>>, fees: Option<ReadyFees> },
    Material { fees: ReadyFees, evaluation: Option<Arc<evaluation::Service>> },
}

impl Worker {
    fn material_state(&mut self) -> Option<(&mut ReadyFees, Option<&evaluation::Service>)> {
        match self {
            Self::Material { fees, evaluation } => Some((fees, evaluation.as_deref())),
            Self::Bootstrap { fees: Some(fees), .. } => Some((fees, None)),
            _ => None,
        }
    }
}

impl ConfiguredHolder {
    pub(super) fn open_public(params: &Params, root: &Path) -> io::Result<Self> {
        let file = Self::lease_directory(root)?;
        let managed_gc = managed_gc::Controller::open(root, params)?;
        let mut fees = ReadyFees::open(root)?.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "missing Court funding"))?;
        fees.bind_operation_policy(params)?;
        if fees.material_only_genesis != Some(params.genesis.hash)
            || holder_panel_policy_at(params, u64::MAX).is_none()
            || !fees.public_court_tasks_only()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected Court funding for this genesis and a replay model, held evidence, explicit public openings or material responses",
            ));
        }
        Ok(Self { service_name: "palw-qf1-court-worker", worker: Worker::Material { evaluation: evaluation::Service::open(root, &fees, params)?, fees }, managed_gc, _directory_lease: Some(file) })
    }

    fn lease_directory(root: &Path) -> io::Result<std::fs::File> {
        let directory = std::fs::File::open(root)?;
        if !directory.metadata()?.is_dir() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "holder custody must be a directory"));
        }
        // Custody provisioning takes short locks on the directory inode.
        // Use a separate lifetime lease so the same process cannot deadlock
        // when common/GC2/SCHEDULE preparation acquires those existing locks.
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(root.join(".holder-service.lock"))?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "holder service lease must be a regular file"));
        }
        misaka_palw_remote::monetary_material::try_exclusive_lease(&file)?;
        directory.sync_all()?;
        Ok(file)
    }

    pub(super) fn open(params: &Params, root: &Path) -> io::Result<Self> {
        if params.palw_tb1_common_roles_cut().is_none()
            && holder_plan_at(params, u64::MAX).is_none()
            && params.isolated_gc2_profile().is_none()
        {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "TB1 holder requires a configured native duty"));
        }
        // A relay shares the same exclusive lease discipline as signing
        // holders, but opens only public mandates and funded originals.
        Self::open_locked(params, root, Self::lease_directory(root)?, false)
    }

    // A standby must carry the original descriptor through restoration and
    // the entire service lifetime, without a release/reacquire interval.
    fn open_locked(params: &Params, root: &Path, file: std::fs::File, common_only: bool) -> io::Result<Self> {
        let lease = Some(file);
        if !common_only && let Some(waiting) = direct_gateway::waiting(root, params)? {
            return Ok(Self {
                service_name: waiting.name(),
                worker: Worker::WaitingGateway(Box::new(waiting)),
                managed_gc: None,
                _directory_lease: lease,
            });
        }
        if !common_only && let Some(waiting) = direct_pending::waiting(root, params)? {
            return Ok(Self {
                service_name: "palw-tb1-common-duty",
                worker: Worker::WaitingDirect(Box::new(waiting.reserve(params)?)),
                managed_gc: managed_gc::Controller::open(root, params)?,
                _directory_lease: lease,
            });
        }
        if !common_only && let Some(relay) = successor_exchange::KeyRelay::open(root, params)? {
            return Ok(Self {
                service_name: "palw-tb1-key-relay", worker: Worker::KeyRelay(Box::new(relay)),
                managed_gc: None, _directory_lease: lease,
            });
        }
        let managed_gc = managed_gc::Controller::open(root, params)?;
        let mut fees = ReadyFees::open(root)?;
        if common_only && fees.is_some() {
            return Err(io::Error::other("standby cannot share a separate holder fee plan"));
        }
        if let Some(fees) = &mut fees {
            fees.bind_operation_policy(params)?;
        }
        if let Some(exchange) = successor_exchange::Exchange::open(root, params)? {
            exchange.require_operation_policy(params, managed_gc.is_some())?;
            if fees.is_some() {
                return Err(io::Error::other("successor exchange requires a separate holder directory"));
            }
            if !common_only {
                direct_pending::seal_installed(root, params)?;
            }
            return Ok(Self {
                service_name: "palw-tb1-common-duty",
                worker: Worker::Successor(Box::new(exchange)),
                managed_gc,
                _directory_lease: lease,
            });
        }
        if common_only {
            return Err(io::Error::other("standby requires an existing common successor exchange"));
        }
        if let Some(worker) = minimal_miner_gateway::Gateway::open(root, params)? {
            if fees.is_some() || root.join("minimal-review-gateway.json").try_exists()? {
                return Err(io::Error::other("Original owner needs its own key and authority directory"));
            }
            return Ok(Self { service_name: "palw-minimal-owner", worker: Worker::MinimalMiner(worker), managed_gc, _directory_lease: lease });
        }
        if let Some(worker) = minimal_review_gateway::Gateway::open(root, params)? {
            if fees.is_some() { return Err(io::Error::other("minimal replay needs its own key and authority directory")); }
            return Ok(Self { service_name: "palw-minimal-review", worker: Worker::Minimal(worker), managed_gc, _directory_lease: lease });
        }
        if let Some(panel) = gc2_panel_gateway::Gateway::open(root, params)? {
            if fees.is_some() {
                return Err(io::Error::other("use a separate directory for funded Court and independent P2 duties"));
            }
            return Ok(Self { service_name: "palw-gc2-panel", worker: Worker::Panel(panel), managed_gc, _directory_lease: lease });
        }
        if params.palw_fast_final600.is_some() && fees.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "FastFinal600 bootstrap worker requires signed funded operation authority",
            ));
        }
        if params.palw_tb1_common_roles_cut().is_some() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "configured common TB1 duty requires successor-peers.json"));
        }
        if holder_plan_at(params, u64::MAX).is_none() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "TB1 holder requires a configured bootstrap plan"));
        }
        let worker = if let Some(material) = fees.take_if(|plan| plan.material_only_genesis.is_some()) {
            if holder_panel_policy_at(params, u64::MAX).is_none()
                || material.material_only_genesis != Some(params.genesis.hash)
                || material.requires_exchange()
                || material.material_tasks().is_empty()
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "material-only holder requires its pinned PANEL genesis and material funding",
                ));
            }
            Worker::Material { evaluation: evaluation::Service::open(root, &material, params)?, fees: material }
        } else {
            Worker::Bootstrap { release: Arc::new(Mutex::new(Holder::open_bootstrap(params, root, &fees)?)), fees }
        };
        Ok(Self { service_name: "palw-tb1-holder", worker, managed_gc, _directory_lease: lease })
    }

    fn reserve_legacy_send(
        &self,
        tip: kaspa_consensus_core::Hash64,
        transactions: &[&kaspa_consensus_core::tx::Transaction],
    ) -> io::Result<successor_exchange::SendPermit> {
        let fees = match &self.worker {
            Worker::Material { fees, .. } => fees,
            Worker::Bootstrap { fees, .. } => fees.as_ref().ok_or(io::ErrorKind::NotFound)?,
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        };
        fees.reserve_funded_send(transactions, kaspa_core::time::unix_now(), tip)
    }

    pub(super) fn service(mut self, manager: Arc<ConsensusManager>, config: Arc<Config>, flow: Arc<FlowContext>) -> HolderService {
        let managed_gc = self.managed_gc.take().map(|gc| Arc::new(Mutex::new(gc)));
        if let Worker::Successor(exchange) = &mut self.worker {
            exchange.attach_archive_controller(managed_gc.clone());
        }
        HolderService {
            name: self.service_name,
            manager,
            config,
            flow,
            holder: Arc::new(Mutex::new(self)),
            managed_gc,
            shutdown: SingleTrigger::default(),
        }
    }
}
impl AsyncService for HolderService {
    fn ident(self: Arc<Self>) -> &'static str {
        self.name
    }
    fn start(self: Arc<Self>) -> AsyncServiceFuture {
        Box::pin(async move {
            if !direct_gateway::mount(&self).await? {
                return Ok(());
            }
            let enabled = self.open_control_service()?;
            if enabled {
                tokio::select! {
                    result = self.clone().start_resident() => result,
                    result = self.run_control_service() => result,
                }
            } else {
                self.start_resident().await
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

impl HolderService {
    fn start_resident(self: Arc<Self>) -> AsyncServiceFuture {
        Box::pin(async move {
            if !direct_pending::mount(&self).await? {
                return Ok(());
            }
            let evaluation = match &self.holder.lock().unwrap().worker {
                Worker::Material { evaluation, .. } => evaluation.clone(),
                _ => None,
            };
            let evaluation_task = evaluation.map(|worker| tokio::spawn(worker.run(self.clone())));
            let gc_task = self.managed_gc.as_ref().map(|_| {
                let service = self.clone();
                tokio::spawn(async move { service.run_managed_gc().await })
            });
            let (dial_ready, bootstrap) = match &self.holder.lock().unwrap().worker {
                Worker::Successor(exchange) => (Some(exchange.dial_ready.clone()), None),
                Worker::Bootstrap { release, .. } => {
                    let wake = release.lock().unwrap().exchange.as_ref().map(|exchange| exchange.wake.clone());
                    (wake, Some(release.clone()))
                }
                _ => (None, None),
            };
            let mut role_profile = None;
            let mut last_fee_warning = None;
            let mut pending = reconnect::Pending::default();
            let mut lane = material_lane::MaterialLane::default();
            let mut material_warning = None;
            let (warnings, mut received) = tokio::sync::mpsc::channel(1);
            loop {
                let instance = self.manager.consensus();
                let session = tokio::select! {_=self.shutdown.listener.clone()=>break,s=instance.session()=>s};
                if dial_ready.is_some() {
                    use kaspa_consensus_core::palw_tb1::common_role::{funded, handover::generation::key_intake};
                    let params = &self.config.params;
                    let daa = session.with_consensus_api_v1(|api| api.get_virtual_daa_score());
                    let intent = params.palw_tb1_generation.is_some_and(|r| r.candidate_intent && daa >= r.activation_daa);
                    let flags = (intent, funded::active(params, daa), key_intake::enabled(params, daa));
                    if role_profile != Some(flags) {
                        kaspa_core::info!("[palw-tb1-holder] ROLE profile virtualDaa={daa} activationDaa={:?} intentEnabled={} fundedControls={} protectedIntake={} reservation=RequiresCandidateCheck",
                            params.palw_tb1_generation.map(|r| r.activation_daa), flags.0, flags.1, flags.2);
                        role_profile = Some(flags);
                    }
                }
                let poll_source = session.weak_consensus_api_v1();
                let replaced = pending.bind(&poll_source);
                let manager = self.manager.clone();
                let holder = self.holder.clone();
                let config = self.config.clone();
                // A busy collector or unknown inventory closes new payload
                // admission without holding up already accepted obligations.
                let archive_admission = self.managed_gc.as_ref()
                    .and_then(|gc|gc.try_lock().ok().map(|gc|gc.admission_available())).unwrap_or(false);
                let collect_material = lane.idle();
                let (bootstrap_delay, fees_open, material_tasks, transfer_work, delivery) = lane.drive(session
                    .spawn_blocking(move |api| {
                        let head = (crate::gc2_bootstrap::require_local_issuer().is_ok() && !api.is_consensus_in_transitional_ibd_state())
                            .then(|| api.get_header(api.get_sink()).ok()).flatten();
                        let Some(head) = head else {
                            if let Worker::Successor(exchange) = &mut holder.lock().unwrap().worker {
                                exchange.cancel_sessions();
                            }
                            return (None, false, Vec::new(), None, None);
                        };
                        let mut holder = holder.lock().unwrap();
                        let (release, fees) = match &mut holder.worker {
                            Worker::WaitingDirect(_) | Worker::WaitingGateway(_) => return (None, false, Vec::new(), None, None),
                            Worker::KeyRelay(_) => return (None, true, Vec::new(), None, None),
                            Worker::MinimalMiner(worker) => {
                                return (None, false, Vec::new(), None, worker.poll(api, &config.params, head.hash));
                            }
                            Worker::Minimal(worker) => {
                                return (None, false, Vec::new(), None, worker.poll(api, &config.params, head.hash));
                            }
                            Worker::Panel(panel) => {
                                return (None, false, Vec::new(), None, panel.poll(api, &config.params, head.hash));
                            }
                            Worker::Material { fees, .. } => {
                                let tasks = holder_panel_policy_at(&config.params, head.daa_score)
                                    .filter(|_| collect_material)
                                    .map(|_| fees.material_tasks())
                                    .unwrap_or_default();
                                return (None, false, tasks, None, None);
                            }
                            Worker::Successor(exchange) => {
                                if replaced {
                                    exchange.cancel_sessions();
                                }
                                if !manager.is_current_consensus_v1(api) {
                                    exchange.cancel_sessions();
                                    return (None, false, Vec::new(), None, None);
                                }
                                exchange.set_new_payload_admission(archive_admission);
                                if config.params.palw_fast_final600.is_some()
                                    || config.params.palw_t12_initial_recovery_active_at(head.daa_score)
                                    || config.params.palw_tb1_common_roles_active_at(head.daa_score)
                                {
                                    #[cfg(feature = "private-integration-clock")]
                                    let measured = config.params.is_paid_devnet() && kaspa_core::time::test_clock::active();
                                    #[cfg(not(feature = "private-integration-clock"))]
                                    let measured = false;
                                    let transfer = exchange.poll(api, measured);
                                    if !manager.is_current_consensus_v1(api) || api.is_consensus_in_transitional_ibd_state() {
                                        exchange.cancel_sessions();
                                        return (None, false, Vec::new(), None, None);
                                    }
                                    return (None, exchange.has_funding(), Vec::new(), transfer, None);
                                }
                                exchange.cancel_sessions();
                                return (None, false, Vec::new(), None, None);
                            }
                            _ if holder_plan_at(&config.params, head.daa_score).is_none() => return (None, false, Vec::new(), None, None),
                            Worker::Bootstrap { release, fees } => (release, fees.as_ref()),
                        };
                        let mut holder = release.lock().unwrap();
                        let history = Instant::now();
                        holder.poll(api);
                        let delay = if head.blue_score < holder.plan.exchange_blue {
                            // Only the journal owner advances protocol state. No
                            // socket waits or connection attempts block this session.
                            let Holder { duties, key, storage, plan, exchange, last_exchange_warning, .. } = &mut *holder;
                            exchange.as_mut().map(|exchange| {
                                let result = exchange.poll_selected(api, head.hash, plan, duties, key, storage, history);
                                if let Err(e) = result {
                                    if e.kind() != io::ErrorKind::WouldBlock
                                        && last_exchange_warning.is_none_or(|at| at.elapsed() >= Duration::from_secs(30))
                                    {
                                        warn!("[palw-tb1-holder] VSS exchange: {e}");
                                        *last_exchange_warning = Some(Instant::now());
                                    }
                                }
                                Duration::from_millis(if exchange.complete() { 100 } else { 25 })
                            })
                        } else {
                            None
                        };
                        (
                            delay,
                            fees.is_some_and(|fees| {
                                (fees.requires_exchange()
                                    && (holder.plan.consistent_blue..holder.plan.ready_blue).contains(&head.blue_score))
                                    || (head.blue_score == holder.plan.ready_blue && fees.preparation.is_some())
                                    || (fees.panel_close.is_some() && panel_close_due(api, &holder.plan, head.blue_score))
                                    || holder.plan.rounds.iter().enumerate().any(|(i, times)| {
                                        fees.batch_point(i).is_some() && (times[1]..times[2]).contains(&head.daa_score)
                                    })
                            }),
                            fees.filter(|_| collect_material).map(ReadyFees::material_tasks).unwrap_or_default(),
                            None,
                            None,
                        )
                    })).await;
                if bootstrap_delay.is_none() {
                    if let Some(release) = &bootstrap {
                        if let Some(exchange) = release.lock().unwrap().exchange.as_mut() {
                            exchange.cancel();
                        }
                    }
                }
                if let Some(delivery) = delivery {
                    if let Err(e) = delivery.send(&self.manager, instance).await {
                        warn!("[palw-tb1-holder] gateway delivery: {e}");
                    }
                }
                if let Ok(at) = received.try_recv() {
                    material_warning = Some(at);
                }
                if !material_tasks.is_empty() {
                    let service = self.clone();
                    let warnings = warnings.clone();
                    lane.start(async move {
                        let mut last = material_warning;
                        for task in material_tasks {
                            if service.shutdown.listener.is_triggered() { break; }
                            if let Err(e) = service.publish_material(task).await {
                                if last.is_none_or(|at: Instant| at.elapsed() >= Duration::from_secs(30)) {
                                    warn!("[palw-tb1-holder] PANEL material: {e}");
                                    let now = Instant::now();
                                    last = Some(now);
                                    let _ = warnings.try_send(now);
                                }
                            }
                        }
                    });
                }
                if fees_open {
                    lane.drive(async {
                        if let Some(notice) = pending.next(self.flow.hub().has_peers()) {
                            // A new offline submission supersedes old-branch notices.
                            // Reconcile in observation order, never socket completion order.
                            let mut fresh = reconnect::Pending::default();
                            tokio::join!(
                                self.announce_on_connect(&poll_source, notice, &mut pending),
                                self.publish_funded(&poll_source, &mut last_fee_warning, &mut fresh, Some(notice)),
                            );
                            while let Some(next) = fresh.next(true) {
                                pending.remember(next);
                            }
                        } else {
                            self.publish_funded(&poll_source, &mut last_fee_warning, &mut pending, None).await;
                        }
                    }).await;
                }
                let delay = bootstrap_delay.unwrap_or_else(|| successor_exchange::after_transfer(transfer_work));
                if lane.drive(async {
                    // Coalesce successful handshakes and queued C1 receipt
                    // requests. No consensus session is held across a wait.
                    // A failed connection does not signal a faster retry.
                    let ready = async {
                        match &dial_ready {
                            Some(signal) => {
                                signal.notified().await;
                                tokio::time::sleep(Duration::from_millis(25)).await;
                            }
                            None => std::future::pending::<()>().await,
                        }
                    };
                    tokio::select! {
                        _ = self.shutdown.listener.clone() => true,
                        _ = tokio::time::sleep(delay) => false,
                        _ = ready => false,
                    }
                }).await { break; }
            }
            if let Worker::Successor(exchange) = &mut self.holder.lock().unwrap().worker {
                exchange.cancel_sessions();
            }
            if let Some(release) = bootstrap {
                if let Some(exchange) = release.lock().unwrap().exchange.as_mut() {
                    exchange.cancel();
                }
            }
            lane.drain().await;
            if let Some(task) = evaluation_task {
                task.await.map_err(|error| kaspa_core::task::service::AsyncServiceError::Service(format!("QF1 evaluation failed: {error}")))?;
            }
            if let Some(task) = gc_task {
                task.await.map_err(|error| kaspa_core::task::service::AsyncServiceError::Service(format!("managed archive task failed: {error}")))?;
            }
            Ok(())
        })
    }

    // Archive copying/deletion must not hold the normal signer worker mutex.
    // It is a bounded sibling task in the same ordinary resident service.
    async fn run_managed_gc(&self) {
        let Some(controller) = &self.managed_gc else { return };
        loop {
            let instance = self.manager.consensus();
            let session = tokio::select! { _=self.shutdown.listener.clone()=>break, s=instance.session()=>s };
            let controller = controller.clone();
            session
                .spawn_blocking(move |native| {
                    if !native.is_consensus_in_transitional_ibd_state() {
                        controller.lock().unwrap().poll(native);
                    }
                })
                .await;
            tokio::select! { _=self.shutdown.listener.clone()=>break, _=tokio::time::sleep(Duration::from_secs(1))=>() }
        }
    }

    async fn publish_material(&self, task: MaterialTask) -> io::Result<()> {
        let instance = self.manager.consensus();
        let session = instance.session().await;
        let holder = self.holder.clone();
        let config = self.config.clone();
        let flow = self.flow.clone();
        let manager = self.manager.clone();
        let material_instance = session.weak_consensus_api_v1();
        let prepared = session
            .clone()
            .spawn_blocking(move |api| {
                let mut h = holder.lock().unwrap();
                let Some((fees, _)) = h.worker.material_state() else { return Ok(None) };
                let tip = api.get_sink();
                let (status, stable) = api.pruning_import_status().map_err(io::Error::other)?;
                if holder_panel_policy_at(&config.params, api.get_header(tip).map_err(io::Error::other)?.daa_score).is_none()
                    || !stable
                    || status.active.is_some()
                    || status.utxos_started
                    || status.utxos_imported
                    || api.is_consensus_in_transitional_ibd_state()
                {
                    return Ok(None);
                }
                fees.bind_material_view(material_instance.clone(), status.epoch);
                if matches!(task, MaterialTask::Request) {
                    fees.observe_verdicts(api, tip)?;
                }
                let Some(points) = fees.task_points(tip, task) else { return Ok(None) };
                if points.iter().all(|point| flow.mining_manager().outpoint_is_spent_in_mempool(point)) {
                    return Ok(None);
                }
                let public = if matches!(task, MaterialTask::Request) {
                    fees.take_public_read()
                } else {
                    None
                };
                let generation = if public.is_some() || matches!(task, MaterialTask::EvaluationApproval) {
                    api.palw_producer_read_generation_v1()
                } else {
                    None
                };
                let daa = api.get_virtual_daa_score();
                let current = || {
                    manager.is_current_consensus_v1(api)
                        && !api.is_consensus_in_transitional_ibd_state()
                        && api.get_sink() == tip && api.get_virtual_daa_score() == daa
                        && generation.is_some() && api.palw_producer_read_generation_v1() == generation
                        && api.pruning_import_status().is_ok_and(|(s, stable)| {
                            stable && s.epoch == status.epoch && s.active.is_none() && !s.utxos_started && !s.utxos_imported
                        })
                };
                // Only the request lane owns this public scan. Never carry
                // the payer, private seat, or signing journal outside the lock.
                let (mut h, read) = if let Some(mut read) = public {
                    drop(h);
                    let selected = if current() {
                        read.select(api, &config, tip, &current)
                    } else {
                        Ok(None)
                    };
                    let mut h = holder.lock().unwrap();
                    let (fees, _) = h.worker.material_state().ok_or(io::ErrorKind::InvalidData)?;
                    let fresh = current();
                    fees.restore_public_read(read, fresh)?;
                    if !fresh { return Ok(None); }
                    let Some(selected) = selected? else { return Ok(None) };
                    if !selected.still_funded(api)? || !current() { return Ok(None); }
                    (h, Some(selected))
                } else {
                    (h, None)
                };
                let Some((fees, evaluation)) = h.worker.material_state() else { return Ok(None) };
                let pair = match task {
                    MaterialTask::Request => match read {
                        Some(selected) => fees.fund_material(api, &config, tip, selected, &current)?,
                        None => fees.material_pair(api, &config, tip)?,
                    },
                    MaterialTask::EvaluationApproval => {
                        let Some(service) = evaluation else { return Ok(None) };
                        if generation.is_none() { return Err(io::ErrorKind::WouldBlock.into()); }
                        fees.approval_pair(api, &config, tip, service, &material_instance, status.epoch)?
                    }
                    MaterialTask::Answer(i) => fees.answer_pair(i, api, &config, tip)?,
                };
                let Some(pair) = pair else { return Ok(None) };
                if api.get_sink() != tip || !api.pruning_import_status().is_ok_and(|(s, stable)| {
                    stable && s.epoch == status.epoch && s.active.is_none() && !s.utxos_started && !s.utxos_imported
                }) || api.is_consensus_in_transitional_ibd_state() {
                    return Ok(None);
                }
                if generation.is_some() && !current() {
                    return Ok(None);
                }
                // Journal the pair once on the blocking worker before any socket exposure.
                match fees.reserve_funded_send(&[&pair[0], &pair[1]], kaspa_core::time::unix_now(), tip)? {
                    successor_exchange::SendPermit::Ready => Ok(Some((tip, status.epoch, generation, pair))),
                    successor_exchange::SendPermit::Backoff => Ok(None),
                    successor_exchange::SendPermit::Exhausted => Err(io::Error::other("RetryBudgetExhausted: material duty retained")),
                }
            })
            .await?;
        let Some((tip, epoch, generation, pair)) = prepared else { return Ok(()) };
        // The flow checks selected tip/import again after the durable send reservation.
        crate::gc2_bootstrap::require_local_issuer()?;
        self.flow.submit_qf1_material_pair_in_view(&session, tip, epoch, generation, pair).await
    }

    async fn announce_on_connect(&self, source: &reconnect::PollSource, notice: reconnect::Notice, pending: &mut reconnect::Pending) {
        use kaspa_mining::model::tx_query::TransactionQuery;
        use successor_exchange::SendPermit;
        let instance = self.manager.consensus();
        let session = instance.session().await;
        if !source.ptr_eq(&session.weak_consensus_api_v1()) { return; }
        let current = || session.with_consensus_api_v1(|api| notice.current(api) && self.manager.is_current_consensus_v1(api));
        if !current() { return; }
        let Some(row) = self.flow.mining_manager().clone().get_transaction(notice.id, TransactionQuery::TransactionsOnly).await
            else { return };
        if !notice.matches(row.tx.as_ref()) || !current() { return; }
        if !self.flow.hub().has_peers() {
            pending.remember(notice);
            return;
        }
        let send_daa = session.with_consensus_api_v1(|api| api.get_virtual_daa_score());
        let start = match successor_exchange::StartDispatch::read(&session, notice.tip, notice.epoch, send_daa, &row.tx.payload).await {
            Ok(Some(start)) => start,
            Ok(None) => return,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && current() => return pending.remember(notice),
            Err(e) => {
                warn!("[palw-tb1-holder] reconnect epoch start: {e}");
                return;
            }
        };
        let permit = {
            let Ok(holder) = self.holder.try_lock() else {
                return pending.remember(notice);
            };
            if !current() { return; }
            match &holder.worker {
                Worker::Successor(exchange) => session.with_consensus_api_v1(|api| {
                    exchange.reserve_funded_send(api, &self.config, row.tx.as_ref(), kaspa_core::time::unix_now(), send_daa, notice.tip, notice.epoch, &start)
                }),
                Worker::KeyRelay(relay) if self.flow.is_consensus_participation_allowed() =>
                    relay.reserve(row.tx.as_ref(), kaspa_core::time::unix_now(), send_daa, notice.tip),
                _ => return,
            }
        };
        match permit {
            Ok(SendPermit::Ready) => (),
            Ok(SendPermit::Backoff) => return pending.remember(notice),
            Ok(SendPermit::Exhausted) => return,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && current() => return pending.remember(notice),
            Err(e) => {
                warn!("[palw-tb1-holder] reconnect send journal: {e}");
                return;
            }
        }
        // Re-read after the journal sync. An inventory announcement cannot
        // reinsert, sign or fund a transaction dropped from the live pool.
        let Some(still) = self.flow.mining_manager().clone().get_transaction(notice.id, TransactionQuery::TransactionsOnly).await
            else { return };
        if !notice.matches(still.tx.as_ref()) || !current() { return; }
        if !self.flow.hub().has_peers() {
            pending.remember(notice);
            return;
        }
        if current() && session.with_consensus_api_v1(|api| {
            start.check(api, notice.tip, notice.epoch, send_daa, &still.tx.payload).is_ok()
        }) {
            self.flow.broadcast_transactions([notice.id], true).await;
        }
    }

    async fn publish_funded(
        &self, source: &reconnect::PollSource, last_warning: &mut Option<Instant>, pending: &mut reconnect::Pending, announcing: Option<reconnect::Notice>,
    ) {
        let mut warn_pending = |reason: std::fmt::Arguments<'_>| {
            if last_warning.is_none_or(|at| at.elapsed() >= Duration::from_secs(30)) {
                warn!("[palw-tb1-holder] publication: {reason}");
                *last_warning = Some(Instant::now());
            }
        };
        if matches!(&self.holder.lock().unwrap().worker, Worker::Successor(_) | Worker::KeyRelay(_)) {
            let instance = self.manager.consensus();
            let session = instance.session().await;
            // A poll's open duties and volatile routes cannot be transferred to
            // another database, even when the selected scores match.
            if !source.ptr_eq(&session.weak_consensus_api_v1()) { return; }
            let manager = self.manager.clone();
            let holder = self.holder.clone();
            let config = self.config.clone();
            let flow = self.flow.clone();
            let managed_gc = self.managed_gc.clone();
            let prepared = session
                .clone()
                .spawn_blocking(move |api| {
                    let mut holder = holder.lock().unwrap();
                    if !manager.is_current_consensus_v1(api) { return Ok(None); }
                    if let Worker::KeyRelay(relay) = &mut holder.worker {
                        if !flow.is_consensus_participation_allowed() { return Ok(None); }
                        return relay.prepare(api, &config, flow.hub().has_peers(),
                            |point| flow.mining_manager().outpoint_is_spent_in_mempool(&point),
                            |point| flow.mining_manager().accepted_spend_in_mempool(&point)
                                .map_err(|_| io::Error::other("KEY pool spend index is inconsistent")),
                        );
                    }
                    let Worker::Successor(exchange) = &mut holder.worker else { return Ok(None) };
                    if api.is_consensus_in_transitional_ibd_state() {
                        return Ok(None);
                    }
                    // Funding runs in a different session from the poll that observed admission.
                    // A busy controller may still drain signed obligations.
                    let admission = managed_gc.as_ref().and_then(|gc| {
                        gc.try_lock().ok().map(|gc| gc.admission_available())
                    }).unwrap_or(false);
                    exchange.set_new_payload_admission(admission);
                    let generation = api.palw_producer_read_generation_v1();
                    let Some((tip, epoch, tx)) = exchange.funded(api, &config, |point, saved| match saved {
                        Some(tx) => flow.mining_manager().conflicts_with_saved_spend(&point, tx),
                        None => flow.mining_manager().outpoint_is_spent_in_mempool(&point),
                    })? else { return Ok(None) };
                    if announcing.is_some_and(|n| n.id == tx.id() && n.current(api)) {
                        return Ok(None);
                    }
                    let clock = exchange.funded_guard(&tx, generation, &config)?;
                    clock.check(api)?;
                    Ok::<_, io::Error>(Some((tip, epoch, tx, clock, generation)))
                })
                .await;
            match prepared {
                Ok(Some((tip, epoch, tx, clock, generation))) => {
                    let tx = if tx.payload.starts_with(kaspa_consensus_core::palw_gc2::certificate::MAGIC) {
                        let config = self.config.clone();
                        match session
                            .clone()
                            .spawn_blocking(move |api| {
                                successor_exchange::c1_payment_needed(api, &config.params, tip, epoch, &tx.payload)
                                    .map(|needed| needed.then_some(tx))
                            })
                            .await
                        {
                            Ok(Some(tx)) => tx,
                            Ok(None) => return,
                            Err(e) => {
                                warn_pending(format_args!("C1 publication receipt unavailable: {e}"));
                                return;
                            }
                        }
                    } else {
                        tx
                    };
                    if session.with_consensus_api_v1(|api| {
                        self.manager.is_current_consensus_v1(api) && !api.is_consensus_in_transitional_ibd_state()
                            && api.get_sink() == tip && clock.check(api).is_ok()
                            && api.pruning_import_status().is_ok_and(|(s, stable)| {
                                stable && s.active.is_none() && !s.utxos_started && !s.utxos_imported && s.epoch == epoch
                            })
                    }) {
                        let send_daa = session.with_consensus_api_v1(|api| api.get_virtual_daa_score());
                        let start = match successor_exchange::StartDispatch::read(&session, tip, epoch, send_daa, &tx.payload).await {
                            Ok(Some(start)) => start,
                            Ok(None) => return,
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return,
                            Err(e) => {
                                warn_pending(format_args!("funded epoch start: {e}"));
                                return;
                            }
                        };
                        let (permit, relay_submission) = {
                            let holder = self.holder.lock().unwrap();
                            if !session.with_consensus_api_v1(|api| {
                                self.manager.is_current_consensus_v1(api) && clock.check(api).is_ok()
                            }) { return; }
                            match &holder.worker {
                                Worker::Successor(exchange) => (session.with_consensus_api_v1(|api| {
                                    exchange.reserve_funded_send(api, &self.config, &tx, kaspa_core::time::unix_now(), send_daa, tip, epoch, &start)
                                }), false),
                                Worker::KeyRelay(relay) if self.flow.hub().has_peers() && self.flow.is_consensus_participation_allowed() => {
                                    let [input] = tx.inputs.as_slice() else { return };
                                    if self.flow.mining_manager().outpoint_is_spent_in_mempool(&input.previous_outpoint) { return; }
                                    (relay.reserve(&tx, kaspa_core::time::unix_now(), send_daa, tip), true)
                                }
                                _ => return,
                            }
                        };
                        match permit {
                            Ok(successor_exchange::SendPermit::Ready) => (),
                            Ok(successor_exchange::SendPermit::Backoff) => return,
                            Ok(successor_exchange::SendPermit::Exhausted) => {
                                warn_pending(format_args!("RetryBudgetExhausted: funded duty retained for receipt reconciliation"));
                                return;
                            }
                            Err(error) => {
                                warn_pending(format_args!("funded duty send journal: {error}"));
                                return;
                            }
                        }
                        // Journal fsync can span a selected/import transition.
                        if !session.with_consensus_api_v1(|api| {
                            self.manager.is_current_consensus_v1(api) && !api.is_consensus_in_transitional_ibd_state()
                                && api.get_sink() == tip && clock.check(api).is_ok()
                                && api.pruning_import_status().is_ok_and(|(s, stable)| {
                                    stable && s.active.is_none() && !s.utxos_started && !s.utxos_imported && s.epoch == epoch
                                })
                        }) {
                            return;
                        }
                        // Observation must never block dispatch or alter a send permit.
                        if log::log_enabled!(target: "kaspad::palw_tb1_holder::successor_timing", log::Level::Debug) {
                            if let Ok(mut holder) = self.holder.try_lock() {
                                if let Worker::Successor(exchange) = &mut holder.worker {
                                    exchange.observe_submit(&tx.payload, epoch);
                                }
                            } else {
                                log::debug!(target: "kaspad::palw_tb1_holder::successor_timing",
                                    "palw-holder-sample-v1 metric=holder_submit_observation_missed_count value=1");
                            }
                        }
                        let notice = generation.map(|g| reconnect::Notice::new(&tx, tip, epoch, g));
                        let offline = !self.flow.hub().has_peers();
                        let guard = if relay_submission {
                            let Some(snapshot) = notice else { return };
                            Some(self.relay_guard(tx.clone(), snapshot))
                        } else {
                            let manager = self.manager.clone();
                            start.submission_guard(move |api| manager.is_current_consensus_v1(api))
                        };
                        if !session.with_consensus_api_v1(|api| {
                            self.manager.is_current_consensus_v1(api) && clock.check(api).is_ok()
                                && start.check(api, tip, epoch, send_daa, &tx.payload).is_ok()
                        }) { return; }
                        let key_event = kaspa_consensus_core::palw_tb1::common_role::funded::elected_key_hint(&tx)
                            .map(|key| (key.assignment, key.seat, tx.id()));
                        let submit = async {
                            if let Some(guard) = guard {
                                self.flow.submit_rpc_transaction_guarded(
                                    &session, tx, kaspa_mining::mempool::tx::RbfPolicy::Forbidden, guard,
                                ).await.map(|_| ())
                            } else {
                                self.flow.submit_rpc_transaction(&session, tx, kaspa_mining::mempool::tx::Orphan::Forbidden).await
                            }
                        };
                        if crate::gc2_bootstrap::require_local_issuer().is_err() { return; }
                        match tokio::time::timeout(Duration::from_secs(2), submit).await {
                            Ok(Ok(())) => {
                                if let Some((assignment, seat, id)) = key_event {
                                    kaspa_core::info!("[palw-tb1-holder] KEY assignment={assignment} seat={seat} state=LocalSubmissionAccepted tx={id} tip={tip} relay={relay_submission} offline={offline}");
                                }
                            }
                            Ok(Err(e)) => warn_pending(format_args!("funded common duty relay: {e}")),
                            Err(_) => warn_pending(format_args!("funded common duty relay timed out")),
                        }
                        if (offline || !self.flow.hub().has_peers()) && let Some(notice) = notice {
                            pending.remember(notice);
                        }
                    }
                }
                Ok(None) => (),
                Err(e) => warn_pending(format_args!("common duty fee preparation: {e}")),
            }
            return;
        }
        #[derive(Clone, Copy)]
        enum Duty {
            Ready(usize, usize),
            Preparation,
            Batch(usize),
            Certificate(usize),
            PanelClose,
        }
        let ready_rows = (0..2).flat_map(|round| (0..4).map(move |dealer| Duty::Ready(round, dealer)));
        for row in ready_rows.chain([
            Duty::Preparation,
            Duty::Batch(0),
            Duty::Batch(1),
            Duty::Certificate(0),
            Duty::Certificate(1),
            Duty::PanelClose,
        ]) {
            let instance = self.manager.consensus();
            let session = instance.unguarded_session();
            let holder = self.holder.clone();
            let config = self.config.clone();
            let flow = self.flow.clone();
            let prepared = session
                .clone()
                .spawn_blocking(move |api| {
                    let mut h = holder.lock().unwrap();
                    let Worker::Bootstrap { release, fees } = &mut h.worker else { return Ok(None) };
                    let mut state = release.lock().unwrap();
                    let Holder { plan, duties, storage, outbox, .. } = &mut *state;
                    let Some(fees) = fees else { return Ok(None) };
                    let tip = api.get_sink();
                    let (status, stable) = api.pruning_import_status().map_err(io::Error::other)?;
                    if holder_plan_at(&config.params, api.get_header(tip).map_err(io::Error::other)?.daa_score).is_none()
                        || !stable
                        || status.active.is_some()
                        || status.utxos_started
                        || status.utxos_imported
                        || api.is_consensus_in_transitional_ibd_state()
                    {
                        return Ok(None);
                    }
                    let point = match row {
                        Duty::Ready(round, dealer) => fees.point(round, dealer),
                        Duty::Batch(round) => fees.batch_point(round),
                        Duty::Certificate(round) => fees.certificate_point(round),
                        Duty::PanelClose => fees.panel_close.as_ref().map(|panel| panel.point),
                        Duty::Preparation => fees.preparation.map(|(point, _)| point),
                    };
                    let Some(point) = point else { return Ok(None) };
                    if flow.mining_manager().outpoint_is_spent_in_mempool(&point) {
                        return Ok(None);
                    }
                    let tx = match row {
                        Duty::Ready(round, dealer) => fees
                            .transaction(api, &config, plan, round, dealer, &mut duties[round], storage, outbox)?
                            .map(|tx| (tx, None)),
                        Duty::Batch(round) => fees.batch_transaction(api, &config, round, &mut duties[round])?.map(|tx| (tx, None)),
                        Duty::Certificate(round) => {
                            fees.certificate_transaction(api, &config, round, tip, &mut duties[round])?.map(|tx| (tx, None))
                        }
                        Duty::PanelClose => {
                            fees.panel_close_transaction(api, &config, plan, tip, &mut duties[0])?.map(|tx| (tx, None))
                        }
                        Duty::Preparation => {
                            fees.preparation_transaction(api, &config, plan, tip)?.map(|(tx, marker)| (tx, Some(marker)))
                        }
                    };
                    Ok::<_, io::Error>(tx.map(|tx| (tip, status.epoch, tx)))
                })
                .await;
            let (tip, epoch, (tx, marker)) = match prepared {
                Ok(Some(v)) => v,
                Ok(None) => continue,
                Err(e) => {
                    warn_pending(format_args!("fee preparation: {e}"));
                    continue;
                }
            };
            if !session.with_consensus_api_v1(|api| {
                api.get_sink() == tip
                    && api.pruning_import_status().is_ok_and(|(s, stable)| {
                        stable && s.active.is_none() && !s.utxos_started && !s.utxos_imported && s.epoch == epoch
                    })
            }) {
                continue;
            }
            match self.holder.lock().unwrap().reserve_legacy_send(tip, &[&tx]) {
                Ok(successor_exchange::SendPermit::Ready) => (),
                Ok(successor_exchange::SendPermit::Backoff) => continue,
                Ok(successor_exchange::SendPermit::Exhausted) => {
                    warn_pending(format_args!("RetryBudgetExhausted: original funded duty retained"));
                    continue;
                }
                Err(error) => {
                    warn_pending(format_args!("funded send journal: {error}"));
                    continue;
                }
            }
            if !session.with_consensus_api_v1(|api| {
                !api.is_consensus_in_transitional_ibd_state()
                    && api.get_sink() == tip
                    && api.pruning_import_status().is_ok_and(|(s, stable)| {
                        stable && s.active.is_none() && !s.utxos_started && !s.utxos_imported && s.epoch == epoch
                    })
            }) {
                continue;
            }
            if crate::gc2_bootstrap::require_local_issuer().is_err() { return; }
            let id = tx.id();
            match tokio::time::timeout(
                Duration::from_secs(2),
                self.flow.submit_rpc_transaction(&session, tx, kaspa_mining::mempool::tx::Orphan::Forbidden),
            )
            .await
            {
                Ok(Ok(())) => {
                    if let Some(marker) = marker {
                        kaspa_core::info!("[palw-tb1-holder] submitted preparation {id} parent {tip} commitment {marker}");
                    }
                }
                Ok(Err(e)) => warn_pending(format_args!("relay pending: {e}")),
                Err(_) => warn_pending(format_args!("relay timed out")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::network::{NetworkId, NetworkType};
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn unarmed_genesis_refuses_worker_before_opening_keys() {
        let mut params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        params.palw_full_protocol_v1 = None;
        let directory = tempfile::tempdir().unwrap();
        let error = Holder::open(&params, directory.path()).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[test]
    fn shipped_plan_is_bound_to_public_genesis_and_activation() {
        use kaspa_consensus_core::config::params::PALW_T12_FULL_PROTOCOL_FENCE_DAA_V1 as AT;
        let mut params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        assert_eq!(holder_plan_at(&params, AT - 1), None);
        assert_eq!(holder_plan_at(&params, AT), Some(Params::palw_t12_public_tb1_plan_id_v1()));
        assert_eq!(holder_panel_policy_at(&params, AT), Some(Params::palw_t12_public_panel_policy_id_v1()));
        let dir = tempfile::tempdir().unwrap();
        let plan = Tb1BootstrapPlan {
            isolation: params.genesis.hash,
            holder_keys: [[0; 2592]; 4],
            exchange_blue: 1,
            complaint_blue: 2,
            reveal_blue: 3,
            consistent_blue: 4,
            ready_blue: 5,
            rounds: [[7, 9, 10], [11, 12, 13]],
        };
        std::fs::write(dir.path().join("plan.borsh"), borsh::to_vec(&plan).unwrap()).unwrap();
        assert_eq!(Holder::open(&params, dir.path()).err().unwrap().kind(), io::ErrorKind::InvalidData);
        assert_eq!(enroll_tb1_holder(&params, dir.path()).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        params.genesis = kaspa_consensus_core::config::genesis::SIMNET_GENESIS;
        assert_eq!(holder_plan_at(&params, AT), None);
        assert_eq!(holder_panel_policy_at(&params, AT), None);
    }

    #[test]
    fn configured_holder_reopens_both_enrollments_for_the_pinned_genesis() {
        use kaspa_consensus_core::{
            Hash64,
            config::params::{ForkActivation, PALW_T12_G14_MODEL_TIER_ENTRY},
            palw_attempt_v2::palw_network_domain_v2_for,
            palw_g14_gates_v1::palw_private_moe2_tb1_genesis,
        };
        use misaka_palw_remote::tb1_exposure::Tb1ExposureJournal;
        let salt = kaspa_consensus_core::config::drill::PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
        let mut params = kaspa_consensus_core::config::params::palw_t12_drill_params_v1(&salt);
        params.palw_model_market = Some(ForkActivation::new(1));
        (PALW_T12_G14_MODEL_TIER_ENTRY.set)(&mut params, Some(ForkActivation::new(1)));
        let keys = [1, 2, 3, 4].map(|i| ml_dsa_87::generate_key_pair([i; 32]));
        let mut plan = Tb1BootstrapPlan {
            isolation: Hash64::from_u64_word(64),
            holder_keys: keys.each_ref().map(|k| k.verification_key.as_slice().try_into().unwrap()),
            exchange_blue: 1,
            complaint_blue: 3,
            reveal_blue: 4,
            consistent_blue: 6,
            ready_blue: 13,
            rounds: [[17, 25, 48], [64, 78, 120]],
        };
        params.genesis = palw_private_moe2_tb1_genesis(&params.genesis, plan.id()).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let args = crate::args::Args::parse(["kaspad".to_string(), format!("--palw-tb1-holder-dir={}", root.display())]).unwrap();
        let dir = Path::new(args.palw_tb1_holder_dir.as_ref().unwrap());
        std::fs::create_dir(dir.join("custody")).unwrap();
        std::fs::create_dir(dir.join("outbox")).unwrap();
        for (name, bytes) in [("signing.seed", [1; 32]), ("storage.key", [56; 32])] {
            std::fs::write(dir.join(name), bytes).unwrap();
            std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        std::fs::write(dir.join("plan.borsh"), borsh::to_vec(&plan).unwrap()).unwrap();
        assert_eq!(Holder::open(&params, dir).err().unwrap().kind(), io::ErrorKind::NotFound);
        let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        for round in plan.rounds(domain.as_bytes()).unwrap() {
            Tb1ExposureJournal::provision(&dir.join("custody"), &round.id(), &keys[0].verification_key, 0).unwrap();
        }
        let active = Holder::open(&params, dir).unwrap();
        assert_eq!(Holder::open(&params, dir).err().unwrap().kind(), io::ErrorKind::WouldBlock);
        drop(active);
        drop(Holder::open(&params, dir).unwrap());
        plan.ready_blue += 1;
        std::fs::write(dir.join("plan.borsh"), borsh::to_vec(&plan).unwrap()).unwrap();
        assert_eq!(Holder::open(&params, dir).err().unwrap().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn material_source_requires_matching_panel_genesis_and_exclusive_funding_role() {
        use kaspa_consensus_core::{
            Hash64,
            config::params::{ForkActivation, PALW_T12_G14_MODEL_TIER_ENTRY},
            palw_g14_gates_v1::palw_private_moe2_tb1_panel_genesis,
        };
        let salt = kaspa_consensus_core::config::drill::PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
        let mut params = kaspa_consensus_core::config::params::palw_t12_drill_params_v1(&salt);
        params.palw_model_market = Some(ForkActivation::new(1));
        (PALW_T12_G14_MODEL_TIER_ENTRY.set)(&mut params, Some(ForkActivation::new(1)));
        let id = Hash64::from_u64_word;
        let mut no_panel = params.clone();
        no_panel.genesis = kaspa_consensus_core::palw_g14_gates_v1::palw_private_moe2_tb1_genesis(&params.genesis, id(14)).unwrap();
        params.genesis = palw_private_moe2_tb1_panel_genesis(&params.genesis, id(14), id(15)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("ready-fee.seed");
        std::fs::write(&key, [9; 32]).unwrap();
        std::fs::set_permissions(key, std::fs::Permissions::from_mode(0o600)).unwrap();
        let mut spec = serde_json::json!({"maximum_fee_sompi":1000,"outpoints":[[null,null,null,null],[null,null,null,null]],
            "panel_answers":[{"original":id(1),"actor":id(2),"outpoints":[format!("{}:0",id(3)),format!("{}:0",id(4))]}]});
        let open = |spec: &serde_json::Value| {
            std::fs::write(dir.path().join("ready-fees.json"), serde_json::to_vec(spec).unwrap()).unwrap();
            ConfiguredHolder::open(&params, dir.path())
        };
        assert_eq!(open(&spec).err().unwrap().kind(), io::ErrorKind::NotFound);
        spec["material_only_genesis"] = serde_json::json!(id(22));
        assert_eq!(open(&spec).err().unwrap().kind(), io::ErrorKind::InvalidInput);
        spec["material_only_genesis"] = serde_json::json!(params.genesis.hash);
        let active = open(&spec).unwrap();
        assert!(matches!(active.worker, Worker::Material { .. }));
        assert_eq!(open(&spec).err().unwrap().kind(), io::ErrorKind::WouldBlock);
        drop(active);
        drop(open(&spec).unwrap());
        spec["material_only_genesis"] = serde_json::json!(no_panel.genesis.hash);
        std::fs::write(dir.path().join("ready-fees.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
        assert_eq!(ConfiguredHolder::open(&no_panel, dir.path()).err().unwrap().kind(), io::ErrorKind::InvalidInput);
        spec["material_only_genesis"] = serde_json::json!(params.genesis.hash);
        spec["outpoints"][0][0] = format!("{}:0", id(5)).into();
        assert_eq!(open(&spec).err().unwrap().kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn service_lease_is_exclusive_without_blocking_custody_provisioning() {
        let directory = tempfile::tempdir().unwrap();
        let lease = ConfiguredHolder::lease_directory(directory.path()).unwrap();
        assert_eq!(ConfiguredHolder::lease_directory(directory.path()).err().unwrap().kind(), io::ErrorKind::WouldBlock);
        // VSS provisioning already locks this inode briefly. The long-lived
        // service lock must not deadlock its own ordinary preparation call.
        let provisioning = std::fs::File::open(directory.path()).unwrap();
        misaka_palw_remote::monetary_material::try_exclusive_lease(&provisioning).unwrap();
        drop(provisioning);
        drop(lease);
        drop(ConfiguredHolder::lease_directory(directory.path()).unwrap());
    }

    #[test]
    fn holder_loads_only_private_fixed_width_key_files() {
        let directory = tempfile::tempdir().unwrap();
        let key = directory.path().join("key");
        let link = directory.path().join("linked-key");
        std::fs::write(&key, [7; 32]).unwrap();
        let permissions = |mode| std::fs::set_permissions(&key, std::fs::Permissions::from_mode(mode)).unwrap();
        permissions(0o600);
        assert_eq!(read_key(&key).unwrap(), [7; 32]);
        symlink(&key, &link).unwrap();
        assert!(read_key(&link).is_err());
        permissions(0o644);
        assert!(read_key(&key).is_err());
        permissions(0o600);
        std::fs::write(&key, [7; 31]).unwrap();
        assert!(read_key(&key).is_err());
    }
}
