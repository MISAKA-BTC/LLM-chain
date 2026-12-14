use super::*;
use kaspa_hashes::Hash64 as Hash;

fn hash(x: u64) -> Hash {
    Hash::from_u64_word(x)
}

fn decision<'a>(roster: &'a [Seat<'a>]) -> FrozenDecision<'a> {
    FrozenDecision {
        network: hash(1),
        genesis: hash(2),
        parent: hash(3),
        prerequisite_state: hash(4),
        prior_policy: hash(5),
        generation: 2,
        roster_generation: 7,
        roster,
        proposal: hash(6),
        opens_daa: 10,
        expires_daa: 18,
        activation_daa: 20,
        minimum_notice: 3,
        authority: Authority::ActiveDual { next_policy: hash(7), descriptor: hash(8) },
    }
}

fn roster(keys: &[Vec<u8>]) -> Vec<Seat<'_>> {
    keys.iter().enumerate().map(|(i, k)| Seat { id: hash(i as u64), operator: hash(i as u64 + 10), keys: k }).collect()
}

#[test]
fn checks_all_roster_rows_and_each_key_even_for_nonvoters() {
    let keys: Vec<_> = (1..=7).map(|i| vec![i; KEY_PAIR_BYTES]).collect();
    let seats = roster(&keys);
    let ctx = decision(&seats);
    let sig = vec![0; SIGNATURE_PAIR_BYTES];
    let votes = [0, 1, 2, 3].map(|i| (i, sig.as_slice()));
    assert_eq!(ctx.verify_yes(17, &votes), Err(Rejection::InsufficientQuorum));
    for n in [0, 1, 3, 5, 6] {
        assert_eq!(decision(&seats[..n]).transcript(), Err(Rejection::InvalidRoster));
    }
    for field in 0..4 {
        let mut bad = seats.clone();
        let mut mixed = keys[6].clone();
        match field {
            0 => bad[6].id = seats[0].id,
            1 => bad[6].operator = seats[0].operator,
            _ => {
                let cut = KEY_PAIR_BYTES - slh::PK_LEN;
                let range = if field == 2 { 0..cut } else { cut..KEY_PAIR_BYTES };
                mixed[range.clone()].copy_from_slice(&keys[0][range]);
                bad[6].keys = &mixed;
            }
        }
        assert_eq!(decision(&bad).transcript(), Err(Rejection::InvalidRoster));
    }
}

#[test]
fn no_implicit_downgrade_or_window_extension() {
    let keys: Vec<_> = (1..=4).map(|i| vec![i; KEY_PAIR_BYTES]).collect();
    let rows = roster(&keys);
    let ctx = decision(&rows);
    let sig = vec![0; SIGNATURE_PAIR_BYTES];
    for indices in [[0, 1, 1], [0, 1, 4], [2, 1, 0]] {
        assert_eq!(ctx.verify_yes(17, &indices.map(|i| (i, sig.as_slice()))), Err(Rejection::InvalidVotes));
    }
    let slh_only = [0, 1, 2].map(|i| (i, &sig[..slh::SIG_LEN]));
    assert_eq!(ctx.verify_yes(17, &slh_only), Err(Rejection::InvalidVotes));
    assert_eq!(ctx.verify_yes(18, &[]), Err(Rejection::ActivationWindowMissed));
    assert_eq!(ctx.verify_yes(19, &[]), Err(Rejection::OutsideVotingWindow));
    assert_eq!(FrozenDecision { generation: u64::MAX, ..ctx }.transcript(), Err(Rejection::InvalidGeneration));
    assert_eq!(FrozenDecision { authority: Authority::Halted, ..ctx }.verify_yes(17, &slh_only), Err(Rejection::Halted));
    assert_eq!(
        FrozenDecision { authority: Authority::FreezeMlDsa87 { plan: hash(10) }, ..ctx }.transcript(),
        Err(Rejection::InvalidRoster)
    );
}

