//! Versioned LtHash32_1024 UTXO accumulators.
//!
//! `LegacyV1` preserves the original BLAKE2b-256/ChaCha20 element map, all old
//! commitments and the untagged 4096-byte persisted state. `Shake256V2` feeds the
//! complete canonical element into domain-separated SHAKE256 and reads 4096 bytes
//! directly, without a 256-bit intermediate fingerprint. The version is part of
//! the persisted state; accumulators of different versions cannot be combined.
//!
//! Consensus selects the version from its explicit activation rule and rehashes
//! the entire UTXO view at a transition. An old accumulator cannot be converted
//! by changing its tag. `new()` deliberately remains legacy for historical callers.
//! Neither element-map domain is an address or wallet-key derivation domain.

use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_hashes::{Hash, Hash64, HasherBase, MuHashElementHash, UtxoCommitmentHash64};
use rand_chacha::ChaCha20Rng;
use rand_chacha::rand_core::{RngCore, SeedableRng};
use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{self, Visitor},
};
use sha3::{
    Shake256,
    digest::{ExtendableOutput, Update, XofReader},
};
use std::error::Error;
use std::fmt::Display;

pub const LTHASH_LANES: usize = 1024;
pub const LTHASH_LANE_BYTES: usize = 4;
pub const LTHASH_STATE_BYTES: usize = LTHASH_LANES * LTHASH_LANE_BYTES;
pub const HASH_SIZE: usize = 64;
/// Legacy raw-state length. V2 persistence uses one tag byte followed by these lanes.
pub const SERIALIZED_MUHASH_SIZE: usize = LTHASH_STATE_BYTES;
pub const VERSIONED_MUHASH_SIZE: usize = LTHASH_STATE_BYTES + 1;

/// These new UTXO-only domains MUST NOT be used for address/key derivation.
pub const LTHASH_V2_ELEMENT_DOMAIN: &[u8] = b"LLMarket/UTXO/LtHash32/SHAKE256/v2\0";
pub const LTHASH_V2_FINAL_DOMAIN: &[u8] = b"UtxoCommitment64/SHAKE256-LtHash32/v2";
const V2_STATE_TAG: u8 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MuHashScheme {
    #[default]
    LegacyV1,
    Shake256V2,
}

pub const EMPTY_MUHASH: Hash64 = Hash64::from_bytes([
    0x7c, 0xa0, 0x83, 0xb7, 0xbf, 0x5b, 0xe3, 0x81, 0x23, 0xa2, 0x45, 0x77, 0x46, 0x16, 0x07, 0x6e, 0x1c, 0x5f, 0x04, 0x43, 0xa1,
    0xa7, 0xbe, 0x2a, 0xa8, 0xee, 0x7f, 0x6d, 0x7d, 0x10, 0x9e, 0x38, 0x6f, 0xe8, 0xb0, 0x97, 0xba, 0x7c, 0xa0, 0xb3, 0x9a, 0xd0,
    0xb3, 0x7d, 0xc4, 0x4b, 0x19, 0xc9, 0x6d, 0x7a, 0x68, 0x6a, 0xe5, 0x69, 0x4a, 0xd9, 0xdd, 0xed, 0x95, 0xee, 0xe2, 0xa2, 0x76,
    0xdc,
]);

#[derive(Clone, Debug)]
pub struct MuHash {
    lanes: [u32; LTHASH_LANES],
    scheme: MuHashScheme,
}

#[derive(Debug, PartialEq, Eq)]
pub struct OverflowError;
impl Display for OverflowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Overflow in the MuHash field")
    }
}
impl Error for OverflowError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MuHashError {
    NonNormalizedValue,
    SchemeMismatch { left: MuHashScheme, right: MuHashScheme },
    InvalidStateLength(usize),
    UnknownStateTag(u8),
}
impl Display for MuHashError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NonNormalizedValue => write!(f, "non-normalized accumulator"),
            Self::SchemeMismatch { left, right } => write!(f, "UTXO accumulator scheme mismatch: {left:?} / {right:?}"),
            Self::InvalidStateLength(n) => write!(f, "invalid UTXO accumulator state length: {n}"),
            Self::UnknownStateTag(tag) => write!(f, "unknown UTXO accumulator state tag: {tag}"),
        }
    }
}
impl Error for MuHashError {}

