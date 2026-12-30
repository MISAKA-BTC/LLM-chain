//! Per-control costs for the shared lifecycle lane. The full booking also
//! reserves all repeated controls, retained records and later KEY payments.
use super::{JOIN_LEN, WITHDRAW_LEN, invalid};
use crate::{
    config::params::Params,
    constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    mass::{UtxoCell, calc_storage_mass},
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS,
    palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22},
    palw_tb1::{stage_capacity::Resources, winner_capacity::funded_control_envelope},
    tx::{PopulatedTransaction, Transaction, UtxoEntry},
};
use std::io;

fn envelope(native: &NativeCarriageMassParamsV22, withdrawal: bool) -> io::Result<(NativeCarrierEnvelopeV22, Resources)> {
    let (len, verifications) = if withdrawal { (WITHDRAW_LEN, 2) } else { (JOIN_LEN, 8) };
    let mut e = NativeCarrierEnvelopeV22 { max_payload_bytes: len as u64, ..funded_control_envelope() };
    let mass = native.non_contextual_envelope(&e).map_err(|_| invalid())?;
    let bytes = mass.transient_mass.checked_div(native.transient_byte_to_mass_factor).ok_or_else(invalid)?;
    e.max_storage_mass = mass.max();
    if native.packet_mass(&e).map_err(|_| invalid())? > PALW_MIRRORED_STANDARD_TX_MASS {
        return Err(invalid());
    }
    Ok((e, Resources([mass.compute_mass, mass.transient_mass, verifications, bytes, bytes, 0])))
}

/// Includes the payer's native witness in addition to all inner ML-DSA proofs.
pub fn demand(params: &Params, withdrawal: bool) -> io::Result<Resources> {
    envelope(&NativeCarriageMassParamsV22::from_consensus_params(params), withdrawal).map(|(_, cost)| cost)
}

pub(crate) fn check(params: &Params, withdrawal: bool, tx: &Transaction, entry: &UtxoEntry) -> io::Result<()> {
    let mut room = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?.partition;
    if let Some(schedule) = params.palw_winner_schedule_policy() {
        room = room.subtract(schedule.schedule_partition).ok_or_else(invalid)?;
    }
    check_in(params, withdrawal, tx, entry, room)
}

pub(crate) fn check_in(params: &Params, withdrawal: bool, tx: &Transaction, entry: &UtxoEntry, room: Resources) -> io::Result<()> {
    let native = NativeCarriageMassParamsV22::from_consensus_params(params);
    let (e, cost) = envelope(&native, withdrawal)?;
    let ([input], [change]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else { return Err(invalid()) };
    if room.subtract(cost).is_none()
        || tx.version != TX_VERSION
        || tx.lock_time != 0
        || tx.gas != 0
        || input.sequence != MAX_TX_IN_SEQUENCE_NUM
        || input.sig_op_count != 1
        || input.signature_script.len() as u64 != e.max_signature_script_bytes
        || entry.amount <= change.value
        || change.value == 0
        || change.script_public_key != entry.script_public_key
        || p2pkh_mldsa87_payload(&entry.script_public_key).is_none()
        || calc_storage_mass(
            false,
            std::iter::once(UtxoCell::from(entry)),
            std::iter::once(UtxoCell::from(change)),
            native.storage_mass_parameter,
        ) != Some(tx.mass())
    {
        return Err(invalid());
    }
    native.check_transaction(&e, &PopulatedTransaction::new(tx, vec![entry.clone()])).map_err(|_| invalid())?;
    Ok(())
}
