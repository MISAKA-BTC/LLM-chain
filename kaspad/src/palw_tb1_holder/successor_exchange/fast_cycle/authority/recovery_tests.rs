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
        next_lease: 0,
        next_round: 0,
        next_route: 0,
        next_packet: 0,
        outbox_count: 0,
        last_selection: None,
        pending: BTreeMap::new(),
        private_attempts: BTreeMap::new(),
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
