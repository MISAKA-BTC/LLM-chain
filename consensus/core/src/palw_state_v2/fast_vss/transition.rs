use super::*;

pub(super) fn bytes(k: &[u8], value: Option<&[u8]>) -> Result<u64, PalwStateV2Error> {
    value.map_or(Ok(0), |v| {
        u64::try_from(k.len()).ok().and_then(|n| n.checked_add(v.len() as u64)).and_then(|n| n.checked_add(9)).ok_or(INVALID)
    })
}
pub(super) fn write<T: BorshSerialize>(
    builder: &mut TransitionBuilder<'_>,
    lease: Hash64,
    k: Vec<u8>,
    row: Option<&T>,
) -> Result<(), PalwStateV2Error> {
    let old = builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux.get(&(TABLE, k.clone()));
    let new = row.map(borsh::to_vec).transpose().map_err(|_| INVALID)?;
    let delta = i128::from(listing::charged_bytes(&builder.state, lease, &k, new.as_deref())?)
        - i128::from(listing::charged_bytes(&builder.state, lease, &k, old.map(Vec::as_slice))?);
    builder.write_kernel_row(TABLE, k, new)?;
    super::super::fast_cycle::charge_retained_stock(builder, lease, i64::try_from(delta).map_err(|_| INVALID)?)
}

/// Called before replacing the previous selected cursor. All cuts identify
/// the same exact prior native point if one acceptance crosses several bounds;
/// no artificial intermediate block, DAA or wall-clock observation is created.
pub(super) fn project_cuts(
    state: &PalwChainStateV2,
    row: &mut CycleVssStateV1,
    point: PalwBlockContextV2,
    clock: ConsensusTimeMs,
) -> io::Result<()> {
    let prior = state.last_point().ok_or_else(|| invalid("cycle cut lacks exact selected parent"))?;
    let elapsed = state.selected_rate_clock_ms()?.ok_or_else(|| invalid("cycle cut lacks parent consensus cursor"))?;
    let old_clock = row.profile.consensus_time(elapsed).map_err(invalid)?.0;
    if point.block == prior.block || point.blue_score <= prior.blue_score || point.daa_score < prior.daa_score || clock.0 < old_clock {
        return Err(invalid("cycle acceptance does not extend exact native preparation order"));
    }
    let bounds = row.phase_bounds(state)?;
    for (i, boundary) in bounds[1..].iter().copied().enumerate() {
        if row.cuts[i].is_none() && clock.0 > boundary {
            if old_clock > boundary {
                return Err(invalid("cycle phase cut was not recorded when its native clock crossed"));
            }
            row.cuts[i] = Some(PhaseCutV1::at(*prior, ConsensusTimeMs(old_clock)));
        }
    }
    Ok(())
}
pub(super) fn finalize(state: &PalwChainStateV2, row: &mut CycleVssStateV1, point: PalwBlockContextV2, clock: ConsensusTimeMs) -> io::Result<()> {
    if row.outcome.is_some() {
        return Ok(());
    }
    let Some(cut) = row.cuts[4] else { return Ok(()) };
    let keys = role_keys(state, row.plan.lease)?;
    let refs = row.round_refs(state)?;
    let mut qualified = [None, None];
    let lease = state.fast_cycle_lease(row.plan.lease)?.ok_or_else(|| invalid("Ready lost native lease"))?;
    for purpose in 0..2u8 {
        let ends = ends(state, row, purpose, false)?.ok_or_else(|| invalid("Ready cut lacks public VSS end"))?;
        let ready = state.fast_vss_packets(refs[purpose as usize].id(), true)?;
        let records: Vec<_> = ready.iter().map(|p| (p.accepted.blue_score, p.payload.as_slice())).collect();
        qualified[purpose as usize] = crypto::qualify_retained(
            &keys,
            refs[purpose as usize].id(),
            lease.lease.capacity_reservation,
            cut.block,
            cut.blue_score,
            &ends,
            &records,
        )?;
    }
    let accepted = PhaseCutV1::at(point, clock);
    row.outcome = Some(match qualified {
        [Some(exec), Some(panel)]
            if clock.0 < row.ready_deadline(state)?
                && point.daa_score < lease.lease.original_service_until_exclusive_daa =>
        {
            PreparationOutcomeV1::Ready(CycleReadyReceiptV1 {
                lease: row.plan.lease,
                cycle_sequence: row.plan.cycle_sequence,
                accepted,
                rounds: [exec, panel],
            })
        }
        _ => PreparationOutcomeV1::Failed(accepted),
    });
    Ok(())
}
// Both purpose streams, including per-packet native framing, Ready, fixed
// receipts and retained phase cuts. Existing Court holds are unavailable.
fn packet_allowance(public: usize, ready: usize) -> u64 {
    public as u64 * (crypto::MAX_PUBLIC_PACKET_BYTES as u64 + 1024)
        + ready as u64 * (crypto::READY_PACKET_BYTES as u64 + 1024)
}

