//! A pruning reply carries only the original fixed-width fee partitions.
//! Order and identity come from the verified authorization rows. The signed
//! registration body is reproducible from those rows and is never sent twice.
use crate::palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1};
use misaka_palw_positive_contract::assignment::funding_relay_rows::FUNDING_RELAY_CHARGE_BYTES_V2 as WIDTH;
use std::io::{self, ErrorKind};

// Each pair occupies >14 KiB even before including its terms. This covers
// all pairs in the existing 512 MiB decoded limit, without an offered count.
const MAX_BYTES: usize = 2 << 20;

pub struct RelayChargesV2 {
    bytes: Vec<u8>,
    _lease: NativeDemandLeaseV1,
}

impl RelayChargesV2 {
    fn reserve(len: usize) -> io::Result<NativeDemandLeaseV1> {
        if len == 0 || len > MAX_BYTES || len % WIDTH != 0 {
            return Err(ErrorKind::InvalidData.into());
        }
        reserve_native_pending_requests_v1(len as u64)
            .map_err(|why| io::Error::new(ErrorKind::WouldBlock, why))?
            .ok_or_else(|| ErrorKind::WouldBlock.into())
    }

    pub fn allocate(count: usize) -> io::Result<Self> {
        let len = count.checked_mul(WIDTH).ok_or(ErrorKind::InvalidData)?;
        let lease = Self::reserve(len)?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).map_err(|_| ErrorKind::WouldBlock)?;
        if bytes.capacity() != len {
            return Err(ErrorKind::WouldBlock.into());
        }
        bytes.resize(len, 0);
        lease.materialized_v1();
        Ok(Self { bytes, _lease: lease })
    }

    pub fn receive(bytes: Vec<u8>) -> io::Result<Self> {
        let lease = Self::reserve(bytes.len())?;
        if bytes.capacity() > MAX_BYTES {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut lease = lease;
        if bytes.capacity() > bytes.len() {
            lease
                .grow_pending_memory_v1((bytes.capacity() - bytes.len()) as u64)
                .map_err(|why| io::Error::new(ErrorKind::WouldBlock, why))?;
        }
        lease.materialized_v1();
        Ok(Self { bytes, _lease: lease })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn slots(&mut self) -> impl Iterator<Item = &mut [u8]> {
        self.bytes.chunks_exact_mut(WIDTH)
    }

    pub fn into_wire(self) -> (Vec<u8>, NativeDemandLeaseV1) {
        (self.bytes, self._lease)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_snapshot_admits_exact_partitions_without_peer_supplied_counts() {
        for n in [0, WIDTH - 1, WIDTH + 1, MAX_BYTES + WIDTH] {
            assert!(RelayChargesV2::receive(vec![0; n]).is_err());
        }
        assert!(RelayChargesV2::allocate(usize::MAX).is_err());
        let mut page = RelayChargesV2::allocate(2).unwrap();
        for (i, slot) in page.slots().enumerate() {
            slot.fill((i + 1) as u8);
        }
        let (wire, _lease) = page.into_wire();
        let received = RelayChargesV2::receive(wire).unwrap();
        assert_eq!(received.bytes().split_at(WIDTH), (&[1; WIDTH][..], &[2; WIDTH][..]));
    }
}
