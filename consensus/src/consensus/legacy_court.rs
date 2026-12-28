//! Resolve old unclocked receipts and share durable Court payload writes. The selected native receipt
//! fixes the Original. Its authenticated award reference fixes the EXEC.
//! Neither an inventory entry nor a peer may supply the second locator.
use super::Consensus;
use crate::model::stores::{
    evm::{DbEvmPayloadStore, EvmPayloadStore, EvmPayloadStoreReader},
    gc2_bootstrap::{available_body, body, check_legacy_pair, legacy_locator},
    headers::HeaderStoreReader,
    qf1_legacy,
};
use kaspa_consensus_core::{
    BlockHash,
    block::Block,
    evm::evm_payload_matches_header,
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{panel_material::OriginalMaterial, verify_accepted_body},
};
use kaspa_database::{
    prelude::{CachePolicy, StoreResultExt},
    registry::DatabaseStorePrefixes,
};
use std::io::{self, Error, ErrorKind};

fn decode_error(e: NativeDecodeErrorV1<()>) -> Error {
    match e {
        NativeDecodeErrorV1::Decode(()) => ErrorKind::InvalidData.into(),
        NativeDecodeErrorV1::Resource(why) => crate::model::stores::gc2_bootstrap::recovery::availability::native(why),
    }
}

