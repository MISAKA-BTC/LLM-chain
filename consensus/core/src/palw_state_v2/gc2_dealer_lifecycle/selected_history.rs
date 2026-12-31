//! Selected-parent coordinates for an isolated PLAN4 quote and its admission.
use super::super::{
    gc2_dealer_funding::{FundingPolicy, StageWindow},
    gc2_dealer_reader::DealerGrant,
};
use super::{ConsensusApi, DealerPlan, Hash64, PalwBlockContextV2, PalwChainStateV2, Params, invalid};
use crate::{
    palw_gc2::{profile::Gc2Profile, selected_calendar::SelectedAllocation},
    palw_tb1::common_role::RoleSource,
};
use std::io;

/// A subsequent isolated adoption supplies its checkpoint and prospective DAA.
/// An unsigned RPC quote is available on the predecessor profile before adoption.
const ADOPTION: Option<(u64, [u8; 64])> = None;

/// PLAN6 requires authenticated successor consent on the selected isolated state.
pub fn event_selected(params: &Params, state: &PalwChainStateV2, daa: u64) -> io::Result<bool> {
    if !crate::palw_tb1::split_contract::active(params, daa) {
        return Ok(false);
    }
    let Some(RoleSource::Common(epoch)) = RoleSource::selected(state)? else { return Ok(false) };
    state.tb1_event_service(epoch.assignment)
}

pub fn activation(profile: Gc2Profile, daa: u64, version: u16) -> Option<(u64, Hash64)> {
    let (from, checkpoint) = match version {
        super::plan2::SELECTED_VERSION => ADOPTION,
        _ => None,
    }?;
    (daa >= from && crate::palw_tb1::split_contract::active_profile(profile, daa)).then(|| (from, Hash64::from_bytes(checkpoint)))
}

pub fn recognizes(params: &Params, state: &PalwChainStateV2, daa: u64, packet: &[u8]) -> io::Result<bool> {
    match super::plan2::selected_packet_version(packet) {
        Some(super::plan2::EVENT_VERSION) => event_selected(params, state, daa),
        Some(version) => Ok(params.isolated_gc2_profile_at(daa).is_some_and(|profile| activation(profile, daa, version).is_some())),
        None => Ok(true),
    }
}

fn adopted_version(
    profile: Gc2Profile,
    native: &dyn ConsensusApi,
    signed: Hash64,
    source_daa: u64,
    accepting_daa: u64,
) -> io::Result<Option<u16>> {
    let version = super::plan2::SELECTED_VERSION;
    if let Some((from, checkpoint)) = activation(profile, accepting_daa, version) {
        if source_daa >= from {
            if !native.palw_gc2_checked_ancestor_v1(checkpoint, signed)? {
                return Err(invalid("selected calendar source lies outside the adopted branch"));
            }
            return Ok(Some(version));
        }
    }
    Ok(None)
}

pub fn adopted_at_source(
    profile: Gc2Profile,
    native: &dyn ConsensusApi,
    source: PalwBlockContextV2,
    accepted_daa: u64,
    version: u16,
) -> io::Result<bool> {
    Ok(adopted_version(profile, native, source.block, source.daa_score, accepted_daa)? == Some(version))
}

