//! Native validation only. No clock override, network preset or signing service.
use super::*;
use libcrux_ml_dsa::ml_dsa_87;

fn h(i: u64) -> Hash64 {
    Hash64::from_u64_word(i)
}

fn rules(interval_ms: u64) -> Rules {
    Rules {
        version: VERSION,
        origin_ms: 10_000,
        interval_ms,
        slot_limit: 32,
        order: [2, 0, 1, 3],
        max_faults: 1,
        quorum: 3,
        max_skew_ms: 10,
        signature_ms: 10,
        propagation_ms: 20,
        verification_ms: 15,
    }
}

fn sample(r: &Rules) -> (SelectedParent, Authority, Original) {
    let parent = SelectedParent {
        network: h(1),
        genesis: h(2),
        rules: r.id(),
        block: h(3),
        state_root: h(4),
        clock_ms: r.origin_ms,
        daa: 6,
        last_slot: Some(2),
    };
    let authority = Authority {
        kind: Stage::Genesis,
        id: h(5),
        term: h(6),
        first_slot: 3,
        end_slot: 23,
        active_mask: 15,
        keys: std::array::from_fn(|i| [1 + i as u8; MLDSA87_PUBKEY_LEN]),
    };
    let original = Original {
        purpose: Purpose::Register,
        round: None,
        id: h(7),
        fees: h(8),
        reservation: h(9),
        deadline_ms: 100_000,
        deadline_daa: 50,
    };
    (parent, authority, original)
}

#[test]
fn absolute_slots_are_half_open_and_rules_fix_every_timing_bound() {
    let r = rules(1_000);
    assert_eq!(borsh::to_vec(&r).unwrap().len(), 64);
    assert_ne!(r.id(), rules(2_000).id());
    assert_eq!(r.processing_ms().unwrap(), 110);
    assert_eq!(r.proposal_window(3).unwrap(), 13_010..13_880);
    assert!(r.slot(9_999).is_err());
    assert_eq!(r.slot(10_000).unwrap(), 0);
    assert_eq!(r.slot(10_999).unwrap(), 0);
    assert_eq!(r.slot(11_000).unwrap(), 1);
    assert_eq!(r.slot(41_999).unwrap(), 31);
    assert!(r.slot(42_000).is_err());
    assert!(r.proposal_window(32).is_err());
    for invalid in [
        Rules { version: 6, ..r },
        Rules { order: [3, 2, 0, 3], ..r },
        Rules { quorum: 2, ..r },
        Rules { max_faults: 2, ..r },
        Rules { origin_ms: 0, ..r },
        Rules { origin_ms: u64::MAX, ..r },
        Rules { interval_ms: 500, ..r },
        Rules { interval_ms: 0, ..r },
        Rules { slot_limit: u64::MAX, ..r },
        Rules { slot_limit: 0, ..r },
        Rules { max_skew_ms: 445, ..r },
        Rules { max_skew_ms: u64::MAX, ..r },
        Rules { signature_ms: 0, ..r },
        Rules { verification_ms: u64::MAX, ..r },
        Rules { propagation_ms: u64::MAX, ..r },
    ] {
        assert_ne!(invalid.id(), r.id());
        assert!(invalid.slot(10_000).is_err());
    }
    assert!(Rules { max_skew_ms: 444, ..r }.validate().is_ok());
}

