//! Ready publication evidence in an accepted lifecycle transaction.
use super::{
    qualification::{Tb1Ready, Tb1VssEnd},
    release_batch_carrier::SIGNATURE_BYTES,
    signatures::ready_message,
};
use crate::{block::Block, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};

const TAG: &[u8; 8] = b"TB1RDY01";
pub const READY_MESSAGE_BYTES: usize = 4 + 64 + 2 * 4 + 2 * 64;

pub const READY_PACKET_BYTES: usize = TAG.len() + READY_MESSAGE_BYTES + SIGNATURE_BYTES;

pub fn encode_ready(row: &Tb1Ready<'_>) -> Option<Vec<u8>> {
    if row.round_ref.len() != 64 || row.signature.len() != SIGNATURE_BYTES {
        return None;
    }
    let message = ready_message(row, READY_MESSAGE_BYTES)?;
    Some([TAG.as_slice(), &message, row.signature].concat())
}

pub(super) fn ready_from_block(block: &Block) -> impl Iterator<Item = Tb1Ready<'_>> {
    block.transactions.iter().filter_map(|tx| {
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
            return None;
        }
        decode_ready(&tx.payload, block.header.blue_score)
    })
}

// Position is supplied by the containing block. Off-chain handoff uses zero.
pub(crate) fn decode_ready(bytes: &[u8], position: u64) -> Option<Tb1Ready<'_>> {
    decode(bytes, position, TAG, SIGNATURE_BYTES)
}

fn decode<'a>(bytes: &'a [u8], position: u64, tag: &[u8; 8], signature_bytes: usize) -> Option<Tb1Ready<'a>> {
    let payload = bytes.strip_prefix(tag.as_slice())?;
    if payload.len() != READY_MESSAGE_BYTES + signature_bytes || payload[..4] != 64u32.to_be_bytes() {
        return None;
    }
    Some(Tb1Ready {
        round_ref: &payload[4..68],
        dealer_slot: u32::from_be_bytes(payload[68..72].try_into().unwrap()) as usize,
        holder_slot: u32::from_be_bytes(payload[72..76].try_into().unwrap()) as usize,
        end: Tb1VssEnd {
            transcript_root: payload[76..140].try_into().unwrap(),
            end_anchor: payload[140..READY_MESSAGE_BYTES].try_into().unwrap(),
        },
        signature: &payload[READY_MESSAGE_BYTES..],
        position,
    })
}

pub fn verify_ready_packet<'a>(
    bytes: &'a [u8],
    round: &[u8; 64],
    slot: u32,
    dealer: u32,
    key: &libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey,
) -> Option<Tb1Ready<'a>> {
    let row = decode_ready(bytes, 0)?;
    if row.round_ref != round || row.holder_slot != slot as usize || row.dealer_slot != dealer as usize {
        return None;
    }
    let msg = ready_message(&row, READY_MESSAGE_BYTES)?;
    super::signatures::verify(key, row.signature, &msg, super::signatures::READY_CONTEXT).then_some(row)
}

pub const SUCCESSOR_READY_CONTEXT: &[u8] = b"MISAKA/TB1/testnet12/Ready/v1";
pub const COMMON_READY_CONTEXT: &[u8] = b"MISAKA/TB1/testnet12/common/Ready/v2";
pub const COMMON_READY_TAG: &[u8; 8] = b"TB1RDY03";
pub const COMMON_READY_PACKET_BYTES: usize = COMMON_READY_TAG.len() + READY_MESSAGE_BYTES + SIGNATURE_BYTES;
const SUCCESSOR_TAG: &[u8; 8] = b"TB1RDY02";

pub fn successor_ready_message(row: &Tb1Ready<'_>) -> Option<Vec<u8>> {
    ready_for_suite(row, SUCCESSOR_TAG)
}

pub fn common_ready_message(row: &Tb1Ready<'_>) -> Option<Vec<u8>> {
    ready_for_suite(row, COMMON_READY_TAG)
}

fn ready_for_suite(row: &Tb1Ready<'_>, tag: &[u8; 8]) -> Option<Vec<u8>> {
    if row.round_ref.len() != 64 || row.dealer_slot >= 4 || row.holder_slot >= 4 {
        return None;
    }
    Some([tag.as_slice(), &ready_message(row, READY_MESSAGE_BYTES)?].concat())
}

/// Verify the message with the key from the authorized roster and the end
/// independently resolved by the caller for this selected-chain dealer.
pub fn verify_successor_ready<'a>(
    payload: &'a [u8],
    receipt: &super::rebootstrap::RecoveryReceipt,
    purpose: super::rebootstrap::RecoveryPurpose,
    dealer: usize,
    end: Tb1VssEnd,
    position: u64,
) -> Option<Tb1Ready<'a>> {
    verify_operational_ready(
        payload,
        receipt.round_ref(purpose),
        receipt.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue,
        dealer,
        end,
        position,
        |slot| receipt.holders.get(slot).map(|h| &h.key),
    )
}

