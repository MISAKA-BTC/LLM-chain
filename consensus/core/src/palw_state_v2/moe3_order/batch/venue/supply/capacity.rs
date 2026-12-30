//! RFC-0016 §11.7 W12. The maximum number of lanes is a ceiling. Only a
//! selected opening owns a lane. Old storage references remain under the
//! original opening, even after the lane number is available again.
use super::*;
use crate::{palw_state_v2::moe3_order::evidence, palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy};

type Duty = fast_cycle::FastCycleLeaseReceipt;

pub(super) fn rules(b: &TransitionBuilder<'_>) -> ResultV<Option<Hash64>> {
    match b.extras.tb1_edge_rules {
        Some(r) if r.version == crate::palw_tb1::carriage::EDGE_MARKET_VERSION => Ok(Some(r.id())),
        Some(_) => Err(MISSING),
        None => Ok(None),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Slot {
    model: Hash64,
    opening: Hash64,
    lane: u16,
}

impl Slot {
    fn verify(self, state: &PalwChainStateV2, rules: Hash64, lease: Option<Hash64>) -> ResultV<()> {
        let minimum = fast_vss::listing::stock_per_lane();
        if rules == Hash64::default()
            || self.model == Hash64::default()
            || self.opening == Hash64::default()
            || evidence::selected_capacity(state, rules, self.model, self.opening, self.lane, lease, minimum).map_err(|_| MISSING)?
                < minimum
        {
            return Err(MISSING);
        }
        Ok(())
    }
}

fn active(r: &Route, maximum: u16) -> ResultV<Vec<(Slot, Listing)>> {
    let mut rows = Vec::new();
    for (key, value) in entries(r, HELD) {
        let lane = u16::from_be_bytes(key.try_into().map_err(|_| MISSING)?);
        let model = id(value)?;
        let (opening, number, closed) = read::<Lane>(r, LANE, model)?.ok_or(MISSING)?;
        let (clock, rank) = read::<State>(r, ACTIVE, model)?.ok_or(MISSING)?;
        if number != lane
            || lane >= maximum
            || closed.is_some()
            || clock.model != model
            || clock.listing != opening
            || rank != 0
            || clock.settled >= ROUNDS
            || read::<State>(r, RUN, model)?.is_some()
        {
            return Err(MISSING);
        }
        clock.validate().map_err(|_| MISSING)?;
        rows.push((Slot { model, opening, lane }, clock));
    }
    if entries(r, ACTIVE).take(MAX_ACTIVE + 1).count() != rows.len() {
        return Err(MISSING);
    }
    Ok(rows)
}

// All NEW entries have the same effective selected position. Sort by the
// canonical bytes (not the native word ordering of Hash64). Never displace
// an existing holder, even if a new model sorts before it.
fn assign(maximum: u16, held: &[Slot], mut new: Vec<(Hash64, Hash64)>) -> ResultV<Vec<Slot>> {
    if maximum == 0 || usize::from(maximum) > MAX_ACTIVE || held.len() + new.len() > usize::from(maximum) {
        return Err(MISSING);
    }
    let mut occupied = BTreeSet::new();
    let mut models = BTreeSet::new();
    for slot in held {
        if slot.lane >= maximum || !occupied.insert(slot.lane) || !models.insert(slot.model) {
            return Err(MISSING);
        }
    }
    new.sort_unstable_by(|a, b| a.0.as_byte_slice().cmp(b.0.as_byte_slice()));
    let mut available = (0..maximum).filter(|n| !occupied.contains(n));
    new.into_iter()
        .map(|(model, opening)| {
            if !models.insert(model) || model == Hash64::default() || opening == Hash64::default() {
                return Err(MISSING);
            }
            Ok(Slot { model, opening, lane: available.next().ok_or(MISSING)? })
        })
        .collect()
}

fn maximum(policy: &SchedulePolicy) -> ResultV<u16> {
    fast_vss::listing::configured_lanes(policy, true).ok_or(MISSING)
}

pub(crate) fn market_room_for(s: &PalwChainStateV2, policy: &SchedulePolicy, rules: Option<Hash64>) -> ResultV<bool> {
    let Some(rules) = rules else { return market_room(s, policy) };
    let r = db(s)?;
    let maximum = maximum(policy)?;
    let rows = active(r, maximum)?;
    for (slot, _) in &rows {
        slot.verify(s, rules, None)?;
    }
    Ok(rows.len() + entries(r, NEW).take(MAX_ACTIVE + 1).count() < usize::from(maximum))
}

pub(super) fn opening_lane(b: &TransitionBuilder<'_>, model: Hash64, opening: Hash64, start: u64, rules: Hash64) -> ResultV<u16> {
    let r = db(&b.state)?;
    let maximum = maximum(b.extras.exec_schedule_policy.as_ref().ok_or(MISSING)?)?;
    let mut held = Vec::new();
    for (slot, _) in active(r, maximum)? {
        slot.verify(&b.state, rules, None)?;
        held.push(slot);
    }
    let new = entries(r, NEW).take(MAX_ACTIVE + 1).map(|(k, v)| Ok((id(k)?, id(v)?))).collect::<ResultV<Vec<_>>>()?;
    let proposed = assign(maximum, &held, new)?;
    let first = proposed.first().ok_or(MISSING)?;
    if (first.model, first.opening) != (model, opening) {
        return Err(MISSING);
    }
    // Validate the entire genesis batch before writing even the first lane.
    for slot in &proposed {
        if read::<Lane>(r, LANE, slot.model)?.is_some() || slot.opening != opening {
            return Err(MISSING);
        }
        slot.verify(&b.state, rules, None)?;
    }
    // An additional opening must not retroactively add unsigned work to
    // a resident lease which already covers one of the forty starts.
    for duty in b.state.fast_cycle_leases().map_err(|_| MISSING)? {
        if !duty.lease.resident() || duty.released_seats != 0 {
            continue;
        }
        for round in 0..ROUNDS {
            let n = sequence(&duty.profile, start, 0, round)?;
            if n >= duty.lease.end_sequence_exclusive {
                break;
            }
            if duty.lease.admits_sequence(n) {
                evidence::check_grant(&b.state, &duty.lease).map_err(|_| MISSING)?;
                for slot in &proposed {
                    slot.verify(&b.state, rules, Some(duty.id()))?;
                }
                let remaining = fast_cycle::available_retained_stock(&b.state, duty.id()).map_err(|_| MISSING)?;
                if stage_peak(0, proposed.len()).is_none_or(|need| need > remaining) {
                    return Err(MISSING);
                }
                break;
            }
        }
    }
    Ok(first.lane)
}

fn sequence(profile: &FastFinalProfileV1, origin: u64, opened: u64, round: u8) -> ResultV<u64> {
    if round >= ROUNDS {
        return Err(MISSING);
    }
    let start = origin.checked_add(opened).and_then(|n| n.checked_add(ROUND_MS * u64::from(round))).ok_or(MISSING)?;
    profile.cycle_at(profile.consensus_time(start).map_err(|_| MISSING)?).ok_or(MISSING)
}

// A lease may cover zero rounds of an active listing. Only prepare pairs
// for a sequence which actually contains one of its forty starts. Preserve
// each of the five independent pairs even though the tenth draw is unused.
fn obligations(state: &PalwChainStateV2, policy: &SchedulePolicy, duty: &Duty, rules: Hash64, at: Option<u64>) -> ResultV<Vec<u16>> {
    if !duty.lease.resident()
        || duty.released_seats != 0
        || duty.lease.profile != duty.profile.id()
        || duty.lease.network != duty.profile.network
        || rules == Hash64::default()
        || at.is_some_and(|n| !duty.lease.admits_sequence(n))
    {
        return Err(MISSING);
    }
    let r = db(state)?;
    let slots = active(r, maximum(policy)?)?;
    if slots.is_empty() {
        return Ok(Vec::new());
    }
    let (origin, last, _): Clock = r.aux_row(TABLE, CLOCK).ok_or(MISSING)?;
    let now = last.checked_sub(origin).ok_or(MISSING)?;
    let mut required = Vec::new();
    for (slot, clock) in slots {
        if clock.observed > now {
            return Err(MISSING);
        }
        slot.verify(state, rules, None)?;
        for round in clock.settled..ROUNDS {
            let n = sequence(&duty.profile, origin, clock.opened, round)?;
            if n >= duty.lease.end_sequence_exclusive || at.is_some_and(|wanted| n > wanted) {
                break;
            }
            if duty.lease.admits_sequence(n) && at.is_none_or(|wanted| n == wanted) {
                if required.is_empty() {
                    evidence::check_grant(state, &duty.lease).map_err(|_| MISSING)?;
                }
                slot.verify(state, rules, Some(duty.id()))?;
                required.push(slot.lane);
                break;
            }
        }
    }
    Ok(required)
}

pub(crate) fn due_lanes(s: &PalwChainStateV2, policy: &SchedulePolicy, duty: &Duty, n: u64, rules: Hash64) -> ResultV<Vec<u16>> {
    obligations(s, policy, duty, rules, Some(n))
}

pub(crate) fn stage_peak(base: u64, lanes: usize) -> Option<u64> {
    let provisional =
        fast_vss::independent_stock_floor().checked_mul(u64::from(fast_vss::listing::PAIRS))?.checked_add(9 * PUBLICATION_BYTES)?;
    base.checked_add(provisional.checked_mul(u64::try_from(lanes).ok()?)?)
}

pub(crate) fn check_selected_lease(state: &PalwChainStateV2, terms: &SchedulePolicy, receipt: &Duty, rules: Hash64) -> io::Result<()> {
    let wanted = obligations(state, terms, receipt, rules, None).map_err(invalid)?;
    if !wanted.is_empty() {
        let base = fast_cycle::first_preparation_stock(state, receipt)?;
        if stage_peak(base, wanted.len()).is_none_or(|need| need > receipt.lease.resources.0[5]) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "insufficient service stock for untransferred market packets"));
        }
    }
    Ok(())
}