pub(in crate::palw_state_v2) fn independent_stock_floor() -> u64 {
    2 * packet_allowance(crypto::MAX_PUBLIC_RECORDS, crypto::MAX_READY_RECORDS) + 65_536
}

/// Account for outstanding slots as well as bytes already written. Prefix
/// scans stop at the native packet limits and do not decode payloads. On a
/// terminal cut only the actual retained frames stay charged. No local cache
/// or separate undo record is needed to recover the outstanding reservation.
pub(in crate::palw_state_v2) fn prepared_stock(state: &PalwChainStateV2, lease: Hash64) -> io::Result<u64> {
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("missing preparation route"))?;
    let remaining = |prefix: Vec<u8>, limit: usize| -> io::Result<usize> {
        let n = route.aux.range((TABLE, prefix.clone())..)
            .take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)).take(limit + 1).count();
        limit.checked_sub(n).ok_or_else(|| invalid("independent preparation exceeds packet bound"))
    };
    let mut total = 0u64;
    for row in state.fast_vss_active()?.into_iter().chain(state.fast_listing_active()?) {
        if row.plan.lease != lease || (row.plan.version != CyclePlanV1::INDEPENDENT && row.plan.listing_pair().is_none()) || row.outcome.is_some() { continue; }
        // Reserve room for all remaining cuts and the terminal receipt.
        total = total.checked_add(4096).ok_or_else(|| invalid("cut reservation overflow"))?;
        for r in row.round_refs(state)? {
            let public = remaining(key(PUBLIC, r.id()), crypto::MAX_PUBLIC_RECORDS)?;
            let ready = remaining(key(READY, r.id()), crypto::MAX_READY_RECORDS)?;
            total = total.checked_add(packet_allowance(public, ready)).ok_or_else(|| invalid("VSS reservation overflow"))?;
        }
    }
    Ok(total)
}

