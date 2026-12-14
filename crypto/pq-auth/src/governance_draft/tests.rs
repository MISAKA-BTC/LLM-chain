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
    let dual = [1u8, 2, 3, 4, 5, 6, 7].map(|i| ml::generate_key_pair([i; 32]));
    let recovery = [1u8, 2, 3, 4, 5, 6, 7].map(|i| slh::KG::keygen_from_seed(&[i + 10; 32], &[i + 20; 32], &[i + 30; 32]));
    let slh_keys = recovery.each_ref().map(|(pk, _)| pk.clone().into_bytes().to_vec());
    let dual_keys: Vec<_> =
        dual.iter().zip(&slh_keys).map(|(pair, k)| [pair.verification_key.as_slice(), k.as_slice()].concat()).collect();
    let normal_rows = roster(&dual_keys);
    let recovery_rows = roster(&slh_keys);
    let normal = decision(&normal_rows[..4]);
    let seven = decision(&normal_rows);
    let enrolled = decision(&recovery_rows[..4]);
    // Simulate a selected parent after the freeze took effect. The caller
    // supplies the authenticated snapshot, not the quorum verifier.
    let plan = EmergencyPlan {
        restrictions: hash(11),
        frozen_policy: hash(17),
        successor_policy: hash(13),
        successor_descriptor: hash(14),
        minimum_notice: 3,
    };
    let pin = plan.commitment(&enrolled).unwrap();
    let freeze = FrozenDecision { authority: Authority::FreezeMlDsa87 { plan: pin }, proposal: hash(10), ..enrolled };
    let freeze_id = freeze.transcript().unwrap().0;
    let mut verified = None;
    let activate = FrozenDecision {
        parent: hash(15),
        prerequisite_state: hash(16),
        prior_policy: hash(17),
        generation: freeze.generation + 1,
        proposal: hash(18),
        opens_daa: 21,
        expires_daa: 29,
        activation_daa: 31,
        authority: Authority::ActivateRecovery {
            plan: pin,
            freeze_decision: freeze_id,
            successor_policy: hash(13),
            successor_descriptor: hash(14),
        },
        ..freeze
    };
    let mut rng = rand_chacha::ChaCha20Rng::from_seed([20; 32]);
    let three = &[0u8, 1, 3][..];
    let five = &[0u8, 1, 3, 4, 6][..];
    for (ctx, daa, indices) in [(normal, 17, three), (seven, 17, five), (freeze, 17, three), (activate, 28, three)] {
        let (digest, domain, policy) = ctx.transcript().unwrap();
        let sigs: Vec<_> = indices
            .iter()
            .map(|&slot| {
                let i = usize::from(slot);
                let mut sig = Vec::new();
                if policy == SignaturePolicy::Both {
                    sig.extend_from_slice(
                        ml::sign(&dual[i].signing_key, digest.as_byte_slice(), domain, [25; 32]).unwrap().as_slice(),
                    );
                }
                sig.extend_from_slice(&recovery[i].1.try_sign_with_rng(&mut rng, digest.as_byte_slice(), domain, false).unwrap());
                sig
            })
            .collect();
        let votes: Vec<_> = indices.iter().copied().zip(sigs.iter().map(Vec::as_slice)).collect();
        match ctx.authority {
            Authority::FreezeMlDsa87 { .. } => {
                assert_eq!(ctx.verify_update(daa, &votes), Err(Rejection::WrongRecoveryContext));
                for changed in [
                    EmergencyPlan { restrictions: hash(502), ..plan },
                    EmergencyPlan { successor_descriptor: hash(503), ..plan },
                    EmergencyPlan { minimum_notice: 1, ..plan },
                ] {
                    assert!(matches!(changed.verify_freeze(pin, ctx, daa, &votes), Err(Rejection::WrongRecoveryContext)));
                }
                let stale = FrozenDecision { roster_generation: 6, ..ctx };
                assert!(matches!(plan.verify_freeze(pin, stale, daa, &votes), Err(Rejection::WrongRecoveryContext)));
                assert!(matches!(plan.verify_freeze(hash(504), ctx, daa, &votes), Err(Rejection::WrongRecoveryContext)));
                verified = Some(plan.verify_freeze(pin, ctx, daa, &votes).unwrap());
            }
            Authority::ActivateRecovery { .. } => {
                assert_eq!(ctx.verify_update(daa, &votes), Err(Rejection::WrongRecoveryContext));
                let proof = verified.as_ref().unwrap();
                assert_eq!(proof.verify_successor(Some(freeze_id), &ctx, daa, &votes), Ok(()));
                for absent in [None, Some(hash(44))] {
                    assert_eq!(proof.verify_successor(absent, &ctx, daa, &votes), Err(Rejection::WrongRecoveryContext));
                }
                for replacement in [
                    FrozenDecision { parent: freeze.parent, ..ctx },
                    FrozenDecision { generation: freeze.generation, ..ctx },
                    FrozenDecision { prior_policy: freeze.prior_policy, ..ctx },
                    FrozenDecision { roster_generation: freeze.roster_generation + 1, ..ctx },
                    FrozenDecision { opens_daa: freeze.activation_daa - 1, ..ctx },
                    FrozenDecision { minimum_notice: 0, ..ctx },
                ] {
                    assert_eq!(
                        proof.verify_successor(Some(freeze_id), &replacement, daa, &votes),
                        Err(Rejection::WrongRecoveryContext)
                    );
                }
            }
            _ => assert_eq!(ctx.verify_update(daa, &votes), Ok(())),
        }
        assert_eq!(ctx.verify_yes(daa, &votes[..votes.len() - 1]), Err(Rejection::InsufficientQuorum));
        for other in [
            FrozenDecision { network: hash(55), ..ctx },
            FrozenDecision { roster_generation: 9, ..ctx },
            FrozenDecision { proposal: hash(99), ..ctx },
        ] {
            assert_eq!(other.verify_yes(daa, &votes), Err(Rejection::InvalidSignature));
        }
        if policy == SignaturePolicy::Both {
            let mut mixed = sigs[0].clone();
            let offset = SIGNATURE_PAIR_BYTES - slh::SIG_LEN;
            mixed[offset..].copy_from_slice(&sigs[1][offset..]);
            let mut altered = votes.clone();
            altered[0].1 = &mixed;
            assert_eq!(ctx.verify_yes(daa, &altered), Err(Rejection::InvalidSignature));

            // Use the MAD2 admission domain on the identical digest, with a
            // correct SLH signature. Only the ML signing purpose differs.
            let model_domain = b"MISAKA/private/MAD2/MODEL_ADMISSION/ballot/v2";
            let model = ml::sign(&dual[0].signing_key, digest.as_byte_slice(), model_domain, [26; 32]).unwrap();
            let mut replay = sigs[0].clone();
            replay[..offset].copy_from_slice(model.as_slice());
            altered[0].1 = &replay;
            assert_eq!(ctx.verify_yes(daa, &altered), Err(Rejection::InvalidSignature));

            let changed = Authority::ActiveDual { next_policy: hash(7), descriptor: hash(49) };
            assert_eq!(FrozenDecision { authority: changed, ..ctx }.verify_yes(daa, &votes), Err(Rejection::InvalidSignature));
        } else {
            let changed = match ctx.authority {
                Authority::FreezeMlDsa87 { .. } => Authority::FreezeMlDsa87 { plan: hash(49) },
                Authority::ActivateRecovery { plan, successor_policy, successor_descriptor, .. } => {
                    for stale in [
                        FrozenDecision { parent: freeze.parent, ..ctx },
                        FrozenDecision { prerequisite_state: freeze.prerequisite_state, ..ctx },
                        FrozenDecision { prior_policy: freeze.prior_policy, ..ctx },
                        FrozenDecision { generation: freeze.generation, ..ctx },
                    ] {
                        assert_eq!(stale.verify_yes(daa, &votes), Err(Rejection::InvalidSignature));
                    }
                    Authority::ActivateRecovery { plan, freeze_decision: hash(45), successor_policy, successor_descriptor }
                }
                _ => unreachable!(),
            };
            assert_eq!(FrozenDecision { authority: changed, ..ctx }.verify_yes(daa, &votes), Err(Rejection::InvalidSignature));
            // Check the other operation inside its own acceptance window.
            let (other, daa) = if domain == FREEZE { (activate, 28) } else { (freeze, 17) };
            assert_eq!(other.verify_yes(daa, &votes), Err(Rejection::InvalidSignature));
        }
    }
}
