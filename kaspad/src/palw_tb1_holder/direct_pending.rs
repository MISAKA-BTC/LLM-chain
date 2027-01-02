//! The lease authority includes a selected block which does not exist at
//! Genesis. Keep the custody lease while waiting for the first complete,
//! normally signed fee plan. Nothing in the declaration permits a payment.
use super::{
    HolderService, Worker, fee_scope, managed_gc, resident_preflight,
    successor_exchange::{Exchange, funding::bounded_packet, retain_once},
};
use kaspa_consensus_core::{Hash64, config::params::Params, palw_tb1::common_keys::channel_commitment};
use kaspa_core::task::service::AsyncServiceError;
use misaka_palw_remote::tb1_exposure::resident_authority::{
    CYCLE_LEASE_ID_DOMAIN, MinimalCollectorSettingsV2, SignedCycleLeasePolicyV1, SignedCycleWorkerPolicyV1, SignedReviewRandomnessV2,
    WORKER_POLICY_DOMAIN, authority_id,
    legacy::{AutonomousOperationPolicyV1, CommonFeePlanV1, SignedAutonomousOperationPolicyV1, SignedMinimalPaymentPolicyV2},
};
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const DECLARED: &str = "direct-holder-v1.json";
const READY: &str = "direct-holder-ready-v1";
const MOUNTED: &str = "direct-holder-installed-v1";
const PACKETS: [&str; 4] = [
    "fast-cycle-resident.packet",
    "minimal-randomness-resident-v2.packet",
    "resident-job-v2.packet",
    "resident-cycle-lease-v1.packet",
];

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    version: u16,
    seat: usize,
    policy: AutonomousOperationPolicyV1,
}

pub(super) struct Waiting {
    pub(super) carriage: Option<super::carriage_signing::Session>,
    root: PathBuf,
    pin: [u8; 64],
    sources: Vec<kaspa_consensus_core::tx::TransactionOutpoint>,
    reservation: Option<fee_scope::Lease>,
    launch: Option<Box<crate::args::Args>>,
}

impl super::ConfiguredHolder {
    pub(crate) fn with_launch_services(mut self, args: &crate::args::Args) -> Self {
        if let Worker::WaitingDirect(wait) = &mut self.worker {
            wait.launch = Some(Box::new(resident_preflight::launch_services(args)));
        }
        self
    }
}

pub(super) fn carriage_seat(root: &Path, pin: Option<[u8; 64]>) -> io::Result<usize> {
    let raw = bounded_packet(&root.join(DECLARED), 1 << 20)?.ok_or(io::ErrorKind::NotFound)?;
    let decl: Declaration = serde_json::from_slice(&raw)?;
    let pin = match pin {
        Some(pin) => pin,
        None => bounded_packet(&root.join(MOUNTED), 64)?.ok_or(io::ErrorKind::NotFound)?.try_into().map_err(|_| io::ErrorKind::InvalidData)?,
    };
    check(decl.seat < 4 && pin == *blake2b_simd::blake2b(&raw).as_array())?;
    Ok(decl.seat)
}

impl Waiting {
    pub(super) fn carriage_identity(&self) -> io::Result<(&Path, usize)> {
        check(self.reservation.is_some() && self.launch.is_some())?;
        Ok((&self.root, carriage_seat(&self.root, Some(self.pin))?))
    }

    pub(super) fn reserve(mut self, params: &Params) -> io::Result<Self> {
        self.reservation = Some(fee_scope::Lease::ordinary(params.genesis.hash, self.sources.iter().copied())?);
        Ok(self)
    }
}

fn check(ok: bool) -> io::Result<()> {
    if ok { Ok(()) } else { Err(io::Error::other("different direct Holder scope or incomplete authority")) }
}

fn record<T: serde::de::DeserializeOwned>(root: &Path, name: &str, size: usize) -> io::Result<T> {
    let raw = bounded_packet(&root.join(name), size)?.ok_or_else(|| io::Error::other("missing direct Holder record"))?;
    Ok(serde_json::from_slice(&raw)?)
}

// All service tokens are entries of the SAME signed fee plan. Adding
// purposes never increases the operation budget or creates new inputs.
fn fee_scope_matches(
    plan: &CommonFeePlanV1,
    worker: Hash64,
    lease: Hash64,
    collector: Option<Hash64>,
    publication: Option<Hash64>,
) -> bool {
    let expected = PACKETS
        .into_iter()
        .map(|name| (name, if name == PACKETS[3] { lease } else { worker }))
        .chain(
            collector.into_iter().flat_map(|id| [("minimal-review-resident-v2.packet", id), ("minimal-miner-resident-v2.packet", id)]),
        )
        .chain(publication.map(|id| ("resident-mining-group-v2.packet", id)));
    plan.entries.iter().all(|e| e.outpoint == "ordinary-policy")
        && plan.entries.iter().map(|e| (e.packet.as_str(), e.assignment)).eq(expected)
}

