//! Crash boundary between the finite worker debit and the dispatch journal.
//! Only the signed local policy and synthetic certificate bytes enter this fixture.
use super::super::{ActiveWorker, Pending};
use super::*;
use kaspa_consensus_core::{
    config::params::DEVNET_PARAMS,
    palw_fast_final600::{EXECUTION_CYCLE_MS, FastFinalProfileV1},
    palw_tb1::{
        fast_cycle_release::{CERTIFICATE_BYTES, ReconstructedCycleSeedV1, certificate_payload},
        winner_capacity::{LocalEvidencePolicy, ServiceVector, SplitFilingPolicy, fast_court::FastCourtPolicyV1},
    },
};

const SEED: [u8; 32] = [91; 32];
const DEBIT: u64 = CERTIFICATE_BYTES as u64 + 4627;

fn provision(root: &Path) -> (Params, ExecutionRoundRefV2) {
    let h = Hash64::from_u64_word;
    let mut params = DEVNET_PARAMS;
    // A local policy identity only. No native activation or ledger is required.
    let profile = FastFinalProfileV1 {
        network: kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            params.net.to_string().as_bytes(), Some(params.genesis.hash),
        ),
        activation_daa: 1,
        origin_ms: 1_700_000_000_000,
        capacity_commitment: h(2),
        carrier_policy: h(3),
        job_class: h(4),
        max_payload_bytes: 1024,
        court: FastCourtPolicyV1 {
            version: 1,
            service_interval_ms: 1,
            data_ms: 1000,
            reexecution_ms: 180_000,
            filing_ms: 1000,
            adjudication_ms: 1000,
            inclusion_ms: 1000,
            replay_units_per_ms: 1_000_000,
            network_stock_bytes: 1 << 30,
            evidence_bytes: 1 << 20,
            source_body_bytes: 1 << 16,
            max_position_tiles: 1024,
            local: LocalEvidencePolicy {
                from_daa: 1, concurrent_cases: 1, openings_per_case: 2, parameter_pieces_per_case: 1, parallel_openings: 1,
            },
            split: SplitFilingPolicy { from_daa: 1, cases_per_claim: 1, witness_bytes: 256, chunk_bytes: 128, min_fee_per_part: 1 },
            per_turn: ServiceVector { compute_mass: 1 << 20, transient_mass: 1 << 20, verification_units: 1_000_000 },
            aggregate_per_interval: ServiceVector { compute_mass: 1 << 24, transient_mass: 1 << 24, verification_units: 16_000_000 },
            max_active_claims: 16,
        },
        economics: None,
        meter: None,
        retarget: None,
        max_jobs_per_cycle: 1,
        review: None,
    };
    params.palw_fast_final600 = Some(profile);
    let key = ml_dsa_87::generate_key_pair(SEED);
    let terms = Terms {
        version: 1,
        genesis: params.genesis.hash,
        consensus_params: params.consensus_params_id(),
        consensus_schedule: params.consensus_schedule_id(),
        profile: profile.id(),
        holder: kaspa_hashes::blake2b_512_address_payload(key.verification_key.as_slice()),
        not_before_daa: 1,
        expires_daa: 10,
        drain_until_daa: 20,
        first_sequence: 1,
        end_sequence_exclusive: 2,
        maximum_leases: 1,
        maximum_rounds: 1,
        maximum_actions: 3,
        maximum_signed_bytes: 3 * DEBIT,
        maximum_private_bytes: 65536,
        maximum_private_attempts_per_route: 1,
        maximum_pending_packets: 3,
    };
    let signature = ml_dsa_87::sign(&key.signing_key, &borsh::to_vec(&terms).unwrap(), DOMAIN, [0; 32]).unwrap();
    let signed = Signed {
        terms,
        verification_key_hex: faster_hex::hex_string(key.verification_key.as_slice()),
        signature_hex: faster_hex::hex_string(signature.as_slice()),
    };
    retain_once(root, "fast-cycle-worker-policy-v1.json", &serde_json::to_vec(&signed).unwrap()).unwrap();
    let start_ms = profile.cycle_start(1).unwrap();
    let round = ExecutionRoundRefV2 {
        version: 2,
        network: profile.network,
        profile: profile.id(),
        role_assignment: h(5),
        role_epoch: 1,
        cycle_sequence: 1,
        purpose: PurposeV2::Exec,
        source_anchor: h(6),
        context_commitment: h(7),
        start_ms,
        end_exclusive_ms: start_ms + EXECUTION_CYCLE_MS,
    };
    round.validate().unwrap();
    (params, round)
}

