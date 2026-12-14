//! Local, content-addressed material for isolated recovery replay. Append
//! with the owning candidate batch. The row is not a decision index, fee
//! payment, signer journal or permission to activate on a different branch.
use super::{
    DatabaseStorePrefixes, DbPalwStateV2Store, Hash64, NativeStoreWriteTicketV1, StoreError, StoreResult, WriteBatch,
    native_writer_is_strict_v1,
};
use crate::model::stores::acceptance_data::DbAcceptanceDataStore;
use crate::processes::transaction_validator::tx_validation_in_utxo_context::isolated_recovery_v1::AcceptedVotes;
use kaspa_consensus_core::{
    block::{Block, BlockTransactionsV3},
    hashing::header,
    hashing::tx::hash,
    merkle::calc_hash_merkle_root,
    palw_mode_v2::PALW_STANDARD_TX_BYTES,
    palw_native_resource_v1::{NativeDemandLeaseV1, actual_hard_database_quota_v1, reserve_native_pending_requests_v1},
    palw_state_v2::{PALW_OBJECT_CHUNK_MAX_BYTES, PALW_OBJECT_CHUNK_MAX_COUNT},
    pq_accounts::native::recovery_fee::transport::{Binding, binding_from_payload},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

fn key(id: Hash64) -> [u8; 66] {
    let mut out = [0; 66];
    out[0] = DatabaseStorePrefixes::PalwStateV2Tip as u8;
    out[1] = 0x4e;
    out[2..].copy_from_slice(id.as_byte_slice());
    out
}

fn unavailable(message: &str) -> StoreError {
    StoreError::LocalResourceUnavailable(format!("private recovery archive: {message}"))
}
fn corrupt(message: &str) -> StoreError {
    StoreError::DataInconsistency(format!("private recovery archive: {message}"))
}

fn extent(binding: Binding, width: usize) -> StoreResult<usize> {
    if width > PALW_STANDARD_TX_BYTES as usize || usize::from(binding.frame_count) > PALW_OBJECT_CHUNK_MAX_COUNT as usize {
        return Err(corrupt("unsupported reservation"));
    }
    let len = binding.archive_len(width).map_err(|_| corrupt("invalid fee counts or reservation"))?;
    if len > usize::from(binding.frame_count) * PALW_OBJECT_CHUNK_MAX_BYTES {
        return Err(corrupt("oversize frames"));
    }
    Ok(len)
}

/// Retain the reservation through the last use of these untrusted bytes.
pub struct ReplayVotes {
    binding: Binding,
    frames: Vec<Vec<u8>>,
    _lease: Option<NativeDemandLeaseV1>,
}
impl ReplayVotes {
    pub fn binding(&self) -> Binding {
        self.binding
    }
    pub fn frames(&self) -> &[Vec<u8>] {
        &self.frames
    }
}

impl DbPalwStateV2Store {
    /// The selected-state writer serializes calls and retains the ticket
    /// until the entire batch commits or is abandoned. Never commit here.
    pub fn stage_isolated_recovery_votes(
        &self,
        batch: &mut WriteBatch,
        body: &BlockTransactionsV3,
        index: u32,
        accepted: AcceptedVotes<'_>,
        max_batch_bytes: u64,
    ) -> StoreResult<NativeStoreWriteTicketV1> {
        let fee = body.get(index as usize).ok_or_else(|| corrupt("missing fee in staged body"))?;
        let source = accepted.source();
        if hash(fee) != accepted.signed_fee_hash || !fee.id_is_current() || binding_from_payload(&fee.payload) != Some(source.binding)
        {
            return Err(corrupt("staged body differs from admitted fee"));
        }
        let len = extent(source.binding, source.max_frame_bytes)?;
        let row = key(source.binding.ordered_digest);
        if batch.size_in_bytes() as u64 > max_batch_bytes {
            return Err(unavailable("batch already over limit"));
        }
        let read_ticket = reserve_native_pending_requests_v1(len as u64).map_err(|e| unavailable(&e.to_string()))?;
        let existing = self.db.get_pinned(row)?;
        if let Some(old) = existing {
            if old.len() != len || !old.iter().eq(source.frames.iter().flatten()) {
                return Err(corrupt("different bytes at the same digest"));
            }
            return Ok(NativeStoreWriteTicketV1 { _lease: None });
        }

        drop(read_ticket);
        // Row key, tag and the largest two varint32 length fields. The
        // transport budget already charges the complete framed vote bytes.
        let added = (len + row.len() + 11) as u64;
        let total = (batch.size_in_bytes() as u64)
            .checked_add(added)
            .filter(|n| *n <= max_batch_bytes)
            .ok_or_else(|| unavailable("batch limit"))?;
        let memory = added.checked_mul(4).and_then(|x| x.checked_add(total)).ok_or_else(|| unavailable("batch extent overflow"))?;
        let lease = reserve_native_pending_requests_v1(memory).map_err(|e| unavailable(&e.to_string()))?;
        if native_writer_is_strict_v1() {
            let path = self.db.native_single_directory_quota_path_v1().ok_or_else(|| unavailable("no database quota"))?;
            let quota = actual_hard_database_quota_v1(path).map_err(|e| unavailable(&e.to_string()))?;
            if total > quota.headroom_bytes() / 2 {
                return Err(unavailable("batch and WAL exceed headroom"));
            }
        }
        let bytes = source.frames.concat();
        if bytes.len() != len {
            return Err(corrupt("accepted frame extent changed"));
        }
        batch.put(row, bytes);
        if let Some(owner) = &lease {
            owner.materialized_v1();
        }
        Ok(NativeStoreWriteTicketV1 { _lease: lease })
    }

    /// Use the caller's selected acceptance prefix and original reservation.
    /// Return the exact transaction for revalidation with the restored votes.
    pub fn isolated_recovery_at<'a>(
        &self,
        archive: &DbAcceptanceDataStore,
        accepting: Hash64,
        ordinal: u32,
        block: &'a Block,
        max_archive_bytes: u64,
        width: usize,
    ) -> StoreResult<Option<(&'a Transaction, ReplayVotes)>> {
        let ticket = reserve_native_pending_requests_v1(max_archive_bytes).map_err(|e| unavailable(&e.to_string()))?;
        let (origin, entry, _) = archive
            .accepted_origin_at_bounded_v2(accepting, ordinal, max_archive_bytes)?
            .ok_or_else(|| corrupt("missing accepted fee ordinal"))?;
        drop(ticket);
        if origin != block.hash() || header::hash(&block.header) != origin {
            return Err(corrupt("wrong containing block"));
        }
        let body = &block.transactions;
        let fee = body.get(entry.index_within_block as usize).ok_or_else(|| corrupt("missing accepted fee"))?;
        if fee.id() != entry.transaction_id || !fee.id_is_current() {
            return Err(corrupt("wrong accepted transaction"));
        }
        // A TXID alone cannot authenticate the signature or mass. Bound the
        // leaves and padded tree before checking the full body commitment.
        let bytes = body
            .len()
            .checked_next_power_of_two()
            .and_then(|n| n.checked_mul(2 * size_of::<Option<Hash64>>() + size_of::<Hash64>()))
            .ok_or_else(|| unavailable("merkle heap"))?;
        let tree = reserve_native_pending_requests_v1(bytes as u64).map_err(|e| unavailable(&e.to_string()))?;
        if calc_hash_merkle_root(body.iter()) != block.header.hash_merkle_root {
            return Err(corrupt("fee body commitment mismatch"));
        }
        drop(tree);
        Ok(self.isolated_recovery_votes(fee, width)?.map(|votes| (fee, votes)))
    }

    /// A miss requests material. A hit supplies bytes, never an approval.
    fn isolated_recovery_votes(&self, fee: &Transaction, width: usize) -> StoreResult<Option<ReplayVotes>> {
        if fee.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE || !fee.id_is_current() {
            return Err(corrupt("wrong fee transaction"));
        }
        let binding = binding_from_payload(&fee.payload).ok_or_else(|| corrupt("invalid fee locator"))?;
        let len = extent(binding, width)?;
        let lease = reserve_native_pending_requests_v1(len as u64 * 3).map_err(|e| unavailable(&e.to_string()))?;
        let Some(raw) = self.db.get_pinned(key(binding.ordered_digest))? else {
            return Ok(None);
        };
        if raw.len() != len {
            return Err(corrupt("unexpected frame extent"));
        }
        let frames = binding.restore_frames(&raw, width).map_err(|_| corrupt("frame sequence or digest mismatch"))?;
        if frames.iter().any(|f| f.len() > PALW_OBJECT_CHUNK_MAX_BYTES) {
            return Err(corrupt("frame exceeds chunk limit"));
        }
        if let Some(owner) = &lease {
            owner.materialized_v1();
        }
        Ok(Some(ReplayVotes { binding, frames, _lease: lease }))
    }
}
