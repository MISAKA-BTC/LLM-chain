use super::*;
use crate::{
    palw_state_v2::PalwBondKeyV2,
    palw_tb1::{bootstrap::Tb1BootstrapPlan, common_role::promotion::Position, signatures},
    tx::TransactionOutpoint,
};
use libcrux_ml_dsa::ml_dsa_87;

fn id(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn pos(n: u64) -> Position {
    Position { edge: n, blue: n * 2, daa: n }
}
fn w(a: u64, b: u64) -> Window {
    Window { open: pos(a), close: pos(b) }
}

/// Synthetic public records. The release assembly, signatures, quorum and
/// shuffle are real. Candidate admission is exercised by the intent tests.
fn retained(purpose: Purpose) -> (Contract, ReturnFreeze, StoredElection) {
    let pairs = (1..=4u8).map(|slot| ml_dsa_87::generate_key_pair([slot; 32])).collect::<Vec<_>>();
    let holder_keys =
        pairs.iter().map(|pair| MLDSA87VerificationKey::new(pair.verification_key.as_slice().try_into().unwrap())).collect::<Vec<_>>();
    let coordinates = Tb1BootstrapPlan::coordinates();
    let roster = Tb1Roster { holder_keys: &holder_keys, coordinates: &coordinates, f: 1 };
    let c = Contract {
        transition: Transition { network: id(1), genesis: id(2), predecessor: id(3), generation: 4 },
        authority: id(4),
        rules: id(5),
        reservations: id(6),
        max_candidates: 8,
        closed: 10,
        holder_root: Hash64::from_bytes(roster.root().unwrap()),
        calendar: Calendar {
            incumbent_until: pos(40),
            certification: w(20, 30),
            ordinary: w(40, 50),
            replay: w(50, 60),
            same_successor: w(60, 70),
            recovery_registration: w(70, 90),
            recovery_start: w(90, 100),
            recovery_term: w(90, 150),
        },
        ordinary: Lane {
            candidates: id(10),
            vss: id(11),
            qualification: id(12),
            release_from: 12,
            release_until: 19,
            registrations: vec![w(25, 35)],
        },
        independent: Lane {
            candidates: id(13),
            vss: id(14),
            qualification: id(15),
            release_from: 12,
            release_until: 19,
            registrations: vec![w(70, 80), w(80, 90)],
        },
    };
    let returned = ReturnFreeze {
        closed: 100,
        certify: w(112, 118),
        start: w(126, 130),
        lane: Lane {
            candidates: id(16),
            vss: id(17),
            qualification: id(18),
            release_from: 102,
            release_until: 110,
            registrations: vec![w(118, 125)],
        },
    };
    let (lane, authority, closed, freeze) = match purpose {
        Purpose::Return => (&returned.lane, id(75), returned.closed, returned.plan(&c, id(75)).unwrap().freeze),
        Purpose::Ordinary => (&c.ordinary, c.authority, c.closed, c.freeze(purpose).unwrap()),
        Purpose::Independent => (&c.independent, c.authority, c.closed, c.freeze(purpose).unwrap()),
    };
    let round = purpose.round(c.transition, c.rules, authority);
    let context =
        Tb1ReleaseContext { round_ref: round.as_byte_slice(), freeze_id: freeze.as_bytes(), qual_root: lane.qualification.as_bytes() };
    let cut = Tb1ReleaseCut {
        context,
        closed_at: closed,
        stable_at: closed + 1,
        release_from: lane.release_from,
        deadline_exclusive: lane.release_until,
        certificate_at: lane.release_until - 1,
    };
    let q = Tb1Qualification {
        round_ref: context.round_ref,
        qual_root: context.qual_root,
        roster,
        preparation_deadline: closed,
        dealers: &[0, 1, 3],
    };
    let shares: Vec<Vec<_>> = (0..4)
        .map(|i| {
            q.dealers
                .iter()
                .map(|&dealer| {
                    let mut b = [0; 66];
                    b[65] = (dealer * 5 + i + 7) as u8;
                    (dealer, Tb1Field::from_bytes(&b).unwrap())
                })
                .collect()
        })
        .collect();
    let rows: Vec<_> =
        shares.iter().enumerate().map(|(holder_slot, shares)| Tb1HolderRelease { context, holder_slot, shares }).collect();
    let limits = PublicationLimits::for_native_batch(100_000, &q).unwrap();
    let signatures: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(slot, row)| {
            let msg = signatures::release_message(row, limits.message_bytes).unwrap();
            // One wrong domain in the middle of the original selected batch.
            let domain = if slot == 1 { signatures::RELEASE_CONTEXT } else { purpose.domain() };
            ml_dsa_87::sign(&pairs[slot].signing_key, &msg, domain, [0; 32]).unwrap()
        })
        .collect();
    let signed: BTreeMap<_, _> = rows
        .into_iter()
        .enumerate()
        .map(|(i, row)| (i, Tb1SignedRelease { row, accepted_position: lane.release_from, signature: signatures[i].as_slice() }))
        .collect();
    let batch = id(45);
    let (result, seed, cert) = authenticate(batch, &cut, &q, &signed, limits, purpose).unwrap();
    let mut candidates: Vec<_> =
        (1..=8).map(|n| CommonRoleSeat { operator: id(n), bond: PalwBondKeyV2(TransactionOutpoint::new(id(200 + n), 0)) }).collect();
    candidates.sort_by_key(|s| s.operator);
    let roster = Roster::draw(round, freeze, &seed, &candidates, lane.registrations.clone()).unwrap();
    let election = Election { contract: c.id(), purpose, result, roster, keys: (20..28).map(id).collect() };
    let stored = StoredElection::retain(election, batch, &cut, &q, &signed, &cert).unwrap();
    (c, returned, stored)
}