// Keep all test key material in memory. Both journals use their normal readers.
fn reopen(root: &Path, params: &Params) -> ActiveWorker {
    let key = ml_dsa_87::generate_key_pair(SEED);
    let authority = Authority::open(root, params, &key.verification_key).unwrap().unwrap();
    let mut worker = ActiveWorker {
        params: params.clone(),
        root: root.into(),
        authority,
        jobs: None,
        leases: None,
        key,
        storage: zeroize::Zeroizing::new([0; 32]),
        last_lease: None,
        turns: Default::default(),
        next_route: 0,
        last_packet: None,
        outbox_count: 0,
        last_selection: None,
        pending: BTreeMap::new(),
        private_attempts: BTreeMap::new(),
        short_replies: Default::default(),
        sessions: Default::default(),
        dials: Default::default(), wake: Default::default(),
    };
    worker.restore_outbox().unwrap();
    worker
}

fn check_counts(w: &ActiveWorker, debits: usize, retained: usize) {
    assert_eq!(w.authority.rounds.len(), 1);
    assert_eq!(w.authority.actions.len(), debits);
    assert_eq!(w.authority.signed_bytes, debits as u64 * DEBIT);
    assert_eq!(w.authority.private_bytes, 0);
    assert_eq!(w.outbox_count, retained);
    assert_eq!(w.pending.len(), retained);
}

#[test]
fn certificate_reservation_survives_restart_before_dispatch_without_double_debit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (params, duty) = provision(root);
    let h = Hash64::from_u64_word;
    let (lease, sequence, round) = (h(8), duty.cycle_sequence, duty.id());
    let certificate = |name: &str, release_root| {
        let payload = certificate_payload(round, h(9), h(10), ReconstructedCycleSeedV1 { release_root, seed: [11; 32] });
        let action = digest(&borsh::to_vec(&(lease, sequence, round, name)).unwrap());
        Pending { lease, sequence, round, action, name: name.into(), payload }
    };
    let first = certificate("certificate-4", h(12));
    let subset = certificate("certificate-012", h(13));
    let alternate = certificate("certificate-123", h(14));
    let reserve = |w: &mut ActiveWorker, daa, p: &Pending| w.authority.packet(root, daa, round, &p.name, &p.payload);
    let mut w = reopen(root, &params);
    w.authority.round(root, 5, lease, None, &duty).unwrap();
    reserve(&mut w, 5, &first).unwrap();
    let journal = root.join(format!("fast-cycle-action-{}-0", w.authority.id()));
    let debit = std::fs::read(&journal).unwrap();
    drop(w); // Crash before the dispatcher receives the first certificate.
    assert!(!root.join("fast-cycle-outbox-0").exists());

    let mut w = reopen(root, &params);
    check_counts(&w, 1, 0);
    let changed = certificate(&first.name, h(15));
    assert!(reserve(&mut w, 6, &changed).is_err());
    // The byte ceiling is independent of the two unspent action slots.
    let oversized = vec![0; (2 * DEBIT - 4627 + 1) as usize];
    assert!(w.authority.packet(root, 6, round, "share-release", &oversized).is_err());
    check_counts(&w, 1, 0);
    // A different branch can need both three-seat variants before the first returns.
    for row in [&subset, &alternate] {
        reserve(&mut w, 6, row).unwrap();
        w.retain_pending(row.clone()).unwrap();
    }
    check_counts(&w, 3, 2);
    let excess = certificate("certificate-013", h(16));
    assert!(reserve(&mut w, 7, &excess).is_err());
    // Even an attempt charged entirely to the unused private budget needs an action.
    assert!(w.authority.private_attempt(root, 7, b"unused route").is_err());
    check_counts(&w, 3, 2);
    drop(w);

    // At the inclusive drain limit, only the original reservation can be replayed.
    let mut w = reopen(root, &params);
    check_counts(&w, 3, 2);
    w.authority.round(root, 20, lease, None, &duty).unwrap();
    reserve(&mut w, 20, &first).unwrap();
    w.retain_pending(first.clone()).unwrap();
    check_counts(&w, 3, 3);
    assert_eq!(std::fs::read(&journal).unwrap(), debit);
    drop(w);

    let mut w = reopen(root, &params);
    for row in [&subset, &alternate, &first] {
        assert!(w.pending.get(&row.action) == Some(row));
        reserve(&mut w, 20, row).unwrap();
        w.retain_pending(row.clone()).unwrap();
    }
    assert!(w.retain_pending(changed).is_err());
    assert!(reserve(&mut w, 21, &first).is_err());
    check_counts(&w, 3, 3);
    assert!(!root.join("fast-cycle-outbox-3").exists());
    assert!(!root.join(format!("fast-cycle-action-{}-3", w.authority.id())).exists());
}

