//! T13-MARKET-1 uses fresh paired VSS preparations. Neither member of a
//! pair is an EXEC/PANEL round. The last unassigned member is never released.
//! All commitments descend from the signed lease's profile (SCHEDULE -> TX
//! -> book and provider), the selected ROLE and the original capacity lot.
use super::*;
use crate::palw_fast_final600::{PurposeV2, cycle::CycleLeaseV1};
mod selected;
pub(in crate::palw_state_v2) use selected::apply_transfer;
pub(super) use selected::charged_bytes;
pub(crate) const PAIRS: u16 = 5;
pub(crate) const SUPPLY: &[u8] = b"MISAKA/T13-MARKET-1/TB1/independent-pairs/v1";

impl CyclePlanV1 {
    pub fn listing_pair(&self) -> Option<u16> {
        self.version.checked_sub(4).filter(|n| *n < PAIRS * 256)
    }
    pub(crate) fn listing(lease: &CycleLeaseV1, n: u64, pair: u16) -> io::Result<Self> {
        if !lease.resident() || pair >= PAIRS * 256 || !lease.admits_sequence(n) {
            return Err(invalid("market preparation outside signed generation"));
        }
        let id = lease.id();
        let context = |i: u16| digest(SUPPLY, &borsh::to_vec(&(id, lease.profile, n, i)).expect("fixed listing round"));
        Ok(Self {
            version: 4 + pair,
            lease: id,
            cycle_sequence: n,
            source_anchor: lease.source_anchor,
            registration_set: lease.capacity_reservation,
            exec_context: context(pair * 2),
            panel_context: context(pair * 2 + 1),
        })
    }
    pub(crate) fn listing_id(&self) -> Hash64 {
        digest(b"MISAKA/T13-MARKET-1/TB1/pair", &borsh::to_vec(self).expect("fixed pair"))
    }
    pub(crate) fn listing_refs(&self, lease: &CycleLeaseV1, profile: &FastFinalProfileV1) -> io::Result<[ExecutionRoundRefV2; 2]> {
        let pair = self.listing_pair().ok_or_else(|| invalid("not market VSS"))?;
        if Self::listing(lease, self.cycle_sequence, pair)? != *self || profile.id() != lease.profile {
            return Err(invalid("market preparation changes original consent"));
        }
        let start_ms = profile.cycle_start(self.cycle_sequence).map_err(invalid)?;
        // Outer lifecycle bound. The unique inner window is fixed on allocation.
        let end_exclusive_ms = start_ms
            .checked_add(crate::palw_fast_final600::EXECUTION_CYCLE_MS)
            .and_then(|n| n.checked_add(885_000))
            .ok_or_else(|| invalid("market scope overflow"))?;
        Ok(std::array::from_fn(|i| ExecutionRoundRefV2 {
            version: 2,
            network: lease.network,
            profile: lease.profile,
            role_assignment: lease.role_assignment,
            role_epoch: lease.role_epoch,
            cycle_sequence: self.cycle_sequence,
            purpose: PurposeV2::Market(pair * 2 + i as u16),
            source_anchor: self.source_anchor,
            context_commitment: if i == 0 { self.exec_context } else { self.panel_context },
            start_ms,
            end_exclusive_ms,
        }))
    }
}

