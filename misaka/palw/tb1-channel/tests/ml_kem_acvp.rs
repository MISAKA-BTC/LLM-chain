//! NIST ACVP FIPS 203 ML-KEM-768. These are public test inputs, never channel keys.
//! See scripts/verify/pq-acvp-fixtures.py for exact case and field order.
use libcrux_ml_kem::mlkem768::{self, MlKem768Ciphertext, MlKem768PrivateKey, MlKem768PublicKey, portable};

#[test]
fn acvp_ml_kem_768_keygen() {
    let input: &[u8; 3648] = include_bytes!("acvp/keygen.bin");
    let seed = input[..64].try_into().unwrap();
    for pair in [mlkem768::generate_key_pair(seed), portable::generate_key_pair(seed)] {
        assert_eq!(pair.pk(), &input[64..1248]);
        assert_eq!(pair.sk(), &input[1248..]);
    }
}

#[test]
fn acvp_ml_kem_768_encapsulation_and_decapsulation() {
    let input: &[u8; 4736] = include_bytes!("acvp/encap.bin");
    let pk = MlKem768PublicKey::from(<&[u8; 1184]>::try_from(&input[..1184]).unwrap());
    let sk = MlKem768PrivateKey::from(<&[u8; 2400]>::try_from(&input[1184..3584]).unwrap());
    let coins = input[3584..3616].try_into().unwrap();
    let ct = MlKem768Ciphertext::from(<&[u8; 1088]>::try_from(&input[3616..4704]).unwrap());
    let shared = &input[4704..];
    assert!(mlkem768::validate_public_key(&pk));
    for (actual, secret) in [mlkem768::encapsulate(&pk, coins), portable::encapsulate(&pk, coins)] {
        assert_eq!(actual.as_slice(), ct.as_slice());
        assert_eq!(secret.as_slice(), shared);
    }
    assert_eq!(mlkem768::decapsulate(&sk, &ct).as_slice(), shared);
    assert_eq!(portable::decapsulate(&sk, &ct).as_slice(), shared);
}