impl MuHash {
    #[inline]
    pub fn new() -> Self {
        Self::new_with_scheme(MuHashScheme::LegacyV1)
    }

    #[inline]
    pub fn new_with_scheme(scheme: MuHashScheme) -> Self {
        Self { lanes: [0; LTHASH_LANES], scheme }
    }

    #[inline]
    pub fn scheme(&self) -> MuHashScheme {
        self.scheme
    }

    #[inline]
    pub fn empty_like(&self) -> Self {
        Self::new_with_scheme(self.scheme)
    }

    pub fn add_element(&mut self, data: &[u8]) {
        let mut writer = self.add_element_builder();
        writer.update(data);
        writer.finalize();
    }

    pub fn remove_element(&mut self, data: &[u8]) {
        let mut writer = self.remove_element_builder();
        writer.update(data);
        writer.finalize();
    }

    pub fn add_element_builder(&mut self) -> MuHashElementBuilder<'_> {
        MuHashElementBuilder::new(&mut self.lanes, BuilderSign::Add, self.scheme)
    }

    pub fn remove_element_builder(&mut self) -> MuHashElementBuilder<'_> {
        MuHashElementBuilder::new(&mut self.lanes, BuilderSign::Remove, self.scheme)
    }

    /// Reject before mutation, even when one side is empty. Callers handling
    /// untrusted/imported state must propagate this error instead of retagging it.
    pub fn try_combine(&mut self, other: &Self) -> Result<(), MuHashError> {
        if self.scheme != other.scheme {
            return Err(MuHashError::SchemeMismatch { left: self.scheme, right: other.scheme });
        }
        for (s, o) in self.lanes.iter_mut().zip(other.lanes.iter()) {
            *s = s.wrapping_add(*o);
        }
        Ok(())
    }

    /// Compatibility surface for callers whose construction already fixes the scheme.
    pub fn combine(&mut self, other: &Self) {
        self.try_combine(other).expect("cannot combine UTXO accumulator schemes");
    }

    pub fn finalize(&mut self) -> Hash64 {
        let bytes = self.lane_bytes();
        match self.scheme {
            MuHashScheme::LegacyV1 => UtxoCommitmentHash64::hash(bytes),
            MuHashScheme::Shake256V2 => {
                let digest = blake2b_simd::Params::new().hash_length(64).key(LTHASH_V2_FINAL_DOMAIN).hash(&bytes);
                Hash64::from_bytes(digest.as_bytes().try_into().expect("64-byte BLAKE2b output"))
            }
        }
    }

    fn lane_bytes(&self) -> [u8; LTHASH_STATE_BYTES] {
        let mut out = [0; LTHASH_STATE_BYTES];
        for (lane, bytes) in self.lanes.iter().zip(out.chunks_exact_mut(4)) {
            bytes.copy_from_slice(&lane.to_le_bytes());
        }
        out
    }

    /// Historical untagged raw codec, deliberately restricted to V1. Use the
    /// versioned codec or serde for V2 so a round trip cannot erase its scheme.
    pub fn serialize(&mut self) -> [u8; SERIALIZED_MUHASH_SIZE] {
        assert_eq!(self.scheme, MuHashScheme::LegacyV1, "V2 requires serialize_versioned or serde");
        self.lane_bytes()
    }

    pub fn deserialize(data: [u8; SERIALIZED_MUHASH_SIZE]) -> Result<Self, OverflowError> {
        Ok(Self::from_lanes(&data, MuHashScheme::LegacyV1))
    }

    fn from_lanes(data: &[u8; LTHASH_STATE_BYTES], scheme: MuHashScheme) -> Self {
        let mut lanes = [0; LTHASH_LANES];
        for (lane, bytes) in lanes.iter_mut().zip(data.chunks_exact(4)) {
            *lane = u32::from_le_bytes(bytes.try_into().expect("four-byte lane"));
        }
        Self { lanes, scheme }
    }

    /// V1 remains byte-for-byte identical to its old payload. V2 is exactly
    /// `0x02 || lanes_le`, with a distinct length and no alternate encodings.
    pub fn serialize_versioned(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(VERSIONED_MUHASH_SIZE);
        if self.scheme == MuHashScheme::Shake256V2 {
            bytes.push(V2_STATE_TAG);
        }
        bytes.extend_from_slice(&self.lane_bytes());
        bytes
    }

    pub fn deserialize_versioned(data: &[u8]) -> Result<Self, MuHashError> {
        match data.len() {
            LTHASH_STATE_BYTES => Ok(Self::from_lanes(data.try_into().expect("checked length"), MuHashScheme::LegacyV1)),
            VERSIONED_MUHASH_SIZE => {
                if data[0] != V2_STATE_TAG {
                    return Err(MuHashError::UnknownStateTag(data[0]));
                }
                Ok(Self::from_lanes(data[1..].try_into().expect("checked length"), MuHashScheme::Shake256V2))
            }
            n => Err(MuHashError::InvalidStateLength(n)),
        }
    }
}