#[test]
fn restart_keeps_only_the_original_generation_purpose_and_packet_charge() {
    use kaspa_consensus_core::palw_tb1::{fast_cycle_release as wire, fast_cycle_vss as crypto};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (params, duty) = provision(root);
    let h = Hash64::from_u64_word;
    let lease = h(8);
    let round = duty.id();
    let mut worker = reopen(root, &params);
    assert!(!worker.authority.has_round_slot(lease, None, &duty));
    worker.authority.round(root, 5, lease, None, &duty).unwrap();
    let name = "ready-1-0";
    let message = [crypto::READY_TAG.as_slice(), &[1, 2, 3]].concat();
    worker.authority.packet(root, 5, round, name, &message).unwrap();
    let action = digest(&borsh::to_vec(&(lease, duty.cycle_sequence, round, name)).unwrap());
    let retained = Pending {
        lease, sequence: duty.cycle_sequence, round, action, name: name.into(),
        payload: [message.as_slice(), &[0; wire::SIGNATURE_BYTES]].concat(),
    };
    // Synthetic bytes check the debit only. Native signature validation
    // remains required before a packet can be funded or dispatched.
    worker.retain_pending(retained.clone()).unwrap();
    drop(worker);

    let mut restored = reopen(root, &params);
    // A pruned previous tip invalidates only cached delivery observations.
    // The journal must be re-read without spending another signing action.
    use kaspa_consensus_core::{
        api::ConsensusApi,
        errors::{consensus::{ConsensusError, ConsensusResult}, pruning::PruningImportError},
        pruning::PruningImportSessionStateV1,
    };
    struct Reader(u8);
    impl ConsensusApi for Reader {
        fn get_sink(&self) -> Hash64 { Hash64::from_u64_word(12) }
        fn is_consensus_in_transitional_ibd_state(&self) -> bool { false }
        fn pruning_import_status(&self) -> Result<(PruningImportSessionStateV1, bool), PruningImportError> {
            Ok((Default::default(), true))
        }
        fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> ConsensusResult<bool> {
            match self.0 {
                0 => Ok(true),
                1 => Ok(false),
                2 => Err(ConsensusError::BlockNotFound(low)),
                3 => Err(ConsensusError::MissingData(low)),
                4 => Err(ConsensusError::HeaderNotFound(low)),
                5 => Err(ConsensusError::HeaderNotFound(high)),
                _ => Err(ConsensusError::GeneralOwned("read failed".into())),
            }
        }
    }
    for status in 0..=6 {
        let reader = Reader(status);
        let epoch = reader.pruning_import_status().unwrap().0.epoch;
        let previous = Some((h(11), epoch));
        restored.last_selection = previous;
        restored.pending.remove(&action);
        let result = restored.reconcile_selection(&reader, reader.get_sink(), epoch);
        assert_eq!(result.is_ok(), status <= 4);
        assert_eq!(restored.last_selection, if status <= 4 { Some((h(12), epoch)) } else { previous });
        assert_eq!(restored.pending.get(&action) == Some(&retained), (1..=4).contains(&status));
    }
    restored.restore_outbox().unwrap();
    let a = &mut restored.authority;
    assert!(a.has_round_slot(lease, None, &duty));
    assert!(!a.has_round_slot(h(9), None, &duty));
    assert!(!a.has_round_slot(lease, Some(h(9)), &duty));
    assert!(!a.has_round_slot(lease, None, &ExecutionRoundRefV2 { purpose: PurposeV2::Panel, ..duty }));
    let changed = ExecutionRoundRefV2 { source_anchor: h(25), ..duty };
    assert!(a.has_round_slot(lease, None, &changed));
    assert!(a.round(root, 6, lease, None, &changed).is_err());
    a.round(root, 20, lease, None, &duty).unwrap();
    assert_eq!(a.rounds.len(), 1);
    assert_eq!(a.actions.len(), 1);

    let mut other = retained.clone();
    other.lease = h(9);
    other.action = digest(&borsh::to_vec(&(other.lease, other.sequence, other.round, &other.name)).unwrap());
    assert!(a.check_restored(&BTreeMap::from([(other.action, other)])).is_err());
    let mut changed = retained.clone();
    changed.payload[crypto::READY_TAG.len()] ^= 1;
    assert!(a.check_restored(&BTreeMap::from([(action, changed)])).is_err());
    a.actions.clear();
    assert!(restored.restore_outbox().is_err());
    assert!(restored.pending.get(&action) == Some(&retained));
}

