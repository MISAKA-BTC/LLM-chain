//! The private key belongs to the public NIST test case. No live channel state.
#[path = "../../../../scripts/verify/openssl_peer.rs"]
mod peer;
use libcrux_ml_kem::mlkem768::{self, MlKem768Ciphertext, MlKem768PrivateKey, MlKem768PublicKey};

#[test]
#[ignore = "requires Python 3 and an OpenSSL provider with ML-KEM-768"]
fn openssl_and_tb1_exchange_ciphertexts() {
    let input: &[u8; 4736] = include_bytes!("acvp/encap.bin");
    let pk = MlKem768PublicKey::from(<&[u8; 1184]>::try_from(&input[..1184]).unwrap());
    let sk = MlKem768PrivateKey::from(<&[u8; 2400]>::try_from(&input[1184..3584]).unwrap());
    let (ct, shared) = mlkem768::encapsulate(&pk, [91; 32]);
    assert_ne!(ct.as_slice(), &input[3616..4704]);
    let response = peer::exchange("ML-KEM-768", ct.as_slice());
    assert_eq!(response.len(), 32 + 1088 + 32);
    let (received, rest) = response.split_at(32);
    assert_eq!(shared.as_slice(), received);
    let (sent, expected) = rest.split_at(1088);
    let from_peer = MlKem768Ciphertext::from(<&[u8; 1088]>::try_from(sent).unwrap());
    assert_eq!(mlkem768::decapsulate(&sk, &from_peer).as_slice(), expected);
}
