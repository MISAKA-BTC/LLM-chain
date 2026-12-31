use super::*;
use crate::{
    api::ConsensusApi,
    palw_gc2::{
        CertificationSubject, WorkContext,
        attestation::{FrozenSelection, GateCAssignment, PanelRegistration, Participant},
        draw::{DrawPolicy, ReservedSeat, SeedMaterial, SharedPanelCandidate},
    },
    palw_native_resource_v1::{
        NativeCoverageV1, NativeHeapV1, NativeRetainedV1, TirNativeRequestsV1, reserve_native_pending_requests_v1,
    },
    palw_tb1::{
        publication::gc2::{GateCHistory, GateCRound, VerifiedGateCRelease},
        qualification::Tb1Qualification,
    },
};
use std::sync::Arc;

#[derive(Debug, Eq, PartialEq)]
struct FrozenPanelData {
    work: WorkContext,
    subject: CertificationSubject,
    authenticated_exec: Hash64,
    computation: crate::palw_gc2::CanonicalComputation,
    selection: FrozenSelection,
    policy: DrawPolicy,
    history: GateCHistory,
    parent: Hash64,
    members: Vec<FrozenMember>,
    positions: u64,
}
/// Process-local owner; restoring it always repeats native history and lot
/// authentication. It has no Borsh/serde decoder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Gc2PanelFreeze {
    profile: crate::palw_gc2::profile::Gc2Profile,
    inner: Arc<NativeRetainedV1<FrozenPanelData>>,
}
impl Gc2PanelFreeze {
    pub fn profile(&self) -> crate::palw_gc2::profile::Gc2Profile {
        self.profile
    }
    pub fn authenticated_exec(&self) -> Hash64 {
        self.inner.authenticated_exec
    }
    pub fn computation(&self) -> &crate::palw_gc2::CanonicalComputation {
        &self.inner.computation
    }
    pub fn work(&self) -> &WorkContext {
        &self.inner.work
    }
    pub fn subject(&self) -> &CertificationSubject {
        &self.inner.subject
    }
    pub fn selection(&self) -> &FrozenSelection {
        &self.inner.selection
    }
    pub fn policy(&self) -> &DrawPolicy {
        &self.inner.policy
    }
    pub fn history(&self) -> GateCHistory {
        self.inner.history
    }
    pub fn security_parent(&self) -> Hash64 {
        self.inner.parent
    }
    pub fn with_assignment<T>(
        &self,
        release: &VerifiedGateCRelease,
        visitor: impl FnOnce(&GateCAssignment<'_>) -> io::Result<T>,
    ) -> io::Result<T> {
        let mut q = TirNativeRequestsV1::new();
        q.exact_v1::<SharedPanelCandidate<'_>>(self.inner.members.len() as u64)
            .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e.to_string()))?;
        // prepare_draw and assignment each use bounded trees and per-position
        // storage; this owner retains the temporary capacity until visitor exits.
        let seats = u64::from(self.inner.selection.threshold.seats());
        q.add_v1(
            crate::palw_gc2::draw::native_draw_requests(self.inner.members.len() as u64, self.inner.positions, seats)
                .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e.to_string()))?,
        )
        .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e.to_string()))?;
        q.add_v1(
            crate::palw_gc2::attestation::native_assignment_requests(self.inner.members.len() as u64, seats)
                .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e.to_string()))?,
        )
        .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e.to_string()))?;
        let _owner =
            reserve_native_pending_requests_v1(q.bytes_v1()).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e.to_string()))?;
        let candidates = candidates(&self.inner);
        let draw = crate::palw_gc2::draw::derive_draw(self.selection(), self.policy(), &candidates, release)
            .map_err(|_| invalid("GC2 native frozen draw cannot be reconstructed"))?;
        let assignment = GateCAssignment::new(
            self.work(),
            self.subject(),
            self.inner.authenticated_exec,
            &self.inner.computation,
            self.selection(),
            &draw,
        )
        .map_err(|_| invalid("GC2 native assignment differs from Original or positive threshold"))?;
        visitor(&assignment)
    }
}
fn candidates(data: &FrozenPanelData) -> Vec<SharedPanelCandidate<'_>> {
    data.members
        .iter()
        .map(|member| SharedPanelCandidate {
            registration: &member.registration,
            active: true,
            mature_at_epoch: member.mature_at_epoch,
            supports_replay: true,
            eligible_stake: member.eligible_stake,
            reservations: &member.reservations,
        })
        .collect()
}
#[derive(Debug, Eq, PartialEq)]
struct FrozenMember {
    registration: PanelRegistration,
    mature_at_epoch: u64,
    eligible_stake: u64,
    reservations: Vec<ReservedSeat>,
}
impl PanelEnrollmentOriginV2 {
    pub fn binds_transaction_v2(&self, transaction: &crate::tx::Transaction) -> io::Result<bool> {
        Ok(self.transaction == transaction.id()
            && self.actual_fee > 0
            && packet_hash(&transaction.payload)? == self.packet_commitment
            && digest(b"MISAKA/PALW/GC2/panel-admission-inputs/v2", &transaction.inputs.as_slice())? == self.fee_inputs_commitment)
    }
}
impl NativeHeapV1 for Gc2PanelFreeze {
    fn native_heap_v1(&self, path: &str) -> NativeCoverageV1 {
        self.inner.native_heap_v1(path)
    }
}
crate::palw_native_resource_v1::native_struct!(FrozenPanelData;work,subject,authenticated_exec,computation,selection,policy,history,parent,members,positions);

