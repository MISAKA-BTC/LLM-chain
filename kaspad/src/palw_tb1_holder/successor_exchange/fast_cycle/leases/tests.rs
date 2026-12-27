use super::*;
use kaspa_consensus_core::{
    palw_fast_final600::cycle::{self, PreparationPhasesV1},
    palw_tb1::stage_capacity::Resources,
};
fn terms()->Terms {
    let h=Hash64::from_u64_word;
    Terms{version:1,genesis:h(1),consensus_params:Default::default(),consensus_schedule:Default::default(),
        profile:h(2),owner:h(3),worker:h(4),initial_assignment:h(5),initial_authority:h(6),initial_source_anchor:h(10),maximum_successor_generations:1,
        not_before_daa:1,expires_daa:10,drain_until_daa:20,first_sequence:4,end_sequence_exclusive:20,cycles_per_lease:4,
        maximum_leases:2,maximum_exchange_attempts_per_peer:2,maximum_exchange_bytes:1_000_000,
        per_seat_exposure_sompi:20,maximum_total_exposure_sompi:40,resources:Resources([1;6]),
        phases:PreparationPhasesV1{lead_ms:1_200_000,exchange_end_ms:180_000,complaints_end_ms:360_000,
            reveals_end_ms:540_000,consistent_end_ms:720_000,ready_end_ms:900_000},
        coverage_until_ms:20_000_000,maximum_service_until_daa:100,maximum_evidence_until_daa:200}
}
fn attempt(t:&Terms,assignment:u64)->Attempt {
    let h=Hash64::from_u64_word;
    let mut lease=CycleLeaseV1{version:t.version,network:h(9),profile:t.profile,source_anchor:h(10),role_assignment:h(assignment),
        role_epoch:0,first_sequence:4,end_sequence_exclusive:8,operational_keys:[h(11),h(12),h(13),h(14)],
        funding_intent:Default::default(),capacity_reservation:Default::default(),resources:t.resources,
        per_seat_exposure_sompi:t.per_seat_exposure_sompi,phases:t.phases,original_service_until_exclusive_daa:100,
        original_evidence_until_exclusive_daa:200,coverage_until_ms:t.coverage_until_ms};
    lease.seal_intents();Attempt{lease,seat:0}
}
fn source(root:&Path,t:Terms)->LeaseSource {
    LeaseSource{root:root.into(),terms:t,id:Hash64::from_u64_word(30),owner:ml_dsa_87::generate_key_pair([7;32]),
        attempts:Vec::new(),next_peer:0,dials:Default::default(),replies:Default::default()}
}
#[test]
fn resumed_lease_drain_keeps_the_original_source_and_does_not_replenish_owner_budget() {
    let dir=tempfile::tempdir().unwrap();let t=terms();t.check_finite().unwrap();
    let a=attempt(&t,50);let mut first=source(dir.path(),t.clone());
    assert_eq!(first.reserve(&a,5).unwrap(),0);
    let path=dir.path().join(format!("resident-cycle-lease-{}-0.intent",first.id));
    let saved=std::fs::read(&path).unwrap();
    let mut resumed=source(dir.path(),t);resumed.attempts.push(borsh::from_slice(&saved).unwrap());
    assert_eq!(resumed.reserve(&a,15).unwrap(),0);
    assert_eq!(std::fs::read(&path).unwrap(),saved);
    let mut changed=a.clone();changed.lease.source_anchor=Hash64::from_u64_word(99);changed.lease.seal_intents();
    assert!(resumed.reserve(&changed,15).is_err());
    assert!(resumed.reserve(&attempt(&resumed.terms,51),15).is_err());
    assert_eq!(resumed.reserve(&attempt(&resumed.terms,51),6).unwrap(),1);
    assert!(resumed.reserve(&attempt(&resumed.terms,52),7).is_err());
    assert!(resumed.reserve(&a,20).is_err());
    assert_eq!(resumed.attempts.len(),2);
}
#[test]
fn peer_consent_binds_both_native_keys_to_the_exact_lease_and_seat() {
    let owners:[MLDSA87KeyPair;4]=std::array::from_fn(|i|ml_dsa_87::generate_key_pair([10+i as u8;32]));
    let workers:[MLDSA87KeyPair;4]=std::array::from_fn(|i|ml_dsa_87::generate_key_pair([20+i as u8;32]));
    let context=native::Context{daa:5,clock:IntakeClock::legacy(Hash64::default()),owners:owners.each_ref().map(|k|*k.verification_key.as_ref()),
        workers:workers.each_ref().map(|k|*k.verification_key.as_ref())};
    let a=attempt(&terms(),50);let message=a.lease.message();
    let proof=Consent{attempt:a,owner_signature:*ml_dsa_87::sign(&owners[0].signing_key,&message,cycle::OWNER_DOMAIN,[0;32]).unwrap().as_ref(),
        worker_signature:*ml_dsa_87::sign(&workers[0].signing_key,&message,cycle::WORKER_DOMAIN,[0;32]).unwrap().as_ref()};
    native::verify_seat(&proof,&context).unwrap();
    let mut wrong=proof.clone();wrong.attempt.seat=1;assert!(native::verify_seat(&wrong,&context).is_err());
    let mut wrong=proof.clone();wrong.attempt.lease.source_anchor=Hash64::from_u64_word(999);
    assert!(native::verify_seat(&wrong,&context).is_err());
    let mut wrong=proof;wrong.owner_signature=wrong.worker_signature;
    assert!(native::verify_seat(&wrong,&context).is_err());
}