fn lanes_from_bytes(bytes: &[u8; LTHASH_STATE_BYTES]) -> [u32; LTHASH_LANES] {
    let mut lanes = [0; LTHASH_LANES];
    for (lane, bytes) in lanes.iter_mut().zip(bytes.chunks_exact(4)) {
        *lane = u32::from_le_bytes(bytes.try_into().expect("four-byte lane"));
    }
    lanes
}

/// Only historical V1 elements pass through this 32-byte compression.
fn legacy_element_lanes(hash: Hash) -> [u32; LTHASH_LANES] {
    let mut bytes = [0; LTHASH_STATE_BYTES];
    ChaCha20Rng::from_seed(hash.as_bytes()).fill_bytes(&mut bytes);
    lanes_from_bytes(&bytes)
}

enum ElementHasher {
    Legacy(MuHashElementHash),
    Shake256(Shake256),
}
impl ElementHasher {
    fn new(scheme: MuHashScheme) -> Self {
        match scheme {
            MuHashScheme::LegacyV1 => Self::Legacy(MuHashElementHash::new()),
            MuHashScheme::Shake256V2 => {
                let mut hasher = Shake256::default();
                hasher.update(LTHASH_V2_ELEMENT_DOMAIN);
                Self::Shake256(hasher)
            }
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        match self {
            Self::Legacy(hasher) => hasher.write(bytes),
            Self::Shake256(hasher) => hasher.update(bytes),
        }
    }

    fn finalize(self) -> [u32; LTHASH_LANES] {
        match self {
            Self::Legacy(hasher) => legacy_element_lanes(hasher.finalize()),
            Self::Shake256(hasher) => {
                let mut bytes = [0; LTHASH_STATE_BYTES];
                hasher.finalize_xof().read(&mut bytes);
                lanes_from_bytes(&bytes)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BuilderSign {
    Add,
    Remove,
}

pub struct MuHashElementBuilder<'a> {
    lanes_field: &'a mut [u32; LTHASH_LANES],
    sign: BuilderSign,
    element_hasher: ElementHasher,
}
impl HasherBase for MuHashElementBuilder<'_> {
    fn update<A: AsRef<[u8]>>(&mut self, data: A) -> &mut Self {
        self.element_hasher.update(data.as_ref());
        self
    }
}
impl<'a> MuHashElementBuilder<'a> {
    fn new(lanes_field: &'a mut [u32; LTHASH_LANES], sign: BuilderSign, scheme: MuHashScheme) -> Self {
        Self { lanes_field, sign, element_hasher: ElementHasher::new(scheme) }
    }
    pub fn finalize(self) {
        let lanes = self.element_hasher.finalize();
        for (s, e) in self.lanes_field.iter_mut().zip(lanes.iter()) {
            *s = match self.sign {
                BuilderSign::Add => s.wrapping_add(*e),
                BuilderSign::Remove => s.wrapping_sub(*e),
            };
        }
    }
}
impl Default for MuHash {
    fn default() -> Self {
        Self::new()
    }
}
impl kaspa_utils::mem_size::MemSizeEstimator for MuHash {
    fn estimate_mem_units(&self) -> usize {
        1
    }
}

// DB stores use serde/bincode: the existing V1 byte-string is untouched, while
// V2 preserves its tag across restart. Old binaries reject V2's different length.
impl Serialize for MuHash {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(&self.serialize_versioned())
    }
}
impl<'de> Deserialize<'de> for MuHash {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MuHashVisitor;
        impl<'de> Visitor<'de> for MuHashVisitor {
            type Value = MuHash;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                write!(f, "a 4096-byte legacy or tagged 4097-byte SHAKE256 UTXO accumulator")
            }
            fn visit_bytes<E: de::Error>(self, bytes: &[u8]) -> Result<MuHash, E> {
                MuHash::deserialize_versioned(bytes).map_err(E::custom)
            }
            fn visit_byte_buf<E: de::Error>(self, bytes: Vec<u8>) -> Result<MuHash, E> {
                self.visit_bytes(&bytes)
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<MuHash, A::Error> {
                let mut bytes = Vec::with_capacity(VERSIONED_MUHASH_SIZE);
                while let Some(byte) = seq.next_element::<u8>()? {
                    if bytes.len() == VERSIONED_MUHASH_SIZE {
                        return Err(de::Error::invalid_length(bytes.len() + 1, &self));
                    }
                    bytes.push(byte);
                }
                self.visit_bytes(&bytes)
            }
        }
        deserializer.deserialize_bytes(MuHashVisitor)
    }
}

// Historical Borsh is an unframed 4096-byte array, so it has no safe in-band
// version discriminator. Preserve its exact V1 contract and reject V2 writes;
// V2 callers must use serialize_versioned/deserialize_versioned or serde.
impl BorshSerialize for MuHash {
    fn serialize<W: std::io::Write>(&self, writer: &mut W) -> std::io::Result<()> {
        if self.scheme != MuHashScheme::LegacyV1 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "V2 requires the versioned UTXO accumulator codec"));
        }
        writer.write_all(&self.lane_bytes())
    }
}
impl BorshDeserialize for MuHash {
    fn deserialize_reader<R: std::io::Read>(reader: &mut R) -> std::io::Result<Self> {
        let mut data = [0; LTHASH_STATE_BYTES];
        reader.read_exact(&mut data)?;
        Ok(Self::from_lanes(&data, MuHashScheme::LegacyV1))
    }
}

