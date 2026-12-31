//! Optional private payment directions carried in the accepted EXEC close before either draw.
//! A PANEL replay key and the native bond key both sign the same destination.
use super::panel_reply_carrier::actor_id;
use crate::{
    Hash64,
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use borsh::BorshDeserialize;
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

pub const TAG: &[u8; 8] = b"TB1PAY01";
pub const DOMAIN: &[u8] = b"MISAKA/private/TB1/PANEL/payee/v1";

pub fn message(chain: &[u8; 64], freeze: &[u8; 64], actor: Hash64, bond: PalwBondKeyV2, payout: Hash64) -> [u8; 64] {
    Sha3_512::new()
        .chain_update(DOMAIN)
        .chain_update(chain)
        .chain_update(freeze)
        .chain_update(actor.as_bytes())
        .chain_update(bond.0.transaction_id.as_bytes())
        .chain_update(bond.0.index.to_be_bytes())
        .chain_update(payout.as_bytes())
        .finalize()
        .into()
}

pub fn payload(
    actor: &MLDSA87VerificationKey,
    bond: PalwBondKeyV2,
    payout: Hash64,
    replay_consent: &MLDSA87Signature,
    bond_consent: &MLDSA87Signature,
) -> Vec<u8> {
    let outpoint = borsh::to_vec(&bond).expect("fixed bond encoding");
    [TAG.as_slice(), actor.as_slice(), &outpoint, payout.as_byte_slice(), replay_consent.as_slice(), bond_consent.as_slice()].concat()
}

pub type Payee = (Hash64, PalwBondKeyV2, Hash64);

#[derive(Debug, PartialEq, Eq)]
pub enum PayeeError {
    History,
    Encoding(&'static str),
}

pub(crate) fn read_committed_close(
    state: &PalwChainStateV2,
    chain: &[u8; 64],
    expected: Hash64,
    freeze: &[u8; 64],
    close: &crate::block::Block,
) -> Result<Vec<Payee>, crate::palw_native_resource_v1::NativeDecodeErrorV1<PayeeError>> {
    use crate::palw_native_resource_v1::NativeDecodeErrorV1::{Decode, Resource};
    super::verify_accepted_body(close, expected).map_err(|error| match error {
        Decode(_) => Decode(PayeeError::History),
        Resource(reason) => Resource(reason),
    })?;
    read_close(state, chain, freeze, close.header.daa_score, &close.transactions).map_err(|why| Decode(PayeeError::Encoding(why)))
}

/// The isolated PANEL policy admits at most three actors. The ledger provides the
/// bond key and payout. Neither key can unilaterally redirect the other's payment.
pub fn read_close(
    state: &PalwChainStateV2,
    chain: &[u8; 64],
    freeze: &[u8; 64],
    close_daa: u64,
    transactions: &[Transaction],
) -> Result<Vec<Payee>, &'static str> {
    let payloads = transactions
        .iter()
        .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(TAG))
        .map(|tx| tx.payload.as_slice());
    verify_payloads(state, chain, freeze, close_daa, payloads)
}

/// Check signed actor/bond directions before assigning fee inputs to their carriers.
pub fn verify_payloads<'a>(
    state: &PalwChainStateV2,
    chain: &[u8; 64],
    freeze: &[u8; 64],
    close_daa: u64,
    payloads: impl IntoIterator<Item = &'a [u8]>,
) -> Result<Vec<Payee>, &'static str> {
    let mut rows = Vec::new();
    for payload in payloads {
        let mut bytes = payload.strip_prefix(TAG).ok_or("expected signed PANEL payee payload")?;
        if rows.len() == 3 {
            return Err("too many private PANEL payees");
        }
        let (public, rest) = bytes.split_first_chunk().ok_or("short PANEL signer key")?;
        let actor_key = MLDSA87VerificationKey::new(*public);
        let actor = actor_id(&actor_key);
        bytes = rest;
        let bond = PalwBondKeyV2::deserialize(&mut bytes).map_err(|_| "invalid PANEL payee outpoint")?;
        let record = state.bond(&bond).ok_or("unknown PANEL payee bond")?;
        if record.registered_daa > close_daa {
            return Err("PANEL payee bond registered after EXEC close");
        }
        let (payout, rest) = bytes.split_first_chunk().ok_or("short PANEL payout")?;
        if record.payout_payload.as_bytes() != *payout || rows.iter().any(|&(a, b, _)| a == actor || b == bond) {
            return Err("different or duplicate PANEL payee");
        }
        let (actor_sig, bond_sig) = rest.split_first_chunk().ok_or("short PANEL actor consent")?;
        let bond_sig = bond_sig.try_into().map_err(|_| "invalid PANEL bond consent length")?;
        let bond_key = MLDSA87VerificationKey::new(record.pubkey.as_slice().try_into().map_err(|_| "invalid PANEL bond key")?);
        let signed = message(chain, freeze, actor, bond, record.payout_payload);
        ml_dsa_87::portable::verify(&actor_key, &signed, DOMAIN, &MLDSA87Signature::new(*actor_sig))
            .map_err(|_| "invalid PANEL actor consent")?;
        ml_dsa_87::portable::verify(&bond_key, &signed, DOMAIN, &MLDSA87Signature::new(bond_sig))
            .map_err(|_| "invalid PANEL bond consent")?;
        rows.push((actor, bond, record.payout_payload));
    }
    Ok(rows)
}