#[test]
fn consent_frame_and_exchange_budget_match_all_lease_versions() {
    for version in [1, CycleLeaseV1::INDEPENDENT, CycleLeaseV1::RESIDENT] {
        let mut t = terms();
        t.version = version;
        let consent = Consent { attempt: attempt(&t, 50), owner_signature: [0; 4627], worker_signature: [0; 4627] };
        let bytes = borsh::to_vec(&consent).unwrap().len();
        assert_eq!(bytes, MAX_CONSENT);
        let exact = 2 * 3 * 2 * 2 * (bytes as u64 + 8);
        for budget in [exact + 1, exact] {
            t.maximum_exchange_bytes = budget;
            t.check_finite().unwrap();
        }
        t.maximum_exchange_bytes = exact - 1;
        assert!(t.check_finite().is_err());
        t.maximum_exchange_bytes = exact;
        t.maximum_total_exposure_sompi -= 1;
        assert!(t.check_finite().is_err());
        t.maximum_total_exposure_sompi += 1;
        t.drain_until_daa = u64::MAX;
        assert!(t.check_finite().is_err());
    }
}

#[test]
fn independent_consent_requires_both_v2_domains_for_the_same_message() {
    let owner = ml_dsa_87::generate_key_pair([41; 32]);
    let worker = ml_dsa_87::generate_key_pair([42; 32]);
    let context = native::Context {
        daa: 5,
        clock: IntakeClock::legacy(Hash64::default()),
        owners: [*owner.verification_key.as_ref(); 4],
        workers: [*worker.verification_key.as_ref(); 4],
    };
    let mut t = terms();
    t.version = CycleLeaseV1::INDEPENDENT;
    let a = attempt(&t, 50);
    let message = a.lease.message();
    let signed = |owner_domain: &[u8], worker_domain: &[u8]| Consent {
        attempt: a.clone(),
        owner_signature: *ml_dsa_87::sign(&owner.signing_key, &message, owner_domain, [0; 32]).unwrap().as_ref(),
        worker_signature: *ml_dsa_87::sign(&worker.signing_key, &message, worker_domain, [0; 32]).unwrap().as_ref(),
    };
    let owner_v2 = b"MISAKA/PALW/TB1/independent/owner/v2";
    let worker_v2 = b"MISAKA/PALW/TB1/independent/worker/v2";
    native::verify_seat(&signed(owner_v2, worker_v2), &context).unwrap();
    assert!(native::verify_seat(&signed(cycle::OWNER_DOMAIN, worker_v2), &context).is_err());
    assert!(native::verify_seat(&signed(owner_v2, cycle::WORKER_DOMAIN), &context).is_err());
}

