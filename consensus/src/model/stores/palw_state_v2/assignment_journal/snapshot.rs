//! Append only checked immutable records to the caller's private pruning
//! batch. An import never synthesizes a delta or updates an active head.
use super::*;
use kaspa_consensus_core::palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1};

pub(crate) struct JournalBatch<'a> {
    store: &'a DbPalwStateV2Store,
    batch: &'a mut WriteBatch,
    room: Option<u64>,
    lease: Option<NativeDemandLeaseV1>,
}

impl<'a> JournalBatch<'a> {
    pub(crate) fn new(store: &'a DbPalwStateV2Store, batch: &'a mut WriteBatch) -> Self {
        Self { store, batch, room: None, lease: None }
    }

    pub(crate) fn assignment(&mut self, id: Digest, raw: &[u8]) -> StoreResult<()> {
        self.put(key(id), raw)
    }

    pub(crate) fn case(&mut self, head: Digest, raw: &[u8]) -> StoreResult<()> {
        self.put(super::super::positive_journal::journal_key(head), raw)
    }

    fn put(&mut self, k: [u8; 66], raw: &[u8]) -> StoreResult<()> {
        if let Some(saved) = self.store.db.get_pinned(k)? {
            if saved.as_ref() != raw {
                return Err(corrupt("snapshot conflicts with retained journal"));
            }
            return Ok(());
        }
        let before = self.batch.size_in_bytes() as u64;
        let added = put_bytes(raw.len() as u64)?;
        let total = add(before, added)?;
        let room = match self.room {
            Some(room) => room,
            None => {
                let path = self.store.db.native_single_directory_quota_path_v1().ok_or_else(|| capacity("journal quota path"))?;
                let room = actual_hard_database_quota_v1(path).map_err(|why| capacity(&why.to_string()))?.headroom_bytes();
                self.room = Some(room);
                room
            }
        };
        // WAL and database headroom apply to the complete state batch.
        bound(mul(total, 2)?, room)?;
        if let Some(lease) = &mut self.lease {
            lease.grow_pending_memory_v1(added).map_err(|why| capacity(&why.to_string()))?;
        } else {
            let held = reserve_native_pending_requests_v1(total).map_err(|why| capacity(&why.to_string()))?;
            self.lease = Some(held.ok_or_else(|| capacity("journal batch lease"))?);
        }
        self.batch.put(k, raw);
        if self.batch.size_in_bytes() as u64 != total {
            return Err(corrupt("snapshot journal batch estimate changed"));
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> NativeStoreWriteTicketV1 {
        if let Some(lease) = &self.lease {
            lease.materialized_v1();
        }
        NativeStoreWriteTicketV1 { _lease: self.lease }
    }
}
