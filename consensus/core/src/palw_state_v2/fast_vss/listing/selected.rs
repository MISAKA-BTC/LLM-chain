//! RFC-0016 simultaneous obligations. The active lanes can be sparse after
//! an earlier listing ends. Neither a missing lane zero nor a previously
//! installed pair on it establishes anything about another opening.
use super::*;
use crate::palw_state_v2::{
    fast_cycle,
    moe3_order::{batch::venue::supply, evidence},
};

pub(super) fn prepare(
    b: &mut TransitionBuilder<'_>,
    point: PalwBlockContextV2,
    clock: ConsensusTimeMs,
    duty: &fast_cycle::FastCycleLeaseReceipt,
    n: u64,
    rules: Hash64,
) -> Result<(), PalwStateV2Error> {
    let policy = b.extras.exec_schedule_policy.as_ref().ok_or(INVALID)?;
    let lanes = supply::due_lanes(&b.state, policy, duty, n, rules)?;
    let mut missing = Vec::new();
    for lane in lanes {
        let start = lane.checked_mul(PAIRS).ok_or(INVALID)?;
        let before = missing.len();
        for pair in start..start.checked_add(PAIRS).ok_or(INVALID)? {
            let plan = CyclePlanV1::listing(&duty.lease, n, pair).map_err(|_| INVALID)?;
            if let Some(row) = b.state.fast_vss_cycle(plan.listing_id()).map_err(|_| INVALID)? {
                if row.plan != plan || row.profile != duty.profile || row.reclaimed_at.is_some() {
                    return Err(INVALID);
                }
            } else {
                missing.push(plan);
            }
        }
        if missing.len() != before && missing.len() - before != usize::from(PAIRS) {
            return Err(INVALID);
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    // All pending packets remain charged here until custody receipts for
    // the exact accepted bytes are present. No forecasted GC savings.
    let required = supply::stage_peak(0, missing.len() / usize::from(PAIRS)).ok_or(INVALID)?;
    if b.state.fast_listing_active().map_err(|_| INVALID)?.len().checked_add(missing.len()).is_none_or(|n| n > MAX_MARKET_ROWS)
        || fast_cycle::available_retained_stock(&b.state, duty.id()).map_err(|_| INVALID)? < required
    {
        return Err(INVALID);
    }
    for plan in missing {
        transition::install(b, point, clock, plan, duty.profile)?;
    }
    Ok(())
}

fn transferred(state: &PalwChainStateV2, lease: Hash64, k: &[u8], raw: &[u8]) -> Result<u64, PalwStateV2Error> {
    if !(k.starts_with(PUBLIC) || k.starts_with(READY)) || !evidence::selected_transfer(state, lease, k, raw).map_err(|_| INVALID)? {
        return Ok(0);
    }
    let packet: AcceptedCyclePacketV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
    let cycle = state.fast_vss_cycle(packet.cycle).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let (expected, round, _, _) = packet_key(&packet.payload).map_err(|_| INVALID)?;
    if cycle.plan.lease != lease
        || cycle.plan.listing_pair().is_none()
        || cycle.id() != packet.cycle
        || k != expected.as_slice()
        || packet.purpose > 1
        || cycle.round_refs(state).map_err(|_| INVALID)?[usize::from(packet.purpose)].id() != round
    {
        return Err(INVALID);
    }
    u64::try_from(packet.payload.len()).map_err(|_| INVALID)
}

pub(in crate::palw_state_v2::fast_vss) fn charged_bytes(
    state: &PalwChainStateV2,
    lease: Hash64,
    k: &[u8],
    raw: Option<&[u8]>,
) -> Result<u64, PalwStateV2Error> {
    let Some(raw) = raw else { return Ok(0) };
    transition::bytes(k, Some(raw))?.checked_sub(transferred(state, lease, k, raw)?).ok_or(INVALID)
}

/// Called in the same delta as the first selected transfer for a packet
/// already charged in full. Only the payload changes owners. The native
/// key, receipt, framing and all other references stay with this lease.
pub(in crate::palw_state_v2) fn apply_transfer(
    b: &mut TransitionBuilder<'_>,
    lease: Hash64,
    k: &[u8],
    raw: &[u8],
) -> Result<(), PalwStateV2Error> {
    let rules = b.extras.tb1_edge_rules.filter(|r| r.version == crate::palw_tb1::carriage::EDGE_MARKET_VERSION).ok_or(INVALID)?;
    if b.state.kernel_route.as_ref().ok_or(INVALID)?.aux.get(&(TABLE, k.to_vec())).map(Vec::as_slice) != Some(raw)
        || evidence::selected_guard(&b.state, lease).map_err(|_| INVALID)? != Some(rules.id())
    {
        return Err(INVALID);
    }
    let bytes = transferred(&b.state, lease, k, raw)?;
    if bytes == 0 {
        return Err(INVALID);
    }
    fast_cycle::charge_retained_stock(b, lease, -i64::try_from(bytes).map_err(|_| INVALID)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_state_v2::fast_cycle::tests::lease_fixture;

    #[test]
    fn w12_no_receipt_keeps_full_packet_stock_for_write_replay_and_gc() {
        let keys = std::array::from_fn(|i| [18 + i as u8; 2592]);
        let (params, state, lease, extras) = lease_fixture(keys, CycleLeaseV1::RESIDENT);
        let original = vec![0x55u8; crypto::MAX_PUBLIC_PACKET_BYTES];
        for prefix in [PUBLIC, READY, CYCLE, ROUND, ACTIVE] {
            let k = key(prefix, Hash64::from_u64_word(88));
            let before = transition::bytes(&k, Some(&original)).unwrap();
            assert_eq!(charged_bytes(&state, lease, &k, Some(&original)).unwrap(), before);
            assert_eq!(charged_bytes(&state, lease, &k, None).unwrap(), 0);
            let mut b = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
            assert!(apply_transfer(&mut b, lease, &k, &original).is_err());
            assert!(b.entries.is_empty());
        }
    }
}
