//! Same-delta P2 stock/service/collateral booking. The signed quote and the
//! adopted shared Court calendar remain the only supply; no extra capacity is
//! synthesized. Members are fixed before EXEC release and before Gate C shares.
use super::*;
use crate::palw_model_market_v1::moe2::settlement::Moe2ExecSlot;
use crate::palw_tb1::{exec_registration::ExecRegistration, freeze::Tb1MiningRound, winner_capacity::ServiceVector};
use sha3::{Digest, Sha3_512};

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(in crate::palw_state_v2) struct PoolBookingV2 {
    pub version: u16,
    pub protocol_profile: Hash64,
    pub registration: Hash64,
    pub exec_slot: u64,
    pub selected_parent: Hash64,
    pub parent_inner_root: Hash64,
    pub close: PalwBlockContextV2,
    pub member_count: u32,
    pub openings_root: Hash64,
    pub full_replays: u32,
    pub material_bytes: u64,
    pub metadata_bytes: u64,
    pub service: ServiceVector,
    pub first_hard: u64,
    pub last_hard: u64,
    pub retention_until: u64,
    pub reservation: Hash64,
    pub resources_and_cost: Hash64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(in crate::palw_state_v2) struct MemberBookingV2 {
    pub version: u16,
    pub panel: Hash64,
    pub bond: PalwBondKeyV2,
    pub operator: Hash64,
    pub model: Hash64,
    pub g14_lot: u64,
    pub gate_c_first_lot: u64,
    pub gate_c_positions: u16,
    pub g14_capital: u64,
    pub gate_c_capital: u64,
}
crate::palw_native_resource_v1::native_struct!(PoolBookingV2; version, protocol_profile, registration, exec_slot, selected_parent,
    parent_inner_root, close, member_count, openings_root, full_replays, material_bytes, metadata_bytes, service, first_hard,
    last_hard, retention_until, reservation, resources_and_cost);
crate::palw_native_resource_v1::native_struct!(MemberBookingV2; version, panel, bond, operator, model, g14_lot,
    gate_c_first_lot, gate_c_positions, g14_capital, gate_c_capital);

/// Constructed only by the ordinary verified EXEC-close path, after its real
/// registered Runtime has supplied the original material and replay bounds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelExecReservationV2 {
    profile: Gc2Profile,
    scope: Hash64,
    booking: PoolBookingV2,
}
crate::palw_native_resource_v1::native_struct!(PanelExecReservationV2; profile, scope, booking);
impl PanelExecReservationV2 {
    pub fn material_bytes(&self) -> u64 {
        self.booking.material_bytes
    }
    pub fn service(&self) -> ServiceVector {
        self.booking.service
    }
}

fn row<T: BorshDeserialize>(state: &PalwChainStateV2, key: Vec<u8>) -> io::Result<Option<T>> {
    state
        .kernel_route
        .as_ref()
        .ok_or_else(|| pending("P2 native route missing"))?
        .aux
        .get(&(TABLE, key))
        .map(|raw| borsh::from_slice(raw))
        .transpose()
}
fn visit<'a>(
    state: &'a PalwChainStateV2,
    scope: Hash64,
    maximum: u32,
    apply: impl FnMut(Hash64, PanelEnrollmentOpeningV2<'a>, usize) -> io::Result<()>,
) -> io::Result<(u32, Hash64)> {
    let route = state.kernel_route.as_ref().ok_or_else(|| pending("P2 native route missing"))?;
    visit_route(route, scope, maximum, apply)
}
pub(super) fn visit_route<'a>(
    route: &'a crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    scope: Hash64,
    maximum: u32,
    mut apply: impl FnMut(Hash64, PanelEnrollmentOpeningV2<'a>, usize) -> io::Result<()>,
) -> io::Result<(u32, Hash64)> {
    let declared: u32 = route.aux.get(&(TABLE, key(COUNT, scope))).map(|raw| borsh::from_slice(raw)).transpose()?.unwrap_or(0);
    if declared > maximum {
        return Err(invalid("P2 complete population exceeds adopted bound"));
    }
    let prefix = key(ENROLLMENT, scope);
    let mut actual = 0u32;
    let mut h = Sha3_512::new()
        .chain_update(b"MISAKA/PALW/GC2/common-panel-openings/v2")
        .chain_update(scope.as_byte_slice())
        .chain_update(declared.to_le_bytes());
    for ((_, key), raw) in
        route.aux.range((TABLE, prefix.clone())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(&prefix))
    {
        actual = actual.checked_add(1).filter(|n| *n <= maximum).ok_or_else(|| invalid("P2 complete population overflows"))?;
        let id = key
            .strip_prefix(prefix.as_slice())
            .filter(|id| id.len() == 64)
            .and_then(|id| id.try_into().ok())
            .map(Hash64::from_bytes)
            .ok_or_else(|| invalid("P2 enrollment key malformed"))?;
        let opening = PanelEnrollmentOpeningV2::decode(raw)?;
        let terms = &opening.packet.terms;
        if terms.enrollment_id()? != id || super::scope(terms.protocol_profile, terms.registration_id, terms.exec_slot)? != scope {
            return Err(invalid("P2 enrollment identity differs from complete population key"));
        }
        h.update(id.as_byte_slice());
        h.update((raw.len() as u64).to_le_bytes());
        h.update(raw);
        apply(id, opening, 1 + key.len() + raw.len())?;
    }
    if actual != declared {
        return Err(invalid("P2 complete population count lost or added a row"));
    }
    Ok((actual, Hash64::from_bytes(h.finalize().into())))
}