#[cfg(test)]
mod tests {
    use crate::{EMPTY_MUHASH, LTHASH_LANES, LTHASH_STATE_BYTES, MuHash, OverflowError, SERIALIZED_MUHASH_SIZE};
    use kaspa_hashes::Hash64;
    use rand::{Rng, SeedableRng};
    use rand_chacha::ChaCha8Rng;

    fn element_from_byte(b: u8) -> [u8; 32] {
        let mut out = [0u8; 32];
        out[0] = b;
        out
    }

    #[test]
    fn test_constants_match_spec() {
        // Locked by docs/spec/pq/kaspa-pq-spec.md §2.
        assert_eq!(LTHASH_LANES, 1024);
        assert_eq!(LTHASH_STATE_BYTES, 4096);
        assert_eq!(SERIALIZED_MUHASH_SIZE, LTHASH_STATE_BYTES);
    }

    #[test]
    fn test_empty_hash() {
        // The `EMPTY_MUHASH` constant must equal `MuHash::new().finalize()`.
        // This is a historical consensus constant: never regenerate it to
        // accommodate another scheme. A new scheme has its own empty root.
        let mut empty = MuHash::new();
        let got = empty.finalize();
        assert_eq!(got, EMPTY_MUHASH, "EMPTYHEX={}=END", got);
    }

    #[test]
    fn test_add_then_remove_is_empty() {
        let mut acc = MuHash::new();
        acc.add_element(b"hello kaspa-pq");
        acc.remove_element(b"hello kaspa-pq");
        assert_eq!(acc.finalize(), EMPTY_MUHASH);
    }

    #[test]
    fn test_order_independence() {
        // For any two permutations of the same set, the finalized commitment
        // must be equal.
        let mut a = MuHash::new();
        let mut b = MuHash::new();
        let mut c = MuHash::new();
        let elements: [&[u8]; 4] = [b"alpha", b"beta", b"gamma", b"delta"];
        for e in elements {
            a.add_element(e);
        }
        for e in elements.iter().rev() {
            b.add_element(e);
        }
        for &i in [2usize, 0, 3, 1].iter() {
            c.add_element(elements[i]);
        }
        assert_eq!(a.finalize(), b.finalize());
        assert_eq!(a.finalize(), c.finalize());
    }