crate::palw_native_resource_v1::native_struct!(FrozenMember;registration,mature_at_epoch,eligible_stake,reservations);
crate::palw_native_resource_v1::native_struct!(GateCHistory;preparation,original,g14);

/// The published upper deadline and the independent P2 replay service limit
/// still apply to event-based dealer publication. A confirmed seed certificate
/// is separately required before a panel can submit a replay attestation.
fn replay_opening(conditional: bool, close_daa: u64, original_start: u64, end: u64, limit: u64) -> io::Result<u64> {
    if end.checked_sub(original_start).is_none_or(|span| span == 0 || span > limit) {
        return Err(invalid("GC2 replay interval exceeds the original P2 limit"));
    }
    let start = if conditional { close_daa.max(end.saturating_sub(limit)) } else { original_start };
    if start >= end {
        return Err(invalid("GC2 selected close leaves no replay interval"));
    }
    Ok(start)
}

#[allow(clippy::too_many_arguments)]
pub fn prepare_gc2_panel_freeze(
    params: &crate::config::params::Params,
    native: &dyn ConsensusApi,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    claim: Hash64,
    round: &GateCRound,
    preparation: Hash64,
    qualified: &Tb1Qualification<'_>,
) -> io::Result<Gc2PanelFreeze> {
    let (profile, state_params) = selected(params, point.daa_score)?;
    let epoch_length = state_params.epoch_length();
    if epoch_length == 0 {
        return Err(invalid("P2 native epoch length is zero"));
    }
    let selected = parent.last_point().ok_or_else(|| pending("GC2 freeze parent state absent"))?.block;
    let source = parent.gc2_original_source(claim)?.ok_or_else(|| invalid("GC2 freeze cannot upgrade an old Original"))?;
    let receipt = parent.gc2_selected_original_receipt(claim)?.ok_or_else(|| invalid("GC2 freeze lacks original G14 approval"))?;
    source.check_manifest(profile.manifest())?;
    round.check_protocol_scope(profile, &source.work)?;
    if receipt.original_block != source.original_block
        || source.subject.original_id != claim
        || receipt.subject != source.subject.subject_id().map_err(|_| invalid("invalid P2 original subject"))?
        || !native.palw_gc2_checked_ancestor_v1(source.original_block, receipt.g14_block)?
    {
        return Err(invalid("P2 original and G14 approval do not share their accepted history"));
    }
    if round.slot != source.work.registration_slot_key
        || preparation == Hash64::default()
        || round.deadline_exclusive_daa > source.deadline
    {
        return Err(invalid("GC2 freeze changes its original EXEC slot, selected work, or deadlines"));
    }
    let conditional = if let Some(id) = parent.gc2_conditional_original_id(round.slot)? {
        let route = parent.kernel_route().ok_or_else(|| pending("GC2 conditional freeze parent state absent"))?;
        let funding = super::super::gc2_dealer_lifecycle::plan2::read_pending(route, id)?
            .ok_or_else(|| invalid("GC2 conditional close lost its signed funding"))?;
        if funding.grant.round != *round
            || super::super::gc2_dealer_lifecycle::selected_slots::completed_claim(route, id)? != Some(claim)
            || parent.gc2_event_stage_state(id)?.is_none_or(|cut| cut.next_stage != Some(4))
            || !parent.gc2_conditional_service_at(id, point.blue_score, point.daa_score, 4)?
        {
            return Err(invalid("GC2 conditional close does not follow its funded native predecessors"));
        }
        true
    } else {
        false
    };
    let replay_from_daa = replay_opening(
        conditional,
        point.daa_score,
        round.release_from_daa,
        round.deadline_exclusive_daa,
        profile.manifest().certification.max_replay_window_daa,
    )?;
    for block in [source.original_block, receipt.g14_block, preparation] {
        if !native.palw_gc2_checked_ancestor_v1(block, selected)? {
            return Err(invalid("GC2 freeze source is outside strict selected history"));
        }
    }
    // Reopen the signatures on their native bodies. A matching imported row
    // identifies the source but cannot stand in for the owner or G14 signer.
    let body = super::super::gc2_dealer_publication::checked_source_body(native, source.original_block)?;
    let exec_body = super::super::gc2_dealer_publication::checked_source_body(native, source.work.execution_anchor)?;
    let award = crate::palw_model_market_v1::moe2::award_reference::Moe2AwardSource::from_transactions(body.transactions.iter())
        .map_err(|_| invalid("GC2 historical Original lacks its paid registration reference"))?;
    if award.reference.claim != claim
        || award.reference.close != exec_body.hash()
        || award.reference.attempt != crate::palw_gc2::container_attempt_label(source.subject.attempt)
    {
        return Err(invalid("GC2 historical Original changes its paid EXEC reference"));
    }
    let (original, _, funding, _) = crate::palw_tb1::qf1_original_carrier::authenticate_certified_original(
        &source.work.network_id.as_bytes(),
        parent,
        award,
        &exec_body,
        &body,
    )
    .map_err(|_| invalid("GC2 historical Original owner, registration or ticket differs"))?;
    source.check_carrier(&original).map_err(|_| invalid("GC2 historical Original differs from the full-width binding"))?;
    if Hash64::from_bytes(funding) != source.funding_ref {
        return Err(invalid("GC2 Original changed its funding reference"));
    }
    let g14 = super::super::gc2_dealer_publication::checked_source_body(native, receipt.g14_block)?;
    let mut verified = false;
    native.palw_gc2_read_parent_state_v1(selected, receipt.g14_block, &mut |prior| {
        let before = prior.last_point().ok_or_else(|| pending("GC2 G14 exact prestate unavailable"))?.block;
        let approval = prior
            .qf1_panel_reply_for_candidate(source.work.network_id.as_bytes(), claim, before, &g14)
            .ok_or_else(|| invalid("GC2 G14 source does not carry the original authorized panel reply"))?;
        let duty = prior.qf1_panel_draw(claim).ok_or_else(|| invalid("GC2 original G14 duty unavailable"))?;
        if verified
            || approval.original() != claim
            || approval.original_block() != source.original_block
            || approval.selected_parent() != before
            || approval.accepting_block() != g14.hash()
            || super::super::gc2_original_receipt::g14_approval(&source, &duty)? != receipt.g14_approval
        {
            return Err(invalid("GC2 historical G14 proof changes the selected duty"));
        }
        verified = true;
        Ok(())
    })?;
    if !verified {
        return Err(pending("GC2 selected G14 source state unavailable"));
    }
    let rules = profile.manifest().certification;
    let registry = parent.gc2_panel_population_checked_v2(params, source.work.registration_id, source.work.exec_slot)?;
    if registry.retained_until() < round.deadline_exclusive_daa
        || registry.state_point().block != selected
        || registry.state_root() != parent.state_root()
    {
        return Err(invalid("P2 freeze changes the booked state or original retention"));
    }
    let population = u64::from(registry.member_count());
    let mut positions = 0u64;
    registry.for_each(|member| {
        positions = positions
            .checked_add(u64::from(member.opening.packet.terms.gate_c_positions))
            .ok_or_else(|| invalid("P2 frozen position count overflow"))?;
        Ok(())
    })?;
    let mut requests = TirNativeRequestsV1::new();
    requests
        .exact_v1::<FrozenMember>(population)
        .and_then(|_| requests.exact_v1::<ReservedSeat>(positions))
        .and_then(|_| requests.exact_v1::<SharedPanelCandidate<'_>>(population))
        .and_then(|_| {
            requests.add_v1(crate::palw_gc2::draw::native_draw_requests(
                population,
                positions,
                u64::from(profile.threshold().seats()),
            )?)
        })
        .and_then(|_| requests.add_v1((std::mem::size_of::<FrozenPanelData>() + 128) as u64))
        .map_err(pending)?;
    let owner = reserve_native_pending_requests_v1(requests.bytes_v1()).map_err(pending)?;
    let route = parent.kernel_route.as_ref().ok_or_else(|| pending("P2 historical state unavailable"))?;
    let draw = parent.qf1_panel_draw(claim).ok_or_else(|| invalid("GC2 freeze actual G14 duty absent"))?;
    if draw.selected.len() != 1 {
        return Err(invalid("GC2 freeze G14 role is not the original one-seat duty"));
    }
    let producer = parent
        .qf1_original_producer(claim, source.original_block)
        .and_then(|b| parent.bond(&b))
        .ok_or_else(|| invalid("GC2 freeze actual Original producer absent"))?;
    let producer_key = libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(
        producer.pubkey.as_slice().try_into().map_err(|_| invalid("GC2 Original producer key malformed"))?,
    );
    let miner = Participant { actor: crate::palw_tb1::panel_reply_carrier::actor_id(&producer_key), operator: producer.operator_id };
    let mut members = Vec::new();
    members.try_reserve_exact(registry.member_count() as usize).map_err(pending)?;
    let mut g14_attestor = None;
    registry.for_each(|member| {
        let terms = &member.opening.packet.terms;
        if terms.resource_envelope != source.work.resource_envelope
            || terms.retention_until_daa < round.deadline_exclusive_daa
            || !(terms.not_before_daa..terms.until_daa_exclusive).contains(&point.daa_score)
        {
            return Err(invalid("P2 signed duties do not cover the frozen work"));
        }
        native.palw_gc2_check_panel_origin_v2(selected, &member.opening.origin)?;
        let mature_at_epoch = member.mature_at_epoch(params, epoch_length)?;
        let registration = terms.registration(member.operator, epoch_length)?;
        if registration.participant().actor == draw.selected[0] {
            let (scope, panel, lot, _) = selected_g14_lot_v2(parent, claim, terms.bond)
                .map_err(state_error)?
                .ok_or_else(|| invalid("P2 selected G14 native duty missing"))?;
            let assigned: Option<Hash64> =
                route.aux.get(&(TABLE, member_key(G14_CLAIM, scope, panel))).map(|raw| borsh::from_slice(raw)).transpose()?;
            if scope != registry.scope()
                || panel != registration.panel_id
                || lot != member.g14_lot
                || assigned != Some(claim)
                || g14_attestor.replace(registration.participant()).is_some()
            {
                return Err(invalid("P2 selected G14 role or original native responsibility differs"));
            }
        }
        let mut reservations = Vec::new();
        reservations.try_reserve_exact(usize::from(terms.gate_c_positions)).map_err(pending)?;
        let mut eligible_stake = 0u64;
        for index in 0..terms.gate_c_positions {
            let seat = member.gate_c_reservation(index)?;
            if seat.liability != terms.position_liability(index)? {
                return Err(invalid("P2 real Gate C lot differs from signed position liability"));
            }
            eligible_stake = eligible_stake.checked_add(seat.liability).ok_or_else(|| invalid("P2 frozen capital overflow"))?;
            reservations.push(seat);
        }
        if eligible_stake != member.gate_c_capital || eligible_stake != terms.gate_c_capital {
            return Err(invalid("P2 independent reservations do not cover all signed capital"));
        }
        members.push(FrozenMember { registration, mature_at_epoch, eligible_stake, reservations });
        Ok(())
    })?;
    let g14_attestor = g14_attestor.ok_or_else(|| invalid("P2 G14 actor not present in the booked common population"))?;
    let exec = parent
        .tb1_exec_close_receipt(source.work.execution_anchor)
        .ok_or_else(|| invalid("GC2 freeze original EXEC close receipt absent"))?;
    let pair = parent
        .tb1_prepared_mining_pair(exec.preparation, selected)?
        .ok_or_else(|| invalid("GC2 freeze original independent EXEC/PANEL material absent"))?;
    let resources = registry.resources_and_cost();
    let original_deadlines =
        (source.work.expiry_policy, source.open_daa, source.deadline, round.release_from_daa, round.deadline_exclusive_daa);
    let deadline_contract = if conditional {
        digest(
            b"MISAKA/PALW/GC2/conditional-original-replay-deadlines/v6",
            &(original_deadlines, round.round_ref()?, selected, point.daa_score, point.blue_score, replay_from_daa),
        )?
    } else {
        digest(b"MISAKA/PALW/GC2/native-original-replay-deadlines/v1", &original_deadlines)?
    };
    let policy = DrawPolicy {
        freeze_position: round.freeze_position_for_contract(point.daa_score, point.blue_score, conditional)?,
        exec: SeedMaterial { session: Hash64::from_bytes(pair.exec().id()), material: Hash64::from_bytes(pair.exec_qual()) },
        g14_panel: SeedMaterial { session: Hash64::from_bytes(pair.panel().id()), material: Hash64::from_bytes(pair.panel_qual()) },
        gate_c: round.prepared_source(qualified)?,
        resources_and_cost: resources,
        minimum_liability_per_seat: rules.minimum_liability_per_position,
        max_population: rules.max_population,
        max_reservations_per_panel: rules.max_reservations_per_panel,
    };
    let history = GateCHistory { preparation, original: source.original_block, g14: receipt.g14_block };
    let assignment = digest(
        b"MISAKA/PALW/GC2/native-one-shot-assignment/v1",
        &(profile.id(), round.round_ref()?, source.work.registration_slot_key, claim, receipt.g14_approval, preparation, selected),
    )?;
    let selection = FrozenSelection {
        subject_id: receipt.subject,
        execution_context_id: receipt.execution_context,
        assignment_id: assignment,
        g14_approval: receipt.g14_approval,
        miner,
        g14_attestor,
        population_root: Hash64::default(),
        selection_epoch: point.daa_score / epoch_length,
        selection_rule: policy.selection_rule().map_err(|_| invalid("GC2 native draw policy malformed"))?,
        resources_and_cost: resources,
        deadline_contract,
        material_manifest_root: digest(
            b"MISAKA/PALW/GC2/native-original-replay-material/v1",
            &(source.work.model_artifact, source.work.model_descriptor, source.subject.roots, source.subject.counts),
        )?,
        replay_from_daa,
        replay_until_daa_exclusive: round.deadline_exclusive_daa,
        threshold: profile.threshold(),
    };
    let mut data = FrozenPanelData {
        work: source.work,
        subject: source.subject,
        authenticated_exec: source.authenticated_exec,
        computation: source.computation,
        selection,
        policy,
        history,
        parent: selected,
        members,
        positions,
    };
    data.selection.population_root =
        crate::palw_gc2::draw::population_root(&candidates(&data)).map_err(|_| invalid("GC2 native common population malformed"))?;
    crate::palw_gc2::draw::prepare_draw(&data.selection, &data.policy, &candidates(&data))
        .map_err(|_| invalid("GC2 native common draw has insufficient real independent reservations"))?;
    Ok(Gc2PanelFreeze { profile, inner: Arc::new(NativeRetainedV1::from_owner_reserved_v1(data, owner)) })
}

#[cfg(test)]
mod replay_window_tests {
    use super::*;

    #[test]
    fn actual_close_can_open_only_the_original_bounded_replay_service() {
        assert_eq!(replay_opening(false, 101, 145, 180, 70).unwrap(), 145);
        assert_eq!(replay_opening(true, 101, 145, 180, 70).unwrap(), 110);
        assert_eq!(replay_opening(true, 120, 145, 180, 70).unwrap(), 120);
        // A fully allocated original replay width keeps the exact lower cut.
        assert_eq!(replay_opening(true, 101, 145, 180, 35).unwrap(), 145);
        assert!(replay_opening(true, 101, 145, 180, 34).is_err());
        assert!(replay_opening(true, 180, 145, 180, 70).is_err());
        assert_eq!(replay_opening(true, 0, 1, 3, u64::MAX).unwrap(), 0);
    }
}
