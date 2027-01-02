//! Versioned local GC2 publication. Version one remains byte-for-byte readable;
//! only version two binds an explicitly derived confirmed head to the same
//! secure head, observed-index root and virtual generation. Neither raw version
//! is a confirmation capability: the native execution owner authenticates it.
use super::{GC2_VIRTUAL_BYTES, Gc2VirtualSidecarV1, invalid};
use crate::model::stores::virtual_state::VirtualState;
use kaspa_consensus_core::{Hash64, palw_gc2::profile::Gc2Profile};
use kaspa_database::prelude::StoreResult;
use std::ops::Deref;

const V2_MAGIC: &[u8; 8] = b"MSKGCV02";
pub(crate) const GC2_VIRTUAL_V2_BYTES: usize = GC2_VIRTUAL_BYTES + 64;
pub(crate) const GC2_VIRTUAL_MAX_BYTES: usize = GC2_VIRTUAL_V2_BYTES;

/// The version-one base codec is unchanged. The version-two envelope replaces
/// its tag/version and appends one full-width confirmed-head identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Gc2VirtualSidecarV2 {
    pub base: Gc2VirtualSidecarV1,
    pub confirmed_head: Hash64,
}
impl Gc2VirtualSidecarV2 {
    pub fn check_shape(&self) -> StoreResult<()> {
        self.base.check_shape()?;
        if self.confirmed_head == Hash64::default() {
            return Err(invalid("GC2 virtual confirmation head is missing"));
        }
        Ok(())
    }
    pub fn check_view(&self, profile: Gc2Profile, state: &VirtualState) -> StoreResult<()> {
        self.check_shape()?;
        self.base.check_view(profile, state)
    }
    pub fn encode(&self) -> StoreResult<[u8; GC2_VIRTUAL_V2_BYTES]> {
        self.check_shape()?;
        let legacy = self.base.encode()?;
        let mut bytes = [0; GC2_VIRTUAL_V2_BYTES];
        bytes[..8].copy_from_slice(V2_MAGIC);
        bytes[8..10].copy_from_slice(&2u16.to_le_bytes());
        bytes[10..GC2_VIRTUAL_BYTES].copy_from_slice(&legacy[10..]);
        bytes[GC2_VIRTUAL_BYTES..].copy_from_slice(self.confirmed_head.as_byte_slice());
        Ok(bytes)
    }
    pub fn decode(raw: &[u8]) -> StoreResult<Self> {
        if raw.len() != GC2_VIRTUAL_V2_BYTES || !raw.starts_with(V2_MAGIC) || raw[8..10] != 2u16.to_le_bytes() {
            return Err(invalid("GC2 virtual v2 has a noncanonical extent, tag or version"));
        }
        let mut legacy = [0; GC2_VIRTUAL_BYTES];
        legacy[..8].copy_from_slice(super::VIRTUAL_MAGIC);
        legacy[8..10].copy_from_slice(&1u16.to_le_bytes());
        legacy[10..].copy_from_slice(&raw[10..GC2_VIRTUAL_BYTES]);
        let mut confirmed = [0; 64];
        confirmed.copy_from_slice(&raw[GC2_VIRTUAL_BYTES..]);
        let value = Self { base: Gc2VirtualSidecarV1::decode(&legacy)?, confirmed_head: Hash64::from_bytes(confirmed) };
        value.check_shape()?;
        Ok(value)
    }
}