    #[test]
    fn test_combine_equivalent_to_add() {
        // combine(a, b) must equal "add every element of b to a".
        let elements_a: [&[u8]; 3] = [b"a1", b"a2", b"a3"];
        let elements_b: [&[u8]; 3] = [b"b1", b"b2", b"b3"];

        let mut combined = MuHash::new();
        for e in elements_a {
            combined.add_element(e);
        }
        let mut other = MuHash::new();
        for e in elements_b {
            other.add_element(e);
        }
        combined.combine(&other);

        let mut by_hand = MuHash::new();
        for e in elements_a.iter().chain(elements_b.iter()) {
            by_hand.add_element(e);
        }

        assert_eq!(combined.finalize(), by_hand.finalize());
    }

    #[test]
    fn test_combine_inverts_remove() {
        // m1 = add(set), m2 = remove(set). combine(m1, m2) is empty.
        let mut m1 = MuHash::new();
        let mut m2 = MuHash::new();
        for e in [b"x".as_slice(), b"y", b"z"] {
            m1.add_element(e);
            m2.remove_element(e);
        }
        m1.combine(&m2);
        assert_eq!(m1.finalize(), EMPTY_MUHASH);
    }

    #[test]
    fn test_serialize_size_is_4096() {
        let mut acc = MuHash::new();
        acc.add_element(b"some data");
        let ser = acc.serialize();
        assert_eq!(ser.len(), LTHASH_STATE_BYTES);
    }

    #[test]
    fn test_serialize_roundtrip() {
        let mut acc = MuHash::new();
        for s in ["one", "two", "three"] {
            acc.add_element(s.as_bytes());
        }
        let ser = acc.serialize();
        let mut roundtripped = MuHash::deserialize(ser).unwrap();
        assert_eq!(acc.finalize(), roundtripped.finalize());
    }

    #[test]
    fn test_deserialize_never_overflows() {
        // Every 4096-byte sequence is a valid LtHash state — this is the
        // explicit replacement for the old upstream `OverflowError`
        // behaviour. The function returns `Result` only for source
        // compatibility.
        let all_max = [0xffu8; SERIALIZED_MUHASH_SIZE];
        let _: Result<MuHash, OverflowError> = MuHash::deserialize(all_max);
        // Use the unwrap to assert it really did succeed:
        MuHash::deserialize(all_max).expect("LtHash deserialize is total");
    }

    #[test]
    fn test_random_add_remove_cancels() {
        // 1024 random adds matched 1:1 with the same 1024 removes -> empty.
        const LOOPS: usize = 1024;
        let mut rng = ChaCha8Rng::seed_from_u64(42);
        let mut set = MuHash::new();
        let list: Vec<_> = (0..LOOPS)
            .map(|_| {
                let mut data = [0u8; 100];
                rng.fill(&mut data[..]);
                set.add_element(&data);
                data
            })
            .collect();
        assert_ne!(set.finalize(), EMPTY_MUHASH);
        for elem in list.iter() {
            set.remove_element(elem);
        }
        assert_eq!(set.finalize(), EMPTY_MUHASH);
    }

    #[test]
    fn test_random_permutation_arithmetic() {
        // Adapted from upstream `test_random_muhash_arithmetic`: pick four
        // small elements with random add/remove signs, and permute the
        // order of operations. All permutations must yield the same
        // finalized commitment.
        let mut rng = ChaCha8Rng::seed_from_u64(1);
        for _ in 0..10 {
            let mut res = Hash64::default();
            let mut table = [0u8; 4];
            rng.fill(&mut table[..]);
            for order in 0..4 {
                let mut acc = MuHash::new();
                for i in 0..4 {
                    let t = table[i ^ order];
                    if (t & 4) != 0 {
                        acc.remove_element(&element_from_byte(t & 3));
                    } else {
                        acc.add_element(&element_from_byte(t & 3));
                    }
                }
                let out = acc.finalize();
                if order == 0 {
                    res = out;
                } else {
                    assert_eq!(res, out);
                }
            }
        }
    }

