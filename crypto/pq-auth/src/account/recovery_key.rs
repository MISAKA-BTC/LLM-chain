//! RFC-0001 §10.4. Offline recovery custodian. No ML secret, mnemonic,
//! caller-supplied seed, signature or authorization is involved here.
use fips205::{
    slh_dsa_shake_256s as slh,
    traits::{KeyGen, SerDes},
};
use zeroize::Zeroizing;

pub type Public = [u8; slh::PK_LEN];
// FIPS 205 SHAKE-256s SerDes: SK.seed, SK.prf, PK.seed, PK.root.
pub const PRIVATE_BYTES: usize = 4 * 32;
pub type Private = Zeroizing<[u8; PRIVATE_BYTES]>;

/// A separate CSPRNG draw for every fresh SK.seed, SK.prf and PK.seed.
/// Return the library's native private encoding directly in a wiping buffer.
pub fn generate() -> Option<(Public, Private)> {
    let mut seeds = Zeroizing::new([[0u8; 32]; 3]);
    for seed in seeds.iter_mut() {
        getrandom::getrandom(seed).ok()?;
    }
    let (pk, sk) = slh::KG::keygen_from_seed(&seeds[0], &seeds[1], &seeds[2]);
    Some((pk.into_bytes(), Zeroizing::new(sk.into_bytes())))
}

/// Recompute rather than trusting the public suffix of an offline copy.
/// This checks the public root, not the integrity of SK.prf, which does
/// not enter the public key. Backups must compare all PRIVATE_BYTES.
pub fn reopen(bytes: &Private) -> Option<Public> {
    let (pk, sk) =
        slh::KG::keygen_from_seed::<32>(bytes[..32].try_into().ok()?, bytes[32..64].try_into().ok()?, bytes[64..96].try_into().ok()?);
    let canonical = Zeroizing::new(sk.into_bytes());
    (canonical[..] == bytes[..]).then(|| pk.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopens_acvp_serialization_and_rejects_substituted_root() {
        let vector: &[u8; 288] = include_bytes!("../../tests/acvp/keygen.bin");
        let mut secret: Private = Zeroizing::new(vector[160..].try_into().unwrap());
        assert_eq!(reopen(&secret).unwrap().as_slice(), &vector[96..160]);
        secret[PRIVATE_BYTES - 1] ^= 1;
        assert!(reopen(&secret).is_none());
    }
}
