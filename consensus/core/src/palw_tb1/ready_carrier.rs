//! Ready publication evidence in an accepted lifecycle transaction.
use super::{
    qualification::{Tb1Ready, Tb1VssEnd},
    release_batch_carrier::SIGNATURE_BYTES,
    signatures::ready_message,
};
use crate::{block::Block, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};

const TAG: &[u8; 8] = b"TB1RDY01";
pub(super) const READY_MESSAGE_BYTES: usize = 4 + 64 + 2 * 4 + 2 * 64;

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
        let payload = tx.payload.strip_prefix(TAG)?;
        if payload.len() != READY_MESSAGE_BYTES + SIGNATURE_BYTES || payload[..4] != 64u32.to_be_bytes() {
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
            position: block.header.blue_score,
        })
    })
}