    #[test]
    fn test_builder_matches_direct() {
        // The hasher-style builder must produce the same accumulator as
        // calling `add_element` / `remove_element` directly with the
        // concatenated input bytes.
        let chunks: [&[u8]; 3] = [b"chunk-one", b"chunk-two", b"chunk-three"];

        let mut concat = Vec::new();
        for c in chunks {
            concat.extend_from_slice(c);
        }

        let mut direct = MuHash::new();
        direct.add_element(&concat);

        let mut via_builder = MuHash::new();
        {
            let mut b = via_builder.add_element_builder();
            for c in chunks {
                let _ = kaspa_hashes::HasherBase::update(&mut b, c);
            }
            b.finalize();
        }

        assert_eq!(direct.finalize(), via_builder.finalize());
    }
}

#[cfg(test)]
mod pq_v2_tests {
    use super::*;

    // Generated independently with Python hashlib + original-layout ChaCha20.
    // See scripts/verify/pq-utxo-commitment-reference.py and the checked-in JSON.
    const V1_ROOTS: [&str; 4] = [
        "7ca083b7bf5be38123a245774616076e1c5f0443a1a7be2aa8ee7f6d7d109e386fe8b097ba7ca0b39ad0b37dc44b19c96d7a686ae5694ad9dded95eee2a276dc",
        "897de3051bbd6af55f1a374d6f611260078c269596d214a8fc71c161090d852453bee001d056ee7cdb1a0b5c7e897640c2e244f3d5a78bc85f67f34983e9cb3a",
        "c8332adba2d555983a9ce2cd488b3c59852c5e77a8d87e63edf7df82241ffc3177800e24a0a69a62ab278bf18986e947bf61910d728b924696d86ef86460d0e3",
        "e9a67cb226d4f1d33c5fa2a5c2d246e716dc06dd15b3f53a880c98e45323b788ea6e92d2f3eada43259d28fde3cde64b68bb7e9b3f33fdbe42dde3ce025c8456",
    ];
    const V2_ROOTS: [&str; 4] = [
        "15f0bd5c5730f4abb5ea9bbd8bc975231ea1e40ff43730d56caaec3d559980d3a9d46aa6f22965df6004e02f95916da99825123c540f7be6f309261a29d70229",
        "bb0d20de2825e6d9e77757814d5e08b51a0aff212a6ccbd7c05e33094a64e10c0b34105ee1830773cf4859e1676716d20ed5932bc9ad291765836a468d44e459",
        "9d342cb307f6f6bfa4278a6444610ab9b7b29681e06d8f4217faa442e20a8486312fe92377bed192fc6eee0cd602a1c15ca84bc688d511c40f686d56e7de96e8",
        "3584267dcfb6cb280ecfc003fd981d50862b19c9db0548c83c6c9184ea0b00cfc153cc903f0bcb99371bed758f95e4015725f07461fc82d774a86e700c28751f",
    ];

    fn sample(scheme: MuHashScheme) -> MuHash {
        let mut acc = MuHash::new_with_scheme(scheme);
        acc.add_element(b"hello kaspa-pq");
        acc
    }

    #[test]
    fn independent_vectors_preserve_v1_and_pin_the_full_input_v2_map() {
        for (scheme, roots) in [(MuHashScheme::LegacyV1, V1_ROOTS), (MuHashScheme::Shake256V2, V2_ROOTS)] {
            let mut empty = MuHash::new_with_scheme(scheme);
            assert_eq!(empty.finalize().to_string(), roots[0]);
            assert_eq!(sample(scheme).finalize().to_string(), roots[1]);
            let mut mixed = empty.empty_like();
            for value in [b"alpha".as_slice(), b"beta", b"gamma"] {
                mixed.add_element(value);
            }
            mixed.remove_element(b"beta");
            assert_eq!(mixed.finalize().to_string(), roots[2]);
            let mut long = empty.empty_like();
            long.add_element(&(0..=255u8).collect::<Vec<_>>().repeat(17));
            assert_eq!(long.finalize().to_string(), roots[3]);
        }
    }