#[test]
fn restored_round_cannot_seed_a_successor_outside_its_signed_sequence_range() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (params, duty) = provision(root);
    let mut worker = reopen(root, &params);
    let lease = Hash64::from_u64_word(8);
    worker.authority.round(root, 5, lease, None, &duty).unwrap();
    assert_eq!(worker.authority.reserved_leases(), BTreeSet::from([lease]));
    let path = root.join(format!("fast-cycle-round-{}-0", worker.authority.id()));
    let mut row = worker.authority.rounds[0].clone();
    row.sequence = worker.authority.terms.end_sequence_exclusive;
    let bytes = borsh::to_vec(&row).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    assert!(Authority::open(root, &params, &worker.key.verification_key).is_err());
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn expired_or_out_of_scope_exchange_yields_to_a_retained_round_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (params, duty) = provision(root);
    let lease = Hash64::from_u64_word(8);
    let mut worker = reopen(root, &params);
    let outside = ExecutionRoundRefV2 { cycle_sequence: 2, ..duty };
    let panel = ExecutionRoundRefV2 { purpose: PurposeV2::Panel, ..duty };
    assert!(!worker.authority.exchange_turn(5, lease, None, &outside));
    assert!(!worker.authority.exchange_turn(5, lease, Some(Hash64::from_u64_word(9)), &panel));
    assert!(!worker.authority.exchange_turn(10, lease, None, &duty));
    assert!(worker.authority.exchange_turn(9, lease, None, &duty));
    worker.authority.round(root, 9, lease, None, &duty).unwrap();
    drop(worker);
    let mut restored = reopen(root, &params);
    let authority = &mut restored.authority;
    assert!(!authority.exchange_turn(9, lease, None, &panel));
    assert!(authority.exchange_turn(20, lease, None, &duty));
    assert!(!authority.exchange_turn(21, lease, None, &duty));
    let altered = ExecutionRoundRefV2 { source_anchor: Hash64::from_u64_word(99), ..duty };
    assert!(authority.exchange_turn(20, lease, None, &altered));
    assert!(authority.round(root, 20, lease, None, &altered).is_err());
    assert_eq!(authority.rounds.len(), 1);
}