#[test]
fn independent_candidate_controls_both_sides_of_lease_expiry_and_recovery() {
    struct Child(u64);
    impl ConsensusApi for Child {
        fn palw_producer_read_generation_v1(&self) -> Option<u64> { Some(99) }
        fn palw_tb1_candidate_clock(&self, _: Hash64) -> io::Result<(u64, u64)> { Ok((110, self.0)) }
    }
    let tip = Hash64::from_u64_word(8);
    let score = |parent, candidate| {
        IntakeClock::read(&Child(candidate), tip, true).unwrap().scores(tip, 100, parent).unwrap().1
    };
    let dir = tempfile::tempdir().unwrap();
    let mut t = terms();
    t.version = CycleLeaseV1::INDEPENDENT;
    let original = attempt(&t, 50);
    let next = attempt(&t, 51);
    let mut owner = source(dir.path(), t.clone());
    assert!(owner.reserve(&original, score(0, 0)).is_err());
    assert!(owner.reserve(&original, score(9, 10)).is_err());
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    assert_eq!(owner.reserve(&original, score(0, 1)).unwrap(), 0);
    let file = dir.path().join(format!("resident-cycle-lease-{}-0.intent", owner.id));
    let frozen = std::fs::read(&file).unwrap();
    let mut resumed = source(dir.path(), t);
    resumed.attempts.push(borsh::from_slice(&frozen).unwrap());
    assert_eq!(resumed.reserve(&original, score(9, 10)).unwrap(), 0);
    assert!(resumed.reserve(&next, score(9, 10)).is_err());
    assert!(resumed.reserve(&original, score(19, 20)).is_err());
    assert_eq!(resumed.reserve(&original, score(19, 19)).unwrap(), 0);
    assert_eq!(std::fs::read(file).unwrap(), frozen);
    assert_eq!(dir.path().read_dir().unwrap().count(), 1);
}

#[test]
fn collector_follows_selected_assignment_across_handover_and_rollback() {
    let root = tempfile::tempdir().unwrap();
    let t = terms();
    let mut worker = source(root.path(), t.clone());
    let predecessor = attempt(&t, 50);
    let successor = attempt(&t, 51);
    worker.attempts = vec![predecessor.clone(), successor.clone()];
    let selected = |id| worker.collector(Hash64::from_u64_word(id));
    assert_eq!(selected(51), Some(&successor));
    assert!(selected(52).is_none());
    assert_eq!(selected(50), Some(&predecessor));
    assert_eq!(selected(51), Some(&successor));
    worker.attempts[1].seat = 1;
    assert!(worker.collector(Hash64::from_u64_word(51)).is_none());
    assert_eq!(worker.attempts.len(), 2);
}