pub(super) fn initialize_due(
    b: &mut TransitionBuilder<'_>,
    point: PalwBlockContextV2,
    elapsed_ms: u64,
) -> Result<(), PalwStateV2Error> {
    let Some((network, _, _)) = b.extras.t13_market_1 else { return Ok(()) };
    for duty in b.state.fast_cycle_leases().map_err(|_| INVALID)? {
        let lease = &duty.lease;
        if !lease.resident()
            || lease.network != network
            || duty.closed()
            || duty.released_seats != 0
            || point.daa_score >= lease.original_service_until_exclusive_daa
        {
            continue;
        }
        let clock = duty.elapsed_clock(elapsed_ms).map_err(|_| INVALID)?;
        let Some(n) = duty
            .profile
            .cycle_at(clock)
            .and_then(|k| k.checked_add(crate::palw_fast_final600::PREPARED_CYCLES_AHEAD))
            .filter(|&n| lease.admits_sequence(n))
        else {
            continue;
        };
        let bounds = lease.phases.absolute(duty.profile.cycle_start(n).map_err(|_| INVALID)?).map_err(|_| INVALID)?;
        if !(bounds[0]..=bounds[1]).contains(&clock.0) {
            continue;
        }
        if let Some(rules) = b.extras.tb1_edge_rules {
            if rules.version != crate::palw_tb1::carriage::EDGE_MARKET_VERSION {
                return Err(INVALID);
            }
            selected::prepare(b, point, clock, &duty, n, rules.id())?;
            continue;
        }
        let count = lane_count(b.extras.exec_schedule_policy.as_ref().ok_or(INVALID)?).ok_or(INVALID)?;
        if lease.resources.0[5] < stock_per_lane() * u64::from(count) {
            continue;
        }
        let first = CyclePlanV1::listing(lease, n, 0).map_err(|_| INVALID)?;
        if b.state.fast_vss_cycle(first.listing_id()).map_err(|_| INVALID)?.is_some() {
            continue;
        }
        let stock = transition::independent_stock_floor().checked_mul(u64::from(PAIRS * count)).ok_or(INVALID)?;
        if b.state.fast_listing_active().map_err(|_| INVALID)?.len() + usize::from(PAIRS * count) > MAX_MARKET_ROWS
            || super::super::fast_cycle::available_retained_stock(&b.state, duty.id()).map_err(|_| INVALID)? < stock
        {
            continue;
        }
        for pair in 0..PAIRS * count {
            let plan = CyclePlanV1::listing(lease, n, pair).map_err(|_| INVALID)?;
            transition::install(b, point, clock, plan, duty.profile)?;
        }
    }
    Ok(())
}

pub(crate) fn stock_per_lane() -> u64 {
    use crate::palw_fast_final600::{EXECUTION_CYCLE_MS, PAYLOAD_EXPIRE_MS, PREPARED_CYCLES_AHEAD};
    let epochs = PAYLOAD_EXPIRE_MS.div_ceil(EXECUTION_CYCLE_MS) + PREPARED_CYCLES_AHEAD + 1;
    epochs
        * (u64::from(PAIRS) * transition::independent_stock_floor()
            + 9 * super::super::moe3_order::batch::venue::supply::PUBLICATION_BYTES)
}
/// A ceiling on *simultaneous* listings, not a request to install that
/// many VSS pairs. Separate custody is verified against the selected ledger
/// on opening, on lease admission and again before installing new rounds.
pub(crate) fn configured_lanes(
    policy: &crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy,
    separate: bool,
) -> Option<u16> {
    if !separate {
        return lane_count(policy);
    }
    policy.schedule_partition.0[5]
        .checked_sub(policy.history_stock_bytes()?)?
        .checked_sub(policy.minimum_retained_plan_bytes().ok()?)?
        .checked_sub(transition::independent_stock_floor())?;
    let limit = (u64::from(policy.max_reservation_changes) / 9).min(256);
    u16::try_from(limit).ok().filter(|n| *n != 0)
}

pub(crate) fn lane_count(policy: &crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy) -> Option<u16> {
    let capacity = policy.schedule_partition.0[5]
        .checked_sub(policy.history_stock_bytes()?)?
        // A resident lease always needs an authenticated SCHEDULE plan.
        // The actual anchor can consume more (overlap or retransmissions).
        .checked_sub(policy.minimum_retained_plan_bytes().ok()?)?
        .checked_sub(transition::independent_stock_floor())?;
    let lanes = (capacity / stock_per_lane()).min(u64::from(policy.max_reservation_changes) / 9).min(256u64);
    u16::try_from(lanes).ok().filter(|n| *n != 0)
}

pub(in crate::palw_state_v2) fn listing_cycle_from_route(
    r: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    id: Hash64,
) -> io::Result<CycleVssStateV1> {
    let row: CycleVssStateV1 = r.aux_row(TABLE, &key(CYCLE, id)).ok_or_else(|| invalid("missing listing cycle"))?;
    if row.id() != id || row.plan.listing_pair().is_none() {
        return Err(invalid("wrong listing cycle"));
    }
    Ok(row)
}

pub(in crate::palw_state_v2) fn check_listing_terms(
    s: &PalwChainStateV2,
    expected: Option<(Hash64, Hash64, Hash64)>,
) -> Result<(), PalwStateV2Error> {
    let Some(r) = &s.kernel_route else { return Ok(()) };
    for ((t, k), raw) in r.aux.range((TABLE, CYCLE.to_vec())..) {
        if *t != TABLE || !k.starts_with(CYCLE) {
            break;
        }
        let c: CycleVssStateV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
        if c.plan.listing_pair().is_some() && expected.is_none_or(|terms| terms.0 != c.profile.network) {
            return Err(INVALID);
        }
    }
    Ok(())
}