fn collector_scope(root: &Path, params: &Params, terms: &AutonomousOperationPolicyV1) -> io::Result<Option<Hash64>> {
    const PAYMENTS: &str = "autonomous-minimal-review-payments-v2.json";
    let Some(raw) = bounded_packet(&root.join("minimal-review-collector-v2.json"), 4096)? else {
        check(!root.join(PAYMENTS).try_exists()?)?;
        return Ok(None);
    };
    let collector: MinimalCollectorSettingsV2 = serde_json::from_slice(&raw)?;
    // The collector may only relay to its own approved payment policy.
    // Fees::open checks the separate payment signature and restores debits.
    let payment: SignedMinimalPaymentPolicyV2 = record(root, PAYMENTS, 1 << 20)?;
    payment.terms.params(params)?;
    check(
        collector.genesis == terms.genesis
            && collector.profile == payment.terms.profile
            && payment.terms.payer == terms.payer
            && payment.terms.fee_plan == terms.fee_plan,
    )?;
    collector.configuration_id(params.consensus_params_id(), params.consensus_schedule_id()).map(Some)
}

// This inventory check is additional to the native signature/domain and
// selected-state checks in Exchange::preflight, open and the individual lanes.
fn complete(root: &Path, params: &Params, mut declaration: Declaration, endpoint: Hash64, ready: &[u8]) -> io::Result<()> {
    let worker: SignedCycleWorkerPolicyV1 = record(root, "fast-cycle-worker-policy-v1.json", 65536)?;
    let cycle: SignedCycleLeasePolicyV1 = record(root, "resident-cycle-lease-policy-v1.json", 65536)?;
    let review: SignedReviewRandomnessV2 = record(root, "fast-review-randomness-policy-v2.json", 16384)?;
    let plan: CommonFeePlanV1 = record(root, "common-fees.json", 1 << 20)?;
    let operation: SignedAutonomousOperationPolicyV1 = record(root, "autonomous-operation-policy-v1.json", 1 << 20)?;
    let mut key = [0u8; 2592];
    check(worker.verification_key_hex.len() == 2 * key.len())?;
    faster_hex::hex_decode(worker.verification_key_hex.as_bytes(), &mut key)
        .map_err(|_| io::Error::other("invalid direct Holder key"))?;
    let worker_id = authority_id(WORKER_POLICY_DOMAIN, &borsh::to_vec(&worker.terms)?);
    let lease_id = authority_id(CYCLE_LEASE_ID_DOMAIN, &borsh::to_vec(&cycle.terms)?);
    let terms = &mut declaration.policy;
    terms.fee_plan = plan.id()?;
    let collector = collector_scope(root, params, terms)?;
    let publication = Exchange::publication(root, params)?.map(|(_, id)| id);
    check(
        channel_commitment(&key) == endpoint
            && review.terms.base_authority == worker_id
            && review.terms.purposes == [0, 1]
            && plan.genesis == terms.genesis
            && plan.maximum_fee_sompi == terms.maximum_fee_per_action_sompi
            && (terms.service_income.is_none() || (collector.is_some() && publication.is_some()))
            && fee_scope_matches(&plan, worker_id, lease_id, collector, publication)
            && ready == terms.fee_plan.as_byte_slice()
            && borsh::to_vec(&operation.terms)? == borsh::to_vec(terms)?,
    )
}

/// Both the Holder and its first lease must already be installed. An
/// interrupted publication can never mount a Job from the staging directory.
pub(super) fn job_publication_pending(root: &Path, params: &Params) -> io::Result<bool> {
    if params.palw_tb1_direct.is_none() || !params.is_paid_devnet() {
        return Ok(false);
    }
    let Some(raw) = bounded_packet(&root.join(DECLARED), 1 << 20)? else { return Ok(false) };
    let declaration: Declaration = serde_json::from_slice(&raw)?;
    Ok(declaration.seat == 0 && waiting(root, params)?.is_none())
}

// The verified Job's fee key selects exactly one signer. A missing key at
// that location is an error, never a request to search another wallet.
fn ordered_fee_seed(publication: bool, payment: bool, holder: Hash64, signed: Hash64) -> io::Result<&'static str> {
    if !publication {
        return Ok("resident-job-original-fee-87.seed");
    }
    check(payment && holder != Hash64::default() && holder == signed)?;
    Ok("ready-fee.seed")
}

