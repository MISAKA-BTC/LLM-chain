use super::*;

// A selected child strictly advances Blue. It may leave both DAA and
// consensus time unchanged. Multiple cuts can refer to one and the same
// parent, but then every recorded coordinate must agree.
fn no_later_than(a: PhaseCutV1, b: PhaseCutV1) -> bool {
    a == b || (a.block != b.block && a.blue_score < b.blue_score && a.daa_score <= b.daa_score && a.clock_ms <= b.clock_ms)
}

fn owner(state: &PalwChainStateV2, k: &[u8], raw: &[u8]) -> io::Result<Hash64> {
    if release::owns(k) {
        return release::owner(state, k, raw);
    }
    let id = if let Some(suffix) = k.strip_prefix(CYCLE).or_else(|| k.strip_prefix(review::SCOPE)) {
        Hash64::from_bytes(suffix.try_into().map_err(|_| invalid("invalid native cycle key"))?)
    } else if k.starts_with(ROUND) {
        borsh::from_slice::<(Hash64, u8)>(raw)?.0
    } else if let Some(suffix) = k.strip_prefix(ACTIVE).or_else(||k.strip_prefix(LISTING_ACTIVE)) {
        Hash64::from_bytes(suffix.try_into().map_err(|_| invalid("invalid active cycle key"))?)
    } else if k.starts_with(PUBLIC) || k.starts_with(READY) {
        borsh::from_slice::<AcceptedCyclePacketV1>(raw)?.cycle
    } else {
        return Err(invalid("unknown recurring VSS row"));
    };
    let row = state.fast_vss_cycle(id)?.ok_or_else(|| invalid("recurring VSS row lost owner cycle"))?;
    Ok(row.plan.lease)
}

/// Reconstruct the write-time charge, including indexes and every packet
/// whose exact original has not been accepted for separate custody.
pub fn retained_bytes(state: &PalwChainStateV2, lease: Hash64) -> io::Result<u64> {
    let Some(route) = &state.kernel_route else { return Ok(0) };
    let mut sum = 0u64;
    for ((table, k), raw) in route.aux.range((TABLE, PREFIX.to_vec())..) {
        if *table != TABLE || !k.starts_with(PREFIX) {
            break;
        }
        if owner(state, k, raw)? == lease {
            sum = sum
                .checked_add(listing::charged_bytes(state, lease, k, Some(raw)).map_err(io::Error::other)?)
                .ok_or_else(|| invalid("recurring VSS stock overflow"))?;
        }
    }
    Ok(sum)
}