pub(super) fn check_version(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    source: Hash64,
    signed: Hash64,
    accepting_daa: u64,
    version: Option<u16>,
) -> io::Result<()> {
    let event = event_selected(params, state, accepting_daa)?;
    if params.isolated_gc2_profile_at(accepting_daa).is_some_and(|p| p.public_activation_id().is_some())
        && (!event || version != Some(super::plan2::EVENT_VERSION))
    {
        return Err(invalid("public GC2 requires PLAN6 and the accepted KEY06 successor"));
    }
    if event {
        let source_parent =
            native.get_selected_parent_hash(source).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e.to_string()))?;
        let mut original = None;
        native.palw_gc2_read_parent_state_v1(source, source, &mut |at| {
            let parent = at
                .last_point()
                .filter(|p| p.block == source_parent)
                .ok_or_else(|| invalid("GC2 retained source has a different selected parent"))?;
            if original.is_some() {
                return Err(invalid("duplicate GC2 signed origin"));
            }
            original = Some(event_selected(params, at, parent.daa_score)?);
            Ok(())
        })?;
        if original.ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "signed GC2 source unavailable"))? {
            if version != Some(super::plan2::EVENT_VERSION)
                || signed != source_parent
                || !crate::palw_tb1::split_contract::on_held_history(params, native, signed)?
            {
                return Err(invalid("GC2 event cohort requires its signed PLAN6 on the adopted history"));
            }
            return Ok(());
        }
    }
    let Some(profile) = params.isolated_gc2_profile_at(accepting_daa) else {
        return if version.is_some() { Err(invalid("selected allocation requires an isolated profile")) } else { Ok(()) };
    };
    if activation(profile, accepting_daa, super::plan2::SELECTED_VERSION).is_none() {
        return if version.is_some() { Err(invalid("selected calendar has no active isolated adoption")) } else { Ok(()) };
    }
    let header = native.get_header(signed).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e.to_string()))?;
    if header.hash != signed || crate::hashing::header::hash(&header) != signed {
        return Err(invalid("selected calendar source header differs from its hash"));
    }
    if adopted_version(profile, native, signed, header.daa_score, accepting_daa)? != version {
        return Err(invalid("GC2 plan version differs from its signed source boundary"));
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn origin(
    native: &dyn ConsensusApi,
    anchor: Hash64,
    parent: Hash64,
    max_edges: u32,
) -> io::Result<(PalwBlockContextV2, u64, Option<Hash64>)> {
    if !native.palw_gc2_checked_ancestor_v1(anchor, parent)? {
        return Err(invalid("GC2 calendar origin left the selected branch"));
    }
    let header = native.get_header(anchor).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e.to_string()))?;
    if header.hash != anchor || crate::hashing::header::hash(&header) != anchor {
        return Err(invalid("GC2 calendar origin header hash mismatch"));
    }
    // No subsidy participates in a clock coordinate or the allocation commitment.
    let point = PalwBlockContextV2 { block: anchor, blue_score: header.blue_score, daa_score: header.daa_score, subsidy: 0 };
    let mut cursor = parent;
    let mut child = None;
    for distance in 0..=max_edges {
        if cursor == anchor {
            return Ok((point, u64::from(distance), child));
        }
        if distance == max_edges {
            break;
        }
        child = Some(cursor);
        cursor = native.get_selected_parent_hash(cursor).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e.to_string()))?;
    }
    Err(invalid("GC2 calendar origin exceeds the adopted selected history budget"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::palw_state_v2) struct CheckedParent {
    version: u16,
    origin: PalwBlockContextV2,
    edges: u64,
    max_edges: u32,
    edge_step: Option<u64>,
    native_mass_limit: u64,
}
impl CheckedParent {
    pub(in crate::palw_state_v2) fn new(
        params: &Params,
        daa: u64,
        origin: PalwBlockContextV2,
        edges: u64,
        version: u16,
    ) -> io::Result<Self> {
        let (max_edges, edge_step) = super::shared_supply::selected_edge_limits(params, daa)?;
        Ok(Self { version, origin, edges, max_edges, edge_step, native_mass_limit: params.max_block_mass })
    }
    pub(in crate::palw_state_v2) fn recheck(
        &self,
        state: &PalwChainStateV2,
        daa: u64,
        grant: &DealerGrant,
        policy: &FundingPolicy,
        booking: &super::conditional::ConditionalBooking,
        expected: Hash64,
        exclude: Option<Hash64>,
        proposed: Option<&SelectedAllocation>,
    ) -> io::Result<()> {
        if self.version == super::plan2::EVENT_VERSION {
            if let Some(layout) = proposed {
                if exclude.is_some() || layout.commitment()? != expected {
                    return Err(invalid("PLAN admission does not match its source layout"));
                }
                return super::shared_supply::check_selected_layout(
                    state,
                    self.origin,
                    self.edges,
                    daa,
                    grant,
                    policy,
                    booking.stages(),
                    booking.retained_bytes(),
                    self.max_edges,
                    self.edge_step,
                    self.native_mass_limit,
                    None,
                    layout,
                );
            }
            if let Some(reservation) = exclude {
                if state.gc2_selected_service_status(reservation)? != Some(true) {
                    return Err(invalid("PLAN6 calendar is no longer available for funding"));
                }
                let route = state.kernel_route().ok_or_else(|| invalid("missing selected funding state"))?;
                let layout =
                    super::selected_slots::read(route, reservation)?.ok_or_else(|| invalid("missing original PLAN6 layout"))?;
                if layout.version != self.version || layout.commitment()? != expected {
                    return Err(invalid("funding differs from the signed PLAN6 allocation"));
                }
                return super::shared_supply::check_remaining_selected(
                    state,
                    self.origin,
                    self.edges,
                    daa,
                    grant,
                    policy,
                    booking.stages(),
                    booking.retained_bytes(),
                    self.max_edges,
                    self.edge_step,
                    self.native_mass_limit,
                    reservation,
                    &layout,
                );
            }
            return Err(invalid("missing original event layout at atomic acceptance"));
        }
        let fresh = super::shared_supply::plan_selected_stages(
            state,
            self.origin,
            self.edges,
            daa,
            grant,
            policy,
            booking.stages(),
            booking.retained_bytes(),
            self.max_edges,
            self.edge_step,
            self.native_mass_limit,
            exclude,
            self.version,
        )?;
        if fresh.commitment()? != expected {
            return Err(invalid("selected calendar changed before the atomic reservation"));
        }
        Ok(())
    }
}
crate::palw_native_resource_v1::native_struct!(CheckedParent; version, origin, edges, max_edges, edge_step, native_mass_limit);

pub(in crate::palw_state_v2) fn verify_funding_cohort(
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    at: Hash64,
    grant: &DealerGrant,
) -> io::Result<()> {
    let Some(RoleSource::Common(epoch)) = RoleSource::selected(state)? else {
        return Err(invalid("GC2 selected calendar has no authenticated common cohort"));
    };
    use crate::palw_tb1::{bootstrap::Tb1BootstrapPlan, common_keys::channel_commitment, qualification::Tb1Roster};
    let keys = grant.holder_verification_keys();
    let roster = Tb1Roster { coordinates: &Tb1BootstrapPlan::coordinates(), holder_keys: &keys, f: 1 };
    if state.last_point().is_none_or(|p| p.block != at)
        || !epoch.authenticated_at(native, at)?
        || roster.root().ok() != Some(grant.round.roster_root.as_bytes())
        || grant.channel_keys.contains(&[0; 2592])
        || grant.channel_keys.iter().collect::<std::collections::BTreeSet<_>>().len() != grant.channel_keys.len()
        || grant.channel_keys.iter().any(|key| epoch.channels.iter().flatten().any(|old| *old == channel_commitment(key)))
        || grant.authority_anchor != epoch.activated_at
        || grant.holder_keys != epoch.keys
    {
        return Err(invalid("GC2 selected calendar changed its generation or authorized seats"));
    }
    Ok(())
}

/// Select capacity from the original signed source, not the later acceptance
/// clock. This also keeps an old PLAN6 resumable after the capacity fence.
fn capacity_policy_at_source(
    profile: Gc2Profile,
    source_daa: u64,
    generation: u64,
    assignment: Hash64,
    policy: Hash64,
    version: u16,
) -> io::Result<Option<crate::palw_gc2::capacity_v1::IsolatedCapacityV1>> {
    let Some(capacity) = profile.capacity() else {
        return Ok(None);
    };
    let expected = crate::palw_gc2::shared_court_schedule::funding_policy_id_for_cohort(profile, source_daa, generation, assignment)?;
    if policy != expected || (policy == capacity.funding_policy_id && version != super::plan2::EVENT_VERSION) {
        return Err(invalid("selected calendar capacity differs from its original cohort contract"));
    }
    Ok((policy == capacity.funding_policy_id).then_some(capacity))
}

/// The ordinary signer quote and accepting fold share this source/cohort
/// boundary. Knowing a capacity ID alone cannot grant its new service scope.
fn verify_capacity_scope(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    source: PalwBlockContextV2,
    policy: &FundingPolicy,
    version: u16,
) -> io::Result<()> {
    let Some(profile) = params.isolated_gc2_profile() else {
        return Err(invalid("selected capacity source has no protocol profile"));
    };
    if let Some(activation) = profile.public_activation() {
        if let Some(adoption) = activation.adoption_v2 {
            let Some(RoleSource::Common(epoch)) = RoleSource::selected(state)? else {
                return Err(invalid("public PLAN6 source has no authenticated successor"));
            };
            let rules = activation.rules;
            if version != super::plan2::EVENT_VERSION
                || source.daa_score < activation.manifest.activation_daa
                || epoch.epoch_number <= rules.predecessor_generation
                || (epoch.epoch_number == rules.predecessor_generation + 1 && epoch.assignment != rules.first_assignment)
                || policy.id()? != activation.manifest.dealer.capacity_policy
                || state.gc2_public_activation()? != Some(activation)
                || !native.palw_gc2_checked_ancestor_v1(adoption.adoption_parent.block, source.block)?
            {
                return Err(invalid("public PLAN6 does not bind its adopted calendar, funding or successor source"));
            }
        }
    }
    if profile.capacity().is_none() {
        return Ok(());
    }
    let Some(RoleSource::Common(epoch)) = RoleSource::selected(state)? else {
        return Err(invalid("selected capacity source has no authenticated cohort"));
    };
    if let Some(capacity) =
        capacity_policy_at_source(profile, source.daa_score, epoch.epoch_number, epoch.assignment, policy.id()?, version)?
    {
        if state.gc2_capacity()? != Some(capacity)
            || !native.palw_gc2_checked_ancestor_v1(capacity.adoption_anchor.block, source.block)?
        {
            return Err(invalid("selected capacity quote lacks its authenticated adoption ancestor"));
        }
    }
    Ok(())
}

/// Reopen the original signed allocation at the prospective DEAL parent. The
/// caller validating a carrier separately checks all eight consents and UTXOs.
pub(in crate::palw_state_v2) fn event_funding_parent(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    accepted_daa: u64,
    booking: &super::conditional::ConditionalBooking,
    booked: &SelectedAllocation,
    grant: &DealerGrant,
    policy: &FundingPolicy,
) -> io::Result<CheckedParent> {
    let point = state
        .last_point()
        .filter(|p| p.block == parent)
        .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "GC2 funding parent unavailable"))?;
    if booked.version != super::plan2::EVENT_VERSION
        || !event_selected(params, state, accepted_daa)?
        || point.daa_score > accepted_daa
        || accepted_daa >= grant.round.release_from_daa
        || point.blue_score >= grant.exchange_from_blue
    {
        return Err(invalid("GC2 funding is outside its signed isolated cohort or clock window"));
    }
    let (limit, _) = super::shared_supply::selected_edge_limits(params, accepted_daa)?;
    let (point, edges, _) = origin(native, booked.origin, parent, limit)?;
    verify_funding_cohort(native, state, parent, grant)?;
    verify_capacity_scope(params, native, state, point, policy, booked.version)?;
    let checked = CheckedParent::new(params, accepted_daa, point, edges, booked.version)?;
    checked.recheck(state, accepted_daa, grant, policy, booking, booked.commitment()?, Some(grant.reserved_capacity), None)?;
    Ok(checked)
}

