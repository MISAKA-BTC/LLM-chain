use super::*;
use crate::{palw_state_v2::PalwBondKeyV2, palw_tb1::common_role::CommonRoleSeat};
use libcrux_ml_dsa::ml_dsa_87;

fn id(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn point(n: u64) -> Position {
    Position { daa: n, blue: 2 * n, edge: n }
}

fn window(a: u64, b: u64) -> Window {
    Window { open: point(a), close: point(b) }
}

fn roster() -> Roster {
    Roster {
        round: id(4),
        freeze: id(5),
        ranked: (1..=6)
            .map(|i| CommonRoleSeat { operator: id(i), bond: PalwBondKeyV2(TransactionOutpoint::new(id(i + 20), 0)) })
            .collect(),
        windows: vec![window(20, 30), window(30, 40)],
    }
}

fn statement(roster: &Roster, ranked_keys: &[Hash64]) -> Statement {
    let transition = Transition { network: id(1), genesis: id(2), predecessor: id(3), generation: 2 };
    Statement::from_selected(transition, id(8), id(9), id(3), id(10), roster, ranked_keys, id(11), id(12), window(10, 20)).unwrap()
}

fn plan() -> Statement {
    statement(&roster(), &[1, 2, 3, 4, 5, 6].map(id))
}

fn ballots(s: &Statement, domain: &[u8]) -> (Keys, [Vec<u8>; 4]) {
    let pairs = [1, 2, 3, 4].map(|n| ml_dsa_87::generate_key_pair([n; 32]));
    let public = pairs.each_ref().map(|pair| pair.verification_key.as_slice().try_into().unwrap());
    let votes = std::array::from_fn(|seat| {
        let message = s
            .reserve_vote(&public, seat, point(10), |key, body| {
                assert_eq!((key, body), (s.transition.key(), s.id()));
                Ok(())
            })
            .unwrap();
        let mut vote = vec![seat as u8];
        vote.extend_from_slice(ml_dsa_87::sign(&pairs[seat].signing_key, &message, domain, [0; 32]).unwrap().as_slice());
        vote
    });
    (public, votes)
}

fn packet(s: &Statement, votes: &[Vec<u8>; 4], order: [usize; 3]) -> Vec<u8> {
    let mut out = TAG.to_vec();
    out.extend_from_slice(s.id().as_byte_slice());
    for i in order {
        out.extend_from_slice(&votes[i]);
    }
    out
}

#[test]
fn early_certificate_survives_retirement_but_does_not_appoint_four_seats() {
    use crate::palw_tb1::common_role::promotion::Status;
    let s = plan();
    let (keys, votes) = ballots(&s, DOMAIN);
    assert_eq!(CERTIFICATE_BYTES, 13956);
    let mut local = votes.each_ref().map(|vote| Some(vote.as_slice()));
    local[1] = local[0];
    let selected = s.packet_from_votes(&keys, local).unwrap().unwrap();
    assert_eq!(selected, packet(&s, &votes, [0, 2, 3]));
    local[2] = None;
    assert!(s.packet_from_votes(&keys, local).unwrap().is_none());
    let receipt = Accepted::from_quorum(&s, &keys, id(14), id(13), point(19), &selected, |signer| Ok(signer != 1)).unwrap();
    let bytes = borsh::to_vec(&receipt).unwrap();
    let mut reopened: Accepted = borsh::from_slice(&bytes).unwrap();
    assert_eq!(reopened, receipt);
    assert_eq!(reopened.verify(&s, &keys).unwrap(), [0, 2, 3]);
    assert_eq!(roster().replay(Some(point(20)), &[]).unwrap().status, Status::Waiting(0));
    assert_eq!(roster().replay(Some(point(45)), &[]).unwrap().status, Status::Exhausted);
    reopened.packet[HEADER_BYTES + 5] ^= 1;
    assert!(reopened.verify(&s, &keys).is_err());
    assert!(borsh::from_slice::<Accepted>(&bytes[..bytes.len() - 1]).is_err());
}

#[test]
fn changing_the_bound_procedure_invalidates_votes_even_with_a_fresh_header() {
    let s = plan();
    let (keys, votes) = ballots(&s, DOMAIN);
    let mut rank = roster();
    rank.ranked.swap(4, 5);
    let mut schedule = roster();
    schedule.windows[1].close = point(41);
    let original = [1, 2, 3, 4, 5, 6].map(id);
    for altered in [
        statement(&rank, &original),
        statement(&schedule, &original),
        statement(&roster(), &[1, 2, 3, 4, 5, 7].map(id)),
        Statement { transition: Transition { generation: 3, ..s.transition }, ..s },
        Statement { transition: Transition { network: id(22), ..s.transition }, ..s },
        Statement { transition: Transition { genesis: id(23), ..s.transition }, ..s },
        Statement { transition: Transition { predecessor: id(24), ..s.transition }, ..s },
        Statement { rules: id(25), ..s },
        Statement { parent_authority: id(26), ..s },
        Statement { parent_assignment: id(27), ..s },
        Statement { role_round: id(28), ..s },
        Statement { freeze: id(29), ..s },
        Statement { role_result: id(30), ..s },
        Statement { schedule: id(31), ..s },
        Statement { reservations: id(32), ..s },
        Statement { certification: window(10, 21), ..s },
    ] {
        assert_ne!(altered.id(), s.id());
        assert!(altered.verify_packet(&keys, &packet(&altered, &votes, [0, 1, 2])).is_err());
    }
}

#[test]
fn three_distinct_funded_predecessors_must_sign_the_same_domain_and_message() {
    let s = plan();
    let (mut keys, votes) = ballots(&s, DOMAIN);
    let correct = packet(&s, &votes, [0, 1, 2]);
    for order in [[0, 0, 2], [1, 0, 2], [0, 1, 1]] {
        assert!(s.verify_packet(&keys, &packet(&s, &votes, order)).is_err());
    }
    assert!(s.verify_packet(&keys, &correct[..correct.len() - VOTE_BYTES]).is_err());
    let (_, legacy) = ballots(&s, super::super::authorization::DOMAIN);
    assert!(s.verify_packet(&keys, &packet(&s, &legacy, [0, 1, 2])).is_err());
    let (_, mut mixed) = ballots(&Statement { schedule: id(33), ..s }, DOMAIN);
    mixed[0] = votes[0].clone();
    mixed[1] = votes[1].clone();
    assert!(s.verify_packet(&keys, &packet(&s, &mixed, [0, 1, 2])).is_err());
    assert!(Accepted::from_quorum(&s, &keys, id(15), id(14), point(10), &correct, |seat| Ok(seat != 2)).is_err());
    keys[3] = keys[0];
    assert!(s.verify_packet(&keys, &correct).is_err());
}

#[test]
fn certification_excludes_each_upper_bound_and_preserves_the_original_intent_on_reorg() {
    let s = plan();
    let (keys, votes) = ballots(&s, DOMAIN);
    let p = packet(&s, &votes, [1, 2, 3]);
    for at in [
        point(9),
        Position { daa: 20, ..point(19) },
        Position { blue: 40, ..point(19) },
        Position { edge: 20, ..point(19) },
        point(21),
    ] {
        assert!(s.reserve_vote(&keys, 1, at, |_, _| panic!("outside the original window")).is_err());
        assert!(Accepted::from_quorum(&s, &keys, id(14), id(13), at, &p, |_| Ok(true)).is_err());
    }
    let original = (s.transition.key(), s.id());
    let persist_once = |key, body| {
        if (key, body) == original { Ok(()) } else { Err(invalid("journal conflict")) }
    };
    let rival = Statement { ranking: id(99), ..s };
    assert_eq!(rival.transition.key(), original.0);
    assert!(rival.reserve_vote(&keys, 1, point(12), persist_once).is_err());
    assert_eq!(s.reserve_vote(&keys, 1, point(13), persist_once).unwrap(), s.message());
}

#[test]
fn retained_approval_binds_the_four_original_keys_including_the_absent_voter() {
    let s = plan();
    let (keys, votes) = ballots(&s, DOMAIN);
    let original = packet(&s, &votes, [0, 1, 3]);
    let receipt = Accepted::from_quorum(&s, &keys, id(14), id(13), point(10), &original, |seat| Ok(seat != 2)).unwrap();
    let root = holder_root(&keys).unwrap();
    assert!(StoredApproval::from_accepted(receipt.clone(), &keys, id(99)).is_err());
    let stored = StoredApproval::from_accepted(receipt.clone(), &keys, root).unwrap();
    let bytes = borsh::to_vec(&stored).unwrap();
    assert_eq!(bytes.len(), StoredApproval::BYTES);
    assert!(borsh::from_slice::<StoredApproval>(&bytes[..bytes.len() - 1]).is_err());
    let mut loaded: StoredApproval = borsh::from_slice(&bytes).unwrap();
    assert_eq!((loaded.block(), loaded.parent(), loaded.at()), (id(14), id(13), point(10)));
    assert_eq!(loaded.keys(), &keys);
    assert_eq!(loaded.reopen(&s, root).unwrap(), receipt);
    assert!(loaded.reopen(&s, id(99)).is_err());
    assert!(loaded.reopen(&Statement { schedule: id(42), ..s }, root).is_err());
    loaded.keys[2] = ml_dsa_87::generate_key_pair([9; 32]).verification_key.as_slice().try_into().unwrap();
    // Checking only the three signers would have missed this change.
    assert_eq!(loaded.receipt.verify(&s, loaded.keys()).unwrap(), [0, 1, 3]);
    assert!(loaded.reopen(&s, root).is_err());
}

#[test]
fn retained_approval_rechecks_quorum_and_original_child_bounds_after_deserialization() {
    let s = plan();
    let (keys, votes) = ballots(&s, DOMAIN);
    let original = packet(&s, &votes, [0, 1, 2]);
    let receipt = Accepted::from_quorum(&s, &keys, id(14), id(13), point(19), &original, |_| Ok(true)).unwrap();
    let root = holder_root(&keys).unwrap();
    let stored = StoredApproval::from_accepted(receipt, &keys, root).unwrap();
    let reject = |corrupt: StoredApproval| {
        let loaded: StoredApproval = borsh::from_slice(&borsh::to_vec(&corrupt).unwrap()).unwrap();
        assert!(loaded.reopen(&s, root).is_err());
    };
    for at in [point(9), Position { daa: 20, ..point(19) }, Position { blue: 40, ..point(19) }, Position { edge: 20, ..point(19) }] {
        let mut corrupt = stored.clone();
        corrupt.receipt.at = at;
        reject(corrupt);
    }
    let mut wrong_parent = stored.clone();
    wrong_parent.receipt.parent = stored.block();
    reject(wrong_parent);
    let mut repeated = stored.clone();
    repeated.receipt.packet[HEADER_BYTES + VOTE_BYTES..HEADER_BYTES + 2 * VOTE_BYTES].copy_from_slice(&votes[0]);
    reject(repeated);
    for index in 0..3 {
        let mut bad_signature = stored.clone();
        bad_signature.receipt.packet[HEADER_BYTES + index * VOTE_BYTES + 1] ^= 1;
        reject(bad_signature);
    }
}