impl Consensus {
    pub(super) fn legacy_court_inventory(
        &self,
        state: &PalwChainStateV2,
        claim: BlockHash,
        origin: BlockHash,
    ) -> io::Result<(Option<BlockHash>, Vec<BlockHash>)> {
        if state.qf1_original_receipt(claim).map(|row| row.0) != Some(origin)
            || state.qf1_deadlines(claim).is_some()
            || state.qf1_source_close(claim).is_some()
        {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut missing = Vec::new();
        let mut inspect = |hash| -> io::Result<Option<Block>> {
            let Some(source) = available_body(&self.db, state, hash)? else {
                missing.push(hash);
                return Ok(None);
            };
            let payload = DbEvmPayloadStore::new(self.db.clone(), CachePolicy::Empty).get(hash).optional().map_err(super::reader_store_io_error)?;
            let exists = payload.is_some();
            if !evm_payload_matches_header(&source.header, &payload.unwrap_or_default()) {
                if exists {
                    return Err(Error::new(ErrorKind::InvalidData, "retained Court EVM commitment mismatch"));
                }
                missing.push(hash);
            }
            Ok(Some(source))
        };
        let Some(original) = inspect(origin)? else { return Ok((None, missing)) };
        let close = legacy_locator(&original, claim)?;
        if let Some(exec) = inspect(close)? {
            check_legacy_pair(state, claim, &original, &exec, &self.config.params)?;
        }
        Ok((Some(close), missing))
    }

    pub(super) fn import_legacy_court_source(
        &self,
        state: &PalwChainStateV2,
        claim: BlockHash,
        origin: BlockHash,
        block: &Block,
    ) -> io::Result<()> {
        let hash = block.hash();
        if state.qf1_original_receipt(claim).map(|row| row.0) != Some(origin)
            || state.qf1_deadlines(claim).is_some()
            || state.qf1_source_close(claim).is_some()
            || !state.qf1_material_required_at_tip(claim)?
        {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut inventory = self.virtual_processor.qf1_legacy.lock();
        if let Some(header) = self.storage.headers_store.get_header(hash).optional().map_err(super::reader_store_io_error)? {
            if header.hash != hash || kaspa_consensus_core::hashing::header::hash(&header) != hash {
                return Err(ErrorKind::InvalidData.into());
            }
        } else if hash == origin && !state.qf1_has_source_body(hash) && qf1_legacy::read(&self.db, hash)?.is_none() {
            // Preserve the old Original-header admission rule. A newly
            // fetched EXEC is bound below to a verified Original.
            return Err(Error::new(ErrorKind::WouldBlock, "legacy Original needs its accepted header"));
        }
        if !evm_payload_matches_header(&block.header, &block.evm_payload) {
            return Err(ErrorKind::InvalidData.into());
        }
        if hash == origin {
            let material = OriginalMaterial::from_accepted(block, origin).map_err(decode_error)?.ok_or(ErrorKind::InvalidData)?;
            if material.request_terms(origin, claim).is_none() {
                return Err(ErrorKind::InvalidData.into());
            }
            let close = legacy_locator(block, claim)?;
            if let Some(exec) = available_body(&self.db, state, close)? {
                check_legacy_pair(state, claim, block, &exec, &self.config.params)?;
            }
        } else {
            let original = body(&self.db, state, origin)?;
            if legacy_locator(&original, claim)? != hash {
                return Err(ErrorKind::InvalidData.into());
            }
            verify_accepted_body(block, hash).map_err(decode_error)?;
            check_legacy_pair(state, claim, &original, block, &self.config.params)?;
        }
        inventory.persist(&self.db, block, self.source_payload_batch(block)?)
    }

    pub(super) fn source_payload_batch(&self, block: &Block) -> io::Result<rocksdb::WriteBatch> {
        let hash = block.hash();
        let mut batch = rocksdb::WriteBatch::default();
        if !block.evm_payload.is_empty() {
            // Do not populate a shared cache before the durable batch commits.
            let store = DbEvmPayloadStore::new(self.db.clone(), CachePolicy::Empty);
            if let Some(existing) = store.get(hash).optional().map_err(super::reader_store_io_error)? {
                if !evm_payload_matches_header(&block.header, &existing) {
                    return Err(ErrorKind::InvalidData.into());
                }
            } else {
                store.insert_batch(&mut batch, hash, (*block.evm_payload).clone()).map_err(Error::other)?;
            }
            let prefix = [DatabaseStorePrefixes::Qf1RetainedEvmPayload as u8];
            batch.put([prefix.as_slice(), hash.as_byte_slice()].concat(), []);
        }
        Ok(batch)
    }
}

/// Inventory and import use the same selected obligation. A legacy
/// clocked contract can still require an auxiliary copy after its material
/// clock (e.g. a timely pending case). A GC2 peer can supply a payload,
/// never a missing commitment in the selected native Original/EXEC pair.
pub(super) fn clocked_refill_native(
    (origin, close): (BlockHash, BlockHash),
    requested: BlockHash,
    court: bool,
    released_award: bool,
    committed: bool,
    native: impl Fn(BlockHash) -> bool,
) -> io::Result<bool> {
    if !court && !released_award {
        return Err(ErrorKind::WouldBlock.into());
    }
    if requested != origin && requested != close {
        return Err(ErrorKind::InvalidData.into());
    }
    if court && committed && (!native(origin) || !native(close)) {
        return Err(Error::new(ErrorKind::InvalidData, "required native GC2 source extent missing"));
    }
    Ok(native(requested))
}

/// Separate local reads for native Court obligations and financial pins. The caller checks the
/// declared limit of *each* owner, including owners of a shared EXEC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SourceRead {
    Available(u64),
    MissingPayload(u64),
    MissingBody,
    MissingNative,
}
impl SourceRead {
    pub(super) fn check_limit(self, limit: u64) -> io::Result<Self> {
        match self {
            Self::Available(size) | Self::MissingPayload(size) if size > limit => {
                Err(Error::new(ErrorKind::InvalidData, "retained Court source exceeds signed size"))
            }
            _ => Ok(self),
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Available(_) => "available",
            Self::MissingPayload(_) => "payloadMissing",
            Self::MissingBody => "bodyMissing",
            Self::MissingNative => "nativeExtentMissing",
        }
    }
    pub(super) fn needs_refill(self) -> io::Result<bool> {
        match self {
            Self::Available(_) => Ok(false),
            Self::MissingPayload(_) | Self::MissingBody => Ok(true),
            // An ordinary IBD reply cannot repair a hole in committed state.
            Self::MissingNative => Err(Error::new(ErrorKind::InvalidData, "required native GC2 source extent missing")),
        }
    }
}

impl Consensus {
    pub(super) fn clocked_source_read(&self, state: &PalwChainStateV2, id: BlockHash, court: bool) -> io::Result<SourceRead> {
        if court && !state.qf1_has_source_body(id) && state.gc2_protocol_manifest()?.is_some() {
            return Ok(SourceRead::MissingNative);
        }
        let Some(source) = available_body(&self.db, state, id)? else { return Ok(SourceRead::MissingBody) };
        let bytes = kaspa_consensus_core::palw_tb1::winner_clock::source_body_size(&source).ok_or(ErrorKind::InvalidData)?;
        let payload = DbEvmPayloadStore::new(self.db.clone(), CachePolicy::Empty).get(id).optional().map_err(super::reader_store_io_error)?;
        let exists = payload.is_some();
        if evm_payload_matches_header(&source.header, &payload.unwrap_or_default()) {
            Ok(SourceRead::Available(bytes))
        } else if exists {
            Err(Error::new(ErrorKind::InvalidData, "retained Court EVM commitment mismatch"))
        } else {
            Ok(SourceRead::MissingPayload(bytes))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clocked_legacy_refill_follows_unresolved_owner_without_repairing_gc2_native_state() {
        let [released, open, exec, unrelated] = [1, 2, 3, 4].map(BlockHash::from_u64_word);
        // Same EXEC, two distinct releases. Expiry alone does not end a
        // pending Court. The selected material policy is evaluated per claim.
        let check = |origin, source, required, committed, missing| {
            clocked_refill_native((origin, exec), source, required, false, committed, |hash| hash != missing)
        };
        assert_eq!(check(released, exec, false, false, exec).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert!(!check(open, exec, true, false, exec).unwrap());
        assert!(!check(open, open, true, false, open).unwrap());
        assert_eq!(check(open, unrelated, true, false, unrelated).unwrap_err().kind(), ErrorKind::InvalidData);
        for requested in [open, exec] {
            for missing in [open, exec] {
                assert_eq!(check(open, requested, true, true, missing).unwrap_err().kind(), ErrorKind::InvalidData);
            }
            assert!(check(open, requested, true, true, unrelated).unwrap());
            assert_eq!(check(open, requested, false, true, unrelated).unwrap_err().kind(), ErrorKind::WouldBlock);
        }
    }

    #[test]
    fn released_award_refills_only_its_two_locators_and_never_repairs_an_active_court() {
        let [origin, exec, other] = [10, 20, 30].map(BlockHash::from_u64_word);
        let check = |request, court, award| {
            clocked_refill_native((origin, exec), request, court, award, true, |id| id == exec)
        };
        assert!(!check(origin, false, true).unwrap());
        assert!(check(exec, false, true).unwrap());
        assert_eq!(check(other, false, true).unwrap_err().kind(), ErrorKind::InvalidData);
        for requested in [origin, exec] {
            assert_eq!(check(requested, true, true).unwrap_err().kind(), ErrorKind::InvalidData);
            assert_eq!(check(requested, false, false).unwrap_err().kind(), ErrorKind::WouldBlock);
        }
    }

    #[test]
    fn shared_source_reads_recheck_each_owner_and_distinguish_native_loss() {
        for read in [SourceRead::Available(17), SourceRead::MissingPayload(17)] {
            assert_eq!(read.check_limit(17).unwrap(), read);
            assert!(read.check_limit(16).is_err());
        }
        assert!(!SourceRead::Available(17).needs_refill().unwrap());
        assert!(SourceRead::MissingPayload(17).needs_refill().unwrap());
        assert!(SourceRead::MissingBody.needs_refill().unwrap());
        assert!(SourceRead::MissingNative.needs_refill().is_err());
    }
}