/// Sum across every enrolled member: U = sum(1 + k), not 1 + sum(k).
/// The existing vector contains one replay; all other U-1 replays add to its
/// verification axis. Existing serial transaction peaks are unchanged.
pub(super) fn combined_demand(
    base_material: u64,
    replay_rate: u64,
    base_service: ServiceVector,
    full_replays: u32,
    metadata: u64,
) -> io::Result<(u64, ServiceVector)> {
    if full_replays == 0 || base_material == 0 || replay_rate == 0 {
        return Err(invalid("P2 original finite replay bounds missing"));
    }
    let material = base_material
        .checked_mul(u64::from(full_replays))
        .and_then(|n| n.checked_add(metadata))
        .ok_or_else(|| invalid("P2 combined retained demand overflow"))?;
    let verification = replay_rate
        .checked_mul(u64::from(full_replays - 1))
        .and_then(|n| n.checked_add(base_service.verification_units))
        .ok_or_else(|| invalid("P2 combined verification demand overflow"))?;
    Ok((material, ServiceVector { verification_units: verification, ..base_service }))
}

/// Read-only demand, recomputed from the exact selected complete population.
/// It contains no booking, signature, future block or capacity authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PanelExecDemandPreviewV2 {
    pub member_count: u32,
    pub full_replays: u32,
    pub material_bytes: u64,
    pub metadata_bytes: u64,
    pub service: ServiceVector,
    pub first_hard: u64,
    pub last_hard: u64,
    pub retention_until: u64,
}

/// A strict lower bound for an unselected future pool. Work bytes, population
/// metadata, fault rows and actual carrier peaks are deliberately omitted, so
/// success against this value is not an admission or a capacity guarantee.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MinimumPanelExecDemandV2 {
    pub full_replays: u32,
    pub material_bytes: u64,
    pub verification_units: u64,
}

fn minimum_independent_replays(seats: u16, maximum_members: u32, maximum_positions: u16) -> io::Result<u32> {
    if seats == 0 || maximum_members < 2 || maximum_positions == 0 {
        return Err(invalid("P2 bounds cannot fund an independent complete population"));
    }
    let mut best = None;
    for members in 2..=maximum_members.min(u32::from(seats) + 1) {
        // Balanced independent operators minimize the largest excluded group.
        // S - ceil(S/m) >= seats iff S >= ceil(seats*m/(m-1)).
        let positions = u64::from(seats)
            .checked_mul(u64::from(members))
            .ok_or_else(|| invalid("P2 minimum population overflow"))?
            .div_ceil(u64::from(members - 1))
            .max(u64::from(members));
        if positions.div_ceil(u64::from(members)) > u64::from(maximum_positions) {
            continue;
        }
        let total = positions
            .checked_add(u64::from(members))
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| invalid("P2 minimum replay count overflow"))?;
        best = Some(best.map_or(total, |old: u32| old.min(total)));
    }
    best.ok_or_else(|| invalid("P2 profile cannot reserve independent Gate C positions"))
}

