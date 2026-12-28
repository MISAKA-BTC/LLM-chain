//! Pin both halves of old Court contracts before the general body sweep.
//! Only the union of authenticated states can release an old preimage.
use super::{BlockHash, BlockHashSet, HeaderStoreReader, PruningProcessor, StoreResultExt};
use crate::model::stores::{
    block_transactions::BlockTransactionsStoreReader,
    evm::EvmPayloadStoreReader,
    gc2_bootstrap::{body, legacy_close},
    qf1_legacy,
};
use kaspa_consensus_core::{block::Block, evm::evm_payload_matches_header, palw_mode_v2::PalwConsensusMode};
use std::io;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct CourtCut {
    epoch: u64,
    serving: (BlockHash, BlockHash),
    tip: (BlockHash, BlockHash),
}

impl PruningProcessor {
    pub(super) fn court_cut(&self, point: BlockHash) -> Result<Option<CourtCut>, String> {
        if !matches!(&self.config.params.palw_consensus_mode, PalwConsensusMode::ConsensusV2(_)) {
            return Ok(None);
        }
        let (session, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable || session.active.is_some() || session.utxos_started || session.utxos_imported {
            return Err("Court collection blocked by incomplete import".into());
        }
        let store = self.palw_state_v2_store.read();
        let serving = store
            .pruning_snapshot_key()
            .map_err(|e| e.to_string())?
            .filter(|v| v.0 == point)
            .ok_or("Court collection lost its serving snapshot")?;
        let tip = store.tip_key().map_err(|e| e.to_string())?.ok_or("Court collection lost its ledger tip")?;
        Ok(Some(CourtCut { epoch: session.epoch, serving, tip }))
    }

    // A writer can yield to block processing between destructive batches.
    // A different import cannot resume this traversal. A different tip must
    // be projected again, without collecting previously retained rows here.
    pub(super) fn refresh_court_pins(
        &self,
        point: BlockHash,
        cut: &mut Option<CourtCut>,
        legacy: &mut BlockHashSet,
        all: &mut BlockHashSet,
    ) -> Result<(), String> {
        let next = self.court_cut(point)?;
        if !needs_refresh(*cut, next)? {
            return Ok(());
        }
        let mut updated = self.court_evm_pins(point)?;
        let old = self.legacy_court_pins(point, &mut self.virtual_processor.qf1_legacy.lock())?;
        if self.court_cut(point)? != next {
            return Err("Court tip changed while refreshing pins".into());
        }
        updated.extend(old.iter().copied());
        *legacy = old;
        *all = updated;
        *cut = next;
        Ok(())
    }

    pub(super) fn legacy_court_pins(
        &self, point: BlockHash, inventory: &mut qf1_legacy::Inventory,
    ) -> Result<BlockHashSet, String> {
        let mut pins = BlockHashSet::default();
        let params = &self.config.params;
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Ok(pins) };
        let store = self.palw_state_v2_store.read().clone();
        for snapshot in [Some(point), None] {
            store
                .visit_legacy_court_v1(&bundle.state, snapshot, |state| {
                    let mut after = None;
                    loop {
                        if self.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
                            return Err(io::ErrorKind::Interrupted.into());
                        }
                        let (page, next) = state.qf1_source_inventory_page(after)?;
                        for (claim, origin) in page {
                            let clocked = state.qf1_deadlines(claim).is_some();
                            if state.qf1_source_close(claim).is_some() != clocked {
                                return Err(io::ErrorKind::InvalidData.into());
                            }
                            let court = state.qf1_material_required_at_tip(claim)?;
                            let award = state.qf1_award_source_pending(claim)?;
                            if !court && !award {
                                continue;
                            }
                            let close = match state.qf1_source_close(claim) {
                                Some(id) => id,
                                None => legacy_close(&self.db, state, claim, origin, params)?,
                            };
                            for hash in [origin, close] {
                                // Clocked native extents have their own durable pins.
                                // Never let auxiliary history repair a broken native root.
                                if clocked && court {
                                    let native = state.qf1_has_source_body(hash);
                                    if !native && state.gc2_protocol_manifest()?.is_some() {
                                        return Err(io::ErrorKind::InvalidData.into());
                                    }
                                    // Pin the ordinary block before pruning even while
                                    // Court retains a copy. Release can occur before
                                    // a subsequent pass, including at ClosedVerified.
                                    if native && !award { continue; }
                                }
                                if !pins.insert(hash) {
                                    continue;
                                }
                                if pins.len() > qf1_legacy::MAX_ROWS {
                                    return Err(io::Error::new(io::ErrorKind::WouldBlock, "legacy source pin capacity"));
                                }
                                let source = body(&self.db, state, hash)?;
                                let header = &source.header;
                                let payload =
                                    self.evm_payload_store.get(hash).optional().map_err(io::Error::other)?.unwrap_or_default();
                                if !evm_payload_matches_header(header, &payload) {
                                    return Err(io::Error::new(io::ErrorKind::WouldBlock, "legacy Court EVM payload unavailable"));
                                }
                                // A pruning snapshot imported by IBD can own the only
                                // remaining copy. There is no ordinary body traversal
                                // for that block, so preserve it before native release.
                                if award && state.qf1_has_source_body(hash)
                                    && !self.block_transactions_store.has(hash).map_err(io::Error::other)?
                                    && qf1_legacy::read(&self.db, hash)?.is_none()
                                {
                                    let daa = state.last_point().ok_or(io::ErrorKind::InvalidData)?.daa_score;
                                    let stock = params.palw_winner_material_stock_at(daa).ok_or(io::ErrorKind::InvalidData)?;
                                    inventory.persist_bounded(&self.db, &source, rocksdb::WriteBatch::default(), Some(stock))?;
                                }
                            }
                        }
                        match next {
                            None => return Ok(()),
                            Some(k) if after.is_none_or(|old| old < k) => after = Some(k),
                            _ => return Err(io::ErrorKind::InvalidData.into()),
                        }
                    }
                })
                .map_err(|e| format!("legacy Court pin audit: {e}"))?;
        }
        Ok(pins)
    }

    pub(super) fn preserve_legacy_preimage(&self, hash: BlockHash) -> Result<(), String> {
        let mut inventory = self.virtual_processor.qf1_legacy.lock();
        if qf1_legacy::read(&self.db, hash).map_err(|e| e.to_string())?.is_some() {
            return Ok(());
        }
        let header = self.headers_store.get_header(hash).map_err(|e| e.to_string())?;
        let transactions = self.block_transactions_store.get(hash).map_err(|e| e.to_string())?;
        if header.hash != hash {
            return Err("legacy Court source key mismatch".into());
        }
        let block = Block::from_arcs(header, transactions);
        inventory.persist(&self.db, &block, rocksdb::WriteBatch::default()).map_err(|e| format!("legacy Court preimage: {e}"))
    }
}

fn needs_refresh(cut: Option<CourtCut>, next: Option<CourtCut>) -> Result<bool, String> {
    if cut.map(|row| (row.epoch, row.serving)) != next.map(|row| (row.epoch, row.serving)) {
        return Err("Court import or serving snapshot changed during traversal".into());
    }
    Ok(cut != next)
}

#[cfg(test)]
#[test]
fn court_sweep_rechecks_the_ledger_and_served_generation_after_yield() {
    let h = BlockHash::from_u64_word;
    let a = CourtCut { epoch: 6, serving: (h(1), h(2)), tip: (h(3), h(4)) };
    assert_eq!(needs_refresh(Some(a), Some(a)), Ok(false));
    assert_eq!(needs_refresh(Some(a), Some(CourtCut { tip: (h(3), h(5)), ..a })), Ok(true));
    assert!(needs_refresh(Some(a), Some(CourtCut { epoch: 7, ..a })).is_err());
    assert!(needs_refresh(Some(a), Some(CourtCut { serving: (h(1), h(5)), ..a })).is_err());
    assert!(needs_refresh(Some(a), None).is_err());
}
