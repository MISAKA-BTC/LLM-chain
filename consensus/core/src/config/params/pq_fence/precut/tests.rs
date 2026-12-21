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

struct Rights {
    parent: PrecutPointV1,
    unlocked: Option<bool>,
    available: Option<bool>,
}

impl PrecutRightsV1 for Rights {
    fn source_unencumbered(&self, parent: PrecutPointV1, _: TransactionOutpoint, _: Hash64) -> Option<bool> {
        assert_eq!(parent, self.parent);
        self.unlocked
    }

    fn successor_available(&self, parent: PrecutPointV1, _: Hash64, _: Hash64) -> Option<bool> {
        assert_eq!(parent, self.parent);
        self.available
    }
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
    let acceptance_parent = point(10, 14);
    let rights = |parent| Rights { parent, unlocked: Some(true), available: Some(true) };
    let acceptance_rights = rights(acceptance_parent);
    let final_rights = rights(parent);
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
    let find = |id| Ok((id == outpoint).then_some(&source));
    let original = PrecutInventoryV1::new(context).unwrap();
    let mut state = original.clone();
    let view = |inclusion| PrecutAcceptanceV1 {
        selected_base: context.base,
        inclusion,
        selected_parent: acceptance_parent,
        prior_policy: context.prior_policy,
        prior_policy_generation: context.prior_policy_generation,
    };
    let accept =
        |state: &mut PrecutInventoryV1, body, proof, point| state.accept(body, proof, view(point), find, find, &acceptance_rights);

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
    // A selected child may share its parent's DAA without sharing its hash.
    assert!(accept(&mut state, consent, valid_witness(), acceptance_parent).is_err());
    assert!(accept(&mut state, consent, valid_witness(), point(5, 13)).is_err());
    assert_eq!(accept(&mut original.clone(), consent, valid_witness(), point(5, 14)), Ok(()));
    let wrong_view = PrecutAcceptanceV1 { prior_policy_generation: 3, ..view(inclusion) };
    assert!(state.accept(consent, valid_witness(), wrong_view, find, find, &acceptance_rights).is_err());
    let wrong_view = PrecutAcceptanceV1 { selected_base: point(91, 10), ..view(inclusion) };
    assert!(state.accept(consent, valid_witness(), wrong_view, find, find, &acceptance_rights).is_err());
    assert!(state.accept(consent, valid_witness(), view(inclusion), find, |_| Ok(None), &acceptance_rights).is_err());
    assert!(
        state.accept(consent, valid_witness(), view(inclusion), find, |_| Ok(Some(&unsigned_source)), &acceptance_rights).is_err()
    );
    assert!(accept(&mut state, consent, witness(wrong_domain.as_slice(), &signatures), inclusion).is_err());
    assert!(accept(&mut state, consent, witness(old_signature.as_slice(), ml_signature.as_slice()), inclusion).is_err());
    let mut corrupted = signatures.clone();
    corrupted[MLDSA87_SIGNATURE_LEN] ^= 1;
    assert!(accept(&mut state, consent, witness(old_signature.as_slice(), &corrupted), inclusion).is_err());
    for (unlocked, available, error) in [
        (Some(false), Some(true), "precut source is encumbered or successor unavailable"),
        (Some(true), Some(false), "precut source is encumbered or successor unavailable"),
        (None, Some(true), RIGHTS_UNAVAILABLE),
        (Some(true), None, RIGHTS_UNAVAILABLE),
    ] {
        let missing = Rights { parent: acceptance_parent, unlocked, available };
        assert_eq!(state.accept(consent, valid_witness(), view(inclusion), find, find, &missing), Err(error));
    }
    assert_eq!(accept(&mut state, consent, valid_witness(), inclusion), Ok(()));
    assert_eq!(accept(&mut state, consent, valid_witness(), inclusion), Err("precut nonce already used"));

    let mut alternative_keys = new_keys.clone();
    alternative_keys[MLDSA87_PUBKEY_LEN] ^= 1;
    let (alternative, _) = AccountPolicy::prepare(context.network, new_owner, None, &alternative_keys, false).unwrap();
    let conflict = PrecutConsentV1 {
        outpoint: unsigned_outpoint,
        old_utxo: old_utxo_commitment(&unsigned_source),
        new_keys: alternative.key_commitment,
        ..consent
    };
    let find_unsigned = |id| Ok((id == unsigned_outpoint).then_some(&unsigned_source));
    assert_eq!(
        state.accept(conflict, valid_witness(), view(inclusion), find_unsigned, find_unsigned, &acceptance_rights),
        Err("precut source is encumbered or successor unavailable")
    );

