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
        attempts:Vec::new(),cursors:Default::default(),turns:Default::default(),dials:Default::default(),replies:Default::default()}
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
    for version in [1, CycleLeaseV1::INDEPENDENT, CycleLeaseV1::RESIDENT, CycleLeaseV1::CERTIFIED_SUCCESSOR] {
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
fn legacy_lease_uses_the_child_at_a_scheduled_resident_fence_and_reopens_on_rollback() {
    struct Child(Option<u64>, u64);
    impl ConsensusApi for Child {
        fn palw_producer_read_generation_v1(&self) -> Option<u64> { self.0 }
        fn palw_tb1_candidate_clock(&self, _: Hash64) -> io::Result<(u64, u64)> { Ok((110, self.1)) }
    }
    let mut params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
    let tip = Hash64::from_u64_word(8);
    for disabled in [None, Some(u64::MAX)] {
        params.palw_resident_service_v3 = disabled;
        let legacy = native::intake_clock(&Child(None, 51), &params, tip, 1).unwrap();
        assert_eq!(legacy.scores(tip, 100, 49).unwrap(), (100, 49));
    }
    params.palw_resident_service_v3 = Some(50);
    assert_eq!(native::intake_clock(&Child(None, 49), &params, tip, 1).err().unwrap().kind(), io::ErrorKind::WouldBlock);
    let before = native::intake_clock(&Child(Some(1), 49), &params, tip, 1).unwrap();
    for (generation, candidate, allowed) in [(1, 49, true), (2, 50, false), (3, 54, false), (4, 49, true)] {
        let api = Child(Some(generation), candidate);
        let live = native::intake_clock(&api, &params, tip, 1).unwrap();
        let (blue, daa) = live.scores(tip, 100, 49).unwrap();
        assert_eq!((blue, daa), (110, candidate));
        assert_eq!(params.admits_new_cycle_version(1, daa), allowed);
        assert_eq!(before.recheck(&api, Some(49)).is_ok(), generation == 1);
    }
}

#[test]
fn changed_child_during_journal_scan_does_not_spend_the_last_exchange_attempt() {
    struct Child(u64);
    impl ConsensusApi for Child {
        fn palw_producer_read_generation_v1(&self) -> Option<u64> { Some(self.0) }
        fn palw_tb1_candidate_clock(&self, _: Hash64) -> io::Result<(u64, u64)> { Ok((110, 6)) }
    }
    let dir = tempfile::tempdir().unwrap();
    let mut policy = terms();
    policy.maximum_exchange_attempts_per_peer = 1;
    let worker = source(dir.path(), policy.clone());
    let lease = attempt(&policy, 5).lease.id();
    let tip = Hash64::from_u64_word(8);
    let clock = IntakeClock::read(&Child(1), tip, true).unwrap();
    let err = worker.reserve_exchange(lease, 2, b"consent", || clock.recheck(&Child(2), Some(6))).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
    assert!(!worker.send_record(lease, 2, 0).present(dir.path()).unwrap());
    let current = IntakeClock::read(&Child(2), tip, true).unwrap();
    assert!(worker.reserve_exchange(lease, 2, b"consent", || current.recheck(&Child(2), Some(6))).unwrap());
    assert_eq!(current.recheck(&Child(3), Some(6)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    let reopened = source(dir.path(), policy);
    assert!(!reopened.reserve_exchange(lease, 2, b"consent", || panic!("already debited")).unwrap());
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

#[test]
fn only_selected_resident_receipt_skips_source_and_reorg_reopens_it() {
    let root = tempfile::tempdir().unwrap();
    let mut t = terms();
    t.version = CycleLeaseV1::RESIDENT;
    let mut worker = source(root.path(), t.clone());
    let mut old = attempt(&t, 5);
    old.lease.role_epoch = 1;
    old.lease.seal_intents();
    let lease = old.lease.clone();
    worker.attempts.push(old);
    let h = Hash64::from_u64_word;
    assert!(!worker.already_selected(h(6), 2, h(20), 0, |_| panic!("other assignment")).unwrap());
    assert!(worker.already_selected(h(5), 1, h(10), 0, |id| {
        assert_eq!(id, lease.id());
        Ok(Some(lease.clone()))
    }).unwrap());
    assert!(!worker.already_selected(h(5), 1, h(10), 0, |_| Ok(None)).unwrap());
    assert_eq!(worker.attempts[0].lease, lease);
}

#[test]
fn resident_receipt_cannot_alias_a_different_source_epoch_seat_or_contract() {
    let root = tempfile::tempdir().unwrap();
    let mut t = terms();
    t.version = CycleLeaseV1::RESIDENT;
    let mut worker = source(root.path(), t.clone());
    let old = attempt(&t, 5);
    let lease = old.lease.clone();
    worker.attempts.push(old);
    let h = Hash64::from_u64_word;
    for (epoch, anchor, seat) in [(0, 11, 0), (1, 10, 0), (0, 10, 1)] {
        assert!(worker.already_selected(h(5), epoch, h(anchor), seat, |_| Ok(Some(lease.clone()))).is_err());
    }
    let mut other = lease.clone();
    other.end_sequence_exclusive -= 1;
    other.seal_intents();
    assert!(worker.already_selected(h(5), 0, h(10), 0, |_| Ok(Some(other))).is_err());
    assert_eq!(worker.attempts[0].lease, lease);
}

#[test]
fn certified_consent_needs_both_new_domains_and_never_rebases_a_saved_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let mut policy = terms();
    policy.version = CycleLeaseV1::CERTIFIED_SUCCESSOR;
    let mut worker = source(dir.path(), policy.clone());
    let mut proposal = attempt(&policy, 5);
    proposal.lease.role_epoch = 2;
    proposal.lease.seal_intents();
    let lease = proposal.lease;
    let keys: [MLDSA87KeyPair; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([12 + i as u8; 32]));
    let owners: [MLDSA87KeyPair; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([20 + i as u8; 32]));
    let context = native::Context {
        daa: 5, clock: IntakeClock::legacy(Hash64::default()),
        owners: owners.each_ref().map(|k| *k.verification_key.as_ref()),
        workers: keys.each_ref().map(|k| *k.verification_key.as_ref()),
    };
    let sign = |owner: &[u8], operational: &[u8]| Consent {
        attempt: proposal.clone(),
        owner_signature: *ml_dsa_87::sign(&owners[0].signing_key, &lease.message(), owner, [0; 32]).unwrap().as_ref(),
        worker_signature: *ml_dsa_87::sign(&keys[0].signing_key, &lease.message(), operational, [0; 32]).unwrap().as_ref(),
    };
    let old = CycleLeaseV1 { version: CycleLeaseV1::RESIDENT, ..lease };
    native::verify_seat(&sign(lease.owner_domain(), lease.worker_domain()), &context).unwrap();
    assert!(native::verify_seat(&sign(old.owner_domain(), lease.worker_domain()), &context).is_err());
    assert!(native::verify_seat(&sign(lease.owner_domain(), old.worker_domain()), &context).is_err());

    assert_eq!(worker.reserve(&proposal, 5).unwrap(), 0);
    let path = dir.path().join(format!("resident-cycle-lease-{}-0.intent", worker.id));
    let raw = std::fs::read(&path).unwrap();
    let mut restored = source(dir.path(), policy);
    restored.attempts.push(borsh::from_slice(&raw).unwrap());
    let mut fork = proposal.clone();
    fork.lease.source_anchor = Hash64::from_u64_word(41);
    fork.lease.seal_intents();
    assert!(restored.reserve(&fork, 6).is_err());
    assert_eq!(restored.reserve(&proposal, 15).unwrap(), 0);
    assert_eq!(restored.attempts.len(), 1);
    assert_eq!(std::fs::read(path).unwrap(), raw);
}

#[test]
fn certified_successor_starts_after_all_prior_resident_ranges() {
    let mut policy = terms();
    policy.version = CycleLeaseV1::CERTIFIED_SUCCESSOR;
    let mut prior = attempt(&policy, 5).lease;
    prior.version = CycleLeaseV1::RESIDENT;
    prior.role_epoch = 1;
    prior.seal_intents();
    let mut next = attempt(&policy, 6).lease;
    next.role_epoch = 2;
    next.seal_intents();
    assert!(native::blocks_exchange(&next, &prior));
    let facts = view::lease_source::CycleLeaseSourceFactsV1 {
        source_anchor: next.source_anchor,
        source_daa_score: 5,
        source_cycle_sequence: 1,
        role_assignment: next.role_assignment,
        role_epoch: next.role_epoch,
        operational_keys: next.operational_keys,
        original_service_until_exclusive_daa: next.original_service_until_exclusive_daa,
        original_evidence_until_exclusive_daa: next.original_evidence_until_exclusive_daa,
    };
    let first = view::lease_source::certified_start_floor(&facts, &[prior]).unwrap();
    assert_eq!(first, prior.end_sequence_exclusive);
    assert!(native::successor_scope(&policy, next.role_assignment, 2, [&prior].into_iter()).is_none());
    next.first_sequence = first;
    next.end_sequence_exclusive = first + policy.cycles_per_lease;
    next.seal_intents();
    assert!(!native::blocks_exchange(&next, &prior));
    // Even a pre-resident lease at the tip can veto this grant, never shift it.
    let mut other = prior;
    other.version = CycleLeaseV1::INDEPENDENT;
    other.end_sequence_exclusive += 1;
    other.seal_intents();
    assert!(native::blocks_exchange(&next, &other));
    assert_eq!(next.first_sequence, first);
}

#[test]
fn certified_pre_fence_incumbent_does_not_block_its_post_fence_successor() {
    let dir = tempfile::tempdir().unwrap();
    let mut policy = terms();
    policy.version = CycleLeaseV1::CERTIFIED_SUCCESSOR;
    let worker = source(dir.path(), policy);
    let h = Hash64::from_u64_word;
    let active = (8, h(10), h(5), 2, 0, Some(h(6)));
    let next = (8, h(11), h(7), 3, 1, Some(h(8)));
    let mut visited = Vec::new();
    let choice = certified::first_eligible(vec![active, next], |target| {
        visited.push(target.2);
        let daa = if target == active { 4 } else { 7 };
        Ok(worker.certificate_in_window(target, target.1, daa, Some(5))?.then_some(target))
    }).unwrap();
    assert_eq!(visited, [active.2, next.2]);
    assert_eq!(choice, Some(next));
    assert!(worker.certificate_in_window(active, active.1, 5, Some(5)).unwrap());
    assert!(worker.certificate_in_window(active, active.1, 8, Some(5)).unwrap());
    assert!(worker.certificate_in_window(active, next.1, 4, Some(5)).is_err());
    assert!(worker.certificate_in_window(active, active.1, 9, Some(5)).is_err());
    for cut in [None, Some(9), Some(u64::MAX)] {
        assert!(worker.certificate_in_window(active, active.1, 4, cut).is_err());
    }
}

#[test]
fn certified_pre_fence_origin_never_releases_a_reserved_assignment_or_generation() {
    let dir = tempfile::tempdir().unwrap();
    let mut policy = terms();
    policy.version = CycleLeaseV1::CERTIFIED_SUCCESSOR;
    let mut saved = attempt(&policy, 5);
    saved.lease.role_epoch = 2;
    saved.lease.seal_intents();
    let mut worker = source(dir.path(), policy);
    worker.reserve(&saved, 5).unwrap();
    let h = Hash64::from_u64_word;
    for (assignment, generation) in [(h(5), 2), (h(5), 3), (h(7), 2)] {
        let target = (8, h(11), assignment, generation, 0, Some(h(6)));
        assert!(worker.certificate_in_window(target, target.1, 4, Some(5)).is_err());
    }
    assert_eq!(worker.attempts, [saved]);
}

#[test]
fn certified_drafting_defers_conflicts_but_preserves_snapshot_errors() {
    let h = Hash64::from_u64_word;
    let pending = (5, h(31), h(7), 3, 1, Some(h(32)));
    let active = (5, h(21), h(6), 2, 0, Some(h(22)));
    let mut policy = terms();
    policy.version = CycleLeaseV1::CERTIFIED_SUCCESSOR;
    let mut proposed = attempt(&policy, 7).lease;
    proposed.role_epoch = 3;
    proposed.seal_intents();
    let mut prior = attempt(&policy, 5).lease;
    prior.role_epoch = 1;
    prior.seal_intents();
    let selected = certified::first_eligible(vec![pending, active], |t| {
        if t == pending && native::blocks_exchange(&proposed, &prior) { return Ok(None); }
        Ok(Some(t))
    }).unwrap();
    assert_eq!(selected, Some(active));
    let expiry = proposed.phases.lead_ms + 10;
    let selected = certified::first_eligible(vec![pending, active], |t| {
        let start = if t == pending { expiry } else { expiry + 1 };
        Ok(native::within_preparation(&proposed, start, 11)?.then_some(t))
    }).unwrap();
    assert_eq!(selected, Some(active));
    for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::InvalidData] {
        let err = certified::first_eligible(vec![pending, active], |t| {
            assert_eq!(t, pending);
            Err::<Option<()>, _>(io::Error::from(kind))
        }).unwrap_err();
        assert_eq!(err.kind(), kind);
    }
}

#[test]
fn certified_collector_skips_an_incomplete_successor_without_rebinding() {
    use certified::Request;
    let dir = tempfile::tempdir().unwrap();
    let mut policy = terms();
    policy.version = CycleLeaseV1::CERTIFIED_SUCCESSOR;
    let mut worker = source(dir.path(), policy.clone());
    let active = attempt(&policy, 5);
    let mut pending = attempt(&policy, 6);
    pending.lease.role_epoch = 1;
    pending.lease.first_sequence = 8;
    pending.lease.end_sequence_exclusive = 12;
    pending.lease.seal_intents();
    assert!(!worker.certified_intent_ready(Request::Collect, &pending).unwrap());
    assert!(!worker.certified_intent_ready(Request::Poll { fresh: false }, &pending).unwrap());
    let peer = Request::Reply { assignment: active.lease.role_assignment, fresh: true };
    assert!(!worker.certified_intent_ready(peer, &pending).unwrap());
    assert!(worker.certified_intent_ready(peer, &active).unwrap());
    worker.reserve(&active, 5).unwrap();
    worker.reserve(&pending, 5).unwrap();
    for seat in 0..4 {
        // Presence only makes the collector selectable, never fundable.
        std::fs::write(dir.path().join(worker.peer_record(active.lease.id(), seat).name), []).unwrap();
    }
    assert!(!worker.certified_intent_ready(Request::Collect, &pending).unwrap());
    assert!(worker.certified_intent_ready(Request::Collect, &active).unwrap());
    let mut rebound = pending.clone();
    rebound.lease.first_sequence += 1;
    rebound.lease.seal_intents();
    assert!(worker.certified_intent_ready(Request::Collect, &rebound).is_err());
    assert!(worker.certified_intent_ready(Request::Poll { fresh: true }, &rebound).is_err());
    assert_eq!(worker.attempts, [active, pending]);
}

#[test]
fn certified_reorg_cannot_replace_the_assignment_in_a_reserved_generation() {
    let dir = tempfile::tempdir().unwrap();
    let mut policy = terms();
    policy.version = CycleLeaseV1::CERTIFIED_SUCCESSOR;
    let mut worker = source(dir.path(), policy.clone());
    let mut original = attempt(&policy, 5);
    original.lease.role_epoch = 3;
    original.lease.seal_intents();
    assert_eq!(worker.reserve(&original, 5).unwrap(), 0);
    let mut replacement = original.clone();
    replacement.lease.role_assignment = Hash64::from_u64_word(70);
    replacement.lease.source_anchor = Hash64::from_u64_word(71);
    replacement.lease.seal_intents();
    assert!(worker.certified_intent_ready(certified::Request::Poll { fresh: true }, &replacement).is_err());
    assert!(worker.reserve(&replacement, 6).is_err());
    assert_eq!(worker.reserve(&original, 6).unwrap(), 0);
    assert_eq!(worker.attempts, [original]);
}

#[test]
fn certified_poll_and_submission_rotate_independently_even_after_a_failed_read() {
    use certified::{Request, Turns};
    let h = Hash64::from_u64_word;
    let pending = (5, h(31), h(7), 3, 0, Some(h(32)));
    let active = (5, h(21), h(6), 2, 0, Some(h(22)));
    let mut turns = Turns::default();
    let poll = Request::Poll { fresh: true };
    for (request, expected) in [
        (poll, pending),
        (Request::Collect, pending),
        (Request::Poll { fresh: false }, active),
        (Request::Collect, active),
        (poll, pending),
        (Request::Collect, pending),
    ] {
        let mut targets = [pending, active];
        turns.order(request, &mut targets);
        // An unclassified wait must still stop the current pass.
        let result = certified::first_eligible(targets.to_vec(), |target| {
            assert_eq!(target, expected);
            Err::<Option<()>, _>(io::ErrorKind::WouldBlock.into())
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let mut reply = [pending];
        turns.order(Request::Reply { assignment: pending.2, fresh: false }, &mut reply);
        assert_eq!(reply, [pending]);
    }
    let mut only = [active];
    turns.order(poll, &mut only);
    turns.order(poll, &mut only);
    assert_eq!(only, [active]);
}

#[test]
fn certified_socket_turn_preserves_only_the_other_bounded_lease_until_reselection() {
    let mut turns = certified::Turns::default();
    let h = Hash64::from_u64_word;
    let (active, pending, stale) = (h(1), h(2), h(3));
    let first = turns.exchange(7, pending, true);
    assert!(first.current(7, pending));
    assert!(!first.retained(7, active));
    let second = turns.exchange(7, active, true);
    assert!(second.retained(7, pending));
    assert!(!second.current(7, pending));
    assert!(!second.retained(6, pending));
    assert!(!second.retained(7, stale));
    let resumed = turns.exchange(7, pending, true);
    assert!(resumed.current(7, pending));
    assert!(resumed.retained(7, active));
    assert!(!resumed.current(7, active));
    // No other committee selected: reclaim any stale occupied seat.
    assert!(!turns.exchange(7, pending, true).retained(7, active));
    let imported = turns.exchange(8, active, true);
    assert!(!imported.retained(7, active));
    assert!(!imported.retained(8, pending));
    turns.clear_exchange();
    assert!(!turns.exchange(8, pending, true).retained(8, active));
    assert!(!turns.exchange(8, active, false).retained(8, pending));
}

#[test]
fn resumed_complete_successor_yields_exchange_to_active_without_releasing_its_intent() {
    use certified::Request;
    let dir = tempfile::tempdir().unwrap();
    let mut policy = terms();
    policy.version = CycleLeaseV1::CERTIFIED_SUCCESSOR;
    let mut original = source(dir.path(), policy.clone());
    let active = attempt(&policy, 5);
    let mut pending = attempt(&policy, 6);
    pending.lease.role_epoch = 1;
    pending.lease.first_sequence = 8;
    pending.lease.end_sequence_exclusive = 12;
    pending.lease.seal_intents();
    for attempt in [&active, &pending] {
        original.reserve(attempt, 5).unwrap();
    }
    let mut reopened = source(dir.path(), policy);
    for index in 0..2 {
        let path = dir.path().join(format!("resident-cycle-lease-{}-{index}.intent", original.id));
        reopened.attempts.push(borsh::from_slice(&std::fs::read(path).unwrap()).unwrap());
    }
    let poll = Request::Poll { fresh: false };
    for seat in 0..4 {
        assert!(reopened.certified_intent_ready(poll, &pending).unwrap());
        // Availability hints only. Empty content cannot provide signatures.
        std::fs::write(dir.path().join(reopened.peer_record(pending.lease.id(), seat).name), []).unwrap();
    }
    assert!(!reopened.certified_intent_ready(poll, &pending).unwrap());
    assert!(reopened.certified_intent_ready(Request::Collect, &pending).unwrap());
    assert!(reopened.certified_intent_ready(poll, &active).unwrap());
    assert!(!reopened.certified_intent_ready(Request::Collect, &active).unwrap());
    assert_eq!(reopened.reserve(&pending, 19).unwrap(), 1);
    assert!(reopened.reserve(&pending, 20).is_err());
    assert_eq!(reopened.attempts, original.attempts);
}

#[test]
fn compact_records_keep_all_seats_and_retry_debits_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut policy = terms();
    policy.version = CycleLeaseV1::CERTIFIED_SUCCESSOR;
    policy.maximum_exchange_attempts_per_peer = 1;
    let mut worker = source(dir.path(), policy.clone());
    let lease = attempt(&policy, 5).lease.id();
    let other = attempt(&policy, 6).lease.id();
    for seat in 0..4 {
        let peer = worker.peer_record(lease, seat);
        assert!(peer.name.len() <= 255);
        assert!(!peer.present(dir.path()).unwrap());
        peer.retain(dir.path(), &[seat]).unwrap();
        assert_eq!(peer.read(dir.path(), MAX_CONSENT).unwrap(), Some(vec![seat]));
        assert!(!worker.peer_record(other, seat).present(dir.path()).unwrap());
        assert!(peer.retain(dir.path(), &[seat + 1]).is_err());
    }
    assert!(worker.send_record(lease, 3, u16::MAX).name.len() <= 255);
    assert!(worker.reserve_exchange(lease, 3, b"original", || Ok(())).unwrap());
    let resumed = source(dir.path(), policy);
    assert!(!resumed.reserve_exchange(lease, 3, b"original", || Ok(())).unwrap());
    assert!(resumed.reserve_exchange(lease, 3, b"changed", || Ok(())).is_err());
    assert!(resumed.reserve_exchange(other, 3, b"other", || Ok(())).unwrap());
    assert!(resumed.reserve_exchange(lease, 2, b"original", || Ok(())).unwrap());
    worker.id = Hash64::from_u64_word(111);
    assert!(!worker.peer_record(lease, 0).present(dir.path()).unwrap());
}

#[test]
fn certified_idle_exchange_skips_only_its_own_history_before_drafting() {
    use certified::Request;
    let dir = tempfile::tempdir().unwrap();
    let mut policy = terms();
    policy.version = CycleLeaseV1::CERTIFIED_SUCCESSOR;
    let mut worker = source(dir.path(), policy.clone());
    let saved = attempt(&policy, 5);
    worker.reserve(&saved, 5).unwrap();
    let lease = &saved.lease;
    let target = (5, lease.source_anchor, lease.role_assignment, lease.role_epoch, 0, Some(policy.initial_authority));
    let poll = Request::Poll { fresh: false };
    let unavailable = || Err::<Option<(Attempt, ())>, _>(io::Error::from(io::ErrorKind::WouldBlock));
    assert!(worker.eligible_draft(Request::Collect, target, unavailable).unwrap().is_none());
    assert!(worker.eligible_draft(poll, target, unavailable).is_err());
    for seat in 0..4 {
        worker.peer_record(lease.id(), seat).retain(dir.path(), &[seat]).unwrap();
    }
    assert!(worker.eligible_draft(poll, target, unavailable).unwrap().is_none());
    assert!(worker.eligible_draft(Request::Collect, target, unavailable).is_err());
    let reply = Request::Reply { assignment: lease.role_assignment, fresh: false };
    assert!(worker.eligible_draft(reply, target, unavailable).is_err());
    let mut other = target;
    other.1 = Hash64::from_u64_word(71);
    assert!(worker.eligible_draft(poll, other, unavailable).is_err());
    let mut changed = saved.clone();
    changed.lease.first_sequence += 1;
    changed.lease.seal_intents();
    assert!(worker.eligible_draft(Request::Collect, target, || Ok(Some((changed, ())))).is_err());
    assert_eq!(worker.attempts, [saved]);
}

#[tokio::test]
async fn separate_collectors_use_the_signed_seat_not_the_transport_slot() {
    use std::net::TcpListener;
    let dir = tempfile::tempdir().unwrap();
    let mut worker = source(dir.path(), terms());
    let h = Hash64::from_u64_word;
    let (a,b) = (TcpListener::bind("127.0.0.1:0").unwrap(), TcpListener::bind("127.0.0.1:0").unwrap());
    let prior = CollectorPeer { epoch: 11, lease:h(1), seat:1, address:a.local_addr().unwrap() };
    let next = CollectorPeer { lease:h(2), address:b.local_addr().unwrap(), ..prior };
    let budget = Duration::from_secs(2);
    let wake = super::super::super::dial::Wake::default();
    for (peer, lane) in [(prior,1), (next,2)] {
        let turn = worker.turns.exchange(11, peer.lease, true);
        assert_eq!(worker.free_lane(peer, &turn), Some(lane));
        worker.dials.start_reserved((peer,h(3),h(4)),lane,peer.address,budget,wake.clone(),None).unwrap();
        assert_eq!(worker.free_lane(peer, &turn), None);
        tokio::time::timeout(budget, wake.notified()).await.unwrap();
    }
    let turn = worker.turns.exchange(11, prior.lease, true);
    assert!(worker.free_lane(next, &turn).is_none());
    for (peer, lane) in [(next,2), (prior,1)] {
        let ready = worker.dials.take(|(p, ..)| p == peer).unwrap();
        assert_eq!((ready.key.0.seat, ready.peer, ready.address), (1,lane,peer.address));
        ready.stream(budget).unwrap();
        assert!(worker.dials.lane_key(lane).is_none());
    }
    assert!(!worker.dials.pending());
}