    #[test]
    fn v2_streaming_parallel_add_and_remove_agree_with_independent_roots() {
        let mut a = MuHash::new_with_scheme(MuHashScheme::Shake256V2);
        let mut b = a.empty_like();
        a.add_element(b"alpha");
        b.add_element(b"gamma");
        a.try_combine(&b).unwrap();
        assert_eq!(a.finalize().to_string(), V2_ROOTS[2]);
        a.remove_element(b"alpha");
        a.remove_element(b"gamma");
        assert_eq!(a.finalize().to_string(), V2_ROOTS[0]);
        let mut writer = a.add_element_builder();
        writer.update(b"hello ");
        writer.update(b"kaspa-");
        writer.update(b"pq");
        writer.finalize();
        assert_eq!(a.finalize().to_string(), V2_ROOTS[1]);
    }

    #[test]
    fn mixed_schemes_fail_before_mutating_including_empty_states() {
        for left in [MuHashScheme::LegacyV1, MuHashScheme::Shake256V2] {
            let right = if left == MuHashScheme::LegacyV1 { MuHashScheme::Shake256V2 } else { MuHashScheme::LegacyV1 };
            for populated in [false, true] {
                let mut a = if populated { sample(left) } else { MuHash::new_with_scheme(left) };
                let before = a.serialize_versioned();
                assert_eq!(a.try_combine(&MuHash::new_with_scheme(right)), Err(MuHashError::SchemeMismatch { left, right }));
                assert_eq!(a.serialize_versioned(), before);
                assert_eq!(a.try_combine(&sample(right)), Err(MuHashError::SchemeMismatch { left, right }));
                assert_eq!(a.serialize_versioned(), before);
            }
        }
    }

    #[test]
    fn persistence_preserves_legacy_bytes_and_v2_tag_across_restart() {
        for scheme in [MuHashScheme::LegacyV1, MuHashScheme::Shake256V2] {
            let mut acc = sample(scheme);
            let payload = acc.serialize_versioned();
            let bytes = bincode::serialize(&acc).unwrap();
            // Frozen bincode-1 byte-string framing. Old rows must not be migrated.
            let mut expected = (payload.len() as u64).to_le_bytes().to_vec();
            expected.extend_from_slice(&payload);
            assert_eq!(bytes, expected);
            let mut restored: MuHash = bincode::deserialize(&bytes).unwrap();
            assert_eq!(restored.scheme(), scheme);
            assert_eq!(restored.finalize(), acc.finalize());
            assert_eq!(restored.serialize_versioned(), payload);
            if scheme == MuHashScheme::LegacyV1 {
                assert_eq!(payload.len(), 4096);
                assert_eq!(payload.as_slice(), MuHash::serialize(&mut acc));
                assert_eq!(borsh::to_vec(&acc).unwrap(), payload);
                let mut old: MuHash = borsh::from_slice(&payload).unwrap();
                assert_eq!(old.finalize(), acc.finalize());
            } else {
                assert_eq!(payload.len(), 4097);
                assert_eq!(payload[0], 2);
                assert_eq!(borsh::to_vec(&acc).unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
                assert!(borsh::from_slice::<MuHash>(&payload).is_err());
            }
        }
    }

    #[test]
    fn versioned_codec_rejects_unknown_tags_and_noncanonical_lengths() {
        let mut encoded = sample(MuHashScheme::Shake256V2).serialize_versioned();
        for tag in 0..=255u8 {
            if tag != 2 {
                encoded[0] = tag;
                assert_eq!(MuHash::deserialize_versioned(&encoded).unwrap_err(), MuHashError::UnknownStateTag(tag));
                let framed = bincode::serialize(&encoded).unwrap();
                assert!(bincode::deserialize::<MuHash>(&framed).is_err());
            }
        }
        for size in [0, 1, 4095, 4098, 8192] {
            assert_eq!(MuHash::deserialize_versioned(&vec![2; size]).unwrap_err(), MuHashError::InvalidStateLength(size));
        }
        // Every 4096-byte string is valid V1. Only a caller with the expected
        // header-derived scheme can reject a V2 message truncated to that size.
        let truncated = MuHash::deserialize_versioned(&encoded[..4096]).unwrap();
        assert_eq!(truncated.scheme(), MuHashScheme::LegacyV1);
    }

    #[test]
    #[should_panic(expected = "V2 requires serialize_versioned or serde")]
    fn legacy_raw_writer_does_not_silently_drop_v2_scheme() {
        MuHash::serialize(&mut sample(MuHashScheme::Shake256V2));
    }
}