    let policy = (context.prior_policy, context.prior_policy_generation);
    let rows = [(outpoint, source.clone()), (unsigned_outpoint, unsigned_source.clone())];
    let selected = |candidate| [context.base, inclusion, parent].contains(&candidate);
    let result = state.finalize(parent, 22, policy, Ok(rows.clone()), selected, &final_rights).unwrap();
    assert_eq!((result.migrated_total, result.frozen_total), (42, 21));
    assert_eq!(result.rows[0], PrecutRowV1 { outpoint, original: source.clone(), migration: Some(consent) });
    assert_eq!(result.rows[1], PrecutRowV1 { outpoint: unsigned_outpoint, original: unsigned_source.clone(), migration: None });
    assert_eq!(result.parent, parent);
    // Two inputs may name one successor in the same block. Undo must
    // follow selected order and retain the first input's key constraint.
    {
        let mut pair = state.clone();
        let second = PrecutConsentV1 { outpoint: unsigned_outpoint, old_utxo: old_utxo_commitment(&unsigned_source), ..consent };
        let digest = second.signing_digest();
        let old_sig = sign(&old.signing_key, digest.as_byte_slice(), RELEASE, [9; 32]).unwrap();
        let ml = sign(&new.signing_key, digest.as_byte_slice(), POSSESSION, [10; 32]).unwrap();
        let slh = slh_sk.try_sign_with_rng(&mut StdRng::from_seed([11; 32]), digest.as_byte_slice(), POSSESSION, false).unwrap();
        let possession = [ml.as_slice(), &slh].concat();
        let keys = PrecutWitnessV1 { old_key, old_signature: old_sig.as_slice(), new_keys: &new_keys, new_signatures: &possession };
        let second_source = |id| Ok((id == unsigned_outpoint).then_some(&unsigned_source));
        pair.accept(second, keys, view(inclusion), second_source, second_source, &acceptance_rights).unwrap();
        let mut bytes = Vec::new();
        pair.write_checkpoint(&mut bytes).unwrap();
        let first_event = || Ok(PrecutReplayV1 { view: view(inclusion), consent, witness: valid_witness() });
        let second_event = || {
            Ok(PrecutReplayV1 {
                view: view(inclusion),
                consent: second,
                witness: PrecutWitnessV1 {
                    old_key,
                    old_signature: old_sig.as_slice(),
                    new_keys: &new_keys,
                    new_signatures: &possession,
                },
            })
        };
        let lookup = |_, id| Ok(rows.iter().find(|(k, _)| *k == id).map(|(_, v)| v.clone()));
        let replay =
            |events: [_; 2]| PrecutInventoryV1::restore_checkpoint(context, bytes.as_slice(), events, lookup, &acceptance_rights);
        assert!(replay([second_event(), first_event()]).is_err());
        let mut pair = replay([first_event(), second_event()]).unwrap();
        assert!(pair.revert(inclusion, consent).is_err());
        assert_eq!(pair.successors[&new_owner], (target.key_commitment, 2));
        assert_eq!(pair.finalize(parent, 22, policy, Ok(rows.clone()), selected, &final_rights).unwrap().migrated_total, 63);
        pair.revert(inclusion, second).unwrap();
        assert_eq!(pair.successors[&new_owner], (target.key_commitment, 1));
        assert_eq!(pair.finalize(parent, 22, policy, Ok(rows.clone()), selected, &final_rights).unwrap(), result);
        pair.revert(inclusion, consent).unwrap();
        assert!(pair.successors.is_empty());
    }
    {
        let mut checkpoint = Vec::new();
        state.write_checkpoint(&mut checkpoint).unwrap();
        let event = || Ok(PrecutReplayV1 { view: view(inclusion), consent, witness: valid_witness() });
        let read = |p, id| {
            assert!(p == context.base || p == acceptance_parent);
            assert_eq!(id, outpoint);
            Ok(Some(source.clone()))
        };
        let restore = |bytes: &[u8]| PrecutInventoryV1::restore_checkpoint(context, bytes, [event()], read, &acceptance_rights);
        let mut reopened = restore(&checkpoint).unwrap();
        assert_eq!(reopened.finalize(parent, 22, policy, Ok(rows.clone()), selected, &final_rights).unwrap(), result);
        assert_eq!(accept(&mut reopened, consent, valid_witness(), inclusion), Err("precut nonce already used"));
        reopened.revert(inclusion, consent).unwrap();
        let mut empty = Vec::new();
        reopened.write_checkpoint(&mut empty).unwrap();
        assert!(restore(&empty).is_err());
        assert!(restore(&checkpoint[..checkpoint.len() - 1]).is_err());
        let mut corrupt = checkpoint.clone();
        *corrupt.last_mut().unwrap() ^= 1;
        assert!(restore(&corrupt).is_err());
        let mut extended = checkpoint.clone();
        extended.push(0);
        assert!(restore(&extended).is_err());
        let wrong = PrecutReplayV1 { view: view(point(16, 15)), consent, witness: valid_witness() };
        let bad_sig = PrecutReplayV1 { view: view(inclusion), consent, witness: witness(old_signature.as_slice(), &corrupted) };
        for item in [Ok(wrong), Ok(bad_sig), Err("selected history unavailable")] {
            assert!(PrecutInventoryV1::restore_checkpoint(context, checkpoint.as_slice(), [item], read, &acceptance_rights).is_err());
        }
        let missing = |_, _| Err("selected UTXO unavailable");
        let saved = PrecutInventoryV1::restore_checkpoint(context, checkpoint.as_slice(), [event()], missing, &acceptance_rights);
        assert_eq!(saved.unwrap_err(), UTXOS_UNAVAILABLE);
    }
    let mut branch = state.clone();
    assert!(branch.revert(point(17, 15), consent).is_err());
    assert!(branch.revert(inclusion, PrecutConsentV1 { nonce: 1, ..consent }).is_err());
    assert_eq!(branch.finalize(parent, 22, policy, Ok(rows.clone()), selected, &final_rights).unwrap(), result);
    branch.revert(inclusion, consent).unwrap();
    assert!(branch.revert(inclusion, consent).is_err());
    assert_eq!(branch.finalize(parent, 22, policy, Ok(rows.clone()), selected, &final_rights).unwrap().frozen_total, 63);
    assert!(branch.successors.is_empty());
    accept(&mut branch, consent, valid_witness(), inclusion).unwrap();
    assert_eq!(branch.finalize(parent, 22, policy, Ok(rows.clone()), selected, &final_rights).unwrap(), result);
    assert_eq!(
        state.finalize(parent, 22, policy, Err::<[(TransactionOutpoint, UtxoEntry); 0], _>("unavailable"), selected, &final_rights),
        Err(UTXOS_UNAVAILABLE)
    );
    let other_parent = point(12, 18);
    let other_parent_result = state.finalize(other_parent, 22, policy, Ok(rows.clone()), selected, &rights(other_parent)).unwrap();
    assert_eq!(other_parent_result.rows, result.rows);
    assert_ne!(other_parent_result.migration, result.migration);
    assert_ne!(other_parent_result.frozen_assets, result.frozen_assets);

