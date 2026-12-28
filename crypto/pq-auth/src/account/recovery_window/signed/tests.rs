use super::*;
use fips205::traits::{KeyGen, SerDes, Signer};
use libcrux_ml_dsa::ml_dsa_87 as ml;
use rand_core::SeedableRng;

// Share the three key pairs and seven SLH signatures across both outcomes and all rejection cases.
#[test]
fn signed_recovery_rechecks_credentials_and_binds_settlement_to_the_selected_request() {
    let hash = Hash64::from_u64_word;
    let ml = ml::generate_key_pair([1; 32]);
    let keys = [2u8, 5, 8].map(|seed| slh::KG::keygen_from_seed(&[seed; 32], &[seed + 1; 32], &[seed + 2; 32]));
    let [old, cancellation_key, new] = keys.each_ref().map(|(pk, _)| pk.clone().into_bytes());
    let [recovery, cancellation, successor] = [0usize, 1, 2];
    let mut rng = rand_chacha::ChaCha20Rng::from_seed([11; 32]);
    let mut sign = |key: usize, message: Hash64, domain: &[u8]| {
        keys[key].1.try_sign_with_rng(&mut rng, message.as_byte_slice(), domain, false).unwrap().to_vec()
    };
    let old_keys = [ml.verification_key.as_slice(), &old].concat();
    let owner = kaspa_hashes::blake2b_512_address_payload(ml.verification_key.as_slice());
    let (account, _) = AccountPolicy::prepare(hash(1), owner, None, &old_keys, true).unwrap();
    let terms = Terms {
        network: hash(1),
        genesis: hash(2),
        plan: hash(3),
        successor_policy: hash(4),
        account,
        cancellation_key,
        wait: 3,
        max_lifetime: 10,
    };
    let consent = terms.consent_id().unwrap();
    let ml_sig = ml::sign(&ml.signing_key, consent.as_byte_slice(), CONSENT, [12; 32]).unwrap();
    let slh_sig = sign(recovery, consent, CONSENT);
    let both = [ml_sig.as_slice(), slh_sig.as_slice()].concat();
    let cancel_pop = sign(cancellation, consent, CANCEL_POSSESSION);
    let enrolled = terms.enroll(&old_keys, &both, &cancel_pop).unwrap();
    assert_eq!(enrolled.id(), consent);
    assert!(terms.enroll(&old_keys, &both, &slh_sig).is_err());
    let wrong_keys = [ml.verification_key.as_slice(), &new].concat();
    assert!(terms.enroll(&wrong_keys, &both, &cancel_pop).is_err());
    for offset in [0, ml_sig.as_slice().len()] {
        let mut bad = both.clone();
        bad[offset] ^= 1;
        assert!(terms.enroll(&old_keys, &bad, &cancel_pop).is_err());
    }
    assert!(Terms { cancellation_key: old, ..terms }.enroll(&old_keys, &both, &cancel_pop).is_err());
    assert!(Terms { wait: 0, ..terms }.consent_id().is_err());
    assert!(Terms { wait: 11, ..terms }.consent_id().is_err());
    for other in [
        Terms { network: hash(9), ..terms },
        Terms { genesis: hash(9), ..terms },
        Terms { plan: hash(9), ..terms },
        Terms { successor_policy: hash(9), ..terms },
        Terms { cancellation_key: new, ..terms },
        Terms { account: AccountPolicy { generation: 1, ..account }, ..terms },
        Terms { account: AccountPolicy { require_both_for_spend: false, ..account }, ..terms },
        Terms { wait: 4, ..terms },
        Terms { max_lifetime: 11, ..terms },
    ] {
        assert_ne!(other.consent_id().unwrap(), consent);
    }

    let selected = Selected {
        enrollment: &enrolled,
        registered: Some(consent),
        current: account,
        freeze: hash(5),
        activation: hash(6),
        crypto_generation: 7,
        activation_daa: 20,
        frozen: true,
        active: true,
        dependencies_healthy: true,
        recovery_healthy: true,
        cancellation_healthy: true,
    };
    let initial = selected.initial(12).unwrap();
    let accepted = Position { block: hash(21), index: 2, daa: 21 };
    let at = Position { block: hash(24), index: 1, daa: 24 };
    let expires = 30;
    let request = selected.request(&initial, expires, &new).unwrap();
    assert_eq!(selected.request_at(&initial, 19, expires, &new), Err(Error::TooEarly));
    assert_eq!(selected.request_at(&initial, 21, 23, &new), Err(Error::Window));
    assert_eq!(selected.request_at(&initial, 21, 32, &new), Err(Error::Window));
    assert_eq!(selected.request_at(&initial, 21, expires, &new), Ok(request));
    let id = request.id;
    assert_eq!(request.successor_key, slh_commitment(&new));
    for invalid in [old, cancellation_key, [0; slh::PK_LEN]] {
        assert!(selected.request(&initial, expires, &invalid).is_err());
    }
    let authorization = sign(recovery, id, REQUEST);
    let possession = sign(successor, id, REQUEST_POSSESSION);
    let proof = Proof { successor: &new, authorization: &authorization, possession: &possession };
    let submit = Signed::Request { expires, proof };
    // Existing one-step domains and request/settlement domains cannot substitute for one another.
    use crate::account::isolated_recovery as legacy;
    assert!(!check(&old, &authorization, id, legacy::AUTHORIZE));
    assert!(!check(&new, &possession, id, legacy::POSSESSION));
    assert!(!check(&old, &authorization, id, FINALIZE));
    assert!(!check(&new, &possession, id, FINAL_POSSESSION));
    let no_cancellation = Selected { cancellation_healthy: false, ..selected };
    assert_eq!(no_cancellation.plan(&initial, accepted, submit), Err(Error::Unauthorized));
    let mut too_long = authorization.clone();
    too_long.push(0);
    for bad in [
        Proof { authorization: &too_long, ..proof },
        Proof { authorization: &possession, ..proof },
        Proof { possession: &authorization, ..proof },
        Proof { possession: &possession[1..], ..proof },
    ] {
        let invalid = Signed::Request { expires, proof: bad };
        assert_eq!(selected.plan(&initial, accepted, invalid), Err(Error::Unauthorized));
    }
    assert!(selected.plan(&initial, accepted, Signed::Request { expires: expires - 1, proof }).is_err());
    let mut state = initial;
    assert_eq!(selected.apply(&mut state, Position { daa: 19, ..accepted }, submit), Err(Error::TooEarly));
    assert_eq!(state, initial);
    let start = selected.apply(&mut state, accepted, submit).unwrap();
    let pending = state;
    assert_ne!(selected.request(&selected.initial(13).unwrap(), expires, &new).unwrap().id, id);
    assert_eq!(pending.next_nonce(), 13);
    assert_eq!(pending.pending_at(at.daa).unwrap(), Some(Pending { request, accepted, earliest: at.daa }));

    let message = settlement(id, accepted);
    let signature = sign(cancellation, message, CANCEL);
    let release = sign(recovery, message, FINALIZE);
    let fresh = sign(successor, message, FINAL_POSSESSION);
    let final_proof = Proof { successor: &new, authorization: &release, possession: &fresh };
    let cancel = Signed::Cancel { id, accepted, signature: &signature };
    let finish = Signed::Finalize { id, accepted, proof: final_proof };
    for bad in [
        Proof { authorization: &authorization, ..final_proof },
        Proof { possession: &possession, ..final_proof },
        Proof { authorization: &signature, ..final_proof },
        Proof { successor: &cancellation_key, ..final_proof },
    ] {
        let invalid = Signed::Finalize { id, accepted, proof: bad };
        assert_eq!(selected.plan(&pending, at, invalid), Err(Error::Unauthorized));
    }
    for wrong in [&cancel_pop, &release, &fresh] {
        let invalid = Signed::Cancel { id, accepted, signature: wrong };
        assert_eq!(selected.plan(&pending, at, invalid), Err(Error::Unauthorized));
    }
    for changed in [
        Selected { registered: None, ..selected },
        Selected { registered: Some(hash(9)), ..selected },
        Selected { current: AccountPolicy { generation: 1, ..account }, ..selected },
        Selected { freeze: hash(9), ..selected },
        Selected { activation: hash(9), ..selected },
        Selected { crypto_generation: 8, ..selected },
        Selected { activation_daa: 19, ..selected },
        Selected { frozen: false, ..selected },
        Selected { dependencies_healthy: false, ..selected },
        Selected { recovery_healthy: false, ..selected },
        Selected { cancellation_healthy: false, ..selected },
        Selected { active: false, ..selected },
    ] {
        assert!(changed.plan(&initial, accepted, submit).is_err(), "{changed:?}");
        assert!(changed.plan(&pending, at, finish).is_err(), "{changed:?}");
    }

    for daa in [23, 30, 31] {
        let pos = Position { block: hash(daa), daa, ..at };
        let mut copy = pending;
        match daa {
            23 => assert_eq!(selected.apply(&mut copy, pos, finish), Err(Error::TooEarly)),
            30 => {
                let undo = selected.apply(&mut copy, pos, finish).unwrap();
                assert_eq!(copy.successor(), Some((1, request.successor_key)));
                undo.undo(pos, &mut copy).unwrap();
            }
            _ => assert_eq!(selected.apply(&mut copy, pos, finish), Err(Error::NoPending)),
        }
        assert_eq!(copy, pending);
    }

    // Re-accept the identical signed request. Supply the correct local anchor,
    // so only settlement signature verification can reject the old signatures.
    for sibling in [Position { block: hash(22), ..accepted }, Position { index: 3, ..accepted }, Position { daa: 20, ..accepted }] {
        let mut branch = initial;
        let _undo = selected.apply(&mut branch, sibling, submit).unwrap();
        let replay_cancel = Signed::Cancel { id, accepted: sibling, signature: &signature };
        let replay_finish = Signed::Finalize { id, accepted: sibling, proof: final_proof };
        assert_eq!(selected.plan(&branch, at, replay_cancel), Err(Error::Unauthorized));
        assert_eq!(selected.plan(&branch, at, replay_finish), Err(Error::Unauthorized));
    }

    let degraded = Selected { active: false, recovery_healthy: false, ..selected };
    for unavailable in [
        Selected { cancellation_healthy: false, ..degraded },
        Selected { dependencies_healthy: false, ..degraded },
        Selected { registered: None, ..degraded },
    ] {
        assert!(unavailable.plan(&pending, at, cancel).is_err());
    }
    // A successful preview under one prefix does not grant a future application.
    assert!(selected.plan(&pending, at, finish).is_ok());
    assert_eq!(degraded.apply(&mut state, at, finish), Err(Error::Unauthorized));
    assert_eq!(state, pending);
    let revoke = degraded.apply(&mut state, at, cancel).unwrap();
    assert_eq!(state.pending_at(at.daa), Ok(None));
    assert_eq!(state.successor(), None);
    assert_eq!(state.next_nonce(), 13);
    let later = Position { index: 2, ..at };
    assert_eq!(selected.plan(&state, later, finish), Err(Error::NoPending));
    assert_eq!(selected.plan(&state, later, submit), Err(Error::Unauthorized));
    revoke.undo(at, &mut state).unwrap();
    assert_eq!(state, pending);

    let finalize = selected.apply(&mut state, at, finish).unwrap();
    assert_eq!(state.successor(), Some((1, request.successor_key)));
    assert_eq!(selected.request(&state, expires, &new), Err(Error::Finalized));
    assert_eq!(state.original(), account);
    assert_eq!(state.pending_at(at.daa), Ok(None));
    assert_eq!(state.next_nonce(), 13);
    assert_eq!(selected.plan(&state, later, cancel), Err(Error::Finalized));
    finalize.undo(at, &mut state).unwrap();
    assert_eq!(state, pending);
    start.undo(accepted, &mut state).unwrap();
    assert_eq!(state, initial);
}
