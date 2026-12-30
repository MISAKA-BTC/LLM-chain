//! Opt-in bounds for one lifecycle slot. The selected assignment owns the
//! contract. A local fee policy or a packet tag cannot upgrade a legacy seat.
use super::intent;
use crate::{
    config::params::Params,
    constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    mass::{UtxoCell, calc_storage_mass},
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS,
    palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{common_keys, stage_capacity::Resources, winner_capacity::funded_control_envelope},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{PopulatedTransaction, Transaction, TransactionOutpoint, UtxoEntry},
};
use std::io;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    Join,
    Withdraw,
    Key,
    ScheduledKey,
}

impl Control {
    fn parse(payload: &[u8]) -> Option<Self> {
        let kind = if payload.starts_with(intent::JOIN) {
            Self::Join
        } else if payload.starts_with(intent::WITHDRAW) {
            Self::Withdraw
        } else if payload.starts_with(common_keys::SCHEDULE_TAG) {
            Self::ScheduledKey
        } else if common_keys::is_binding(payload) {
            Self::Key
        } else {
            return None;
        };
        (payload.len() == kind.cost().0).then_some(kind)
    }

    // Payload and inner signature checks. The native payer adds one check.
    fn cost(self) -> (usize, u64) {
        match self {
            Self::Join => (intent::JOIN_LEN, 6),
            Self::Withdraw => (intent::WITHDRAW_LEN, 1),
            Self::Key => (common_keys::PAYLOAD_LEN, 5),
            Self::ScheduledKey => (common_keys::SCHEDULE_PAYLOAD_LEN, 5),
        }
    }

    fn envelope(self, native: &NativeCarriageMassParamsV22, room: Resources) -> Option<NativeCarrierEnvelopeV22> {
        let (payload, work) = self.cost();
        let mut e = NativeCarrierEnvelopeV22 { max_payload_bytes: payload as u64, ..funded_control_envelope() };
        let mass = native.non_contextual_envelope(&e).ok()?;
        let bytes = mass.transient_mass.checked_div(native.transient_byte_to_mass_factor)?;
        // The dedicated lifecycle slot serves one of these controls at a
        // time. Retained rows remain charged independently by generation_fits.
        room.subtract(Resources([mass.compute_mass, mass.transient_mass, work + 1, bytes, bytes, 0]))?;
        e.max_storage_mass = mass.max();
        (native.packet_mass(&e).ok()? <= PALW_MIRRORED_STANDARD_TX_MASS).then_some(e)
    }
}

fn room(params: &Params) -> Option<Resources> {
    let partition = params.palw_tb1_stage_capacity_policy()?.partition;
    match params.palw_winner_schedule_policy() {
        Some(schedule) => partition.subtract(schedule.schedule_partition),
        None => Some(partition),
    }
}

pub(super) fn fits_profile(params: &Params) -> bool {
    if params.palw_tb1_carriage.is_some_and(|r| r.per_edge()) {
        // Startup envelope only. A payment still needs actual selected room.
        return params.palw_tb1_stage_capacity_policy().is_some_and(|p| fits_in(params, p.partition));
    }
    room(params).is_some_and(|available| fits_in(params, available))
}

pub(crate) fn fits_in(params: &Params, available: Resources) -> bool {
    let native = NativeCarriageMassParamsV22::from_consensus_params(params);
    [Control::Join, Control::Withdraw, Control::Key, Control::ScheduledKey]
        .into_iter()
        .all(|kind| kind.envelope(&native, available).is_some())
}

pub fn active(params: &Params, daa: u64) -> bool {
    params.palw_tb1_generation.is_some_and(|r| r.bounded_role_controls && r.candidate_intent && daa >= r.activation_daa)
}