#[test]
fn same_seat_and_message_for_both_signatures_and_separate_emergency_decisions() {
    use fips205::traits::{KeyGen, SerDes, Signer};
    use libcrux_ml_dsa::ml_dsa_87 as ml;
    use rand_core::SeedableRng;
    let dual = [1u8, 2, 3, 4].map(|i| ml::generate_key_pair([i; 32]));
    let recovery = [1u8, 2, 3, 4].map(|i| slh::KG::keygen_from_seed(&[i + 4; 32], &[i + 8; 32], &[i + 12; 32]));
    let slh_keys = recovery.each_ref().map(|(pk, _)| pk.clone().into_bytes().to_vec());
    let dual_keys: Vec<_> =
        dual.iter().zip(&slh_keys).map(|(pair, k)| [pair.verification_key.as_slice(), k.as_slice()].concat()).collect();
    let normal_rows = roster(&dual_keys);
    let recovery_rows = roster(&slh_keys);
    let normal = decision(&normal_rows);
    let freeze = FrozenDecision { authority: Authority::FreezeMlDsa87 { plan: hash(11) }, ..decision(&recovery_rows) };
    let activate = FrozenDecision {
        authority: Authority::ActivateRecovery {
            plan: hash(11),
            freeze_decision: hash(12),
            successor_policy: hash(13),
            successor_descriptor: hash(14),
        },
        ..freeze
    };
    let mut rng = rand_chacha::ChaCha20Rng::from_seed([20; 32]);
    for ctx in [normal, freeze, activate] {
        let (digest, domain, policy) = ctx.transcript().unwrap();
        let sigs = [0usize, 1, 3].map(|i| {
            let mut sig = Vec::new();
            if policy == SignaturePolicy::Both {
                sig.extend_from_slice(ml::sign(&dual[i].signing_key, digest.as_byte_slice(), domain, [25; 32]).unwrap().as_slice());
            }
            sig.extend_from_slice(&recovery[i].1.try_sign_with_rng(&mut rng, digest.as_byte_slice(), domain, false).unwrap());
            sig
        });
        let votes = [(0, sigs[0].as_slice()), (1, sigs[1].as_slice()), (3, sigs[2].as_slice())];
        assert_eq!(ctx.verify_yes(17, &votes), Ok(()));
        assert_eq!(ctx.verify_yes(17, &votes[..2]), Err(Rejection::InsufficientQuorum));
        for other in [
            FrozenDecision { network: hash(55), ..ctx },
            FrozenDecision { roster_generation: 9, ..ctx },
            FrozenDecision { proposal: hash(99), ..ctx },
        ] {
            assert_eq!(other.verify_yes(17, &votes), Err(Rejection::InvalidSignature));
        }
        if policy == SignaturePolicy::Both {
            let mut mixed = sigs[0].clone();
            let offset = SIGNATURE_PAIR_BYTES - slh::SIG_LEN;
            mixed[offset..].copy_from_slice(&sigs[1][offset..]);
            assert_eq!(ctx.verify_yes(17, &[(0, &mixed), votes[1], votes[2]]), Err(Rejection::InvalidSignature));
        } else {
            let changed = match ctx.authority {
                Authority::FreezeMlDsa87 { .. } => Authority::FreezeMlDsa87 { plan: hash(49) },
                Authority::ActivateRecovery { plan, successor_policy, successor_descriptor, .. } => {
                    Authority::ActivateRecovery { plan, freeze_decision: hash(45), successor_policy, successor_descriptor }
                }
                _ => unreachable!(),
            };
            assert_eq!(FrozenDecision { authority: changed, ..ctx }.verify_yes(17, &votes), Err(Rejection::InvalidSignature));
            let other = if domain == FREEZE { activate } else { freeze };
            assert_eq!(other.verify_yes(17, &votes), Err(Rejection::InvalidSignature));
        }
    }
}