/// Read-only signer preflight. The result identifies the paid original PLAN,
/// its profile, and its unchanged allocation on this selected funding parent.
pub fn review_event_funding(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    reservation: Hash64,
    candidate_blue: u64,
    accepted_daa: u64,
) -> io::Result<(Hash64, Hash64, Hash64)> {
    let route = state.kernel_route().ok_or_else(|| invalid("GC2 selected funding route missing"))?;
    let pending = super::plan2::read_pending(route, reservation)?.ok_or_else(|| invalid("GC2 pending PLAN6 missing"))?;
    let auth = super::plan2::opening(route, &pending)?
        .filter(|a| a.version == super::plan2::EVENT_VERSION && a.reservation == reservation)
        .ok_or_else(|| invalid("GC2 funding review requires the original paid PLAN6"))?;
    if candidate_blue >= pending.grant.exchange_from_blue {
        return Err(invalid("the current GC2 funding candidate has reached the signed exchange opening"));
    }
    if state.gc2_dealer_freeze_authorization(reservation)?.is_some()
        || !native.palw_gc2_checked_ancestor_v1(auth.accepted_block, parent)?
    {
        return Err(invalid("GC2 plan is funded or outside the selected funding branch"));
    }
    let booking = super::conditional::read(route, reservation)?.ok_or_else(|| invalid("GC2 original funding booking missing"))?;
    let booked = super::selected_slots::read(route, reservation)?.ok_or_else(|| invalid("GC2 original funding allocation missing"))?;
    event_funding_parent(params, native, state, parent, accepted_daa, &booking, &booked, &pending.grant, &pending.policy)?;
    Ok((auth.protocol_profile, auth.transaction, booked.commitment()?))
}