pub fn minimum_exec_reservation_v2(
    profile: Gc2Profile,
    clock: crate::palw_tb1::winner_clock::Policy,
    split: Option<crate::palw_tb1::winner_capacity::SplitFilingPolicy>,
) -> io::Result<MinimumPanelExecDemandV2> {
    if profile.manifest().version != 2 || !clock.valid() {
        return Err(invalid("P2 minimum demand requires its exact valid original policy"));
    }
    let rules = profile.manifest().certification;
    let full_replays = minimum_independent_replays(
        profile.threshold().seats(),
        rules.max_population,
        rules.max_reservations_per_panel.min(rules.max_positions),
    )?;
    let split_bytes = split.map(|p| p.reserved_bytes()).transpose().map_err(invalid)?.unwrap_or(0);
    let fixed = clock
        .source_body_bytes
        .checked_mul(2)
        .and_then(|n| n.checked_add(clock.evidence_bytes))
        .and_then(|n| n.checked_add(split_bytes))
        .ok_or_else(|| invalid("P2 minimum material overflow"))?;
    Ok(MinimumPanelExecDemandV2 {
        full_replays,
        material_bytes: fixed.checked_mul(u64::from(full_replays)).ok_or_else(|| invalid("P2 minimum stock overflow"))?,
        verification_units: clock
            .replay_units_per_daa
            .checked_mul(u64::from(full_replays))
            .ok_or_else(|| invalid("P2 minimum verification overflow"))?,
    })
}

/// Uses the ordinary booking validator with an unobservable scratch namespace.
/// The returned projection cannot be installed as a reservation. Missing or
/// incomplete accepted enrollments are pending, never a one-replay success.
#[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
pub fn preview_exec_reservation_v2(
    params: &Params,
    state: &PalwChainStateV2,
    candidate_blue: u64,
    candidate_daa: u64,
    slot: u64,
    registration: &ExecRegistration<'_>,
    actual_program: &[u8],
    round: &Tb1MiningRound,
    base_material: u64,
    base_service: ServiceVector,
    first_hard: u64,
    last_hard: u64,
) -> io::Result<Option<PanelExecDemandPreviewV2>> {
    let point = PalwBlockContextV2 { block: Hash64::default(), blue_score: candidate_blue, daa_score: candidate_daa, subsidy: 0 };
    let slot = Moe2ExecSlot {
        registration: registration.key,
        slot,
        close: point.block,
        close_daa: candidate_daa,
        quote: registration.quote.ok_or_else(|| invalid("P2 original quote missing"))?,
    };
    prepare_exec_reservation_inner_v2(
        params,
        state,
        &point,
        &slot,
        registration,
        actual_program,
        round,
        base_material,
        base_service,
        first_hard,
        last_hard,
        true,
    )
    .map(|booking| {
        booking.map(|plan| {
            let b = plan.booking;
            PanelExecDemandPreviewV2 {
                member_count: b.member_count,
                full_replays: b.full_replays,
                material_bytes: b.material_bytes,
                metadata_bytes: b.metadata_bytes,
                service: b.service,
                first_hard: b.first_hard,
                last_hard: b.last_hard,
                retention_until: b.retention_until,
            }
        })
    })
}

#[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
pub(crate) fn prepare_exec_reservation_v2(
    params: &Params,
    state: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    slot: &Moe2ExecSlot,
    registration: &ExecRegistration<'_>,
    actual_program: &[u8],
    round: &Tb1MiningRound,
    base_material: u64,
    base_service: ServiceVector,
    first_hard: u64,
    last_hard: u64,
) -> io::Result<Option<PanelExecReservationV2>> {
    prepare_exec_reservation_inner_v2(
        params,
        state,
        point,
        slot,
        registration,
        actual_program,
        round,
        base_material,
        base_service,
        first_hard,
        last_hard,
        false,
    )
}