/// Identify the release record of an already checked local common Ready.
/// Decoding alone authenticates neither a signature nor a selected VSS end.
pub fn common_ready_custody_target(
    payload: &[u8],
    assignment: crate::Hash64,
    holder: usize,
) -> Option<(crate::Hash64, usize, Tb1VssEnd)> {
    let row = decode(payload, 0, COMMON_READY_TAG, SIGNATURE_BYTES)?;
    if holder >= 4 || row.holder_slot != holder || row.dealer_slot >= 4 {
        return None;
    }
    let round = super::rebootstrap::RecoveryPurpose::ORDERED
        .into_iter()
        .map(|purpose| super::vss_public::successor_ready::common_round_ref(assignment, purpose))
        .find(|id| id.as_byte_slice() == row.round_ref)?;
    Some((round, row.dealer_slot, row.end))
}

/// Preflight for funding a locally produced packet. Native admission separately
/// resolves the selected dealer transcript and checks its end at inclusion.
pub fn check_common_ready_packet_at(
    payload: &[u8],
    epoch: &super::vss_public::successor_ready::CommonVssEpoch,
    purpose: super::rebootstrap::RecoveryPurpose,
    inclusion_blue: u64,
) -> Option<(usize, usize)> {
    if !epoch.permits_scheduled_purpose(purpose) { return None; }
    let row = decode(payload, inclusion_blue, COMMON_READY_TAG, SIGNATURE_BYTES)?;
    let scores = epoch.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
    verify_common_ready(payload, epoch.round_ref(purpose), scores, row.dealer_slot, row.end, inclusion_blue, |slot| {
        epoch.keys.get(slot)
    })
    .map(|r| (r.dealer_slot, r.holder_slot))
}

pub(crate) fn verify_operational_ready<'a, 'key>(
    payload: &'a [u8],
    round: crate::Hash64,
    scores: [u64; 6],
    dealer: usize,
    end: Tb1VssEnd,
    position: u64,
    key_for: impl FnOnce(usize) -> Option<&'key [u8; 1952]>,
) -> Option<Tb1Ready<'a>> {
    use libcrux_ml_dsa::ml_dsa_65::{MLDSA65Signature, MLDSA65VerificationKey, portable};
    let row = checked_ready(payload, round, [scores[3], scores[4]], dealer, end, position, SUCCESSOR_TAG, 3309)?;
    let key = MLDSA65VerificationKey::new(*key_for(row.holder_slot)?);
    let message = payload.get(..8 + READY_MESSAGE_BYTES)?;
    portable::verify(&key, message, SUCCESSOR_READY_CONTEXT, &MLDSA65Signature::new(row.signature.try_into().ok()?)).ok()?;
    Some(row)
}

pub(crate) fn verify_common_ready<'a, 'key>(
    payload: &'a [u8],
    round: crate::Hash64,
    scores: [u64; 6],
    dealer: usize,
    end: Tb1VssEnd,
    position: u64,
    key_for: impl FnOnce(usize) -> Option<&'key [u8; 2592]>,
) -> Option<Tb1Ready<'a>> {
    verify_common_ready_window(payload, round, [scores[3], scores[4]], dealer, end, position, key_for)
}

/// Ready depends on the consistency and Ready cuts only. A future freeze
/// score is neither known nor needed for the selected-edge projection.
pub(crate) fn verify_common_ready_window<'a, 'key>(
    payload: &'a [u8],
    round: crate::Hash64,
    window: [u64; 2],
    dealer: usize,
    end: Tb1VssEnd,
    position: u64,
    key_for: impl FnOnce(usize) -> Option<&'key [u8; 2592]>,
) -> Option<Tb1Ready<'a>> {
    let row = checked_ready(payload, round, window, dealer, end, position, COMMON_READY_TAG, SIGNATURE_BYTES)?;
    let key = libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(*key_for(row.holder_slot)?);
    let message = payload.get(..8 + READY_MESSAGE_BYTES)?;
    super::signatures::verify(&key, row.signature, message, COMMON_READY_CONTEXT).then_some(row)
}

fn checked_ready<'a>(
    payload: &'a [u8],
    round: crate::Hash64,
    window: [u64; 2],
    dealer: usize,
    end: Tb1VssEnd,
    position: u64,
    tag: &[u8; 8],
    signature_bytes: usize,
) -> Option<Tb1Ready<'a>> {
    let row = decode(payload, position, tag, signature_bytes)?;
    if row.round_ref != round.as_byte_slice()
        || dealer >= 4
        || row.dealer_slot != dealer
        || row.end != end
        || position <= window[0]
        || position > window[1]
    {
        return None;
    }
    Some(row)
}