fn check_cycle(state: &PalwChainStateV2, row: &CycleVssStateV1) -> io::Result<()> {
    let profile = if let Some(pair)=row.plan.listing_pair(){
        let lease=state.fast_cycle_lease(row.plan.lease)?.ok_or_else(||invalid("market VSS lost original generation"))?;
        if row.plan!=CyclePlanV1::listing(&lease.lease,row.plan.cycle_sequence,pair)? || row.profile!=lease.profile {
            return Err(invalid("market VSS changed signed term"));
        }
        row.profile
    } else if row.plan.version == 2 {
        let scope = review::check_scope(state, row)?;
        if row.initialized.blue_score <= scope.frozen_at.blue_score
            || row.initialized.daa_score < scope.frozen_at.daa_score
        { return Err(invalid("review preparation precedes accepted candidate freeze")); }
        row.profile
    } else {
        let (plan, profile) = derive_plan(state, row.plan.lease, row.plan.cycle_sequence)?;
        if row.plan != plan || row.profile != profile {
            return Err(invalid("cycle changed its prior immutable job queue"));
        }
        profile
    };
    let lease = state.fast_cycle_lease(row.plan.lease)?.ok_or_else(|| invalid("cycle lost original native lease"))?;
    let point = state.last_point().ok_or_else(|| invalid("cycle snapshot lacks native selected point"))?;
    let elapsed = state.selected_rate_clock_ms()?.ok_or_else(|| invalid("cycle snapshot lacks native clock"))?;
    let now = profile.consensus_time(elapsed).map_err(invalid)?.0;
    let resident = lease.lease.resident();
    let tip = PhaseCutV1::at(*point, ConsensusTimeMs(now));
    if resident && (row.initialized.daa_score < lease.accepted_daa
        || row.initialized.clock_ms < lease.accepted_clock_ms
        || !no_later_than(row.initialized, tip))
    {
        return Err(invalid("resident preparation is outside the selected lease history"));
    }
    let start = row.ready_deadline(state)?;
    let boundaries = row.phase_bounds(state)?;
    if row.initialized.block == Hash64::default()
        || row.initialized.blue_score > point.blue_score
        || row.initialized.daa_score > point.daa_score
        || row.initialized.clock_ms > now
        || row.initialized.clock_ms < boundaries[0]
        || (lease.lease.independent() && (row.plan.is_execution() || row.plan.listing_pair().is_some())
            && (row.initialized.clock_ms > boundaries[1]
                || row.initialized.daa_score >= lease.lease.original_service_until_exclusive_daa))
    {
        return Err(invalid("cycle initialization differs from accepted native preparation"));
    }
    let mut previous = None::<PhaseCutV1>;
    let mut missing = false;
    for (i, cut) in row.cuts.iter().enumerate() {
        match cut {
            Some(cut) => {
                if missing
                    || cut.block == Hash64::default()
                    || cut.blue_score > point.blue_score
                    || cut.daa_score > point.daa_score
                    || (resident && (!no_later_than(*cut, tip) || previous.is_some_and(|p| !no_later_than(p, *cut))))
                    || cut.clock_ms > boundaries[i + 1]
                    || now <= boundaries[i + 1]
                    || previous
                        .is_some_and(|p| p.blue_score > cut.blue_score || p.daa_score > cut.daa_score || p.clock_ms > cut.clock_ms)
                {
                    return Err(invalid("cycle phase cuts are not complete monotonic native boundaries"));
                }
                previous = Some(*cut);
            }
            None => {
                missing = true;
                if now > boundaries[i + 1] {
                    return Err(invalid("crossed cycle phase has no native cut"));
                }
            }
        }
    }
    let refs = row.round_refs(state)?;
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("cycle route unavailable"))?;
    for (purpose, round) in refs.iter().enumerate() {
        if route.aux_row::<(Hash64, u8)>(TABLE, &key(ROUND, round.id())) != Some((row.id(), purpose as u8)) {
            return Err(invalid("cycle round lookup changed its source"));
        }
    }
    if route.aux_row::<Hash64>(TABLE, &active_key(row)) != row.reclaimed_at.is_none().then_some(row.plan.lease) {
        return Err(invalid("cycle active index and reclaimed state disagree"));
    }
    if let Some(gc) = row.reclaimed_at {
        if gc.block == Hash64::default()
            || gc.clock_ms < row.expiry_ms(state)?
            || (row.plan.version == 2 && gc.daa_score < lease.lease.original_evidence_until_exclusive_daa)
            || gc.clock_ms > now
            || gc.daa_score > point.daa_score
            || gc.blue_score > point.blue_score
            || row.outcome.is_none()
        {
            return Err(invalid("cycle payload was reclaimed before its native terminal retention"));
        }
        for round in refs {
            if !state.fast_vss_packets(round.id(), false)?.is_empty() || !state.fast_vss_packets(round.id(), true)?.is_empty() {
                return Err(invalid("reclaimed cycle still owns public payload rows"));
            }
        }
    }
    if resident && let Some(outcome) = row.outcome {
        let at = match outcome {
            PreparationOutcomeV1::Ready(ready) => ready.accepted,
            PreparationOutcomeV1::Failed(failed) => failed,
        };
        if !no_later_than(row.initialized, at)
            || row.cuts[4].is_none_or(|cut| !no_later_than(cut, at))
            || !no_later_than(at, tip)
        {
            return Err(invalid("resident outcome disagrees with preparation, cut or selected tip"));
        }
    }
    match row.outcome {
        None if row.cuts[4].is_none() => {}
        Some(PreparationOutcomeV1::Ready(ready)) => {
            let cut = row.cuts[4].ok_or_else(|| invalid("joint Ready lacks complete native cut"))?;
            if ready.lease != row.plan.lease
                || ready.cycle_sequence != row.plan.cycle_sequence
                || ready.accepted.clock_ms <= boundaries[5]
                || ready.accepted.clock_ms >= start
                || ready.accepted.clock_ms > now
                || ready.accepted.blue_score <= cut.blue_score
                || ready.accepted.blue_score > point.blue_score
                || ready.accepted.daa_score > point.daa_score
                || ready.accepted.daa_score >= lease.lease.original_service_until_exclusive_daa
                || ready.accepted.block == Hash64::default()
            {
                return Err(invalid("joint Ready was not accepted before its execution cycle"));
            }
            for (purpose, qualified) in ready.rounds.iter().enumerate() {
                qualified.validate()?;
                if qualified.round != refs[purpose].id() || qualified.ready_cut != cut.block || qualified.ready_blue != cut.blue_score
                {
                    return Err(invalid("joint Ready changed its independently qualified cycle round"));
                }
            }
            if row.reclaimed_at.is_none() {
                let keys = role_keys(state, row.plan.lease)?;
                for purpose in 0..2 {
                    let ends =
                        ends(state, row, purpose as u8, false)?.ok_or_else(|| invalid("joint Ready lost terminal public cut"))?;
                    let packets = state.fast_vss_packets(refs[purpose].id(), true)?;
                    let records: Vec<_> = packets.iter().map(|p| (p.accepted.blue_score, p.payload.as_slice())).collect();
                    let expected = crypto::qualify_retained(
                        &keys,
                        refs[purpose].id(),
                        lease.lease.capacity_reservation,
                        cut.block,
                        cut.blue_score,
                        &ends,
                        &records,
                    )?;
                    if expected != Some(ready.rounds[purpose]) {
                        return Err(invalid("joint Ready changed complete native supporter set"));
                    }
                }
            }
        }
        Some(PreparationOutcomeV1::Failed(at)) => {
            let cut = row.cuts[4].ok_or_else(|| invalid("failed preparation lacks terminal cut"))?;
            if at.block == Hash64::default()
                || at.blue_score <= cut.blue_score
                || at.blue_score > point.blue_score
                || at.daa_score > point.daa_score
                || at.clock_ms <= boundaries[5]
                || at.clock_ms > now
            {
                return Err(invalid("failed preparation differs from actual terminal point"));
            }
        }
        _ => return Err(invalid("cycle outcome and complete phase cuts disagree")),
    }
    Ok(())
}
fn check_packet(state: &PalwChainStateV2, k: &[u8], packet: &AcceptedCyclePacketV1, signature: bool) -> io::Result<()> {
    let row = state.fast_vss_cycle(packet.cycle)?.ok_or_else(|| invalid("packet lost original cycle"))?;
    let (expected, round, sender, phase) = packet_key(&packet.payload)?;
    let refs = row.round_refs(state)?;
    if k != expected || packet.purpose > 1 || refs[packet.purpose as usize].id() != round || row.reclaimed_at.is_some() {
        return Err(invalid("cycle packet changed immutable native round or slot"));
    }
    let lease = state.fast_cycle_lease(row.plan.lease)?.ok_or_else(|| invalid("packet lost finite cycle lease"))?;
    let bounds = row.phase_bounds(state)?;
    let before = row.cuts[phase as usize].ok_or_else(|| invalid("packet's preceding phase cut is unavailable"))?;
    let point = state.last_point().ok_or_else(|| invalid("packet snapshot lacks selected point"))?;
    if lease.lease.resident() {
        let now = state.selected_rate_clock_ms()?.ok_or_else(|| invalid("packet snapshot lacks selected clock"))?;
        let tip = PhaseCutV1::at(*point, lease.elapsed_clock(now)?);
        if !no_later_than(before, packet.accepted)
            || !no_later_than(row.initialized, packet.accepted)
            || !no_later_than(packet.accepted, tip)
            || row.cuts[phase as usize + 1].is_some_and(|cut| !no_later_than(packet.accepted, cut))
        {
            return Err(invalid("resident packet disagrees with its selected phase history"));
        }
    }
    if packet.accepted.block == Hash64::default()
        || packet.accepted.blue_score <= before.blue_score
        || packet.accepted.blue_score > point.blue_score
        || packet.accepted.daa_score > point.daa_score
        || packet.accepted.daa_score >= lease.lease.original_service_until_exclusive_daa
        || packet.accepted.clock_ms <= bounds[phase as usize + 1]
        || packet.accepted.clock_ms > bounds[phase as usize + 2]
        || row.cuts[phase as usize + 1].is_some_and(|cut| packet.accepted.blue_score > cut.blue_score)
    {
        return Err(invalid("packet lies outside the native accepted phase interval"));
    }
    let keys = role_keys(state, row.plan.lease)?;
    if phase < 3 {
        let header = if signature {
            crypto::verify_public_signature(&keys, &packet.payload)?
        } else {
            crypto::inspect_public(&packet.payload)?
        };
        if header.preceding_cut != before.block || header.slot.sender != sender {
            return Err(invalid("packet changes prior native cut"));
        }
    } else {
        let ends = ends(state, &row, packet.purpose, false)?.ok_or_else(|| invalid("Ready lost public VSS cut"))?;
        if signature {
            crypto::verify_ready(&keys, &packet.payload, round, &ends, packet.accepted.blue_score)?;
        } else {
            let ready = crypto::inspect_ready(&packet.payload)?;
            if ends[ready.dealer as usize].is_none_or(|end| end.end != ready.end) {
                return Err(invalid("Ready changes public dealer end"));
            }
        }
    }
    Ok(())
}
pub(in crate::palw_state_v2) fn validate_state(state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    let mut checked = BTreeSet::new();
    for ((table, k), raw) in route.aux.range((TABLE, PREFIX.to_vec())..) {
        if *table != TABLE || !k.starts_with(PREFIX) {
            break;
        }
        if release::owns(k) {
            continue;
        }
        let id = if let Some(suffix) = k.strip_prefix(CYCLE).or_else(|| k.strip_prefix(review::SCOPE)) {
            let id = Hash64::from_bytes(suffix.try_into().map_err(|_| INVALID)?);
            if k.starts_with(review::SCOPE) {
                let scope: crate::palw_minimal_randomness_v1::ReviewRandomnessScopeV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
                if scope.cycle_id() != id { return Err(INVALID) }
            }
            id
        } else if let Some(suffix) = k.strip_prefix(ACTIVE).or_else(||k.strip_prefix(LISTING_ACTIVE)) {
            let id = Hash64::from_bytes(suffix.try_into().map_err(|_| INVALID)?);
            let lease: Hash64 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            if state.fast_vss_cycle(id).map_err(|_| INVALID)?.is_none_or(|r| active_key(&r)!=*k || r.plan.lease != lease || r.reclaimed_at.is_some()) {
                return Err(INVALID);
            }
            id
        } else if let Some(suffix) = k.strip_prefix(ROUND) {
            let (id, purpose): (Hash64, u8) = borsh::from_slice(raw).map_err(|_| INVALID)?;
            let row = state.fast_vss_cycle(id).map_err(|_| INVALID)?.ok_or(INVALID)?;
            if purpose > 1 || suffix != row.round_refs(state).map_err(|_| INVALID)?[purpose as usize].id().as_byte_slice() {
                return Err(INVALID);
            }
            id
        } else if k.starts_with(PUBLIC) || k.starts_with(READY) {
            let packet: AcceptedCyclePacketV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            check_packet(state, k, &packet, false).map_err(|_| INVALID)?;
            packet.cycle
        } else {
            return Err(INVALID);
        };
        if checked.insert(id) {
            check_cycle(state, &state.fast_vss_cycle(id).map_err(|_| INVALID)?.ok_or(INVALID)?).map_err(|_| INVALID)?;
        }
    }
    release::validate(state, false).map_err(|_| INVALID)?;
    Ok(())
}
pub(in crate::palw_state_v2) fn check_delta(
    state: &PalwChainStateV2,
    delta: &PalwStateDeltaV2,
    _revert: bool,
) -> Result<(), PalwStateV2Error> {
    check_clock_delta(delta)?;
    release::check_delta(state, delta)?;
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if !k.starts_with(PREFIX) || release::owns(k) {
            continue;
        }
        if k.starts_with(CYCLE) {
            let next: CycleVssStateV1 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            if key(CYCLE, next.id()) != *k {
                return Err(INVALID);
            }
            if let Some(old) = old {
                let prior: CycleVssStateV1 = borsh::from_slice(old).map_err(|_| INVALID)?;
                if prior.plan != next.plan
                    || prior.profile != next.profile
                    || prior.initialized != next.initialized
                    || prior.cuts.iter().zip(next.cuts).any(|(p, n)| p.is_some() && *p != n)
                    || prior.outcome.is_some() && prior.outcome != next.outcome
                    || prior.reclaimed_at.is_some() && prior.reclaimed_at != next.reclaimed_at
                {
                    return Err(INVALID);
                }
                if prior.reclaimed_at.is_none() && next.reclaimed_at.is_some_and(|p| p.block != delta.point.block) {
                    return Err(INVALID);
                }
            } else if next.initialized.block != delta.point.block
                || next.initialized.blue_score != delta.point.blue_score
                || next.initialized.daa_score != delta.point.daa_score
                || next.reclaimed_at.is_some()
            {
                return Err(INVALID);
            }
            if let Some(PreparationOutcomeV1::Ready(r)) = next.outcome {
                if old.is_none() && r.accepted.block != delta.point.block {
                    return Err(INVALID);
                }
            }
        } else if k.starts_with(review::SCOPE) {
            let scope: crate::palw_minimal_randomness_v1::ReviewRandomnessScopeV1 =
                borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            if old.is_some() || key(review::SCOPE, scope.cycle_id()) != *k
                || scope.frozen_at.blue_score >= delta.point.blue_score
                || scope.frozen_at.daa_score > delta.point.daa_score
            { return Err(INVALID) }
        } else if k.starts_with(ROUND) {
            if old.is_some() || new.is_none() {
                return Err(INVALID);
            }
        } else if k.starts_with(ACTIVE) || k.starts_with(LISTING_ACTIVE) {
            if old.is_some() == new.is_some() {
                return Err(INVALID);
            }
        } else if k.starts_with(PUBLIC) || k.starts_with(READY) {
            if old.is_some() == new.is_some() {
                return Err(INVALID);
            }
            if let Some(raw) = new {
                let packet: AcceptedCyclePacketV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
                if packet.accepted.block != delta.point.block
                    || packet.accepted.blue_score != delta.point.blue_score
                    || packet.accepted.daa_score != delta.point.daa_score
                {
                    return Err(INVALID);
                }
                // The completed destination snapshot has all prior phase cuts.
                if state.last_point().is_some_and(|p| p.block == delta.point.block) {
                    check_packet(state, k, &packet, true).map_err(|_| INVALID)?;
                }
            }
        } else {
            return Err(INVALID);
        }
    }
    Ok(())
}
pub(crate) fn scan_row<R: io::Read>(k: &[u8], frame: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
    if release::owns(k) {
        return release::scan(k, frame);
    }
    if k.strip_prefix(CYCLE).is_some_and(|s| s.len() == 64) {
        return CycleVssStateV1::scan_native_wire_v1(frame);
    }
    if k.strip_prefix(review::SCOPE).is_some_and(|s| s.len() == 64) {
        return crate::palw_minimal_randomness_v1::ReviewRandomnessScopeV1::scan_native_wire_v1(frame);
    }
    if k.strip_prefix(ROUND).is_some_and(|s| s.len() == 64) {
        return <(Hash64, u8)>::scan_native_wire_v1(frame);
    }
    if k.strip_prefix(ACTIVE).or_else(||k.strip_prefix(LISTING_ACTIVE)).is_some_and(|s| s.len() == 64) {
        return Hash64::scan_native_wire_v1(frame);
    }
    if k.strip_prefix(PUBLIC).is_some_and(|s| s.len() == 68) || k.strip_prefix(READY).is_some_and(|s| s.len() == 66) {
        return AcceptedCyclePacketV1::scan_native_wire_v1(frame);
    }
    Err(invalid("unknown native recurring VSS row"))
}