pub(super) fn job_fee_seed(root: &Path, params: &Params, signed: &[u8]) -> io::Result<&'static str> {
    // Direct generation one can start with only its original four fee
    // purposes. A paid publisher additionally binds the common payer to
    // the exact signed two-output payment policy and Job owner consent.
    check(waiting(root, params)?.is_none())?;
    let Some(raw) = bounded_packet(&root.join(DECLARED), 1 << 20)? else {
        return Ok("resident-job-original-fee-87.seed");
    };
    let decl: Declaration = serde_json::from_slice(&raw)?;
    let plan: CommonFeePlanV1 = record(root, "common-fees.json", 1 << 20)?;
    let purpose = |name: &str| plan.entries.iter().any(|e| e.packet == name);
    ordered_fee_seed(
        purpose("resident-mining-group-v2.packet"),
        purpose("minimal-review-resident-v2.packet") && purpose("minimal-miner-resident-v2.packet"),
        decl.policy.payer,
        kaspa_hashes::blake2b_512_address_payload(signed),
    )
}

pub(super) fn waiting(root: &Path, params: &Params) -> io::Result<Option<Waiting>> {
    if params.palw_tb1_direct.is_none() || !params.is_paid_devnet() {
        return Ok(None);
    }
    let Some(raw) = bounded_packet(&root.join(DECLARED), 1 << 20)? else {
        check(!root.join(READY).try_exists()? && !root.join(MOUNTED).try_exists()?)?;
        return Ok(None);
    };
    let decl: Declaration = serde_json::from_slice(&raw)?;
    let config = kaspa_consensus_core::palw_tb1::direct::Config::selected(params)?;
    let endpoint = config.seats.get(decl.seat).ok_or_else(|| io::Error::other("unknown direct seat"))?.keys[0];
    let policy = &decl.policy;
    policy.validate()?;
    policy.check_params(params)?;
    check(
        decl.version == 1
            && params.palw_fast_final600.is_some()
            && policy.gc2_profile.is_some()
            && policy.fee_plan == Hash64::default()
            && policy.service_income.is_none_or(|income| {
                decl.seat == 0
                    && params.is_paid_split_genesis()
                    && income.from_block == params.genesis.hash
                    && income.maximum_outputs <= policy.maximum_actions
                    && income.maximum_sompi < policy.maximum_reserved_input_sompi
            })
            && !policy.authorized_sources.is_empty()
            && policy.payer != Hash64::default()
            && managed_gc::Controller::preflight(root, params)?
            && bounded_packet(&root.join("successor-peers.json"), 65536)?.is_some()
            && !root.join("common-fees-next.json").try_exists()?
            && !root.join("ready-fees.json").try_exists()?
            && !root.join("role-key-relay-v1.json").try_exists()?,
    )?;
    let pin = *blake2b_simd::blake2b(&raw).as_array();
    let installed = bounded_packet(&root.join(MOUNTED), 64)?;
    if let Some(ready) = bounded_packet(&root.join(READY), 64)? {
        check(installed.is_none_or(|v| v == pin))?;
        complete(root, params, decl, endpoint, &ready)?;
        return Ok(None);
    }
    check(installed.is_none())?;
    Ok(Some(Waiting { carriage: None, root: root.to_owned(), pin, sources: decl.policy.authorized_sources, reservation: None, launch: None }))
}

// A restart may see READY after publication but before the first poll.
// Seal the same declaration even when this is a normal cold mount.
pub(super) fn seal_installed(root: &Path, params: &Params) -> io::Result<()> {
    if params.palw_tb1_direct.is_some()
        && params.is_paid_devnet()
        && let Some(raw) = bounded_packet(&root.join(DECLARED), 1 << 20)?
    {
        check(waiting(root, params)?.is_none())?;
        retain_once(root, MOUNTED, blake2b_simd::blake2b(&raw).as_bytes())?;
    }
    Ok(())
}

fn activate(service: &HolderService) -> io::Result<()> {
    let mut holder = service.holder.lock().map_err(|_| io::Error::other("direct Holder lock poisoned"))?;
    let Worker::WaitingDirect(wait) = &mut holder.worker else { return Err(io::Error::other("direct Holder already mounted")) };
    let root = &wait.root;
    let params = &service.config.params;
    let raw = bounded_packet(&root.join(DECLARED), 1 << 20)?.ok_or_else(|| io::Error::other("lost Holder declaration"))?;
    check(wait.reservation.is_some() && wait.pin == *blake2b_simd::blake2b(&raw).as_array() && waiting(root, params)?.is_none())?;
    let launch = wait.launch.as_deref().ok_or_else(|| io::Error::other("direct Holder lacks launch services"))?;
    resident_preflight::holder(launch, params, root).map_err(io::Error::other)?;
    // Stop the bootstrap-only socket before opening the normal, same
    // address. Keep the bounded queues, pending dials and original wake.
    if let Some(session) = &mut wait.carriage { drop(session.early.take()); }
    let mut exchange = Exchange::open(root, params)?.ok_or_else(|| io::Error::other("missing direct Holder exchange"))?;
    exchange.require_operation_policy(params, service.managed_gc.is_some())?;
    check(waiting(root, params)?.is_none() && bounded_packet(&root.join(DECLARED), 1 << 20)?.as_ref() == Some(&raw))?;
    retain_once(root, MOUNTED, &wait.pin)?;
    exchange.attach_archive_controller(service.managed_gc.clone());
    if let Some(session) = wait.carriage.take() { exchange.attach_carriage(session)?; }
    holder.worker = Worker::Successor(Box::new(exchange));
    Ok(())
}

