//! Account cold-restore workspace against the native request budget.
use crate::palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_requests_v1};
use std::io::{
    self,
    ErrorKind::{InvalidData, OutOfMemory},
};

// Reserve by observed primary count, never by an untrusted declared maximum.
// The lease stays alive until the exact-size scratch buffer has been dropped.
pub(super) struct Scratch<T> {
    items: Vec<T>,
    limit: usize,
    _lease: Option<NativeDemandLeaseV1>,
}

impl<T> Scratch<T> {
    pub(super) fn new(limit: usize) -> io::Result<Self> {
        let bytes = limit.checked_mul(std::mem::size_of::<T>()).ok_or(InvalidData)?;
        let lease = reserve_native_requests_v1(bytes as u64).map_err(|_| OutOfMemory)?;
        let mut items = Vec::new();
        items.try_reserve_exact(limit).map_err(|_| OutOfMemory)?;
        Ok(Self { items, limit, _lease: lease })
    }
    pub(super) fn push(&mut self, item: T) -> io::Result<()> {
        if self.items.len() >= self.limit {
            return Err(InvalidData.into());
        }
        self.items.push(item);
        Ok(())
    }
    pub(super) fn as_mut_slice(&mut self) -> &mut [T] {
        &mut self.items
    }
    pub(super) fn sorted(&mut self) -> &[T]
    where
        T: Ord,
    {
        self.items.sort_unstable();
        &self.items
    }
}