pub(crate) fn has_publication(state: &PalwChainStateV2, refs: &[ExecutionRoundRefV2; 2], clock: ConsensusTimeMs) -> io::Result<bool> {
    for round in refs {
        let Some(f) = state.fast_vss_freeze(round.id())? else { continue };
        let (lo, hi) = super::super::moe3_order::batch::venue::supply::window(state, &f, false)?;
        if (lo..=hi).contains(&clock.0)
            && state.fast_vss_certificate(round.id())?.is_none()
            && super::super::moe3_order::batch::venue::supply::pending(state, round.id())?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_state_v2::fast_cycle::tests::lease_fixture;
    #[test]
    fn market_rounds_are_disjoint_across_leases_lanes_and_execution() {
        let keys = std::array::from_fn(|i| [41 + i as u8; 2592]);
        let (_, state, id, _) = lease_fixture(keys, CycleLeaseV1::RESIDENT);
        let duty = state.fast_cycle_lease(id).unwrap().unwrap();
        let lease = &duty.lease;
        let mut ids = BTreeSet::new();
        for n in [102, 103] {
            let exec = CyclePlanV1::independent(lease, n).unwrap();
            for r in exec.round_refs(lease, &duty.profile).unwrap() {
                assert!(ids.insert(r.id()));
            }
            for pair in 0..2 * PAIRS {
                let plan = CyclePlanV1::listing(lease, n, pair).unwrap();
                assert!(!plan.is_execution());
                assert_ne!(plan.listing_id(), cycle_id(id, n));
                let refs = plan.listing_refs(lease, &duty.profile).unwrap();
                for (i, r) in refs.into_iter().enumerate() {
                    assert_eq!(r.purpose, PurposeV2::Market(pair * 2 + i as u16));
                    assert!(ids.insert(r.id()));
                }
                let mut changed = plan;
                changed.registration_set = Hash64::default();
                assert!(changed.listing_refs(lease, &duty.profile).is_err());
            }
        }
        for n in [101, 104] {
            assert!(CyclePlanV1::listing(lease, n, 0).is_err())
        }
        assert!(CyclePlanV1::listing(lease, 102, PAIRS * 256).is_err());
        assert!(CyclePlanV1::listing(&CycleLeaseV1 { version: CycleLeaseV1::INDEPENDENT, ..*lease }, 102, 0).is_err());
    }
    #[test]
    fn listing_capacity_reserves_history_and_original_preparation_before_market() {
        let mut policy = crate::palw_state_v2::moe3_order::fixture_market_stage().schedule;
        policy.max_reservation_changes = 18;
        let history = policy.history_stock_bytes().unwrap();
        let plan = policy.minimum_retained_plan_bytes().unwrap();
        assert!(plan > 0);
        let base = history + plan + transition::independent_stock_floor();
        let stock = stock_per_lane();
        for (extra, want) in [
            (stock - 1, None),
            (stock, Some(1)),
            (stock + 1, Some(1)),
            (2 * stock - 1, Some(1)),
            (2 * stock, Some(2)),
            (3 * stock, Some(2)),
        ] {
            policy.schedule_partition.0[5] = base + extra;
            assert_eq!(lane_count(&policy), want);
        }
        policy.max_reservation_changes = 8;
        assert_eq!(lane_count(&policy), None);
    }

    #[test]
    fn anchored_schedule_and_market_cannot_both_claim_the_same_last_bytes() {
        let mut policy = crate::palw_state_v2::moe3_order::fixture_market_stage().schedule;
        policy.max_reservation_changes = 9;
        let previous = policy.history_stock_bytes().unwrap() + transition::independent_stock_floor() + stock_per_lane();
        policy.schedule_partition.0[5] = previous;
        assert_eq!(lane_count(&policy), None);
        policy.schedule_partition.0[5] += policy.minimum_retained_plan_bytes().unwrap();
        assert_eq!(lane_count(&policy), Some(1));
        policy.max_schedule_slots = u64::MAX;
        assert_eq!(lane_count(&policy), None);
    }
}