#[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
fn prepare_exec_reservation_inner_v2(
    params: &Params,
    state: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    slot: &Moe2ExecSlot,
    registration: &ExecRegistration<'_>,
    actual_program: &[u8],
    round: &Tb1MiningRound,
    base_material: u64,
    base_service: ServiceVector,
    first_hard: u64,
    last_hard: u64,
    preview_only: bool,
) -> io::Result<Option<PanelExecReservationV2>> {
    let Some(profile) = params.isolated_gc2_profile_at(point.daa_score).filter(|p| p.manifest().version == 2) else {
        return Ok(None);
    };
    let _workspace = read_workspace()?;
    let (_, state_params) = selected(params, point.daa_score)?;
    let registration_id = Hash64::from_bytes(registration.key);
    let scope = super::scope(profile.id(), registration_id, slot.slot)?;
    let parent = state.last_point().ok_or_else(|| pending("P2 selected EXEC parent absent"))?;
    if registration.gc2_terms.is_none()
        || slot.registration != registration.key
        || slot.quote != registration.quote.ok_or_else(|| invalid("P2 original quote missing"))?
        || point.block != slot.close
        || point.daa_score != slot.close_daa
        || row::<PoolBookingV2>(state, key(POOL, scope))?.is_some()
    {
        return Err(invalid("P2 EXEC already booked or original quote changed"));
    }
    let count = super::count(state, scope)?;
    let mut operator_slots = Vec::new();
    let workspace_bytes = (u64::from(count))
        .checked_mul(std::mem::size_of::<(Hash64, u16)>() as u64)
        .ok_or_else(|| invalid("P2 pre-EXEC population workspace overflow"))?;
    let _operators = reserve_native_pending_requests_v1(workspace_bytes).map_err(pending)?;
    operator_slots.try_reserve_exact(count as usize).map_err(pending)?;
    let executor = crate::palw_tb1::panel_reply_carrier::actor_id(&MLDSA87VerificationKey::new(*registration.owner));
    let mut full_replays = 0u32;
    let mut metadata = (1
        + COUNT.len()
        + 64
        + 4
        + 1
        + POOL.len()
        + 64
        + rows::POOL_BYTES
        + evidence::pool_stock()
        + 1
        + DUE.len()
        + 72
        + 1
        + DUE_AT.len()
        + 64
        + 8) as u64;
    let (member_count, openings_root) =
        visit(state, scope, profile.manifest().certification.max_population, |id, opening, retained| {
            let terms = &opening.packet.terms;
            let row = verify_opening(params, state, point.daa_score, &opening.packet)?;
            if row.key != registration.key
                || opening.packet.descriptor != actual_program
                || !round.registration_open_at(opening.origin.accepted.blue_score, opening.origin.accepted.daa_score)
                || opening.origin.accepted.block == point.block
                || terms.retention_until_daa != slot.quote.deadline
            {
                return Err(invalid("P2 population was not accepted before EXEC release under the original program"));
            }
            let bond = backing(state, state_params, terms)?;
            let total = terms.g14_liability.checked_add(terms.gate_c_capital).ok_or_else(|| invalid("P2 capital overflow"))?;
            let committed =
                super::super::palw_bond_committed_checked_v2(state, &terms.bond, point.daa_score, None, state_params.window_court())
                    .map_err(state_error)?;
            if committed.checked_add(u128::from(total)).is_none_or(|n| n > u128::from(bond.collateral)) {
                return Err(invalid("P2 original combined collateral is no longer available at EXEC"));
            }
            let actor = crate::palw_tb1::panel_reply_carrier::actor_id(&MLDSA87VerificationKey::new(terms.worker_key));
            if actor != executor && bond.pubkey.as_slice() != registration.owner.as_slice() {
                operator_slots.push((bond.operator_id, terms.gate_c_positions));
            }
            full_replays = full_replays.checked_add(terms.full_replay_units()?).ok_or_else(|| invalid("P2 replay count overflow"))?;
            let extra = rows::member_retained_bytes(terms)?;
            metadata = metadata
                .checked_add(retained as u64)
                .and_then(|n| n.checked_add(extra))
                .ok_or_else(|| invalid("P2 retained metadata overflow"))?;
            let _ = id;
            Ok(())
        })?;
    operator_slots.sort_unstable_by_key(|r| r.0);
    let mut all = 0u64;
    let mut largest = 0u64;
    for group in operator_slots.chunk_by(|a, b| a.0 == b.0) {
        let capacity = group
            .iter()
            .try_fold(0u64, |n, x| n.checked_add(u64::from(x.1)))
            .ok_or_else(|| invalid("P2 operator capacity overflow"))?;
        all = all.checked_add(capacity).ok_or_else(|| invalid("P2 pool capacity overflow"))?;
        largest = largest.max(capacity);
    }
    if all.saturating_sub(largest) < u64::from(profile.threshold().seats()) {
        let reason = "P2 pre-EXEC reservation lacks independent Gate C capacity after the original G14 exclusion";
        return Err(if preview_only { pending(reason) } else { invalid(reason) });
    }
    if member_count == 0 {
        let reason = "fresh profile EXEC has no explicitly enrolled complete P2 population";
        return Err(if preview_only { pending(reason) } else { invalid(reason) });
    }
    let replay_rate = registration.court_policy.ok_or_else(|| invalid("P2 original Court contract missing"))?.replay_units_per_daa;
    if registration.court_v3.is_some() {
        let signed = crate::palw_gc2::court_v3::registration::admit(profile, registration, point.daa_score)?
            .ok_or_else(|| invalid("missing GC2CRT03 storage contract"))?;
        metadata = metadata.checked_add(signed.limits.reserved_history).ok_or_else(|| invalid("GC2CRT03 custody overflow"))?;
    }
    let (material_bytes, service) = combined_demand(base_material, replay_rate, base_service, full_replays, metadata)?;
    let material_bytes = crate::palw_gc2::registration::with_fault_stock(material_bytes, registration.gc2_terms).map_err(invalid)?;
    let mut booking = PoolBookingV2 {
        version: 2,
        protocol_profile: profile.id(),
        registration: registration_id,
        exec_slot: slot.slot,
        selected_parent: parent.block,
        parent_inner_root: state.state_root(),
        close: *point,
        member_count,
        openings_root,
        full_replays,
        material_bytes,
        metadata_bytes: metadata,
        service,
        first_hard,
        last_hard,
        retention_until: slot.quote.deadline,
        reservation: slot.reservation_key(),
        resources_and_cost: Hash64::default(),
    };
    booking.resources_and_cost = digest(b"MISAKA/PALW/GC2/common-panel-resources-and-cost/v2", &booking)?;
    Ok(Some(PanelExecReservationV2 { profile, scope, booking }))
}