/// A native replay cannot introduce a new packet merely by forging its cached
/// signature result. Verify each inserted signed row at the completed cut.
pub(in crate::palw_state_v2) fn finish_delta(state: &PalwChainStateV2, delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    validate_state(state)?;
    check_clock_delta(delta)?;
    release::finish_delta(state, delta)?;
    let new_elapsed = delta.entries.iter().find_map(|e| match e {
        PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, new: Some(raw), .. } if k == super::super::exec_carrier::CURSOR => {
            borsh::from_slice::<(u8, Hash64, u64, u64, bool)>(raw).ok().map(|v| v.3)
        }
        _ => None,
    });
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old: None, new: Some(raw) } = entry else { continue };
        if !(k.starts_with(PUBLIC) || k.starts_with(READY)) {
            continue;
        }
        if !state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, k.clone()))) {
            continue;
        }
        let row: AcceptedCyclePacketV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
        let cycle = state.fast_vss_cycle(row.cycle).map_err(|_| INVALID)?.ok_or(INVALID)?;
        if cycle.profile.consensus_time(new_elapsed.ok_or(INVALID)?).map_err(|_| INVALID)?.0 != row.accepted.clock_ms {
            return Err(INVALID);
        }
        check_packet(state, k, &row, true).map_err(|_| INVALID)?;
    }
    Ok(())
}
pub(in crate::palw_state_v2) fn validate_restored_state(state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
    validate_state(state)?;
    release::validate(state, true).map_err(|_| INVALID)?;
    let Some(route) = &state.kernel_route else { return Ok(()) };
    for ((table, k), raw) in route.aux.range((TABLE, PREFIX.to_vec())..) {
        if *table != TABLE || !k.starts_with(PREFIX) {
            break;
        }
        if k.starts_with(PUBLIC) || k.starts_with(READY) {
            let row: AcceptedCyclePacketV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            check_packet(state, k, &row, true).map_err(|_| INVALID)?;
        }
    }
    Ok(())
}