pub(crate) fn selected_bonds(
    state: &PalwChainStateV2,
    chain: &[u8; 64],
    claim: Hash64,
    miner: Option<PalwBondKeyV2>,
    rows: &[Payee],
) -> Result<Vec<PalwBondKeyV2>, &'static str> {
    let duty = state.qf1_panel_draw(claim).ok_or("missing PANEL draw for award")?;
    if state.qf1_panel_approval_block(claim).is_none()
        || duty.chain != *chain
        || duty.original != claim
        || state.qf1_original_receipt(claim) != Some((duty.original_block, duty.deadline))
        || duty.selected.is_empty()
        || duty.selected.len() > 3
    {
        return Err("PANEL award has no matching approved draw");
    }
    let mut selected = Vec::with_capacity(duty.selected.len());
    for actor in duty.selected {
        let (_, bond, payout) = rows.iter().find(|(id, _, _)| *id == actor).ok_or("selected PANEL actor has no signed payee")?;
        if selected.contains(bond) || miner == Some(*bond) || state.bond(bond).is_none_or(|record| record.payout_payload != *payout) {
            return Err("ineligible PANEL award destination");
        }
        selected.push(*bond);
    }
    Ok(selected)
}

/// All approved full-replay seats have the same share. The caller supplies
/// only the immediately releasable total, after reserve and vesting.
pub(crate) fn payments(bonds: Vec<PalwBondKeyV2>, panel_now: u64) -> Result<Vec<(PalwBondKeyV2, u64)>, &'static str> {
    if panel_now == 0 {
        return Ok(Vec::new());
    }
    let seats = bonds.len() as u64;
    if seats == 0 || !panel_now.is_multiple_of(seats) {
        return Err("PANEL release differs from equal credited seat shares");
    }
    Ok(bonds.into_iter().map(|bond| (bond, panel_now / seats)).collect())
}

/// Resolve the MOE3 Panel service leg from the parent's approved draw and the
/// archived EXEC close. Uses the same signed destinations as award acceptance.
pub fn moe3_service_outputs(
    state: &PalwChainStateV2,
    claim: Hash64,
    miner: PalwBondKeyV2,
    close_id: Hash64,
    close: &crate::block::Block,
    amount: u64,
) -> Result<Vec<(Hash64, u64)>, crate::palw_native_resource_v1::NativeDecodeErrorV1<PayeeError>> {
    use crate::palw_native_resource_v1::NativeDecodeErrorV1::Decode;
    let draw = state.qf1_panel_draw(claim).ok_or(Decode(PayeeError::History))?;
    let receipt = state.tb1_exec_close_receipt(close_id).ok_or(Decode(PayeeError::History))?;
    let rows = read_committed_close(state, &draw.chain, close_id, &receipt.freeze_id, close)?;
    let seats = selected_bonds(state, &draw.chain, claim, Some(miner), &rows).map_err(|e| Decode(PayeeError::Encoding(e)))?;
    crate::palw_model_market_v1::moe3::service_payments(&seats, amount)
        .map(|(seat, value)| state.bond(&seat).map(|b| (b.payout_payload, value)).ok_or(Decode(PayeeError::History)))
        .collect()
}