/// Bounded selected-state observation for operators. Free capacity is evaluated
/// at the supplied candidate coordinates; execution still checks the real body.
pub fn conditional_status(
    state: &PalwChainStateV2,
    tip: Hash64,
    reservation: Hash64,
    blue: u64,
    daa: u64,
) -> io::Result<Option<serde_json::Value>> {
    let at = state
        .last_point()
        .filter(|at| at.block == tip)
        .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "conditional status tip unavailable"))?;
    if blue <= at.blue_score || daa < at.daa_score {
        return Err(invalid("conditional GC2 status requires candidate clocks after the selected parent"));
    }
    let Some(route) = state.kernel_route() else { return Ok(None) };
    let Some(pending) = super::plan2::read_pending(route, reservation)? else {
        let Some(raw) = route.aux.get(&(super::TABLE, super::key(super::TERMINAL_RECEIPT, reservation))) else { return Ok(None) };
        // Earlier compact receipts omit the wire version. The conditional
        // slot tombstone independently identifies a retired PLAN6 pair.
        let (deadline, settled, budget): (u64, u64, Hash64) = borsh::from_slice(raw)?;
        if settled <= deadline || settled > at.daa_score || budget == Hash64::default() {
            return Err(invalid("unactivated terminal differs from the selected state clock"));
        }
        let pair = super::selected_slots::conditional_claim_sources(route, reservation)?;
        let version = pair.map(|_| super::plan2::EVENT_VERSION);
        let claim_use = pair.map(|(claim, blocks)| {
            serde_json::json!({
                "claim":claim, "originalBlock":blocks[0], "g14Block":blocks[1]
            })
        });
        return Ok(Some(serde_json::json!({"statusViewVersion":6,"version":version,"point":tip,"stateDaa":at.daa_score,
            "candidateBlue":blue,"candidateDaa":daa,"reservation":reservation,"status":"unactivatedTerminal","claimUse":claim_use,
            "evidenceDeadlineDaa":deadline,"settledDaa":settled,"serviceBudget":budget})));
    };
    let Some(auth) = super::plan2::opening(route, &pending)?.filter(|a| a.version == super::plan2::EVENT_VERSION) else {
        return Ok(None);
    };
    let booking = super::conditional::read(route, reservation)?.ok_or_else(|| invalid("conditional GC2 quota is missing"))?;
    let layout =
        super::selected_slots::read(route, reservation)?.ok_or_else(|| invalid("conditional GC2 service layout is missing"))?;
    let progress = state.gc2_event_stage_state(reservation)?.ok_or_else(|| invalid("conditional GC2 stage cursor is missing"))?;
    let live = state.gc2_selected_service_status(reservation)?.ok_or_else(|| invalid("conditional GC2 service status is missing"))?;
    let funded = state.gc2_dealer_freeze_authorization(reservation)?.is_some();
    let round = &pending.grant.round;
    let activated = state.gc2_dealer_slot_was_activated(round.slot);
    let (claim, claim_blocks) = super::selected_slots::conditional_claim_sources(route, reservation)?
        .ok_or_else(|| invalid("conditional GC2 claim cursor is missing"))?;
    let first_unclosed = progress.closed.iter().position(Option::is_none);
    let room = match progress.next_stage {
        Some(stage) if live && funded && activated => Some(state.gc2_conditional_service_at(reservation, blue, daa, stage)?),
        _ => None,
    };
    let status = if progress.closed[6].is_some() {
        "servicesCompleted"
    } else if !live {
        "unsuccessful"
    } else if !funded {
        "awaitingEightPartyFunding"
    } else if !activated {
        "awaitingActivation"
    } else if room == Some(false) {
        "waitingForSharedCapacityOrEligibility"
    } else if room == Some(true) {
        "candidateEligibleSubjectToCarrierChecks"
    } else {
        "waitingForAcceptedPredecessorOrStageOpening"
    };
    let stages: Vec<_> = booking
        .stages()
        .iter()
        .enumerate()
        .map(|(i, stage)| {
            let close = progress.closed[i].map(|cut| serde_json::json!({"block":cut.block,"blue":cut.blue_score,"daa":cut.daa_score}));
            serde_json::json!({"stage":i,"unitQuota":stage.units,"sourceDaa":stage.earliest,"deadlineDaa":stage.deadline,
            "minimumPredecessorEdges":stage.delay,"closedAt":close})
        })
        .collect();
    let failed = progress.failed_at.map(|(stage, cut)| {
        serde_json::json!({
        "stage":stage,"block":cut.block,"blue":cut.blue_score,"daa":cut.daa_score})
    });
    let seats = pending.grant.holder_keys.each_ref().map(|k| kaspa_hashes::blake2b_512_address_payload(k));
    let mut view = serde_json::json!({"statusViewVersion":6,"version":auth.version,"point":tip,"stateBlue":at.blue_score,"stateDaa":at.daa_score,
        "candidateBlue":blue,"candidateDaa":daa,"profile":auth.protocol_profile,"reservation":reservation,
        "slot":round.slot,"signedOrigin":layout.origin,"commitment":layout.commitment()?,"conditions":layout.conditional});
    let execution = serde_json::json!({
        "sourceUnits":progress.source_units,"paidUnits":progress.paid_units,"emptyOpportunities":progress.empty_opportunities,
        "failedAt":failed,"status":status,"funded":funded,"activated":activated,
        "claimUse":{"claim":claim,"originalBlock":claim_blocks[0],"g14Block":claim_blocks[1]},"nextUnclosedStage":first_unclosed,"nextEligibleStage":progress.next_stage,
        "sharedCapacityAtCandidate":room,"stages":stages,"authorityAnchor":pending.grant.authority_anchor,"holderKeyHashes":seats,
        "acceptedPlan":auth.transaction,"planAcceptedAt":auth.accepted_block,"deadlineExclusiveDaa":round.deadline_exclusive_daa});
    if let (serde_json::Value::Object(fields), serde_json::Value::Object(execution)) = (&mut view, execution) {
        fields.extend(execution);
    }
    Ok(Some(view))
}

