//! Unauthenticated public material. No selected history or signing keys.
//! Keep small approvals independent of an owner uploading a long facts row.
use super::{NativeDemandLeaseV1, PER_LANE, reserve_native_pending_requests_v1};
use crate::palw_tb1_holder::minimal_wire::Kind;
use std::{
    io::{self, Read},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

const STEP: usize = 64 * 1024;

struct Budget {
    used: AtomicUsize,
    max: usize,
}

impl Budget {
    fn new(max: usize) -> Arc<Self> {
        Arc::new(Self { used: AtomicUsize::new(0), max })
    }

    fn take(self: &Arc<Self>, bytes: usize) -> io::Result<Charge> {
        self.used
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(bytes).filter(|&sum| sum <= self.max))
            .map_err(|_| io::ErrorKind::WouldBlock)?;
        Ok(Charge { owner: self.clone(), bytes })
    }
}

struct Charge {
    owner: Arc<Budget>,
    bytes: usize,
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.owner.used.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

pub(in crate::palw_tb1_holder::successor_exchange) struct Limits {
    max_facts: u32,
    approvals: Arc<Budget>,
    miners: Arc<Budget>,
}

impl Limits {
    pub(in crate::palw_tb1_holder::successor_exchange) fn new(max_facts: u32, max_bytes: u64) -> Self {
        let cap = max_bytes.min(crate::palw_tb1_holder::minimal_wire::STORAGE_LIMIT as u64) as usize;
        Self { max_facts, approvals: Budget::new(cap.min(PER_LANE * Kind::Approval.limit(0))), miners: Budget::new(cap) }
    }

    pub(super) fn begin(&self, tag: &[u8; 4], len: [u8; 4]) -> io::Result<Material> {
        let kind = Kind::from_tag(tag)?;
        let n = u32::from_le_bytes(len) as usize;
        kind.length(n, self.max_facts)?;
        let budget = match kind {
            Kind::Approval => &self.approvals,
            Kind::Miner => &self.miners,
        };
        let charge = budget.take(n)?;
        let memory = reserve_native_pending_requests_v1(n as u64).map_err(|_| io::ErrorKind::WouldBlock)?;
        let mut payload = Vec::new();
        payload.try_reserve_exact(n).map_err(|_| io::ErrorKind::OutOfMemory)?;
        if let Some(lease) = &memory {
            lease.materialized_v1();
        }
        Ok(Material { payload, used: 0, memory, charge })
    }
}

pub(in crate::palw_tb1_holder::successor_exchange) struct Material {
    payload: Vec<u8>,
    used: usize,
    memory: Option<NativeDemandLeaseV1>,
    charge: Charge,
}

impl Material {
    // One bounded read per ready socket per pass. Reserve the full extent
    // first, but touch only the next fragment, even on a slow connection.
    pub(super) fn advance(&mut self, socket: &mut impl Read) -> io::Result<bool> {
        let end = (self.used + STEP).min(self.charge.bytes);
        self.payload.resize(end, 0);
        match socket.read(&mut self.payload[self.used..end]) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => self.used += n,
            Err(e) if matches!(e.kind(), io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock) => return Ok(false),
            Err(e) => return Err(e),
        }
        Ok(self.used == self.charge.bytes)
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn payload(&self) -> io::Result<&[u8]> {
        if self.used != self.charge.bytes || self.payload.len() != self.used {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(&self.payload)
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn into_journal(self) -> (Vec<u8>, Option<NativeDemandLeaseV1>) {
        (self.payload, self.memory)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_tb1_holder::minimal_wire::{MINER, REVIEW};

    #[test]
    fn fragmented_owner_and_approval_have_independent_bounded_storage() {
        let n = STEP as u32 + 1;
        let limits = Limits::new(n, u64::from(n));
        let mut body = limits.begin(MINER, n.to_le_bytes()).unwrap();
        assert!(limits.begin(MINER, 10u32.to_le_bytes()).is_err());
        assert!(limits.begin(REVIEW, n.to_le_bytes()).is_err());
        let mut small = limits.begin(REVIEW, 10u32.to_le_bytes()).unwrap();
        assert!(small.advance(&mut &[3; 10][..]).unwrap());
        assert_eq!(small.payload().unwrap(), &[3; 10]);
        let mut bytes = io::repeat(4);
        assert!(!body.advance(&mut bytes).unwrap());
        assert!(body.payload().is_err());
        assert!(body.advance(&mut bytes).unwrap());
        assert_eq!(body.payload().unwrap().len(), n as usize);
        let _retained = body.into_journal();
        assert!(limits.begin(MINER, n.to_le_bytes()).is_ok());
        assert!(limits.begin(MINER, n.to_be_bytes()).is_err());
    }

    #[test]
    fn partial_eof_returns_the_entire_byte_reservation() {
        let limits = Limits::new(1, 16);
        let mut body = limits.begin(MINER, 16u32.to_le_bytes()).unwrap();
        assert!(!body.advance(&mut &[9; 3][..]).unwrap());
        assert!(body.advance(&mut io::empty()).is_err());
        assert!(body.payload().is_err());
        drop(body);
        assert!(limits.begin(MINER, 16u32.to_le_bytes()).is_ok());
    }
}
