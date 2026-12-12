//! Local, sticky protection of previously published settlement coordinates.
//! Consensus keeps resolving and replaying branches. No reorg erases this
//! record and no RPC can clear it or turn it into consensus authority.
use super::*;
use crate::consensus::reader_store_io_error;
use kaspa_database::registry::DatabaseStorePrefixes;
use std::io;

fn key() -> [u8; 1] {
    [u8::from(DatabaseStorePrefixes::Gc2MarketSafetyStopV1)]
}

impl VirtualStateProcessor {
    pub(crate) fn market_safety_stopped_v1(&self) -> io::Result<bool> {
        // A damaged record is still a stop and may never be overwritten.
        self.db.get_pinned(key()).map(|row| row.is_some()).map_err(io::Error::other)
    }

    /// Every published settled prefix could already have been consumed by
    /// an independent external service. Preserve the first conflicting pair
    /// atomically with the replacement publication.
    pub(super) fn market_stop_record_v1(
        &self,
        profile: Gc2Profile,
        previous: Option<BlockHash>,
        confirmed: BlockHash,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    ) -> io::Result<Option<Vec<u8>>> {
        let Some(point) = state.last_point() else { return Ok(None) };
        let Some(tx) = self.native_redemption_params_v33.palw_tx_profile_at(point.daa_score) else { return Ok(None) };
        if self.market_safety_stopped_v1()? {
            return Ok(None);
        }
        let fault = state.gc2_consensus_fault_receipt(profile.id())?.is_some();
        let conflict = match previous {
            Some(old) if old != confirmed => !self.gc2_is_chain_ancestor_checked_v1(old, confirmed)?,
            _ => false,
        };
        if !fault && !conflict {
            return Ok(None);
        }
        borsh::to_vec(&(1u16, tx.id(), profile.id(), previous, confirmed, point.block, fault)).map(Some)
    }

    pub(crate) fn check_market_settlement_v1(&self, confirmed: BlockHash) -> io::Result<()> {
        if self.market_safety_stopped_v1()? {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let header = self.headers_store.get_header(confirmed).map_err(reader_store_io_error)?;
        let utxo = self.utxo_multisets_store.get(confirmed).map_err(reader_store_io_error)?.finalize();
        let evm = self.gc2_executed_evm_root_v1(confirmed).map_err(|why| io::Error::other(why.to_string()))?;
        if header.hash != confirmed
            || kaspa_consensus_core::hashing::header::hash(&header) != confirmed
            || header.utxo_commitment != utxo
            || evm.unwrap_or_default() != header.evm_commitment_root
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

pub(super) fn stage(batch: &mut WriteBatch, record: Option<Vec<u8>>) {
    if let Some(bytes) = record {
        batch.put(key(), bytes);
    }
}