fn fits(native: &NativeCarriageMassParamsV22, available: Resources, tx: &Transaction, entry: UtxoEntry, signed: bool) -> bool {
    let Some(envelope) = Control::parse(&tx.payload).and_then(|kind| kind.envelope(native, available)) else { return false };
    let ([input], [change]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else { return false };
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
        || tx.version != TX_VERSION
        || tx.gas != 0
        || tx.lock_time != 0
        || input.sequence != MAX_TX_IN_SEQUENCE_NUM
        || input.sig_op_count != 1
        || input.signature_script.len() as u64 != if signed { envelope.max_signature_script_bytes } else { 0 }
        || change.value == 0
        || entry.amount <= change.value
        || change.script_public_key != entry.script_public_key
        || p2pkh_mldsa87_payload(&entry.script_public_key).is_none()
    {
        return false;
    }
    let actual = calc_storage_mass(
        false,
        std::iter::once(UtxoCell::from(&entry)),
        std::iter::once(UtxoCell::from(change)),
        native.storage_mass_parameter,
    );
    actual == Some(tx.mass()) && native.check_transaction(&envelope, &PopulatedTransaction::new(tx, vec![entry])).is_ok()
}

/// Used during coin selection before retaining a payer source. A tiny
/// change output must not hide a later suitable coin. No signer is needed.
pub fn quote_fits(params: &Params, payload: &[u8], compute: u64, transient: u64, storage: u64) -> bool {
    let native = NativeCarriageMassParamsV22::from_consensus_params(params);
    let Some(envelope) = Control::parse(payload).and_then(|kind| kind.envelope(&native, room(params)?)) else { return false };
    native
        .non_contextual_envelope(&envelope)
        .is_ok_and(|mass| compute <= mass.compute_mass && transient <= mass.transient_mass && storage <= envelope.max_storage_mass)
}

/// For the worker's pre-draw quote (the assignment is not known yet).
/// Call only for a consent or the corresponding elected key. Payload sizing
/// and payment are checked here; authenticity is always checked separately.
pub fn check_payment(params: &Params, daa: u64, tx: &Transaction, entry: &UtxoEntry, signed: bool) -> io::Result<()> {
    if !active(params, daa) {
        return Ok(());
    }
    if !room(params).is_some_and(|r| fits(&NativeCarriageMassParamsV22::from_consensus_params(params), r, tx, entry.clone(), signed)) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "ROLE payment exceeds its signed carrier contract"));
    }
    Ok(())
}

/// Local template policy shared with cache retargeting. Replacing the
/// miner data alone cannot add or release an occupied ROLE position.
pub fn marker_available(extra: &[u8]) -> bool {
    use crate::coinbase::{palw_coinbase_marker, private_moe2_award_marker};
    palw_coinbase_marker(extra).is_none() && matches!(private_moe2_award_marker(extra), Ok(None))
}

/// Shared, untrusted routing hint for the pool and template. This checks
/// only the exact KEY02/06 envelope and ordinal, never the election itself.
pub fn elected_key_hint(tx: &Transaction) -> Option<common_keys::CommonDutyKeyBinding> {
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
        || !((tx.payload.starts_with(common_keys::TAG) && tx.payload.len() == common_keys::PAYLOAD_LEN)
            || (tx.payload.starts_with(common_keys::SCHEDULE_TAG) && tx.payload.len() == common_keys::SCHEDULE_PAYLOAD_LEN))
    {
        return None;
    }
    let key: common_keys::CommonDutyKeyBinding = borsh::from_slice(tx.payload.get(8..8 + common_keys::BODY_LEN)?).ok()?;
    (key.seat < 4).then_some(key)
}

/// A cheap tag filter only. Never grants a slot.
pub fn relevant(tx: &Transaction) -> bool {
    tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && (intent::is_control(&tx.payload) || common_keys::is_binding(&tx.payload))
}

/// Same check for a producer and a received block, against that candidate's
/// UTXO view. Only elected seats with the selected pre-draw lock are in scope.
pub fn permits(
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
    tx: &Transaction,
    lookup: impl FnOnce(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> io::Result<bool> {
    if !active(params, daa) || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return Ok(true);
    }
    if common_keys::is_binding(&tx.payload) {
        let Some(raw) = tx.payload.get(8..8 + common_keys::BODY_LEN) else { return Ok(false) };
        let Ok(binding) = borsh::from_slice::<common_keys::CommonDutyKeyBinding>(raw) else { return Ok(false) };
        let Some(locked) = state.tb1_role_key_lock(binding.assignment)? else { return Ok(true) };
        if !intent::matches(&binding, &locked) {
            return Ok(false);
        }
    } else if !intent::is_control(&tx.payload) {
        return Ok(true);
    }
    let [input] = tx.inputs.as_slice() else { return Ok(false) };
    Ok(lookup(&input.previous_outpoint).is_some_and(|entry| check_payment(params, daa, tx, &entry, true).is_ok()))
}

#[cfg(test)]
mod tests;
