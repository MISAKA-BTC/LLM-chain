//! Bounded carrier-independent transport data. These are not verified authority.
use super::{certificate::check_envelope_shape, profile::Gc2Profile};
use crate::{
    BlockHash, Hash64,
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1},
};
use std::io::{self, Error, ErrorKind};
pub const INVENTORY_LIMIT: usize = 16;
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CertificateLocatorV1 {
    pub certificate_id: Hash64,
    pub original_block: BlockHash,
}
#[derive(Clone, Copy, Debug)]
pub struct CertificateInventoryV1 {
    pub entries: [CertificateLocatorV1; INVENTORY_LIMIT],
    pub len: u8,
    pub complete: bool,
}
impl Default for CertificateInventoryV1 {
    fn default() -> Self {
        Self { entries: [CertificateLocatorV1::default(); INVENTORY_LIMIT], len: 0, complete: true }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct CertificateSubmitV1 {
    pub certificate_id: Hash64,
    pub inserted: bool,
}
/// Owns the copied frame and its reservation through the wire queue.
pub struct CertificateFrameV1 {
    original_block: BlockHash,
    bytes: Vec<u8>,
    owner: Option<NativeDemandLeaseV1>,
}
impl CertificateFrameV1 {
    pub fn copy_from(profile: Gc2Profile, original_block: BlockHash, bytes: &[u8]) -> io::Result<Self> {
        if original_block == Hash64::default() {
            return Err(Error::new(ErrorKind::InvalidData, "missing GC2 Original locator"));
        }
        check_envelope_shape(profile, bytes).map_err(|_| Error::new(ErrorKind::InvalidData, "invalid GC2 certificate frame"))?;
        let memory = (bytes.len() as u64)
            .checked_add(std::mem::size_of::<Self>() as u64)
            .ok_or_else(|| Error::new(ErrorKind::WouldBlock, "GC2 frame capacity overflow"))?;
        let owner = reserve_native_pending_requests_v1(memory).map_err(|e| Error::new(ErrorKind::WouldBlock, e.to_string()))?;
        let value = Self { original_block, bytes: bytes.to_vec(), owner };
        if let Some(owner) = &value.owner {
            owner.materialized_v1();
        }
        Ok(value)
    }
    pub fn original_block(&self) -> BlockHash {
        self.original_block
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn into_parts(self) -> (BlockHash, Vec<u8>, Option<NativeDemandLeaseV1>) {
        (self.original_block, self.bytes, self.owner)
    }
}
