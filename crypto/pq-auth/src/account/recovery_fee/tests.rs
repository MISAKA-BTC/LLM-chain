use super::*;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn fixture() -> (Context, [Input; 2], [Output; 2]) {
    let owner = h(5);
    let account = AccountPolicy { owner, generation: 9, key_commitment: h(6), require_both_for_spend: false };
    let ctx = Context {
        network: h(1),
        genesis: h(2),
        plan: h(3),
        crypto_generation: 4,
        account,
        pre_enrolled: account,
        allowed: Operation::AuthRecover,
        next_nonce: 7,
        max_fee: 10,
        max_inputs: 2,
        max_outputs: 2,
    };
    let input = Input { txid: h(11), index: 0, sequence: 12, owner, amount: 17, unencumbered: true };
    (ctx, [input, Input { index: 1, ..input }], [Output { owner, amount: 20 }, Output { owner, amount: 10 }])
}

fn request<'a>(inputs: &'a [Input], outputs: &'a [Output]) -> Request<'a> {
    Request { operation: Operation::AuthRecover, payload: h(13), nonce: 7, expires_daa: 99, fee_limit: 6, inputs, outputs }
}

#[test]
fn binds_frozen_context_and_ordered_rows() {
    let (ctx, inputs, outputs) = fixture();
    let req = request(&inputs, &outputs);
    let digest = ctx.digest(&req, 99).unwrap();
    assert_eq!(ctx.digest(&req, 98), Ok(digest));
    for other in [
        Context { network: h(45), ..ctx },
        Context { genesis: h(45), ..ctx },
        Context { plan: h(45), ..ctx },
        Context { crypto_generation: 45, ..ctx },
        Context { max_fee: 45, ..ctx },
        Context { max_inputs: 45, ..ctx },
        Context { max_outputs: 45, ..ctx },
    ] {
        assert_ne!(other.digest(&req, 99).unwrap(), digest);
    }
    for account in [
        AccountPolicy { generation: 45, ..ctx.account },
        AccountPolicy { key_commitment: h(45), ..ctx.account },
        AccountPolicy { require_both_for_spend: true, ..ctx.account },
    ] {
        let stale = Context { account, ..ctx };
        assert_eq!(stale.digest(&req, 99), Err(Rejection::IneligiblePolicy));
        assert_ne!(Context { pre_enrolled: account, ..stale }.digest(&req, 99).unwrap(), digest);
    }
    let operation = Operation::CryptoRecoveryActivate;
    let activate = Request { operation, ..req };
    assert_eq!(ctx.digest(&activate, 99), Err(Rejection::OperationNotAllowed));
    assert_ne!(Context { allowed: operation, ..ctx }.digest(&activate, 99).unwrap(), digest);
    assert_ne!(Context { next_nonce: 8, ..ctx }.digest(&Request { nonce: 8, ..req }, 99).unwrap(), digest);
    for other in [
        Request { payload: h(45), ..req },
        Request { expires_daa: 100, ..req },
        Request { fee_limit: 5, ..req },
        Request { inputs: &[inputs[1], inputs[0]], ..req },
        Request { outputs: &[outputs[1], outputs[0]], ..req },
    ] {
        assert_ne!(ctx.digest(&other, 99).unwrap(), digest);
    }
    for changed in [
        Input { txid: h(45), ..inputs[0] },
        Input { index: 45, ..inputs[0] },
        Input { sequence: 45, ..inputs[0] },
        Input { amount: 18, ..inputs[0] },
    ] {
        assert_ne!(ctx.digest(&request(&[changed, inputs[1]], &outputs), 99).unwrap(), digest);
    }
    let split = [Output { amount: 19, ..outputs[0] }, Output { amount: 11, ..outputs[1] }];
    assert_ne!(ctx.digest(&request(&inputs, &split), 99).unwrap(), digest);
}