#[test]
fn resident_successor_uses_only_unclaimed_sequences_at_the_activation_anchor() {
    let mut terms = terms();
    terms.version = CycleLeaseV1::RESIDENT;
    let mut old = attempt(&terms, 50).lease;
    old.role_epoch = 1;
    old.seal_intents();
    let mut later = attempt(&terms, 51).lease;
    later.role_epoch = 2;
    later.first_sequence = 8;
    later.end_sequence_exclusive = 12;
    later.seal_intents();
    let mut candidate = attempt(&terms, 52).lease;
    candidate.role_epoch = 3;
    candidate.seal_intents();
    let assignment = candidate.role_assignment;
    assert!(old.conflicts(&candidate));
    for prior in [[old, later], [later, old]] {
        let narrowed = native::successor_scope(&terms, assignment, 3, prior.iter()).unwrap();
        assert_eq!(narrowed.first_sequence, 12);
        assert_eq!(narrowed.end_sequence_exclusive, terms.end_sequence_exclusive);
        assert_eq!(narrowed.cycles_per_lease, terms.cycles_per_lease);
        let mut proposal = candidate;
        proposal.first_sequence = narrowed.first_sequence;
        proposal.end_sequence_exclusive = proposal.first_sequence + narrowed.cycles_per_lease;
        proposal.seal_intents();
        assert!(!prior.iter().any(|r| r.conflicts(&proposal)));
        assert_ne!(proposal.funding_intent, candidate.funding_intent);
        assert_ne!(proposal.capacity_reservation, candidate.capacity_reservation);
        terms.check_attempt(&Attempt { lease: proposal, seat: 0 }).unwrap();
    }
    assert_eq!(terms.first_sequence, 4);
    assert!(native::successor_scope(&terms, assignment, 2, [later].iter()).is_none());
    assert!(native::successor_scope(&terms, later.role_assignment, 3, [later].iter()).is_none());
    let mut exhausted = terms.clone();
    exhausted.end_sequence_exclusive = 12;
    assert!(native::successor_scope(&exhausted, assignment, 3, [later].iter()).is_none());
    let initial = native::successor_scope(&terms, terms.initial_assignment, 3, [later].iter()).unwrap();
    assert_eq!(initial.first_sequence, 4);
    terms.version = CycleLeaseV1::INDEPENDENT;
    assert_eq!(native::successor_scope(&terms, assignment, 3, [later].iter()).unwrap().first_sequence, 4);
}

#[test]
fn independent_resident_range_is_not_an_exchange_receipt_for_this_policy() {
    let mut t = terms();
    t.version = CycleLeaseV1::RESIDENT;
    let mut previous = attempt(&t, 50);
    previous.lease.role_epoch = 4;
    previous.lease.seal_intents();
    let mut authorized = previous.clone();
    authorized.lease.first_sequence = previous.lease.end_sequence_exclusive;
    authorized.lease.end_sequence_exclusive = authorized.lease.first_sequence + t.cycles_per_lease;
    authorized.lease.seal_intents();
    assert_ne!(previous.lease.id(), authorized.lease.id());
    assert!(!native::blocks_exchange(&authorized.lease, &previous.lease));
    assert!(native::blocks_exchange(&authorized.lease, &authorized.lease));
    let mut overlap = previous.lease;
    overlap.end_sequence_exclusive += 1;
    overlap.seal_intents();
    assert!(native::blocks_exchange(&authorized.lease, &overlap));
    let mut reversed = previous.lease;
    reversed.role_assignment = Hash64::from_u64_word(77);
    reversed.role_epoch += 1;
    reversed.seal_intents();
    assert!(native::blocks_exchange(&authorized.lease, &reversed));
    for version in [1, CycleLeaseV1::INDEPENDENT] {
        let old = CycleLeaseV1 { version, ..previous.lease };
        assert!(native::blocks_exchange(&authorized.lease, &old));
        assert!(native::blocks_exchange(&CycleLeaseV1 { version, ..authorized.lease }, &old));
    }

    // An existing local intent remains exclusive even when both leases
    // could coexist on the native ledger.
    let dir = tempfile::tempdir().unwrap();
    let mut owner = source(dir.path(), t);
    assert_eq!(owner.reserve(&authorized, 5).unwrap(), 0);
    assert!(owner.reserve(&previous, 6).is_err());
    assert_eq!(owner.reserve(&authorized, 10).unwrap(), 0);
    assert_eq!(owner.attempts, [authorized]);
}

#[test]
fn expired_resident_lease_yields_publication_until_the_original_cut_is_selected_again() {
    let mut t = terms();
    t.version = CycleLeaseV1::RESIDENT;
    let lease = attempt(&t, 50).lease;
    let first_start = 2_400_000;
    let deadline = first_start - lease.phases.lead_ms;
    for (clock, expected) in [(deadline, true), (deadline + 1, false), (deadline - 1, true)] {
        assert_eq!(native::within_preparation(&lease, first_start, clock).unwrap(), expected);
    }
    assert!(native::within_preparation(&lease, lease.phases.lead_ms - 1, 0).is_err());
}