    for (unlocked, available) in [(Some(false), Some(true)), (Some(true), Some(false))] {
        let blocked = Rights { parent, unlocked, available };
        let frozen = state.finalize(parent, 22, policy, Ok(rows.clone()), selected, &blocked).unwrap();
        assert_eq!((frozen.migrated_total, frozen.frozen_total), (0, 63));
    }
    for (unlocked, available) in [(None, Some(true)), (Some(true), None)] {
        let missing = Rights { parent, unlocked, available };
        assert_eq!(state.finalize(parent, 22, policy, Ok(rows.clone()), selected, &missing), Err(RIGHTS_UNAVAILABLE));
    }
    let reward = UtxoEntry { is_coinbase: true, ..source.clone() };
    assert!(state.finalize(parent, 22, policy, Ok([(outpoint, reward)]), selected, &final_rights).is_err());
    let permutation = state.finalize(parent, 22, policy, Ok(rows.clone().into_iter().rev()), selected, &final_rights).unwrap();
    assert_eq!(result, permutation);
    assert!(state.finalize(parent, 19, policy, Ok(rows.clone()), selected, &final_rights).is_err());
    assert!(state.finalize(parent, 22, policy, Ok([rows[0].clone(), rows[0].clone()]), selected, &final_rights).is_err());
    assert!(state.finalize(parent, 22, policy, Ok(rows.clone()), |candidate| candidate != context.base, &final_rights).is_err());

    let spent = state.finalize(parent, 20, policy, Ok([rows[1].clone()]), selected, &final_rights).unwrap();
    assert_eq!((spent.migrated_total, spent.frozen_total), (0, 21));
    let changed = state.finalize(parent, 20, policy, Ok([(outpoint, unsigned_source)]), selected, &final_rights).unwrap();
    assert_eq!((changed.migrated_total, changed.frozen_total), (0, 21));
    let expired = state.finalize(point(8, 19), 20, policy, Ok(rows.clone()), selected, &rights(point(8, 19))).unwrap();
    assert_eq!((expired.migrated_total, expired.frozen_total), (0, 63));

    let changed_policy = state.finalize(parent, 20, (context.prior_policy, 3), Ok(rows.clone()), selected, &final_rights).unwrap();
    assert_eq!((changed_policy.migrated_total, changed_policy.frozen_total), (0, 63));

    let other_branch = |candidate| [context.base, parent].contains(&candidate);
    let rolled_back = state.finalize(parent, 20, policy, Ok(rows.clone()), other_branch, &final_rights).unwrap();
    assert_eq!((rolled_back.migrated_total, rolled_back.frozen_total), (0, 63));
    assert_eq!(rolled_back, original.finalize(parent, 20, policy, Ok(rows), selected, &final_rights).unwrap());
    assert_ne!((result.migration, result.frozen_assets), (rolled_back.migration, rolled_back.frozen_assets));
}
