//! Offline checks before funding a signed common VSS packet. Canonical cut
//! ancestry, earlier complaints, reveals and duplicates require replay of
//! selected blocks by read_public. A funded packet alone has no VSS effect.
use super::{FIELD_BYTES, FIXED_BYTES, PublicRoster, SIGNATURE_BYTES, Tb1Field, decode_frame, successor_ready::CommonVssEpoch};
use crate::{Hash64, palw_tb1::rebootstrap::RecoveryPurpose};

mod clock;
pub use clock::can_fund_public_phase;

pub const MAX_PACKET_BYTES: usize = FIXED_BYTES + 4 + 4 * FIELD_BYTES + SIGNATURE_BYTES;

fn valid_body(phase: u8, dealer: usize, sender: usize, body: &[u8]) -> bool {
    if phase == 2 {
        return body.is_empty();
    }
    let Some((slot, fields)) = body.split_first_chunk::<4>() else { return false };
    let slot = u32::from_be_bytes(*slot) as usize;
    if slot >= 4 {
        return false;
    }
    let count = match phase {
        0 if sender != slot => 2,
        1 if sender == dealer => 4,
        _ => return false,
    };
    fields.len() == count * FIELD_BYTES
        && fields.chunks_exact(FIELD_BYTES).all(|bytes| bytes.try_into().ok().and_then(Tb1Field::from_bytes).is_some())
}

/// Return the dealer, sender and public phase at the earliest prospective
/// child score. The caller supplies the expected hash of the preceding cut.
pub fn check_packet(
    packet: &[u8],
    epoch: &CommonVssEpoch,
    purpose: RecoveryPurpose,
    parent_blue: u64,
    parent: Hash64,
    preceding_cut: Hash64,
) -> Option<(usize, usize, u8)> {
    if !epoch.permits_scheduled_purpose(purpose) || packet.len() > MAX_PACKET_BYTES || preceding_cut == Hash64::default() {
        return None;
    }
    let phase = *packet.get(FIXED_BYTES - 1)?;
    if phase > 2 {
        return None;
    }
    let dealer = u32::from_be_bytes(packet.get(136..140)?.try_into().ok()?) as usize;
    let schedule = &epoch.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
    let start = schedule[usize::from(phase)];
    let end = schedule[usize::from(phase) + 1];
    if dealer >= 4 || parent_blue < start || parent_blue >= end || (parent_blue == start && preceding_cut != parent) {
        return None;
    }
    let roster = PublicRoster::Common(epoch);
    let frame = decode_frame(roster, packet, &epoch.round_ref(purpose).as_bytes(), dealer, phase, preceding_cut)?;
    (valid_body(phase, dealer, frame.sender, frame.body) && roster.verify(&frame)).then_some((dealer, frame.sender, phase))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_frames_use_native_phase_widths_and_authorities() {
        let mut complaint = [0; 4 + 2 * FIELD_BYTES];
        complaint[3] = 2;
        assert!(valid_body(0, 0, 1, &complaint));
        assert!(!valid_body(0, 0, 2, &complaint));
        assert!(!valid_body(0, 0, 1, &complaint[..complaint.len() - 1]));
        complaint[4] = 255;
        assert!(!valid_body(0, 0, 1, &complaint));
        let reveal = [0; 4 + 4 * FIELD_BYTES];
        assert!(valid_body(1, 1, 1, &reveal));
        assert!(!valid_body(1, 0, 1, &reveal));
        assert!(valid_body(2, 0, 1, &[]));
        assert!(!valid_body(2, 0, 1, &[0]));
    }
}
