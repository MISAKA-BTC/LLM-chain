//! Exercise the resident service's dispatch gate and the real deferred activation
//! reader. This fixture has no elected ROLE; reaching it must never create a key
//! policy, activate fees, or sign a packet.
use super::super::super::{AdditionalSuccessor, Exchange};
use super::*;
use kaspa_consensus_core::{errors::pruning::PruningImportResult, pruning::PruningImportSessionStateV1};
use std::{
    net::TcpListener,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Unselected {
    stable: bool,
    sink_reads: AtomicUsize,
    selection_reads: AtomicUsize,
}
impl Unselected {
    fn new() -> Self {
        Self { stable: true, sink_reads: AtomicUsize::new(0), selection_reads: AtomicUsize::new(0) }
    }
}
impl ConsensusApi for Unselected {
    fn get_sink(&self) -> Hash64 {
        self.sink_reads.fetch_add(1, Ordering::SeqCst);
        Hash64::from_u64_word(901)
    }
    fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
        Ok((Default::default(), self.stable))
    }
    fn is_consensus_in_transitional_ibd_state(&self) -> bool {
        false
    }
    fn get_virtual_daa_score(&self) -> u64 {
        5
    }
    fn palw_tb1_read_schedule_state(
        &self,
        tip: Hash64,
        block: Hash64,
        read: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
    ) -> io::Result<()> {
        assert_eq!(tip, Hash64::from_u64_word(901));
        assert_eq!(block, tip);
        self.selection_reads.fetch_add(1, Ordering::SeqCst);
        read(&PalwChainStateV2::genesis())
    }
}

fn open_idle(root: &Path, params: &Params) -> Exchange {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let listen = listener.local_addr().unwrap();
    std::fs::write(
        root.join("successor-peers.json"),
        serde_json::to_vec(&serde_json::json!({
            "listen": listen, "legacy_journal_slot": null, "endpoints": {}
        }))
        .unwrap(),
    )
    .unwrap();
    drop(listener);
    let exchange = Exchange::open(root, params).unwrap().unwrap();
    assert!(exchange.fees.is_none());
    assert!(exchange.deferred_duty.is_none());
    assert!(exchange.additional_successor.is_none());
    exchange
}

fn pending(root: &Path, params: &Params) -> Pending {
    let id = Hash64::from_u64_word;
    let keys = [41, 42].map(|seed| *ml_dsa_87::generate_key_pair([seed; 32]).verification_key.as_ref());
    let width = common_keys::SCHEDULE_PAYLOAD_LEN as u64;
    let duty = DutyKeyPolicyTermsV1 {
        version: 2,
        genesis: params.genesis.hash,
        consensus_params: params.consensus_params_id(),
        consensus_schedule: params.consensus_schedule_id(),
        profile: params.genesis.hash,
        initial_assignment: id(3),
        initial_authority: id(4),
        owner: kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(&keys[0]),
        worker: kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(&keys[1]),
        channels: [id(11), id(12), id(13)],
        maximum_successor_generations: 1,
        not_before_daa: 0,
        expires_daa: 10,
        drain_until_daa: 20,
        maximum_bindings: 1,
        maximum_signed_bytes: width,
        maximum_retained_bytes: 2 * width,
        maximum_role_exposure_sompi: 100,
        maximum_service_until_daa: 100,
        maximum_evidence_until_daa: 200,
    };
    let payer = AutonomousOperationPolicyV1 {
        version: 1,
        network: kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            params.net.to_string().as_bytes(),
            Some(params.genesis.hash),
        ),
        genesis: params.genesis.hash,
        consensus_params: params.consensus_params_id(),
        consensus_schedule: params.consensus_schedule_id(),
        gc2_profile: params.isolated_gc2_profile().map(|profile| profile.id()),
        fast_final_profile: params.palw_fast_final600.map(|profile| profile.id()),
        payer: id(21),
        change_recipient: id(21),
        fee_plan: id(22),
        not_before_daa: 0,
        expires_daa: 10,
        drain_until_daa: 20,
        maximum_actions: 1,
        maximum_fee_per_action_sompi: 100,
        maximum_total_fees_sompi: 100,
        maximum_reserved_input_sompi: 1000,
        maximum_signed_bytes: 100_000,
        maximum_retry_bytes: 500_000,
        authorized_sources: vec![TransactionOutpoint::new(id(23), 0)],
        service_income: None,
        confirmed_change: None,
    };
    duty.check_finite().unwrap();
    payer.validate().unwrap();
    payer.check_params(params).unwrap();
    let worker = Worker {
        root: root.into(),
        journal: root.into(),
        params: params.clone(),
        id: duty.id().unwrap(),
        terms: duty.clone(),
        keys,
        transition: None,
        activation: None,
        intents: Vec::new(),
        role_cursor: 0,
        role_references: BTreeMap::new(),
    };
    Pending {
        scope: Scope { bond: TransactionOutpoint::new(id(24), 0), input_sompi: 1000, duty, payer },
        digest: id(25),
        worker,
        activation_journal: root.into(),
    }
}