fn initialize(
    builder: &mut TransitionBuilder<'_>,
    point: PalwBlockContextV2,
    clock: ConsensusTimeMs,
    lease: Hash64,
    sequence: u64,
) -> Result<(), PalwStateV2Error> {
    let id = cycle_id(lease, sequence);
    if builder.state.fast_vss_cycle(id).map_err(|_| INVALID)?.is_some()
        || (builder.state.fast_cycle_queue(lease, sequence).map_err(|_| INVALID)?.is_none()
            && !builder.state.fast_cycle_lease(lease).map_err(|_| INVALID)?.ok_or(INVALID)?.lease.independent())
    {
        return Ok(());
    }
    let (plan, profile) = derive_plan(&builder.state, lease, sequence).map_err(|_| INVALID)?;
    let duty = builder.state.fast_cycle_lease(lease).map_err(|_| INVALID)?.ok_or(INVALID)?;
    if duty.closed() {
        return Err(INVALID);
    }
    let bounds = duty.lease.phases.absolute(profile.cycle_start(sequence).map_err(|_| INVALID)?).map_err(|_| INVALID)?;
    if clock.0 < bounds[0] {
        return Ok(());
    }
    install(builder,point,clock,plan,profile)
}
pub(super) fn install(builder:&mut TransitionBuilder<'_>,point:PalwBlockContextV2,clock:ConsensusTimeMs,plan:CyclePlanV1,profile:FastFinalProfileV1)->Result<(),PalwStateV2Error>{
    let lease=plan.lease;
    let mut row = CycleVssStateV1 {
        plan,
        profile,
        initialized: PhaseCutV1::at(point, clock),
        cuts: [None; 5],
        outcome: None,
        reclaimed_at: None,
    };
    let id = row.id();
    if builder.state.fast_vss_cycle(id).map_err(|_|INVALID)?.is_some(){return Err(INVALID);}
    project_cuts(&builder.state, &mut row, point, clock).map_err(|_| INVALID)?;
    // No messages can precede this native row. A leap beyond Ready therefore
    // gives the genuine empty preparation result rather than fabricating Ready.
    finalize(&builder.state, &mut row, point, clock).map_err(|_| INVALID)?;
    let refs = row.round_refs(&builder.state).map_err(|_| INVALID)?;
    if row.plan.listing_pair().is_none() && builder.state.fast_vss_active().map_err(|_| INVALID)?.len() >= 256 {
        return Err(INVALID);
    }
    write(builder, lease, key(CYCLE, id), Some(&row))?;
    for (purpose, round) in refs.iter().enumerate() {
        let k = key(ROUND, round.id());
        if builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE, k.clone())) {
            return Err(INVALID);
        }
        write(builder, lease, k, Some(&(id, purpose as u8)))?;
    }
    write(builder, lease, active_key(&row), Some(&lease))
}
fn has_open_case(state: &PalwChainStateV2, lease: Hash64) -> Result<bool, PalwStateV2Error> {
    let p = [b"FastCycle/v1/case/".as_slice(), lease.as_byte_slice()].concat();
    Ok(state
        .kernel_route
        .as_ref()
        .ok_or(INVALID)?
        .aux
        .range((TABLE, p.clone())..)
        .next()
        .is_some_and(|((t, k), _)| *t == TABLE && k.starts_with(&p)))
}
fn reclaim(
    builder: &mut TransitionBuilder<'_>,
    point: PalwBlockContextV2,
    clock: ConsensusTimeMs,
    row: &mut CycleVssStateV1,
) -> Result<(), PalwStateV2Error> {
    let end = row.expiry_ms(&builder.state).map_err(|_| INVALID)?;
    if row.plan.version == 2 {
        let lease = builder.state.fast_cycle_lease(row.plan.lease).map_err(|_| INVALID)?.ok_or(INVALID)?;
        if point.daa_score < lease.lease.original_evidence_until_exclusive_daa { return Ok(()) }
    }
    if clock.0 < end || row.outcome.is_none() || row.reclaimed_at.is_some() || has_open_case(&builder.state, row.plan.lease)? {
        return Ok(());
    }
    let rounds=row.round_refs(&builder.state).map_err(|_| INVALID)?;
    if row.plan.listing_pair().is_some(){
        for round in &rounds{
            if super::super::moe3_order::batch::venue::supply::outstanding(&builder.state,round.id())? {return Ok(())}
        }
    }
    for round in rounds {
        for prefix in [key(PUBLIC, round.id()), key(READY, round.id())] {
            let keys: Vec<_> = builder
                .state
                .kernel_route
                .as_ref()
                .ok_or(INVALID)?
                .aux
                .range((TABLE, prefix.clone())..)
                .take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix))
                .map(|((_, k), _)| k.clone())
                .collect();
            if keys.len() > crypto::MAX_PUBLIC_RECORDS {
                return Err(INVALID);
            }
            for k in keys {
                write::<AcceptedCyclePacketV1>(builder, row.plan.lease, k, None)?;
            }
        }
    }
    release::reclaim(builder, row)?;
    row.reclaimed_at = Some(PhaseCutV1::at(point, clock));
    write(builder, row.plan.lease, active_key(row), None::<&Hash64>)?;
    Ok(())
}