#[allow(clippy::too_many_arguments)]
pub fn quote(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    anchor: Hash64,
    accepted_daa: u64,
    grant: &DealerGrant,
    policy: &FundingPolicy,
    windows: &[StageWindow; 7],
    exclude: Option<Hash64>,
    version: u16,
) -> io::Result<(SelectedAllocation, PalwBlockContextV2, u64)> {
    let tip = state.last_point().ok_or_else(|| invalid("selected calendar lacks its native parent"))?;
    let profile =
        params.isolated_gc2_profile_at(tip.daa_score).ok_or_else(|| invalid("selected calendar requires an isolated GC2 profile"))?;
    if accepted_daa < tip.daa_score
        || !crate::palw_tb1::split_contract::active(params, tip.daa_score)
        || !crate::palw_tb1::split_contract::on_held_history(params, native, anchor)?
        || grant.round.profile != profile.dealer_id()
        || grant.round.genesis != profile.manifest().genesis
        || grant.round.network != profile.manifest().network
        || grant.round.slot == Hash64::default()
        || !crate::palw_gc2::shared_court_schedule::is_shared_id_for_profile(profile, policy.id()?)
        || tip.blue_score >= grant.exchange_from_blue
        || accepted_daa >= grant.round.release_from_daa
    {
        return Err(invalid("selected calendar quote is outside its original funding scope"));
    }
    let (limit, _) = super::shared_supply::selected_edge_limits(params, accepted_daa)?;
    let (origin, distance, child) = origin(native, anchor, tip.block, limit)?;
    verify_funding_cohort(native, state, tip.block, grant)?;
    verify_capacity_scope(params, native, state, origin, policy, version)?;
    let mut pinned = None;
    if let Some(child) = child {
        let mut checked = false;
        native.palw_gc2_read_parent_state_v1(tip.block, child, &mut |source| {
            if checked {
                return Err(invalid("duplicate source cohort"));
            }
            verify_funding_cohort(native, source, anchor, grant)?;
            verify_capacity_scope(params, native, source, origin, policy, version)?;
            if version == super::plan2::EVENT_VERSION && exclude.is_none() {
                pinned = Some(source.quote_selected_dealer_calendar(
                    params,
                    origin,
                    0,
                    origin.daa_score,
                    grant,
                    policy,
                    windows,
                    None,
                    version,
                )?);
            }
            checked = true;
            Ok(())
        })?;
        if !checked {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "source cohort unavailable"));
        }
    }
    let allocation = if version == super::plan2::EVENT_VERSION && exclude.is_none() {
        let layout = match pinned {
            Some(layout) => layout,
            None => {
                state.quote_selected_dealer_calendar(params, origin, 0, origin.daa_score, grant, policy, windows, None, version)?
            }
        };
        let (stages, legacy_bytes) =
            PalwChainStateV2::prospective_dealer_stages_for_version(params, policy, windows, accepted_daa, version)?;
        let retained = super::conditional::selected_retention(policy, legacy_bytes, version)?;
        let (max_edges, step) = super::shared_supply::selected_edge_limits(params, accepted_daa)?;
        super::shared_supply::check_selected_layout(
            state,
            origin,
            distance,
            accepted_daa,
            grant,
            policy,
            &stages,
            retained,
            max_edges,
            step,
            params.max_block_mass,
            None,
            &layout,
        )?;
        layout
    } else {
        state.quote_selected_dealer_calendar(params, origin, distance, accepted_daa, grant, policy, windows, exclude, version)?
    };
    Ok((allocation, origin, distance))
}

