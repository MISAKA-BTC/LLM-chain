//! Parent-bound Original reservation. The checked marker never leaves this
//! module's call into the ordinary template or admission verifier.
use super::{Block, Moe2AwardSource, PalwChainStateV2, Qf1OriginalAdmission, owned};
use crate::{
    api::ConsensusApi,
    config::params::Params,
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_tb1::{
        common_role::handover::generation::edge_contract::anchor::paid_close,
        material_supplier::{SupplierFunding, SupplierTerms},
        winner_capacity::LocalEvidencePolicy,
    },
    tx::Transaction,
};
use std::io;

#[derive(Clone, Copy)]
pub(super) struct Checked(());

pub(super) fn check(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    close: &Block,
    slot: u64,
    blue: u64,
    daa: u64,
) -> io::Result<Option<Checked>> {
    let Some(row) = state.tb1_exec_close_receipt(close.hash()) else { return Ok(None) };
    let Some(epoch) = state.tb1_common_prepared_epoch(row.preparation)?.filter(|e| e.has_selected_joint()) else {
        return Ok(None);
    };
    let Ok((_, registration, _)) = state.execution_registration(close, slot) else { return Ok(None) };
    match paid_close::original(params, state, native, &epoch, close.hash(), blue, daa, &registration) {
        Ok(_) => Ok(Some(Checked(()))),
        // No marker means slot_open rejects the selected contract. In
        // particular a future or expired reservation cannot fall back to Blue.
        Err(e) if matches!(e.kind(), io::ErrorKind::InvalidData | io::ErrorKind::WouldBlock) => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn admission(
    params: &Params,
    chain: &[u8; 64],
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    source: Moe2AwardSource<'_>,
    close: &Block,
    block: &Block,
) -> io::Result<Result<Qf1OriginalAdmission, NativeDecodeErrorV1<&'static str>>> {
    if source.reference.close != close.hash() {
        return Ok(Err(NativeDecodeErrorV1::Decode("Original close differs")));
    }
    let edge = check(params, state, native, close, source.reference.slot, block.header.blue_score, block.header.daa_score)?;
    Ok(Qf1OriginalAdmission::prepare_certified_inner(chain, state, source, close, block, None, edge)
        .map_err(owned::PreparationError::native))
}

pub fn submission(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    close: &Block,
    txs: &[Transaction],
    blue: u64,
    daa: u64,
) -> io::Result<Result<Option<(SupplierTerms, SupplierFunding, LocalEvidencePolicy)>, &'static str>> {
    let Ok(source) = Moe2AwardSource::from_transactions(txs) else { return Ok(Err("invalid Original source")) };
    if source.reference.close != close.hash() {
        return Ok(Err("Original close differs"));
    }
    let edge = check(params, state, native, close, source.reference.slot, blue, daa)?;
    Ok(super::check_original_submission_with_packet(params, state, close, txs, blue, daa, None, edge))
}

use crate::Hash64;

/// RPC preflight only. No method taking this value may construct admission.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Review {
    pub tip: Hash64,
    pub source: Hash64,
    pub tip_daa: u64,
    pub close: Hash64,
    pub certificate: Hash64,
    pub preparation: Hash64,
    pub qualification: Hash64,
    pub slot: u64,
    pub blue: u64,
    pub daa: u64,
    pub due: bool,
}

pub fn review(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    close: &Block,
    slot: u64,
    blue: u64,
    daa: u64,
) -> io::Result<Review> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "unavailable selected Original reservation");
    let point = state.last_point().ok_or_else(invalid)?;
    let id = close.hash();
    let preparation = state.tb1_exec_close_receipt(id).ok_or_else(invalid)?.preparation;
    let certificate = state.tb1_exec_certificate(id).ok_or_else(invalid)?.certificate();
    let epoch = state.tb1_common_prepared_epoch(preparation)?.filter(|e| e.has_selected_joint()).ok_or_else(invalid)?;
    let pair = state.tb1_prepared_mining_pair(preparation, point.block)?.ok_or_else(invalid)?;
    let (_, registration, _) = state.execution_registration(close, slot)?;
    if state.qf1_panel_slot_admitted(id, slot) {
        return Err(invalid());
    }
    let due = match paid_close::original(params, state, native, &epoch, id, blue, daa, &registration) {
        Ok(_) => true,
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => false,
        Err(e) => return Err(e),
    };
    Ok(Review {
        tip: point.block,
        source: native.get_selected_parent_hash(point.block).map_err(io::Error::other)?,
        tip_daa: point.daa_score,
        close: id,
        certificate,
        preparation,
        qualification: Hash64::from_bytes(pair.commitment()),
        slot,
        blue,
        daa,
        due,
    })
}

impl Review {
    pub fn verify_hint(
        &self,
        state: &PalwChainStateV2,
        tip: Hash64,
        close: Hash64,
        slot: u64,
        blue: u64,
        daa: u64,
    ) -> Result<(), &'static str> {
        let bad = "Original review differs from committed intake";
        let row = state.tb1_exec_close_receipt(close).ok_or(bad)?;
        if (self.tip, self.close, self.slot, self.blue, self.daa) != (tip, close, slot, blue, daa)
            || self.preparation != row.preparation
            || state.last_point().is_none_or(|p| p.block != self.source || p.daa_score > self.tip_daa)
            || state.tb1_exec_certificate(close).is_none_or(|c| c.certificate() != self.certificate)
            || !state.tb1_common_prepared_epoch(row.preparation).map_err(|_| bad)?.is_some_and(|e| e.has_selected_joint())
            || state
                .tb1_prepared_mining_pair(row.preparation, self.source)
                .map_err(|_| bad)?
                .is_none_or(|pair| pair.commitment() != self.qualification.as_bytes())
            || state.qf1_panel_slot_admitted(close, slot)
        {
            return Err(bad);
        }
        Ok(())
    }

    pub fn packet(
        &self,
        params: &Params,
        state: &PalwChainStateV2,
        tip: Hash64,
        close: &Block,
        txs: &[Transaction],
        blue: u64,
        daa: u64,
    ) -> Result<Option<(SupplierTerms, SupplierFunding, LocalEvidencePolicy)>, &'static str> {
        let source = Moe2AwardSource::from_transactions(txs).map_err(|e| e.reason())?;
        if !self.due || source.reference.close != close.hash() {
            return Err("Original not due at selected close");
        }
        self.verify_hint(state, tip, close.hash(), source.reference.slot, blue, daa)?;
        super::check_original_submission_with_packet(params, state, close, txs, blue, daa, None, Some(Checked(())))
    }
}