#[test]
fn rejects_foreign_or_locked_funds_replays_and_invalid_fees() {
    let (ctx, inputs, outputs) = fixture();
    let req = request(&inputs, &outputs);
    assert_eq!(ctx.digest(&req, 100), Err(Rejection::Expired));
    assert_eq!(ctx.digest(&Request { nonce: 6, ..req }, 99), Err(Rejection::WrongNonce));
    let exhausted = Context { next_nonce: u64::MAX, ..ctx };
    assert_eq!(exhausted.digest(&Request { nonce: u64::MAX, ..req }, 99), Err(Rejection::WrongNonce));
    assert_eq!(ctx.digest(&request(&[], &outputs), 99), Err(Rejection::Capacity));
    assert_eq!(Context { max_inputs: 1, ..ctx }.digest(&req, 99), Err(Rejection::Capacity));
    assert_eq!(Context { max_outputs: 1, ..ctx }.digest(&req, 99), Err(Rejection::Capacity));
    for (bad, expected) in [
        (Input { owner: h(77), ..inputs[1] }, Rejection::InvalidInput),
        (Input { unencumbered: false, ..inputs[1] }, Rejection::InvalidInput),
        (Input { amount: 0, ..inputs[1] }, Rejection::InvalidInput),
        (Input { sequence: 55, ..inputs[0] }, Rejection::DuplicateInput),
        (Input { amount: u64::MAX, ..inputs[1] }, Rejection::AmountOverflow),
    ] {
        assert_eq!(ctx.digest(&request(&[inputs[0], bad], &outputs), 99), Err(expected));
    }
    for (bad, expected) in [
        (Output { owner: h(77), ..outputs[1] }, Rejection::InvalidChange),
        (Output { amount: 0, ..outputs[1] }, Rejection::InvalidChange),
        (Output { amount: u64::MAX, ..outputs[1] }, Rejection::AmountOverflow),
        (Output { amount: 15, ..outputs[1] }, Rejection::InvalidFee),
        (Output { amount: 14, ..outputs[1] }, Rejection::InvalidFee),
        (Output { amount: 7, ..outputs[1] }, Rejection::InvalidFee),
    ] {
        assert_eq!(ctx.digest(&request(&inputs, &[outputs[0], bad]), 99), Err(expected));
    }
    for fee_limit in [0, 3, 11] {
        assert_eq!(ctx.digest(&Request { fee_limit, ..req }, 99), Err(Rejection::InvalidFee));
    }
    assert!(ctx.digest(&Request { fee_limit: 4, ..req }, 99).is_ok());
}

#[test]
fn only_pre_enrolled_slh_can_authorize_the_fee_even_for_an_ml_spending_policy() {
    use fips205::traits::{KeyGen, SerDes, Signer};
    use libcrux_ml_dsa::ml_dsa_87 as ml;
    use rand_core::SeedableRng;

    let (mut ctx, mut inputs, mut outputs) = fixture();
    let ml_key = ml::generate_key_pair([1; 32]);
    let (pk, sk) = slh::KG::keygen_from_seed(&[2; 32], &[3; 32], &[4; 32]);
    let keys = [ml_key.verification_key.as_slice(), &pk.into_bytes()].concat();
    let owner = kaspa_hashes::blake2b_512_address_payload(ml_key.verification_key.as_slice());
    let (payer, _) = AccountPolicy::prepare(ctx.network, owner, None, &keys, false).unwrap();
    ctx.account = payer;
    ctx.pre_enrolled = payer;
    for input in &mut inputs {
        input.owner = owner;
    }
    for output in &mut outputs {
        output.owner = owner;
    }
    let req = request(&inputs, &outputs);
    let digest = ctx.digest(&req, 99).unwrap();
    let mut rng = rand_chacha::ChaCha20Rng::from_seed([5; 32]);
    let sig = sk.try_sign_with_rng(&mut rng, digest.as_byte_slice(), DOMAIN, false).unwrap();
    assert_eq!(ctx.verify(&req, 99, &keys, &sig), Ok(4));
    let changed = Request { payload: h(99), ..req };
    assert_eq!(ctx.verify(&changed, 99, &keys, &sig), Err(Rejection::InvalidSignature));
    let mut other_keys = keys.clone();
    *other_keys.last_mut().unwrap() ^= 1;
    assert_eq!(ctx.verify(&req, 99, &other_keys, &sig), Err(Rejection::InvalidKeys));
    assert_eq!(ctx.verify(&req, 99, &[], &sig), Err(Rejection::InvalidKeys));
    let ml_sig = ml::sign(&ml_key.signing_key, digest.as_byte_slice(), DOMAIN, [6; 32]).unwrap();
    let both = [ml_sig.as_slice(), &sig].concat();
    for bad in [ml_sig.as_slice(), both.as_slice(), &sig[..sig.len() - 1]] {
        assert_eq!(ctx.verify(&req, 99, &keys, bad), Err(Rejection::InvalidSignature));
    }
    assert!(!crate::verify(
        SignaturePolicy::SlhDsaShake256s,
        &keys[keys.len() - slh::PK_LEN..],
        &sig,
        digest.as_byte_slice(),
        super::super::RECOVER
    ));
}