pub(super) fn check_plan(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    plan: &DealerPlan,
    accepted_daa: u64,
    signed: super::plan2::SignedAssignment,
) -> io::Result<(SelectedAllocation, PalwBlockContextV2, u64)> {
    let result = quote(
        params,
        native,
        state,
        plan.terms.parent,
        accepted_daa,
        &plan.funding.grant,
        &plan.funding.policy,
        &plan.terms.stages,
        None,
        signed.version,
    )?;
    if result.0.commitment()? != signed.commitment {
        return Err(invalid("GC2 selected allocation differs from the signed commitment"));
    }
    Ok(result)
}

#[cfg(test)]
mod capacity_tests {
    use super::*;

    #[test]
    fn signer_scope_uses_original_source_and_exact_successor_consent() {
        let (base, capacity) = crate::palw_gc2::capacity_v1::fixture();
        let profile = base.with_capacity(capacity).unwrap();
        let old = crate::palw_gc2::shared_court_schedule::funding_policy_id_for_manifest(profile.manifest(), capacity.activation_daa)
            .unwrap();
        let generation = capacity.rules.predecessor_generation;
        let assignment = capacity.rules.first_assignment;
        let new = capacity.funding_policy_id;
        // A late current parent does not rewrite the earlier source contract.
        assert_eq!(
            capacity_policy_at_source(
                profile,
                capacity.activation_daa - 1,
                generation + 1,
                assignment,
                old,
                super::super::plan2::EVENT_VERSION
            )
            .unwrap(),
            None
        );
        assert_eq!(
            capacity_policy_at_source(
                profile,
                capacity.activation_daa,
                generation,
                capacity.rules.predecessor_assignment,
                old,
                super::super::plan2::EVENT_VERSION
            )
            .unwrap(),
            None
        );
        assert!(
            capacity_policy_at_source(
                profile,
                capacity.activation_daa,
                generation,
                capacity.rules.predecessor_assignment,
                new,
                super::super::plan2::EVENT_VERSION
            )
            .is_err()
        );
        assert!(
            capacity_policy_at_source(
                profile,
                capacity.activation_daa,
                generation + 1,
                assignment,
                old,
                super::super::plan2::EVENT_VERSION
            )
            .is_err()
        );
        assert_eq!(
            capacity_policy_at_source(
                profile,
                capacity.activation_daa,
                generation + 1,
                assignment,
                new,
                super::super::plan2::EVENT_VERSION
            )
            .unwrap(),
            Some(capacity)
        );
        assert!(
            capacity_policy_at_source(
                profile,
                capacity.activation_daa,
                generation + 1,
                assignment,
                new,
                super::super::plan2::SELECTED_VERSION
            )
            .is_err()
        );
        assert!(
            capacity_policy_at_source(
                profile,
                capacity.activation_daa,
                generation + 1,
                Hash64::from_u64_word(999),
                new,
                super::super::plan2::EVENT_VERSION
            )
            .is_err()
        );
    }
}