/// Called after the existing stock/service and original reward budget writers
/// in the same TransitionBuilder. A refusal discards that entire candidate.
pub(in crate::palw_state_v2) fn fold_exec_reservation_v2(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    slot: &Moe2ExecSlot,
    plan: &PanelExecReservationV2,
) -> Result<(), PalwStateV2Error> {
    let b = plan.booking;
    if b.version != 2
        || plan.profile.manifest().version != 2
        || b.close != *point
        || parent.last_point().map(|p| p.block) != Some(b.selected_parent)
        || parent.state_root() != b.parent_inner_root
        || b.registration != Hash64::from_bytes(slot.registration)
        || b.exec_slot != slot.slot
        || b.reservation != slot.reservation_key()
        || b.retention_until != slot.quote.deadline
        || !builder.extras.private_common_admission
        || builder.state.winner_work_material_bytes(b.reservation) != Some(b.material_bytes)
        || row::<PoolBookingV2>(&builder.state, key(POOL, plan.scope)).map_err(|_| refusal())?.is_some()
    {
        return Err(refusal());
    }
    let (count, root) = visit(&builder.state, plan.scope, plan.profile.manifest().certification.max_population, |_, _, _| Ok(()))
        .map_err(|_| refusal())?;
    if count != b.member_count || root != b.openings_root {
        return Err(refusal());
    }
    // Borrow from the unchanged selected parent; the current builder is
    // independently checked on every collateral reservation below.
    visit(parent, plan.scope, plan.profile.manifest().certification.max_population, |id, opening, _| {
        let terms = &opening.packet.terms;
        let member =
            super::super::bmr1::panel_v2::reserve_member(builder, plan.scope, id, terms, point.daa_score).map_err(state_error)?;
        builder.write_kernel_row_encoded_v1(TABLE, &member_key(MEMBER, plan.scope, id), Some(&member)).map_err(state_error)
    })
    .map_err(|e| {
        if e.kind() == io::ErrorKind::WouldBlock {
            PalwStateV2Error::NativeContextUnavailable(
                crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
            )
        } else {
            refusal()
        }
    })?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(POOL, plan.scope), Some(&b))
}

