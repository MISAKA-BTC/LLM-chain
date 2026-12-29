//! Read the remaining G14SPLT1 work from this selected prefix. All markers
//! below belong to the original reservation. No extra service is granted.
use super::*;
use crate::{palw_model_market_v1::moe2::award_reference::LENGTH, palw_tb1::split_filing::SPLIT_HEADER_BYTES};

#[derive(Default, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Progress {
    pub(super) used: u32,
    pub(super) open: u32,
    pub(super) unused: u32,
    pub(super) retained_body_bytes: u64,
    pub(super) open_body_bytes_left: u64,
    pub(super) open_fragments_left: u64,
    pub(super) open_final_stream_verification_units: u64,
    pub(super) unused_fragment_allowance: u64,
    pub(super) reserved_fragment_turns_left: u64,
    pub(super) reserved_decision_turns_left: u64,
    pub(super) open_paired_payload_bytes_left: u64,
    pending_material_replies: Option<u64>,
    // Header counters for a readback, not new grants. Distinguish the
    // declared maximum, accepted prefix, and actual last part even after GC.
    maximum_cases: u32,
    maximum_completed: u32,
    maximum_accepted_bytes: u64,
    maximum_last_daa: Option<u64>,
    maximum_final_block: Option<Hash64>,
    maximum_final_fees_sompi: Option<String>,
}
const BAD: &str = "split work differs from the paid prefix";
const OVERFLOW: &str = "split work exceeds the selected reservation";

/// Admission reads the bounded case headers, not every byte of every other
/// witness at each fragment. Snapshot validation checks the full payments;
/// the external report repeats that check for active streams.
pub(super) fn remaining(
    r: &PalwKernelRouteStateV1,
    claim: Hash64,
    p: SplitFilingPolicy,
    report: bool,
) -> Result<Progress, &'static str> {
    let expected = counts(r, claim)?;
    if !p.valid() || expected.0 > p.cases_per_claim {
        return Err(BAD);
    }
    let mut out = Progress::default();
    let prefix = public_key(CASE, claim);
    for ((_, k), raw) in r.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
        out.used = out.used.checked_add(1).filter(|n| *n <= expected.0).ok_or(BAD)?;
        let h: Header = borsh::from_slice(raw).map_err(|_| BAD)?;
        let m = &h.manifest;
        let id = m.case(&h.chain);
        if k != &case_key(CASE, claim, id)
            || m.claim != claim
            || !shape(m, p)
            || h.next == 0
            || h.next > m.parts
            || match h.status {
                OPEN => h.next == m.parts || h.released_daa != 0,
                DISMISSED | REFUTED => h.next != m.parts,
                ABANDONED => h.next == m.parts,
                _ => true,
            }
        {
            return Err(BAD);
        }
        let body = u64::from(m.bytes);
        let stored = body.min(u64::from(h.next) * u64::from(p.chunk_bytes));
        if report && m.bytes == p.witness_bytes {
            out.maximum_cases += 1; // <= checked used
            out.maximum_accepted_bytes = out.maximum_accepted_bytes.checked_add(stored).ok_or(OVERFLOW)?;
            if h.next == m.parts {
                out.maximum_completed += 1;
                if out.maximum_last_daa.is_none_or(|last| h.last_daa > last) {
                    // Deterministic first case in native key order for ties.
                    out.maximum_last_daa = Some(h.last_daa);
                    out.maximum_final_block = Some(h.last);
                    out.maximum_final_fees_sompi = Some(h.fees.to_string());
                }
            }
        }
        if h.released_daa == 0 {
            out.retained_body_bytes = out.retained_body_bytes.checked_add(stored).ok_or(OVERFLOW)?;
        }
        if h.status != OPEN {
            continue;
        }
        if report {
            validate_parts(&h, p, None, |i| r.aux.get(&(TABLE, piece_key(claim, id, i))).map(Vec::as_slice)).map_err(|_| BAD)?;
        }
        out.open += 1;
        out.open_fragments_left = out.open_fragments_left.checked_add(u64::from(m.parts - h.next)).ok_or(OVERFLOW)?;
        out.open_body_bytes_left = out.open_body_bytes_left.checked_add(body - stored).ok_or(OVERFLOW)?;
        // The last part traverses the entire original stream. Only unaccepted
        // fragments need more carriers. Match winner_capacity::service_rate.
        let units = body.checked_add(u64::from(m.parts) * SPLIT_HEADER_BYTES as u64).ok_or(OVERFLOW)?;
        out.open_final_stream_verification_units = out.open_final_stream_verification_units.checked_add(units).ok_or(OVERFLOW)?;
    }
    if (out.used, out.open) != expected {
        return Err(BAD);
    }
    out.unused = p.cases_per_claim - out.used;
    out.unused_fragment_allowance = u64::from(out.unused) * u64::from(p.witness_bytes.div_ceil(p.chunk_bytes));
    out.reserved_fragment_turns_left = out.open_fragments_left.checked_add(out.unused_fragment_allowance).ok_or(OVERFLOW)?;
    out.reserved_decision_turns_left = u64::from(out.open) + u64::from(out.unused);
    out.open_paired_payload_bytes_left = out
        .open_fragments_left
        .checked_mul((SPLIT_HEADER_BYTES + LENGTH) as u64)
        .and_then(|n| n.checked_add(out.open_body_bytes_left))
        .ok_or(OVERFLOW)?;
    // Independent protected material work. It never consumes split slots.
    if report {
        out.pending_material_replies = r
            .aux
            .get(&(TABLE, public_key(MATERIAL_PENDING, claim)))
            .map(|raw| borsh::from_slice(raw).map_err(|_| "invalid pending material counter"))
            .transpose()?;
    }
    Ok(out)
}
