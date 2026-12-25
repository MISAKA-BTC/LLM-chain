//! Synthetic test identities only. Neither signature is a network transaction.
#[path = "../../../scripts/verify/openssl_peer.rs"]
mod peer;

use fips205::{
    slh_dsa_shake_256s as slh,
    traits::{KeyGen, SerDes, Signer},
};
use libcrux_ml_dsa::ml_dsa_87 as ml;
use misaka_pq_auth::{SignaturePolicy, verify};
use rand_core::SeedableRng;

#[test]
#[ignore = "requires Python 3 and an OpenSSL provider with ML-DSA-87 and SLH-DSA-SHAKE-256s"]
fn openssl_and_account_exchange_both_signatures() {
    let msg = b"isolated interoperability test\0generation 42";
    let domain = b"MISAKA/test/PQ/interop/v1\0";
    let ml_pair = ml::generate_key_pair([71; 32]);
    let ml_sig = ml::sign(&ml_pair.signing_key, msg, domain, [72; 32]).unwrap();
    let ml_input = [ml_pair.verification_key.as_slice(), ml_sig.as_ref()].concat();
    let ml_reply = peer::exchange("ML-DSA-87", &ml_input);
    assert_eq!(ml_reply.len(), 2592 + 4627);
    let (mkey, msig) = ml_reply.split_at(2592);

    let (pk, sk) = slh::KG::keygen_from_seed(&[81; 32], &[82; 32], &[83; 32]);
    let mut rng = rand_chacha::ChaCha20Rng::from_seed([84; 32]);
    let sig = sk.try_sign_with_rng(&mut rng, msg, domain, false).unwrap();
    let slh_reply = peer::exchange("SLH-DSA-SHAKE-256s", &[pk.into_bytes().as_slice(), &sig].concat());
    assert_eq!(slh_reply.len(), slh::PK_LEN + slh::SIG_LEN);
    let (skey, ssig) = slh_reply.split_at(slh::PK_LEN);

    for (policy, key, signature) in [(SignaturePolicy::MlDsa87, mkey, msig), (SignaturePolicy::SlhDsaShake256s, skey, ssig)] {
        assert!(verify(policy, key, signature, msg, domain));
        assert!(!verify(policy, key, signature, msg, &domain[..domain.len() - 1]));
    }
    let keys = [mkey, skey].concat();
    let signatures = [msig, ssig].concat();
    assert!(verify(SignaturePolicy::Both, &keys, &signatures, msg, domain));
    assert!(!verify(SignaturePolicy::Both, &keys, msig, msg, domain));
    assert!(!verify(SignaturePolicy::Both, &keys, &signatures, b"another generation", domain));
}
