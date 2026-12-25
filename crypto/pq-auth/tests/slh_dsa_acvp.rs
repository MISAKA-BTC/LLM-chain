//! NIST ACVP FIPS 205 external pure SLH-DSA-SHAKE-256s. Public test data only.
//! See scripts/verify/pq-acvp-fixtures.py for exact case and field order.
use fips205::{
    slh_dsa_shake_256s as slh,
    traits::{KeyGen, SerDes},
};
use misaka_pq_auth::{SignaturePolicy, verify};

#[test]
fn acvp_slh_dsa_shake_256s_keygen() {
    let input: &[u8; 288] = include_bytes!("acvp/keygen.bin");
    let (pk, sk) = slh::KG::keygen_from_seed::<32>(
        input[..32].try_into().unwrap(),
        input[32..64].try_into().unwrap(),
        input[64..96].try_into().unwrap(),
    );
    assert_eq!(pk.into_bytes().as_slice(), &input[96..160]);
    assert_eq!(sk.into_bytes().as_slice(), &input[160..]);
}

#[test]
fn acvp_slh_dsa_shake_256s_external_context_through_account_verifier() {
    let input: &[u8; 34038] = include_bytes!("acvp/sigver.bin");
    let (pk, rest) = input.split_at(slh::PK_LEN);
    let (context, rest) = rest.split_at(183);
    let (message, signature) = rest.split_at(3999);
    assert_eq!(signature.len(), slh::SIG_LEN);
    let suite = SignaturePolicy::SlhDsaShake256s;
    assert!(verify(suite, pk, signature, message, context));
    assert!(!verify(suite, pk, signature, message, &context[1..]));
    assert!(!verify(SignaturePolicy::Both, pk, signature, message, context));
}
