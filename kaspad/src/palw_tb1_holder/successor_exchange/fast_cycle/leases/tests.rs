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
        attempts:Vec::new(),next_peer:0,next_attempt:0}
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
fn consent_frame_and_exchange_budget_match_both_lease_versions() {
    for version in [1, CycleLeaseV1::INDEPENDENT] {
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