// HolderService uses this gate before publish_funded calls Exchange::funded.
fn service_dispatch(exchange: &mut Exchange, native: &Unselected, config: &Config) -> io::Result<()> {
    if exchange.has_funding() {
        assert!(exchange.funded(native, config, |_, _| false)?.is_none());
    }
    Ok(())
}

#[test]
fn successor_only_service_polls_native_selection_without_initial_fees_or_premature_signatures() {
    let root = tempfile::tempdir().unwrap();
    let config = Config::new(kaspa_consensus_core::config::params::palw_t12_shipped_params());
    let mut exchange = open_idle(root.path(), &config.params);
    exchange.deferred_duty = Some(pending(root.path(), &config.params));
    let native = Unselected::new();
    service_dispatch(&mut exchange, &native, &config).unwrap();
    assert_eq!(native.selection_reads.load(Ordering::SeqCst), 0, "archive admission still gates new activation");
    exchange.set_new_payload_admission(true);
    service_dispatch(&mut exchange, &native, &config).unwrap();
    assert_eq!(native.selection_reads.load(Ordering::SeqCst), 1, "unsigned selected-only scope must reach the native election reader");
    assert!(exchange.deferred_duty.is_some() && exchange.fees.is_none() && exchange.duty_keys.is_none());
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1, "an unselected scope cannot create signatures or authority");
}

#[test]
fn additional_only_service_rechecks_the_cut_and_keeps_its_own_pending_authority() {
    let root = tempfile::tempdir().unwrap();
    let config = Config::new(kaspa_consensus_core::config::params::palw_t12_shipped_params());
    let mut exchange = open_idle(root.path(), &config.params);
    exchange.additional_successor = Some(AdditionalSuccessor {
        journal: root.path().join("additional-successor-v1"),
        pending: Some(pending(root.path(), &config.params)),
        active: None,
    });
    exchange.set_new_payload_admission(true);
    let mut native = Unselected::new();
    native.stable = false;
    assert_eq!(service_dispatch(&mut exchange, &native, &config).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert_eq!(native.selection_reads.load(Ordering::SeqCst), 0);
    native.stable = true;
    service_dispatch(&mut exchange, &native, &config).unwrap();
    assert_eq!(native.selection_reads.load(Ordering::SeqCst), 1);
    let additional = exchange.additional_successor.as_ref().unwrap();
    assert!(additional.pending.is_some() && additional.active.is_none());
    assert!(exchange.fees.is_none() && exchange.duty_keys.is_none());
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1, "unselected additional scope must remain unsigned");
}

#[test]
fn separate_owner_dispatches_without_a_payer_but_cannot_sign_with_missing_pins() {
    let root = tempfile::tempdir().unwrap();
    let config = Config::new(kaspa_consensus_core::config::params::palw_t12_shipped_params());
    let mut exchange = open_idle(root.path(), &config.params);
    let mut native = Unselected::new();
    let owner = root.path().join("resident-duty-owner");
    assert!(!exchange.has_funding());
    std::fs::create_dir(&owner).unwrap();
    std::fs::create_dir(owner.join("exchange")).unwrap();
    exchange.set_new_payload_admission(true);
    native.stable = false;
    assert_eq!(service_dispatch(&mut exchange, &native, &config).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    native.stable = true;
    service_dispatch(&mut exchange, &native, &config).unwrap();
    assert!(exchange.last_warning.is_some(), "the incomplete owner must reach the custody checks");
    assert_eq!(native.selection_reads.load(Ordering::SeqCst), 0);
    assert!(exchange.fees.is_none() && exchange.duty_keys.is_none());
    assert_eq!(std::fs::read_dir(&owner).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(owner.join("exchange")).unwrap().count(), 0);
    let moved = root.path().join("moved");
    std::fs::rename(&owner, &moved).unwrap();
    std::os::unix::fs::symlink(moved, &owner).unwrap();
    assert!(!exchange.has_funding(), "a symlink must not activate the owner");
}

#[test]
fn idle_service_without_fees_or_successor_scopes_does_not_read_or_sign() {
    let root = tempfile::tempdir().unwrap();
    let config = Config::new(kaspa_consensus_core::config::params::palw_t12_shipped_params());
    let mut exchange = open_idle(root.path(), &config.params);
    let native = Unselected::new();
    service_dispatch(&mut exchange, &native, &config).unwrap();
    assert!(exchange.funded(&native, &config, |_, _| false).unwrap().is_none());
    assert_eq!(native.sink_reads.load(Ordering::SeqCst), 0);
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
}