/// An immutable native state borrow and its complete booked row range. Callers
/// must retain their checked historical-state Arc and recheck its capture after
/// using this owner; this value does not turn an untrusted snapshot into history.
pub struct NativePanelPopulationV2<'a> {
    state: &'a PalwChainStateV2,
    profile: Gc2Profile,
    scope: Hash64,
    booking: PoolBookingV2,
    _workspace: Option<NativeDemandLeaseV1>,
}
pub struct NativePanelMemberV2<'a> {
    pub opening: PanelEnrollmentOpeningV2<'a>,
    pub operator: Hash64,
    pub g14_lot: crate::palw_bmr1::Lot,
    pub gate_c_first_lot: u64,
    pub gate_c_capital: u64,
    state: &'a PalwChainStateV2,
    member: MemberBookingV2,
}
impl NativePanelMemberV2<'_> {
    /// Epoch containing the native maturity threshold at this selected evaluation.
    /// The exact DAA eligibility test still runs before this projection.
    pub fn mature_at_epoch(&self, _params: &Params, epoch_length: u64) -> io::Result<u64> {
        self.opening.origin.mature_daa.checked_div(epoch_length).ok_or_else(|| invalid("zero P2 epoch length"))
    }
    pub fn gate_c_lot(&self, position: u16) -> io::Result<crate::palw_bmr1::Lot> {
        super::super::bmr1::panel_v2::checked_position(self.state, &self.opening.packet.terms, self.member, position)
            .map_err(state_error)
    }
    pub fn gate_c_reservation(&self, position: u16) -> io::Result<crate::palw_gc2::draw::ReservedSeat> {
        let lot = self.gate_c_lot(position)?;
        let terms = &self.opening.packet.terms;
        Ok(crate::palw_gc2::draw::ReservedSeat {
            reservation: crate::palw_gc2::attestation::Reservation {
                resource_slot: terms.reservation_slot(position)?,
                liability_lot: digest(b"MISAKA/PALW/GC2/common-panel-native-lot/v2", &(lot.funding, lot.index))?,
            },
            liability: lot.remaining,
        })
    }
}
impl NativePanelPopulationV2<'_> {
    pub fn state_point(&self) -> PalwBlockContextV2 {
        *self.state.last_point().expect("checked native population point")
    }
    pub fn state_root(&self) -> Hash64 {
        self.state.state_root()
    }
    pub fn scope(&self) -> Hash64 {
        self.scope
    }
    pub fn member_count(&self) -> u32 {
        self.booking.member_count
    }
    pub fn resources_and_cost(&self) -> Hash64 {
        self.booking.resources_and_cost
    }
    pub fn retained_until(&self) -> u64 {
        self.booking.retention_until
    }
    pub fn for_each(&self, mut visitor: impl FnMut(NativePanelMemberV2<'_>) -> io::Result<()>) -> io::Result<()> {
        visit(self.state, self.scope, self.profile.manifest().certification.max_population, |id, opening, _| {
            let member: MemberBookingV2 =
                row(self.state, member_key(MEMBER, self.scope, id))?.ok_or_else(|| invalid("P2 population member booking missing"))?;
            let g14_lot =
                super::super::bmr1::panel_v2::checked_member(self.state, &opening.packet.terms, member).map_err(state_error)?;
            visitor(NativePanelMemberV2 {
                gate_c_first_lot: member.gate_c_first_lot,
                gate_c_capital: member.gate_c_capital,
                operator: member.operator,
                opening,
                g14_lot,
                state: self.state,
                member,
            })
        })?;
        Ok(())
    }
}

impl PalwChainStateV2 {
    pub(super) fn panel_recheck_count_v2(&self, profile: Gc2Profile, registration: Hash64, slot: u64) -> io::Result<u64> {
        let _workspace = read_workspace()?;
        let scope = super::scope(profile.id(), registration, slot)?;
        // Use the very same complete, bounded walk as EXEC. A missing packet
        // must never turn the retained COUNT into a cheaper authorization.
        let (members, _) = visit(self, scope, profile.manifest().certification.max_population, |_, _, _| Ok(()))?;
        Ok(u64::from(members) * crate::palw_gc2::panel_v2::ENROLLMENT_CHECKS_V2)
    }

    /// AUTH_LIMITS_V1 only. prepare_exec_reservation_inner_v2 reopens every
    /// selected enrollment once. Subsequent stock/bookkeeping walks only
    /// compare the originals and do not perform another signature check.
    pub fn gc2_exec_panel_rechecks_v2(&self, profile: Gc2Profile, close: &[u8]) -> io::Result<u64> {
        if profile.manifest().version != 2 {
            return Err(invalid("P2 authorization population requires version 2"));
        }
        let mut checks = 0u64;
        crate::palw_tb1::exec_close_carrier::ExecCloseCarrier::visit_authorization_slots(close, |registration, slot| {
            checks = checks.checked_add(self.panel_recheck_count_v2(profile, registration, slot)?)
                .ok_or_else(|| invalid("P2 EXEC authorization count overflow"))?;
            Ok(())
        })?;
        Ok(checks)
    }