#[test]
fn reopens_each_domain_with_original_support_and_recomputes_the_whole_draw() {
    for purpose in [Purpose::Ordinary, Purpose::Independent, Purpose::Return] {
        let (c, returning, saved) = retained(purpose);
        let bytes = borsh::to_vec(&saved).unwrap();
        let restored: StoredElection = borsh::from_slice(&bytes).unwrap();
        assert_eq!(restored, saved);
        assert_eq!(restored.releases.iter().map(|r| r.ordinal).collect::<Vec<_>>(), [0, 2, 3]);
        assert!(borsh::from_slice::<StoredElection>(&bytes[..bytes.len() - 1]).is_err());
        let context = (purpose == Purpose::Return).then_some((&returning, id(75)));
        let election = restored.reopen(&c, context).unwrap();
        assert_eq!(election.roster.ranked, saved.ranked);
        assert_eq!(election.ranked_keys(), saved.keys);
        assert_eq!(election.result(), saved.result());
        if purpose == Purpose::Return {
            assert!(restored.reopen(&c, None).is_err());
            assert!(restored.reopen(&c, Some((&returning, id(76)))).is_err());
        } else {
            assert!(restored.reopen(&c, Some((&returning, id(75)))).is_err());
        }
        let mut altered = c;
        altered.transition.generation += 1;
        assert!(restored.reopen(&altered, context).is_err());
    }
}

#[test]
fn absent_or_altered_release_evidence_never_yields_a_usable_election() {
    let (c, _, saved) = retained(Purpose::Independent);
    let reject = |change: fn(&mut StoredElection)| {
        let mut altered = saved.clone();
        change(&mut altered);
        assert!(altered.reopen(&c, None).is_err());
    };
    reject(|s| s.ranked.swap(4, 5));
    reject(|s| s.keys.swap(6, 7));
    reject(|s| s.releases[1].signature[5] ^= 1);
    reject(|s| s.releases[0].ordinal = 1);
    reject(|s| s.releases[0].accepted = 18);
    reject(|s| s.releases.truncate(2));
    reject(|s| s.releases[0].shares[1][0] = 2);
    reject(|s| s.dealers.swap(1, 2));
    reject(|s| s.holders.swap(1, 2));
    reject(|s| s.certificate_at = 19);
    reject(|s| s.stable_at = 12);
    reject(|s| s.purpose = Purpose::Ordinary);
    reject(|s| s.batch = id(401));
    reject(|s| s.result = id(402));
}