#[test]
fn stalled_parent_does_not_reassign_an_expired_seat_or_backfill_gaps() {
    for r in [rules(1_000), rules(2_000)] {
        let (parent, mut a, original) = sample(&r);
        let at = |slot| r.proposal_window(slot).unwrap().start;
        a.active_mask &= !(1 << 2);
        assert!(prepare(&r, &parent, &a, &original, at(3)).is_err());
        let next = prepare(&r, &parent, &a, &original, at(4)).unwrap();
        assert_eq!((next.seat, next.slot), (0, 4));
        assert!(prepare(&r, &parent, &a, &original, at(7)).is_err());
        assert!(prepare(&r, &parent, &a, &original, at(23)).is_err());
        let resumed = SelectedParent { last_slot: Some(4), ..parent };
        a.first_slot = 4;
        a.active_mask = 15;
        assert!(prepare(&r, &resumed, &a, &original, at(4)).is_err());
        assert!(prepare(&r, &resumed, &a, &original, at(3)).is_err());
        a.first_slot = 5;
        assert_eq!(prepare(&r, &resumed, &a, &original, at(5)).unwrap().seat, 2);
        for mask in [0, 3, 16, 255] {
            a.active_mask = mask;
            assert!(prepare(&r, &resumed, &a, &original, at(6)).is_err());
        }
        a.active_mask = 15;
        a.keys[1] = a.keys[0];
        assert!(prepare(&r, &resumed, &a, &original, at(6)).is_err());
    }
}

#[test]
fn authority_stages_do_not_mint_rounds_or_extend_original_deadlines() {
    let r = rules(1_000);
    let (parent, mut a, o) = sample(&r);
    let stamp = 13_100;
    for wrong in [
        Original { deadline_ms: stamp, ..o },
        Original { deadline_daa: parent.daa, ..o },
        Original { fees: Hash64::default(), ..o },
        Original { reservation: Hash64::default(), ..o },
        Original { id: Hash64::default(), ..o },
        Original { round: Some(h(12)), ..o },
        Original { purpose: Purpose::InitialLease, ..o },
    ] {
        assert!(prepare(&r, &parent, &a, &wrong, stamp).is_err());
    }
    for time in [13_009, 13_880] {
        assert!(prepare(&r, &parent, &a, &o, time).is_err());
    }
    assert!(prepare(&r, &SelectedParent { clock_ms: stamp, ..parent }, &a, &o, stamp).is_err());
    assert!(prepare(&r, &parent, &a, &Original { purpose: Purpose::Start, ..o }, stamp).is_ok());
    for (kind, purpose) in [
        (Stage::Start, Purpose::InitialLease),
        (Stage::Lease, Purpose::Vss),
        (Stage::Lease, Purpose::ExecCertificate),
        (Stage::Lease, Purpose::PanelShare),
        (Stage::Succession, Purpose::Handover),
        (Stage::Recovery, Purpose::Recovery),
    ] {
        a.kind = kind;
        let round = (kind == Stage::Lease).then_some(h(77));
        assert!(prepare(&r, &parent, &a, &Original { purpose, round, ..o }, stamp).is_ok());
        assert!(prepare(&r, &parent, &a, &o, stamp).is_err());
        let wrong = round.is_none().then_some(h(77));
        assert!(prepare(&r, &parent, &a, &Original { purpose, round: wrong, ..o }, stamp).is_err());
    }
}

fn signed(request: SigningRequest) -> [u8; MLDSA87_SIGNATURE_LEN] {
    let key = ml_dsa_87::generate_key_pair([15 + request.seat(); 32]);
    ml_dsa_87::sign(&key.signing_key, request.message(), request.domain(), [0; 32]).unwrap().as_slice().try_into().unwrap()
}