/// This advance runs on ordinary authenticated native carriers before their
/// bodies fold. It is the only authority for automatic phase terminalization.
pub(in crate::palw_state_v2) fn advance(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    elapsed_ms: u64,
) -> Result<(), PalwStateV2Error> {
    super::super::fast_jobs::freeze_due(builder, point, elapsed_ms)?;
    let jobs = builder.state.fast_cycle_pending_jobs().map_err(|_| INVALID)?;
    for job in jobs {
        if !matches!(job.phase, super::super::fast_jobs::JobPhaseV1::Queued) {
            continue;
        }
        let lease = builder.state.fast_cycle_lease(job.offer.lease).map_err(|_| INVALID)?.ok_or(INVALID)?;
        if lease.lease.independent() { continue; }
        let clock = lease.elapsed_clock(elapsed_ms).map_err(|_| INVALID)?;
        initialize(builder, *point, clock, job.offer.lease, job.offer.cycle_sequence)?;
    }
    review::initialize_due(builder, *point, elapsed_ms)?;
    // Pending Jobs and reviews consume their promised slots before speculative preparation.
    // Jump directly to the one exchange window that can start now. Prior
    // windows already in flight advance below, even if this one cannot start.
    for duty in builder.state.fast_cycle_leases().map_err(|_| INVALID)? {
        if !duty.lease.independent() || duty.closed()
            || point.daa_score >= duty.lease.original_service_until_exclusive_daa { continue; }
        let clock = duty.elapsed_clock(elapsed_ms).map_err(|_| INVALID)?;
        let Some(n) = duty.profile.cycle_at(clock)
            .and_then(|k| k.checked_add(crate::palw_fast_final600::PREPARED_CYCLES_AHEAD))
            .filter(|&n| duty.lease.admits_sequence(n)) else { continue; };
        let start = duty.profile.cycle_start(n).map_err(|_| INVALID)?;
        let bounds = duty.lease.phases.absolute(start).map_err(|_| INVALID)?;
        if !(bounds[0]..=bounds[1]).contains(&clock.0)
            || builder.state.fast_vss_cycle(cycle_id(duty.id(), n)).map_err(|_| INVALID)?.is_some()
            || builder.state.fast_vss_active().map_err(|_| INVALID)?.len() >= 256
            || super::super::fast_cycle::available_retained_stock(&builder.state, duty.id()).map_err(|_| INVALID)?
                < independent_stock_floor() { continue; }
        initialize(builder, *point, clock, duty.id(), n)?;
    }
    listing::initialize_due(builder,*point,elapsed_ms)?;
    for mut row in builder.state.fast_vss_active().map_err(|_| INVALID)?.into_iter().chain(builder.state.fast_listing_active().map_err(|_|INVALID)?) {
        let clock = row.profile.consensus_time(elapsed_ms).map_err(|_| INVALID)?;
        let before = row.clone();
        if row.outcome.is_none() {
            project_cuts(&builder.state, &mut row, *point, clock).map_err(|_| INVALID)?;
            finalize(&builder.state, &mut row, *point, clock).map_err(|_| INVALID)?;
        }
        review::freeze_due(builder, &row, *point, clock)?;
        reclaim(builder, *point, clock, &mut row)?;
        if row != before {
            write(builder, row.plan.lease, key(CYCLE, row.id()), Some(&row))?;
        }
    }
    Ok(())
}
pub(in crate::palw_state_v2) fn bind_packet(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    checked: &VerifiedCyclePacketV1,
) -> Result<(), PalwStateV2Error> {
    let packet = &checked.row;
    let row = builder.state.fast_vss_cycle(packet.cycle).map_err(|_| INVALID)?.ok_or(INVALID)?;
    if builder.state.last_point().is_none_or(|p| p.block != checked.expected_parent)
        || packet.accepted.block != point.block
        || packet.accepted.blue_score != point.blue_score
        || packet.accepted.daa_score != point.daa_score
        || row.outcome.is_some()
        || row.reclaimed_at.is_some()
        || builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE, checked.storage_key.clone()))
    {
        return Err(INVALID);
    }
    let round = row.round_refs(&builder.state).map_err(|_| INVALID)?[packet.purpose as usize].id();
    if packet_key(&packet.payload).map_err(|_| INVALID)?.1 != round {
        return Err(INVALID);
    }
    write(builder, row.plan.lease, checked.storage_key.clone(), Some(packet))
}