pub(super) fn check_allocation(
    state: &PalwChainStateV2,
    rules: Hash64,
    model: Hash64,
    opening: Hash64,
    lane: u16,
    source: Option<&Duty>,
) -> ResultV<()> {
    let slot = Slot { model, opening, lane };
    if db(state)?.aux_row::<Hash64>(TABLE, &held(lane)) != Some(model) {
        return Err(MISSING);
    }
    slot.verify(state, rules, None)?;
    if let Some(duty) = source {
        evidence::check_grant(state, &duty.lease).map_err(|_| MISSING)?;
        slot.verify(state, rules, Some(duty.id()))?;
    }
    Ok(())
}

/// Transfers may arrive after the auction moved to continuous trading.
/// A historical lane index alone is never a proof of the opening: bind
/// its immutable clock to the exact signed sequence of this preparation.
pub(crate) fn check_evidence_scope(
    s: &PalwChainStateV2,
    model: Hash64,
    opening: Hash64,
    lane: u16,
    lease: Hash64,
    n: u64,
) -> io::Result<()> {
    let r = db(s).map_err(invalid)?;
    let (original, number, closed) = read::<Lane>(r, LANE, model).map_err(invalid)?.ok_or_else(|| invalid(MISSING))?;
    let (clock, _) = match (read::<State>(r, ACTIVE, model).map_err(invalid)?, read::<State>(r, RUN, model).map_err(invalid)?) {
        (Some(state), None) if closed.is_none() && r.aux_row::<Hash64>(TABLE, &held(lane)) == Some(model) => state,
        (None, Some(state)) if closed.is_some() && state.0.settled == ROUNDS => state,
        _ => return Err(invalid(MISSING)),
    };
    let (origin, last, _): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(|| invalid(MISSING))?;
    let duty = s.fast_cycle_lease(lease)?.ok_or_else(|| invalid(MISSING))?;
    if original != opening
        || number != lane
        || lane >= MAX_ACTIVE as u16
        || clock.model != model
        || clock.listing != opening
        || clock.validate().is_err()
        || last.checked_sub(origin).is_none_or(|elapsed| clock.observed > elapsed)
        || !duty.lease.resident()
        || !duty.lease.admits_sequence(n)
        || duty.id() != lease
    {
        return Err(invalid(MISSING));
    }
    for round in 0..ROUNDS {
        if sequence(&duty.profile, origin, clock.opened, round).map_err(invalid)? == n {
            return Ok(());
        }
    }
    Err(invalid(MISSING))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_fast_final600::{cycle::CycleLeaseV1, test_native_profile},
        palw_state_v2::{fast_cycle::tests::lease_fixture, moe3_order::fixture_market_stage},
    };
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn policy(changes: u16) -> SchedulePolicy {
        let mut p = fixture_market_stage().schedule;
        p.max_reservation_changes = changes.into();
        p.schedule_partition.0[5] =
            p.history_stock_bytes().unwrap() + p.minimum_retained_plan_bytes().unwrap() + fast_vss::independent_stock_floor();
        p
    }

    #[test]
    fn w12_only_simultaneous_openings_consume_lanes() {
        assert!(maximum(&policy(8)).is_err());
        for n in [1u16, 2, 3, 6, 256] {
            let p = policy(9 * n);
            let max = maximum(&p).unwrap();
            assert_eq!(max, n);
            assert_eq!(fast_vss::listing::configured_lanes(&p, false), None);
            assert_eq!(maximum(&policy(9 * n + 8)).unwrap(), n);
            let mut smaller = p;
            smaller.schedule_partition.0[5] -= 1;
            assert!(maximum(&smaller).is_err());
            let new = (1..=u64::from(n)).map(|i| (h(i), h(900))).collect::<Vec<_>>();
            let result = assign(max, &[], new.clone()).unwrap();
            assert!(assign(max, &result, vec![(h(999), h(901))]).is_err());
            assert_eq!(result.len(), n as usize);
            assert_eq!(assign(max, &[], new.into_iter().rev().collect()).unwrap(), result);
            assert!(result.windows(2).all(|a| a[0].model.as_byte_slice() < a[1].model.as_byte_slice() && a[0].lane + 1 == a[1].lane));
        }
        assert_eq!(maximum(&policy(9 * 257)).unwrap(), 256);
        assert!(assign(6, &[], Vec::new()).unwrap().is_empty());
        assert_eq!(stage_peak(100, 0), Some(100));
        assert_eq!(stage_peak(100, 6), Some(100 + 6 * (stage_peak(0, 1).unwrap())));
        assert!(stage_peak(u64::MAX, 1).is_none());
    }

    #[test]
    fn w12_rounds_are_not_prepared_for_arbitrary_execution_cycles() {
        let mut p = test_native_profile();
        p.origin_ms = 1_700_000_000_000;
        assert_eq!(sequence(&p, 400_000, 199_999, 0).unwrap(), 0);
        assert_eq!(sequence(&p, 400_000, 200_000, 0).unwrap(), 1);
        assert_eq!(sequence(&p, 400_000, 200_000, 1).unwrap(), 2);
        assert_eq!(sequence(&p, 400_000, 200_000, 2).unwrap(), 4);
        assert_eq!(sequence(&p, 400_000, 200_000, 39).unwrap(), 59);
        assert!(sequence(&p, 400_000, 200_000, 40).is_err());
        assert!(sequence(&p, u64::MAX, 1, 0).is_err());
        assert!(sequence(&p, 0, u64::MAX, 0).is_err());
    }

    #[test]
    fn w12_existing_lanes_survive_reuse_and_ambiguous_inputs_are_rejected() {
        let prior = Slot { model: h(22), opening: h(900), lane: 1 };
        let mut assigned = assign(3, &[prior], vec![(h(3), h(901)), (h(4), h(901))]).unwrap();
        assert_eq!(assigned.iter().map(|s| s.lane).collect::<Vec<_>>(), [0, 2]);
        let replacement = assign(3, &assigned, vec![(h(5), h(902))]).unwrap();
        assert_eq!(replacement[0].lane, prior.lane);
        assert_ne!(replacement[0].opening, prior.opening);
        assert!(assign(3, &assigned, vec![(h(3), h(903))]).is_err());
        assert!(assign(3, &[], vec![(h(5), h(900)), (h(5), h(900))]).is_err());
        assigned[1].lane = 0;
        assert!(assign(3, &assigned, vec![]).is_err());
        assert!(assign(3, &[], vec![(h(1), Hash64::default())]).is_err());
    }

    #[test]
    fn w12_no_selected_storage_does_not_substitute_a_negative_draw() {
        let keys = std::array::from_fn(|i| [77 + i as u8; 2592]);
        let (_, mut state, lease, _) = lease_fixture(keys, CycleLeaseV1::RESIDENT);
        let d = state.fast_cycle_lease(lease).unwrap().unwrap();
        let p = policy(18);
        let rules = h(333);
        assert!(due_lanes(&state, &p, &d, 102, rules).unwrap().is_empty());
        assert!(check_selected_lease(&state, &p, &d, rules).is_ok());
        assert!(due_lanes(&state, &p, &d, 104, rules).is_err());
        let (m, opening, lane) = (h(44), h(55), 1);
        let mut put = |k: Vec<u8>, v: Vec<u8>| {
            state.kernel_route.as_mut().unwrap().aux.insert((TABLE, k), v);
        };
        put(held(lane), borsh::to_vec(&m).unwrap());
        put(index(LANE, m), borsh::to_vec(&(opening, lane, None::<Hash64>)).unwrap());
        let clock = Listing::new(m, opening, 0).unwrap();
        put(index(ACTIVE, m), borsh::to_vec(&(clock, 0u64)).unwrap());
        put(CLOCK.to_vec(), borsh::to_vec(&(61_200_000u64, 61_200_000u64, fixture_market_stage().market.unwrap().book)).unwrap());
        assert!(check_evidence_scope(&state, m, opening, lane, lease, 102).is_ok());
        assert!(check_evidence_scope(&state, m, h(56), lane, lease, 102).is_err());
        assert!(check_evidence_scope(&state, m, opening, 0, lease, 102).is_err());
        assert!(check_evidence_scope(&state, m, opening, lane, lease, 104).is_err());
        assert!(market_room_for(&state, &p, Some(rules)).is_err());
        assert!(check_selected_lease(&state, &p, &d, rules).is_err());
        assert!(due_lanes(&state, &p, &d, 102, rules).is_err());
        assert!(check_allocation(&state, rules, m, opening, lane, None).is_err());
        assert!(check_allocation(&state, rules, m, opening, lane, Some(&d)).is_err());
    }
}