    /// G14 uses this same signed, source-backed pool as Gate C. Reopen at the
    /// opportunity's native parent, while the complete EXEC reservation is live.
    pub(crate) fn gc2_common_g14_pool(&self, original: Hash64) -> io::Result<Option<(Hash64, Vec<(Hash64, u64)>)>> {
        let Some(source) = self.gc2_original_source(original)? else {
            return Ok(None);
        };
        let manifest = self.gc2_protocol_manifest()?.ok_or_else(|| invalid("GC2 Original lacks a retained profile"))?;
        let profile = Gc2Profile::from_retained_original(manifest, &source.work, self.gc2_public_activation()?)
            .map_err(|_| invalid("Original profile mismatch"))?;
        if manifest.version != 2 {
            return Ok(None);
        }
        let scope = super::scope(profile.id(), source.work.registration_id, source.work.exec_slot)?;
        let book: PoolBookingV2 = row(self, key(POOL, scope))?.ok_or_else(|| invalid("G14 lacks its booked common Panel pool"))?;
        if book.close.block != source.work.execution_anchor
            || book.reservation != source.reservation
            || book.protocol_profile != profile.id()
            || book.registration != source.work.registration_id
            || book.exec_slot != source.work.exec_slot
        {
            return Err(invalid("G14 common booking differs from Original"));
        }
        let (executor, producer) = self
            .g14_excluded_actors(original)
            .and_then(|(a, b)| b.map(|b| (a, b)))
            .ok_or_else(|| invalid("P2 Original lacks selected producer or executor identity"))?;
        let producer_bond = self
            .qf1_original_producer(original, source.original_block)
            .and_then(|bond| self.bond(&bond))
            .ok_or_else(|| invalid("P2 original native producer not found"))?;
        let mut eligible = Vec::new();
        eligible
            .try_reserve_exact(usize::try_from(book.member_count).map_err(|_| invalid("P2 pool size overflow"))?)
            .map_err(pending)?;
        let (count, root) = visit(self, scope, manifest.certification.max_population, |id, opening, _| {
            let terms = &opening.packet.terms;
            let member: MemberBookingV2 =
                row(self, member_key(MEMBER, scope, id))?.ok_or_else(|| invalid("G14 pool lost a member"))?;
            let lot = super::super::bmr1::panel_v2::checked_member(self, terms, member).map_err(state_error)?;
            if lot.remaining != terms.g14_liability {
                return Err(invalid("G14 original liability lost principal"));
            }
            let actor = crate::palw_tb1::panel_reply_carrier::actor_id(&MLDSA87VerificationKey::new(terms.worker_key));
            if actor != executor && actor != producer && member.operator != producer_bond.operator_id {
                eligible.push((actor, member.gate_c_capital));
            }
            Ok(())
        })?;
        eligible.sort_unstable_by_key(|(actor, _)| *actor);
        if count != book.member_count
            || root != book.openings_root
            || eligible.is_empty()
            || eligible.windows(2).any(|p| p[0].0 == p[1].0)
        {
            return Err(invalid("G14 complete pool lacks independent backed candidates"));
        }
        Ok(Some((book.resources_and_cost, eligible)))
    }