#[test]
fn a_stalled_parent_needs_three_live_clocks_and_the_exact_backup_signature() {
    let r = rules(2_000);
    let (parent, mut a, o) = sample(&r);
    a.active_mask = 0b1011; // unavailable primary is seat 2
    a.keys = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([15 + i as u8; 32]).verification_key.as_slice().try_into().unwrap());
    let stamp = 18_100;
    let s = prepare(&r, &parent, &a, &o, stamp).unwrap();
    assert_eq!(s.seat, 0);
    let clock = |seat, time| s.time_request(&r, &a, seat, time);
    for (seat, time) in [(0, stamp - 11), (0, stamp + 31), (2, stamp), (4, stamp), (255, stamp)] {
        assert!(clock(seat, time).is_err());
    }
    let votes = [0, 1, 3].map(|seat| {
        let time_ms = stamp + u64::from(seat);
        TimeVote { seat, time_ms, signature: signed(clock(seat, time_ms).unwrap()) }
    });
    let producer = s.carrier_request(&r, &a, &votes).unwrap();
    let first = clock(0, stamp).unwrap();
    let SigningAction::Persist(row) = first.reserve(None).unwrap() else { panic!() };
    assert_eq!(first.key(), producer.key());
    let restored = borsh::from_slice(&borsh::to_vec(&row).unwrap()).unwrap();
    let SigningAction::Persist(done) = producer.reserve(Some(restored)).unwrap() else { panic!() };
    assert_eq!(first.reserve(Some(done)).unwrap(), SigningAction::ReplayOnly);
    assert_eq!(producer.reserve(Some(done)).unwrap(), SigningAction::ReplayOnly);
    assert!(clock(0, stamp + 1).unwrap().reserve(Some(done)).is_err());
    let changed = SelectedParent { block: h(100), ..parent };
    let other = prepare(&r, &changed, &a, &o, stamp).unwrap().time_request(&r, &a, 0, stamp).unwrap();
    assert_eq!(first.key(), other.key());
    assert!(other.reserve(Some(done)).is_err());
    let proof = Proof { votes, signature: signed(producer) };
    let raw = borsh::to_vec(&proof).unwrap();
    assert_eq!(raw.len(), PROOF_BYTES);
    let mut reopened: Proof = borsh::from_slice(&raw).unwrap();
    let verify_here = |proof: &Proof| verify(&r, &parent, &a, &o, stamp, proof);
    assert_eq!(verify_here(&reopened).unwrap().statement(), &s);
    assert!(verify(&r, &changed, &a, &o, stamp, &proof).is_err());
    assert!(verify(&r, &parent, &a, &Original { fees: h(99), ..o }, stamp, &proof).is_err());
    assert!(verify(&r, &parent, &a, &o, stamp + 1, &proof).is_err());
    reopened.signature[0] ^= 1;
    assert!(verify_here(&reopened).is_err());
    reopened = proof.clone();
    reopened.votes[2].signature[0] ^= 1;
    assert!(verify_here(&reopened).is_err());
    reopened.votes[2] = reopened.votes[0].clone();
    assert!(verify_here(&reopened).is_err());
    reopened = proof.clone();
    reopened.votes.swap(0, 1);
    assert!(verify_here(&reopened).is_err());
}

#[test]
fn paid_actions_require_a_w13_lease_an_unspent_slot_and_the_original_deadlines() {
    assert_eq!(borsh::to_vec(&Purpose::NextLease).unwrap(), [16]);
    for version in 1..=5 {
        let r = Rules { version, ..rules(1000) };
        let (parent, mut authority, mut original) = sample(&r);
        assert_eq!(r.permits(Stage::Genesis, Purpose::PaidOperator), version >= 4);
        for stage in [Stage::Start, Stage::Lease, Stage::Succession, Stage::Recovery] {
            assert!(!r.permits(stage, Purpose::PaidOperator));
        }
        for p in [Purpose::PaidJob, Purpose::PaidOriginal, Purpose::PaidFacts, Purpose::PaidG14, Purpose::MinimalSecond, Purpose::PaidSupply, Purpose::PaidFinal] {
            for stage in [Stage::Genesis, Stage::Start, Stage::Succession, Stage::Recovery] {
                assert!(!r.permits(stage, p));
            }
            authority.kind = Stage::Lease;
            original.purpose = p;
            original.round = Some(h(10));
            let check = |view: &SelectedParent, row: &Original| prepare(&r, view, &authority, row, 13_011);
            assert_eq!(check(&parent, &original).is_ok(), version >= 4);
            assert!(check(&SelectedParent { last_slot: Some(3), ..parent }, &original).is_err());
            assert!(check(&parent, &Original { deadline_ms: 13_011, ..original }).is_err());
            assert!(check(&parent, &Original { deadline_daa: parent.daa, ..original }).is_err());
            assert!(check(&parent, &Original { fees: Hash64::default(), ..original }).is_err());
            assert!(check(&parent, &Original { round: None, ..original }).is_err());
        }
    }
}