/// Old rows can restore their original execution base. They have no confirmed
/// head and must never synthesize one from secure_head or ledger_tip.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Gc2VirtualPublication {
    Legacy(Gc2VirtualSidecarV1),
    Confirmed(Gc2VirtualSidecarV2),
}
impl Deref for Gc2VirtualPublication {
    type Target = Gc2VirtualSidecarV1;
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Legacy(base) => base,
            Self::Confirmed(value) => &value.base,
        }
    }
}
impl From<Gc2VirtualSidecarV1> for Gc2VirtualPublication {
    fn from(base: Gc2VirtualSidecarV1) -> Self {
        Self::Legacy(base)
    }
}
impl From<Gc2VirtualSidecarV2> for Gc2VirtualPublication {
    fn from(value: Gc2VirtualSidecarV2) -> Self {
        Self::Confirmed(value)
    }
}
impl Gc2VirtualPublication {
    pub fn format_version(&self) -> u16 {
        match self {
            Self::Legacy(_) => 1,
            Self::Confirmed(_) => 2,
        }
    }
    pub fn confirmed_head(&self) -> Option<Hash64> {
        match self {
            Self::Legacy(_) => None,
            Self::Confirmed(value) => Some(value.confirmed_head),
        }
    }
    pub fn check_shape(&self) -> StoreResult<()> {
        match self {
            Self::Legacy(base) => base.check_shape(),
            Self::Confirmed(value) => value.check_shape(),
        }
    }
    pub fn check_view(&self, profile: Gc2Profile, state: &VirtualState) -> StoreResult<()> {
        self.check_shape()?;
        self.deref().check_view(profile, state)
    }
    pub fn decode(raw: &[u8]) -> StoreResult<Self> {
        if raw.starts_with(super::VIRTUAL_MAGIC) {
            Gc2VirtualSidecarV1::decode(raw).map(Self::Legacy)
        } else if raw.starts_with(V2_MAGIC) {
            Gc2VirtualSidecarV2::decode(raw).map(Self::Confirmed)
        } else {
            Err(invalid("unknown GC2 virtual publication format"))
        }
    }
    pub fn encode(&self) -> StoreResult<EncodedGc2VirtualPublication> {
        let mut encoded = EncodedGc2VirtualPublication { bytes: [0; GC2_VIRTUAL_MAX_BYTES], len: 0 };
        match self {
            Self::Legacy(base) => {
                encoded.bytes[..GC2_VIRTUAL_BYTES].copy_from_slice(&base.encode()?);
                encoded.len = GC2_VIRTUAL_BYTES;
            }
            Self::Confirmed(value) => {
                encoded.bytes.copy_from_slice(&value.encode()?);
                encoded.len = GC2_VIRTUAL_V2_BYTES;
            }
        }
        Ok(encoded)
    }
}

pub(crate) struct EncodedGc2VirtualPublication {
    bytes: [u8; GC2_VIRTUAL_MAX_BYTES],
    len: usize,
}
impl EncodedGc2VirtualPublication {
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }
    fn base() -> Gc2VirtualSidecarV1 {
        Gc2VirtualSidecarV1 {
            version: 1,
            protocol_profile: h(1),
            network: h(2),
            genesis: h(3),
            ledger_tip: h(4),
            secure_head: h(5),
            parent_palw_commitment: h(6),
            parent_utxo_commitment: h(7),
            parent_evm_commitment: h(8),
            effective_order: h(9),
            virtual_binding: h(10),
            certified_index: h(11),
            generation: 1,
        }
    }
    #[test]
    fn gc2_publication_v2_preserves_legacy_extent_without_inventing_confirmation() {
        let base = base();
        let legacy = base.encode().unwrap();
        let restored = Gc2VirtualPublication::decode(&legacy).unwrap();
        assert_eq!(legacy.len(), 722);
        assert_eq!(*restored, base);
        assert_eq!(restored.confirmed_head(), None);
        assert_eq!(restored.encode().unwrap().as_bytes(), legacy);
        let value = Gc2VirtualSidecarV2 { base, confirmed_head: h(12) };
        let raw = value.encode().unwrap();
        assert_eq!(raw.len(), 786);
        assert_eq!(&raw[10..722], &legacy[10..]);
        assert_eq!(&raw[722..], h(12).as_byte_slice());
        assert_eq!(Gc2VirtualPublication::decode(&raw).unwrap(), value.into());
    }
    #[test]
    fn gc2_publication_v2_rejects_truncation_tag_version_and_missing_confirmation() {
        let value = Gc2VirtualSidecarV2 { base: base(), confirmed_head: h(12) };
        let raw = value.encode().unwrap();
        assert!(Gc2VirtualPublication::decode(&raw[..785]).is_err());
        let mut extra = raw.to_vec();
        extra.push(0);
        assert!(Gc2VirtualPublication::decode(&extra).is_err());
        let mut wrong = raw;
        wrong[8] = 1;
        assert!(Gc2VirtualPublication::decode(&wrong).is_err());
        wrong = raw;
        wrong[7] = b'3';
        assert!(Gc2VirtualPublication::decode(&wrong).is_err());
        wrong = raw;
        wrong[722..].fill(0);
        assert!(Gc2VirtualPublication::decode(&wrong).is_err());
        let mut old = base().encode().unwrap();
        old[8] = 2;
        assert!(Gc2VirtualPublication::decode(&old).is_err());
    }
}