#[test]
fn candidate_expiry_drains_the_bound_packet_without_opening_another_peer_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (params, duty) = provision(root);
    let lease = Hash64::from_u64_word(8);
    let round = duty.id();
    let mut worker = reopen(root, &params);
    worker.authority.round(root, 9, lease, None, &duty).unwrap();
    worker.authority.packet(root, 9, round, "short-vote", b"original").unwrap();
    drop(worker);
    let mut restored = reopen(root, &params);
    let a = &mut restored.authority;
    for candidate in [10, 20] {
        a.round(root, candidate, lease, None, &duty).unwrap();
        a.packet(root, candidate, round, "short-vote", b"original").unwrap();
        assert!(a.packet(root, candidate, round, "short-vote", b"other").is_err());
        assert!(a.packet(root, candidate, round, "share-release", b"fresh").is_err());
        assert!(a.check_private_attempt(candidate, b"unused route").is_err());
        assert!(a.private_attempt(root, candidate, b"unused route").is_err());
    }
    assert!(a.packet(root, 21, round, "short-vote", b"original").is_err());
    assert_eq!(a.actions.len(), 1);
    assert_eq!(a.private_bytes, 0);
    assert!(a.private_route_available(b"unused route").unwrap());
    assert!(!root.join(format!("fast-cycle-action-{}-1", a.id())).exists());
}

#[test]
fn superseded_dial_checks_the_original_binding_without_allocating_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (params, duty) = provision(root);
    let lease = Hash64::from_u64_word(8);
    let mut worker = reopen(root, &params);
    assert!(worker.authority.check_retained_round(9, lease, None, &duty).is_err());
    assert!(worker.authority.rounds.is_empty());
    worker.authority.round(root, 9, lease, None, &duty).unwrap();
    drop(worker);
    let worker = reopen(root, &params);
    let authority = &worker.authority;
    let changed = ExecutionRoundRefV2 { source_anchor: Hash64::from_u64_word(99), ..duty };
    assert!(authority.has_round_slot(lease, None, &changed));
    assert!(authority.check_retained_round(20, lease, None, &changed).is_err());
    assert!(authority.check_retained_round(20, Hash64::from_u64_word(9), None, &duty).is_err());
    assert!(authority.check_retained_round(20, lease, Some(Hash64::from_u64_word(10)), &duty).is_err());
    authority.check_retained_round(20, lease, None, &duty).unwrap();
    assert!(authority.check_retained_round(21, lease, None, &duty).is_err());
    assert_eq!(authority.rounds.len(), 1);
    assert!(authority.actions.is_empty());
}

#[test]
fn first_delivery_priority_does_not_refill_after_reopening_an_ambiguous_dial() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (params, duty) = provision(root);
    let lease = Hash64::from_u64_word(8);
    let mut w = reopen(root, &params);
    w.authority.round(root, 5, lease, None, &duty).unwrap();
    let route = b"unanswered dealer route";
    assert!(w.authority.private_route_unattempted(route).unwrap());
    assert!(w.authority.actions.is_empty());
    w.authority.private_attempt(root, 5, route).unwrap();
    drop(w);
    let mut w = reopen(root, &params);
    assert!(!w.authority.private_route_unattempted(route).unwrap());
    assert!(!w.authority.private_route_available(route).unwrap());
    assert!(w.authority.private_route_unattempted(b"different route").unwrap());
    assert!(w.authority.private_attempt(root, 5, b"different route").is_err());
    assert_eq!(w.authority.private_bytes, 65536);
    assert_eq!(w.authority.actions.len(), 1);
}
