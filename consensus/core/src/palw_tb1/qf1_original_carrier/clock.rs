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

pub(super) struct Checked(());

fn check(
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
