//! Private MOE3 source records in the selected-state writer's RocksDB batch.
//! A row alone confers no right to spend. The owner must authenticate its
//! digest and ancestry and serialize source changes through batch commit.
use super::*;
use kaspa_consensus_core::palw_model_market_v1::moe3::reservation::{ReservationBook, SourceReservation};

fn source_key(source: Hash64) -> [u8; 66] {
    let mut key = [0; 66];
    key[0] = DatabaseStorePrefixes::PalwStateV2Tip as u8;
    key[1] = 0x4d;
    key[2..].copy_from_slice(&source.as_bytes());
    key
}

impl DbPalwStateV2Store {
    /// Stage the source beside its accepted delta, under the owner's block
    /// commit lock. Retain the returned ticket until commit or abandonment.
    /// Identical source rows are shared across replays and tip snapshots.
    pub fn stage_moe3_reservation(
        &self,
        batch: &mut WriteBatch,
        source: Hash64,
        root: Hash64,
        reservation: &SourceReservation,
    ) -> StoreResult<(Hash64, NativeStoreWriteTicketV1)> {
        use kaspa_consensus_core::palw_native_resource_v1::{actual_hard_database_quota_v1, reserve_native_requests_v1};
        if reservation.source_point() != (source, root) {
            return Err(StoreError::DataInconsistency("MOE3 reservation does not match source point".into()));
        }
        let key = source_key(source);
        let existing = self.db.get_pinned(key)?;
        let missing = existing.is_none();
        let mut lease = None;
        if native_writer_is_strict_v1() {
            let capacity = |msg: &str| StoreError::LocalResourceUnavailable(format!("MOE3 reservation: {msg}"));
            let len = reservation.checkpoint_len().map_err(|e| capacity(&e.to_string()))? as u64;
            // Key, two varint lengths and the record tag. Include the
            // coexisting batch buffer and checkpoint Vec's growth in memory.
            let extent = len.checked_add(key.len() as u64 + 11).ok_or_else(|| capacity("row extent overflow"))?;
            let memory = extent
                .checked_mul(4)
                .and_then(|n| n.checked_add(batch.size_in_bytes() as u64))
                .ok_or_else(|| capacity("batch extent overflow"))?;
            lease = reserve_native_requests_v1(memory).map_err(|e| capacity(&e.to_string()))?;
            if missing {
                let path =
                    self.db.native_single_directory_quota_path_v1().ok_or_else(|| capacity("database quota provenance missing"))?;
                let quota = actual_hard_database_quota_v1(path).map_err(|e| capacity(&e.to_string()))?;
                if extent > quota.headroom_bytes() / 2 {
                    return Err(capacity("insufficient space for reservation and WAL"));
                }
            }
        }
        let (digest, bytes) = reservation.checkpoint();
        if let Some(old) = existing {
            if old.as_ref() != bytes {
                return Err(StoreError::DataInconsistency("MOE3 source already has different terms".into()));
            }
        } else {
            batch.put(key, bytes);
        }
        Ok((digest, NativeStoreWriteTicketV1 { _lease: lease }))
    }

    /// Restore exactly the record referenced by the owning branch. A missing
    /// or corrupt committed record must never become an empty reservation.
    pub fn restore_moe3_reservation(
        &self,
        source: Hash64,
        root: Hash64,
        digest: Hash64,
        book: &mut ReservationBook,
    ) -> StoreResult<()> {
        let bytes =
            self.db.get_pinned(source_key(source))?.ok_or_else(|| StoreError::DataInconsistency("missing MOE3 source".into()))?;
        book.restore_source(source, root, digest, &bytes).map_err(|why| StoreError::DataInconsistency(format!("MOE3 source: {why:?}")))
    }
}