pub(super) async fn mount(service: &Arc<HolderService>) -> Result<bool, AsyncServiceError> {
    let ready = match &service.holder.lock().unwrap().worker {
        Worker::WaitingDirect(wait) => wait.root.join(READY),
        _ => return Ok(true),
    };
    let failure = |err: io::Error| AsyncServiceError::Service(format!("direct Holder start failed: {err}"));
    while !ready.try_exists().map_err(failure)? {
        tokio::select! {
            _ = service.shutdown.listener.clone() => return Ok(false),
            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
        }
    }
    let owned = service.clone();
    tokio::task::spawn_blocking(move || activate(&owned))
        .await
        .map_err(|e| AsyncServiceError::Service(format!("direct Holder start interrupted: {e}")))?
        .map_err(failure)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_palw_remote::tb1_exposure::resident_authority::legacy::CommonFeeEntryV1;

    #[test]
    fn direct_waiting_cannot_select_a_legacy_holder() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join(DECLARED), b"not an activation").unwrap();
        assert!(waiting(root.path(), &kaspa_consensus_core::config::params::palw_t12_shipped_params()).unwrap().is_none());
    }

    #[test]
    fn direct_paid_job_needs_a_new_matching_fee_signature_without_key_fallback() {
        let h = Hash64::from_u64_word;
        assert_eq!(ordered_fee_seed(false, false, h(1), h(2)).unwrap(), "resident-job-original-fee-87.seed");
        assert_eq!(ordered_fee_seed(true, true, h(1), h(1)).unwrap(), "ready-fee.seed");
        assert!(ordered_fee_seed(true, true, h(1), h(2)).is_err());
        assert!(ordered_fee_seed(true, false, h(1), h(1)).is_err());
        assert!(ordered_fee_seed(true, true, Hash64::default(), Hash64::default()).is_err());
    }

    #[test]
    fn direct_fee_plan_binds_both_distinct_mandates_and_four_packets() {
        let worker = Hash64::from_u64_word(1);
        let lease = Hash64::from_u64_word(2);
        let initial = || CommonFeePlanV1 {
            genesis: Hash64::from_u64_word(3),
            maximum_fee_sompi: 100,
            entries: PACKETS
                .map(|packet| CommonFeeEntryV1 {
                    assignment: if packet == PACKETS[3] { lease } else { worker },
                    packet: packet.into(),
                    outpoint: "ordinary-policy".into(),
                })
                .into(),
        };
        let mut plan = initial();
        assert!(fee_scope_matches(&plan, worker, lease, None, None));
        let collector = Hash64::from_u64_word(4);
        let publication = Hash64::from_u64_word(5);
        let mut full = initial();
        let entry = |name: &str, assignment| CommonFeeEntryV1 { packet: name.into(), assignment, outpoint: "ordinary-policy".into() };
        full.entries.push(entry("minimal-review-resident-v2.packet", collector));
        assert!(!fee_scope_matches(&full, worker, lease, Some(collector), None));
        full.entries.push(entry("minimal-miner-resident-v2.packet", collector));
        assert!(fee_scope_matches(&full, worker, lease, Some(collector), None));
        full.entries.push(entry("resident-mining-group-v2.packet", publication));
        assert!(fee_scope_matches(&full, worker, lease, Some(collector), Some(publication)));
        assert!(!fee_scope_matches(&full, worker, lease, None, Some(publication)));
        assert!(!fee_scope_matches(&full, worker, lease, Some(collector), Some(worker)));
        assert!(!fee_scope_matches(&full, worker, lease, Some(publication), Some(publication)));
        assert_ne!(plan.id().unwrap(), full.id().unwrap());
        assert_eq!(plan.maximum_fee_sompi, full.maximum_fee_sompi);
        full.entries[5].outpoint = "service-income".into();
        assert!(!fee_scope_matches(&full, worker, lease, Some(collector), Some(publication)));
        full.entries[5].outpoint = "ordinary-policy".into();
        full.entries.swap(4, 5);
        assert!(!fee_scope_matches(&full, worker, lease, Some(collector), Some(publication)));
        plan.entries[3].assignment = worker;
        assert!(!fee_scope_matches(&plan, worker, lease, None, None));
        plan.entries.pop();
        assert!(!fee_scope_matches(&plan, worker, lease, None, None));
    }
}
