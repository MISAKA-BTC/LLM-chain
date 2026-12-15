use super::*;
use crate::mldsa87_primitives::p2pkh_mldsa87_spk;
use fips205::{
    slh_dsa_shake_256s::KG,
    traits::{KeyGen, SerDes, Signer},
};
use libcrux_ml_dsa::ml_dsa_87::{generate_key_pair, sign};
use rand::{SeedableRng, rngs::StdRng};

fn hash(word: u64) -> Hash64 {
    Hash64::from_u64_word(word)
}

fn point(word: u64, daa_score: u64) -> PrecutPointV1 {
    PrecutPointV1 { block: hash(word), daa_score, utxo_commitment: hash(word + 100) }
}

#[test]
fn precut_native_consent_and_frozen_balance() {
    let context = PrecutContextV1 {
        network: hash(1),
        genesis: hash(2),
        base: point(3, 10),
        prior_policy: hash(4),
        prior_policy_generation: 2,
        first_daa: 11,
        last_daa: 17,
        cut_daa: 20,
    };
    let inclusion = point(5, 15);
    let parent = point(6, 18);
    let old = generate_key_pair([1; 32]);
    let old_key = old.verification_key.as_slice();
    let old_owner = blake2b_512_address_payload(old_key);
    let source = UtxoEntry::new(42, p2pkh_mldsa87_spk(&old_owner.as_bytes()), 9, false);
    let new = generate_key_pair([2; 32]);
    let (slh_pk, slh_sk) = KG::keygen_from_seed(&[3; 32], &[4; 32], &[5; 32]);
    let new_keys = [new.verification_key.as_slice(), &slh_pk.into_bytes()].concat();
    let new_owner = blake2b_512_address_payload(new.verification_key.as_slice());
    let (target, _) = AccountPolicy::prepare(context.network, new_owner, None, &new_keys, false).unwrap();
    let outpoint = TransactionOutpoint::new(hash(7), 0);
    let unsigned_outpoint = TransactionOutpoint::new(hash(7), 1);
    let unsigned_source = UtxoEntry { amount: 21, ..source.clone() };

    let consent = PrecutConsentV1 {
        version: 1,
        context,
        outpoint,
        old_utxo: old_utxo_commitment(&source),
        old_owner,
        new_owner,
        new_keys: target.key_commitment,
        right_generation: 0,
        nonce: 0,
        expires_daa: 18,
    };
    let digest = consent.signing_digest();
    let old_signature = sign(&old.signing_key, digest.as_byte_slice(), RELEASE, [6; 32]).unwrap();
    let wrong_domain = sign(&old.signing_key, digest.as_byte_slice(), POSSESSION, [6; 32]).unwrap();
    let ml_signature = sign(&new.signing_key, digest.as_byte_slice(), POSSESSION, [7; 32]).unwrap();
    let slh_signature = slh_sk.try_sign_with_rng(&mut StdRng::from_seed([8; 32]), digest.as_byte_slice(), POSSESSION, false).unwrap();
    let signatures = [ml_signature.as_slice(), &slh_signature].concat();
    let witness =
        |release, possession| PrecutWitnessV1 { old_key, old_signature: release, new_keys: &new_keys, new_signatures: possession };
    let valid_witness = || witness(old_signature.as_slice(), &signatures);
    let find = |id| (id == outpoint).then_some(&source);
    let original = PrecutInventoryV1::new(context).unwrap();
    let mut state = original.clone();
    let view = |inclusion| PrecutAcceptanceV1 {
        selected_base: context.base,
        inclusion,
        prior_policy: context.prior_policy,
        prior_policy_generation: context.prior_policy_generation,
    };
    let accept = |state: &mut PrecutInventoryV1, body, proof, point| state.accept(body, proof, view(point), find, find);

    for altered in [
        PrecutConsentV1 { nonce: 1, ..consent },
        PrecutConsentV1 { right_generation: 1, ..consent },
        PrecutConsentV1 { context: PrecutContextV1 { prior_policy_generation: 3, ..context }, ..consent },
        PrecutConsentV1 { context: PrecutContextV1 { genesis: hash(90), ..context }, ..consent },
        PrecutConsentV1 { context: PrecutContextV1 { base: point(91, 10), ..context }, ..consent },
        PrecutConsentV1 { outpoint: unsigned_outpoint, ..consent },
        PrecutConsentV1 { old_utxo: old_utxo_commitment(&unsigned_source), ..consent },
        PrecutConsentV1 { expires_daa: 14, ..consent },
        PrecutConsentV1 { expires_daa: 17, ..consent },
    ] {
        assert!(accept(&mut state, altered, valid_witness(), inclusion).is_err());
    }
    assert!(accept(&mut state, consent, valid_witness(), point(5, 18)).is_err());
    let wrong_view = PrecutAcceptanceV1 { prior_policy_generation: 3, ..view(inclusion) };
    assert!(state.accept(consent, valid_witness(), wrong_view, find, find).is_err());
    let wrong_view = PrecutAcceptanceV1 { selected_base: point(91, 10), ..view(inclusion) };
    assert!(state.accept(consent, valid_witness(), wrong_view, find, find).is_err());
    assert!(state.accept(consent, valid_witness(), view(inclusion), find, |_| None).is_err());
    assert!(state.accept(consent, valid_witness(), view(inclusion), find, |_| Some(&unsigned_source)).is_err());
    assert!(accept(&mut state, consent, witness(wrong_domain.as_slice(), &signatures), inclusion).is_err());
    assert!(accept(&mut state, consent, witness(old_signature.as_slice(), ml_signature.as_slice()), inclusion).is_err());
    let mut corrupted = signatures.clone();
    corrupted[MLDSA87_SIGNATURE_LEN] ^= 1;
    assert!(accept(&mut state, consent, witness(old_signature.as_slice(), &corrupted), inclusion).is_err());
    assert_eq!(accept(&mut state, consent, valid_witness(), inclusion), Ok(()));
    assert_eq!(accept(&mut state, consent, valid_witness(), inclusion), Err("precut nonce already used"));

    let policy = (context.prior_policy, context.prior_policy_generation);
    let rows = [(outpoint, source.clone()), (unsigned_outpoint, unsigned_source.clone())];
    let selected = |candidate| [context.base, inclusion, parent].contains(&candidate);
    let result = state.finalize(parent, 22, policy, rows.clone(), selected).unwrap();
    assert_eq!((result.migrated_total, result.frozen_total), (42, 21));
    assert_eq!(result.rows[0], PrecutRowV1 { outpoint, original: source.clone(), migration: Some(consent) });
    assert_eq!(result.rows[1], PrecutRowV1 { outpoint: unsigned_outpoint, original: unsigned_source.clone(), migration: None });
    let permutation = state.finalize(parent, 22, policy, rows.clone().into_iter().rev(), selected).unwrap();
    assert_eq!(result, permutation);
    assert!(state.finalize(parent, 19, policy, rows.clone(), selected).is_err());
    assert!(state.finalize(parent, 22, policy, [rows[0].clone(), rows[0].clone()], selected).is_err());
    assert!(state.finalize(parent, 22, policy, rows.clone(), |candidate| candidate != context.base).is_err());

    let spent = state.finalize(parent, 20, policy, [rows[1].clone()], selected).unwrap();
    assert_eq!((spent.migrated_total, spent.frozen_total), (0, 21));
    let changed = state.finalize(parent, 20, policy, [(outpoint, unsigned_source)], selected).unwrap();
    assert_eq!((changed.migrated_total, changed.frozen_total), (0, 21));
    let expired = state.finalize(point(8, 19), 20, policy, rows.clone(), selected).unwrap();
    assert_eq!((expired.migrated_total, expired.frozen_total), (0, 63));

    let changed_policy = state.finalize(parent, 20, (context.prior_policy, 3), rows.clone(), selected).unwrap();
    assert_eq!((changed_policy.migrated_total, changed_policy.frozen_total), (0, 63));

    let other_branch = |candidate| [context.base, parent].contains(&candidate);
    let rolled_back = state.finalize(parent, 20, policy, rows.clone(), other_branch).unwrap();
    assert_eq!((rolled_back.migrated_total, rolled_back.frozen_total), (0, 63));
    assert_eq!(rolled_back, original.finalize(parent, 20, policy, rows, selected).unwrap());
    assert_ne!((result.migration, result.frozen_assets), (rolled_back.migration, rolled_back.frozen_assets));
}