pub(super) fn delta_clock(delta: &PalwStateDeltaV2) -> Result<(PalwBlockContextV2, u64, u64), PalwStateV2Error> {
    let mut parent = None;
    let mut clocks = None;
    for entry in &delta.entries {
        match entry {
            PalwDeltaEntryV2::LastPoint { old: Some(p), new: Some(n) } => {
                if parent.replace(*p).is_some() || *n != delta.point {
                    return Err(INVALID);
                }
            }
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old: Some(old), new: Some(new) }
                if k == super::super::exec_carrier::CURSOR =>
            {
                let old: (u8, Hash64, u64, u64, bool) = borsh::from_slice(old).map_err(|_| INVALID)?;
                let new: (u8, Hash64, u64, u64, bool) = borsh::from_slice(new).map_err(|_| INVALID)?;
                if old.0 != 2 || new.0 != 2 || new.1 != delta.point.block || new.3 < old.3 || clocks.is_some() {
                    return Err(INVALID);
                }
                clocks = Some((old.1, old.3, new.3));
            }
            _ => {}
        }
    }
    let (parent, (old_block, old, new)) = (parent.ok_or(INVALID)?, clocks.ok_or(INVALID)?);
    if parent.block != old_block || parent.blue_score >= delta.point.blue_score || parent.daa_score > delta.point.daa_score {
        return Err(INVALID);
    }
    Ok((parent, old, new))
}
fn check_clock_delta(delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    if !delta.entries.iter().any(|e| matches!(e,PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key:k,..} if k.starts_with(PREFIX))) {
        return Ok(());
    }
    let (parent, old_elapsed, new_elapsed) = delta_clock(delta)?;
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if k.starts_with(CYCLE) {
            let next: CycleVssStateV1 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            let prior: Option<CycleVssStateV1> = old.as_ref().map(|v| borsh::from_slice(v)).transpose().map_err(|_| INVALID)?;
            let old_clock = next.profile.consensus_time(old_elapsed).map_err(|_| INVALID)?.0;
            let clock = next.profile.consensus_time(new_elapsed).map_err(|_| INVALID)?.0;
            if prior.is_none() && next.initialized != PhaseCutV1::at(delta.point, ConsensusTimeMs(clock)) {
                return Err(INVALID);
            }
            for (i, cut) in next.cuts.iter().enumerate() {
                if prior.as_ref().is_none_or(|p| p.cuts[i].is_none())
                    && cut.is_some()
                    && *cut != Some(PhaseCutV1::at(parent, ConsensusTimeMs(old_clock)))
                {
                    return Err(INVALID);
                }
            }
            if prior.as_ref().is_none_or(|p| p.outcome.is_none()) {
                let outcome = next.outcome.map(|v| match v {
                    PreparationOutcomeV1::Ready(r) => r.accepted,
                    PreparationOutcomeV1::Failed(p) => p,
                });
                if outcome.is_some_and(|p| p != PhaseCutV1::at(delta.point, ConsensusTimeMs(clock))) {
                    return Err(INVALID);
                }
            }
            if prior.as_ref().is_none_or(|p| p.reclaimed_at.is_none())
                && next.reclaimed_at.is_some_and(|p| p != PhaseCutV1::at(delta.point, ConsensusTimeMs(clock)))
            {
                return Err(INVALID);
            }
        }
    }
    Ok(())
}

#[test]
fn resident_cuts_allow_shared_parent_and_sparse_blue_but_not_mixed_coordinates() {
    let a = PhaseCutV1 { block: Hash64::from_u64_word(17), blue_score: 10, daa_score: 9, clock_ms: 200 };
    let b = PhaseCutV1 { block: Hash64::from_u64_word(18), blue_score: 17, ..a };
    assert!(no_later_than(a, a) && no_later_than(a, b));
    assert!(!no_later_than(b, a));
    for invalid in [
        PhaseCutV1 { block: a.block, ..b },
        PhaseCutV1 { blue_score: a.blue_score, ..b },
        PhaseCutV1 { daa_score: a.daa_score - 1, ..b },
        PhaseCutV1 { clock_ms: a.clock_ms - 1, ..b },
        PhaseCutV1 { daa_score: a.daa_score + 1, ..a },
    ] {
        assert!(!no_later_than(a, invalid));
    }
}