    pub(crate) fn gc2_original_stock_matches(
        &self,
        registration: &ExecRegistration<'_>,
        reference: crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        original_bytes: u64,
    ) -> Result<bool, &'static str> {
        if let Some(terms) = registration.fast_final {
            let offer = self
                .fast_cycle_offer_for_terms(&terms)
                .map_err(|_| "invalid native minimal Job")?
                .ok_or("missing native minimal Job")?;
            let lease = self
                .fast_cycle_lease(offer.offer.lease)
                .map_err(|_| "invalid original minimal lease")?
                .ok_or("missing original minimal lease")?;
            return self
                .fast_court_native_demand_fits(&terms, original_bytes, lease.profile.court.per_turn)
                .map_err(|_| "invalid prior minimal material reservation");
        }
        let manifest = self.gc2_protocol_manifest().map_err(|_| "invalid GC2 stock profile")?;
        if manifest.is_none_or(|manifest| manifest.version != 2) {
            return Ok(self.winner_work_material_bytes(reference.reservation) == Some(original_bytes));
        }
        let terms = registration.gc2_terms.ok_or("P2 stock requires signed GC2 terms")?;
        let scope = scope(terms.protocol_profile, Hash64::from_bytes(registration.key), reference.slot)
            .map_err(|_| "invalid P2 stock scope")?;
        let booking: PoolBookingV2 = row(self, key(POOL, scope))
            .map_err(|_| "invalid P2 stock booking")?
            .ok_or("P2 original has no pre-EXEC booked population")?;
        if registration.court_v3.is_some() {
            let reg = self.gc2_court_registration_v3(reference.reservation).map_err(|_|"invalid GC2CRT03 reservation")?
                .ok_or("missing GC2CRT03 close reservation")?;
            if reg.scope.contract != terms.original_contract || reg.limits.reserved_history > booking.metadata_bytes {
                return Err("GC2CRT03 history differs from the funded P2 close");
            }
        }
        let extra = crate::palw_gc2::registration::with_fault_stock(0, Some(terms))?;
        let full = original_bytes
            .checked_sub(extra)
            .and_then(|base| base.checked_mul(u64::from(booking.full_replays)))
            .and_then(|total| total.checked_add(booking.metadata_bytes))
            .and_then(|total| total.checked_add(extra));
        Ok(booking.registration == Hash64::from_bytes(registration.key)
            && booking.close.block == reference.close
            && booking.reservation == reference.reservation
            && full == Some(booking.material_bytes)
            && self.winner_work_material_bytes(reference.reservation) == full)
    }

    pub fn gc2_panel_population_checked_v2<'a>(
        &'a self,
        params: &Params,
        registration: Hash64,
        slot: u64,
    ) -> io::Result<NativePanelPopulationV2<'a>> {
        let workspace = read_workspace()?;
        let at = self.last_point().ok_or_else(|| pending("P2 population has no native point"))?;
        let (profile, _) = selected(params, at.daa_score)?;
        let _workspace = read_workspace()?;
        let scope = super::scope(profile.id(), registration, slot)?;
        let booking: PoolBookingV2 = row(self, key(POOL, scope))?.ok_or_else(|| pending("P2 EXEC reservation is not yet selected"))?;
        let (count, root) = visit(self, scope, profile.manifest().certification.max_population, |_, opening, _| {
            let bond = self.bond(&opening.packet.terms.bond).ok_or_else(|| invalid("P2 held source missing"))?;
            let terms = &opening.packet.terms;
            if !(terms.not_before_daa..terms.until_daa_exclusive).contains(&opening.origin.accepted.daa_score)
                || opening.origin.accepted.daa_score > booking.close.daa_score
            {
                return Err(invalid("P2 historical enrollment deadline mismatch"));
            }
            opening.packet.verify_signatures(profile, &owner_key(bond)?).map(|_| ())
        })?;
        if booking.protocol_profile != profile.id()
            || booking.registration != registration
            || booking.exec_slot != slot
            || booking.member_count != count
            || booking.openings_root != root
            || booking.close.daa_score > at.daa_score
            || booking.retention_until < at.daa_score
            || self.winner_work_material_bytes(booking.reservation) != Some(booking.material_bytes)
        {
            return Err(invalid("P2 booked complete population is stale or lacks its original stock"));
        }
        let owner = NativePanelPopulationV2 { state: self, profile, scope, booking, _workspace: workspace };
        owner.for_each(|member| {
            for position in 0..member.opening.packet.terms.gate_c_positions {
                member.gate_c_lot(position)?;
            }
            Ok(())
        })?;
        Ok(owner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn minimum_population_preserves_exclusion_and_never_assumes_four_replays() {
        assert_eq!(minimum_independent_replays(4, 8, 4).unwrap(), 9);
        assert_eq!(minimum_independent_replays(4, 2, 4).unwrap(), 10);
        assert!(minimum_independent_replays(4, 2, 3).is_err());
        assert_eq!(minimum_independent_replays(4, 5, 1).unwrap(), 10);
        assert!(minimum_independent_replays(0, 8, 4).is_err());
    }

    #[test]
    fn minimum_population_matches_exhaustive_independent_operator_allocations() {
        fn enumerate(seats: u16, left: u32, positions: u16, values: &mut Vec<u16>, best: &mut Option<u32>) {
            if left == 0 {
                let total: u32 = values.iter().map(|n| u32::from(*n)).sum();
                let largest = u32::from(*values.iter().max().unwrap());
                if total - largest >= u32::from(seats) {
                    let cost = total + values.len() as u32;
                    *best = Some(best.map_or(cost, |old| old.min(cost)));
                }
                return;
            }
            for count in 1..=positions {
                values.push(count);
                enumerate(seats, left - 1, positions, values, best);
                values.pop();
            }
        }
        for seats in 1..=6 {
            for members in 2..=5 {
                for positions in 1..=3 {
                    let mut expected = None;
                    for count in 2..=members {
                        enumerate(seats, count, positions, &mut Vec::new(), &mut expected);
                    }
                    assert_eq!(minimum_independent_replays(seats, members, positions).ok(), expected);
                }
            }
        }
    }

    #[test]
    fn p2_all_members_and_replays_share_original_deadlines_rates_and_stock() {
        let rates = ServiceVector { compute_mass: 36, transient_mass: 37, verification_units: 38 };
        let (bytes, service) = combined_demand(49, 9, rates, 7, 20).unwrap();
        assert_eq!(bytes, 363);
        assert_eq!(service, ServiceVector { verification_units: 92, ..rates });
        assert!(combined_demand(u64::MAX, 9, rates, 7, 20).is_err());
        assert!(combined_demand(49, u64::MAX, rates, 7, 20).is_err());
        assert!(combined_demand(49, 9, rates, 0, 20).is_err());
    }
}
