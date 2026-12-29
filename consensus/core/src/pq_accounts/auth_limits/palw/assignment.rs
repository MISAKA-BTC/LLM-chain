//! Price only the literal r1 signatures. The native header and body walks
//! cannot decide an earlier Open's relay requirements. The selected pass
//! accounts for archived Full inputs and actual role and relay rechecks.
use super::{Scheme, Usage, invalid};
use crate::{palw_positive_court_v2::coordinator::assignment_body::*, palw_positive_funding_relay_v2::quote_funding_relay_body_v2};
use misaka_palw_positive_contract::assignment::funding_relay::FUNDING_RELAY_MAX_BODY_BYTES_V2;
use std::io;

pub(super) fn outer(raw: &[u8]) -> io::Result<Usage> {
    let n = match raw.get(4) {
        Some(8..=13) => {
            // Absolute codec ceilings only. The original signed policy can
            // be stricter. Both the layout and receipt counts are bounded
            // by the bytes actually available before walking their contents.
            let frames = u32::try_from(raw.len()).map_err(|_| invalid())?;
            let limits = AssignmentBodyLimitsV2 {
                max_body_bytes: MAX_ASSIGNMENT_BODY_BYTES_V2,
                max_layout_bytes: MAX_ASSIGNMENT_LAYOUT_BYTES_V2,
                max_layout_entries: frames,
                max_settlement_receipts: frames,
                max_outer_signatures: MAX_ASSIGNMENT_ROLE_SIGNATURES_V2,
                max_decode_heap: MAX_ASSIGNMENT_DECODE_HEAP_BYTES_V2,
            };
            scan_assignment_body_v2(raw, limits).map_err(|_| invalid())?.signatures
        }
        Some(14) => {
            u64::from(quote_funding_relay_body_v2(raw, FUNDING_RELAY_MAX_BODY_BYTES_V2 as u64).map_err(|_| invalid())?.signatures)
        }
        // The old 0..7 Case codec has its own nested application budget.
        // Never treat those packets as unsigned Assignment controls.
        _ => return Err(invalid()),
    };
    Scheme::MlDsa87.cost().times(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pq_accounts::auth_limits::native_static, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};
    use misaka_palw_positive_contract::identity::SIGNATURE_BYTES;

    fn cost(body: &[u8]) -> io::Result<Usage> {
        let payload = [&[1, 0, 176][..], body].concat();
        native_static(&Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload))
    }

    #[test]
    fn assignment_outer_uses_the_exact_role_layout_and_fixed_control_shapes() {
        let version = [2, 0, 1, 0];
        let mut open = Vec::from([2, 0, 1, 0, 8]);
        for size in [ASSIGNMENT_BUNDLE_BYTES_V2, ASSIGNMENT_SOURCE_CONSENT_BYTES_V2, ASSIGNMENT_PROVER_CONSENT_BYTES_V2] {
            open.extend_from_slice(&version);
            open.resize(open.len() + size as usize - 4, 0);
        }
        open.resize(open.len() + 3 * SIGNATURE_BYTES, 0);
        open.extend_from_slice(&22u32.to_le_bytes());
        open.extend_from_slice(&crate::palw_tir_class_v1::PALW_TIR_LAYOUT_VERSION_V1.to_le_bytes());
        open.resize(open.len() + 20, 0);
        let mut join = Vec::from([2, 0, 1, 0, 13]);
        join.extend_from_slice(&version);
        join.resize(join.len() + 128 + 1 + 276 + SIGNATURE_BYTES, 0);
        let packet = |kind, size| {
            let mut bytes = Vec::from([2, 0, 1, 0, kind]);
            bytes.resize(bytes.len() + size, 0);
            bytes
        };
        // Fixed r1 assigned result, exact profile, empty signature slots.
        let mut result = packet(9, 64);
        for (width, suffix) in [
            (4 + 16 * 64 + 32 + 4 * 4, SIGNATURE_BYTES),
            (4 + 4 * 64 + 7 * 8 + 4 + 8, 1 + 5 * 64 + 3 * 8),
            (4 + 4 * 64 + 3 * 8 + 4, SIGNATURE_BYTES),
        ] {
            result.extend_from_slice(&version);
            result.resize(result.len() + width - 4 + suffix, 0);
        }
        // InitialAssignment carries a 72 B target, versus the 264 B
        // Continuation target used in the maximum literal body extent.
        let mut relay = packet(14, FUNDING_RELAY_MAX_BODY_BYTES_V2 - 5 - (264 - 72));
        relay[5..9].copy_from_slice(&version);
        for (mut frame, n) in [
            (open, 3),
            (result, 2),
            (packet(10, 3 * 64 + 8 + 2 * SIGNATURE_BYTES), 2),
            (packet(11, 64), 0),
            (packet(12, 64 + 1 + 4), 0),
            (join, 1),
            (relay, 2),
        ] {
            assert_eq!(cost(&frame).unwrap(), Scheme::MlDsa87.cost().times(n).unwrap());
            assert!(cost(&frame[..frame.len() - 1]).is_err());
            frame.push(0);
            assert!(cost(&frame).is_err());
        }
        let mut huge = packet(12, 64 + 1);
        huge.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(cost(&huge).is_err());
        for kind in [0, 7, 9, 14, 15] {
            assert!(cost(&packet(kind, 64)).is_err());
        }
    }
}
