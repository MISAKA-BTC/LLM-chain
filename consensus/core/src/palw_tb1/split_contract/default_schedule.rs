//! Bounded isolated first-fit schedule. Blue and DAA rules are independent;
//! this is a necessary-capacity search, never a forecast of block production.
use super::*;
use borsh::{BorshDeserialize, BorshSerialize};

pub const RULES_VERSION: u64 = 1;
pub const ACTIVATION_DAA: u64 = 2_630;
pub const FIRST_ASSIGNMENT: &str =
    "1733a011e38aaa170c957be1a1396daa42a8be3297c5cf7facb55d169be673c54b860e1c289fdd61860709d9ce163935c8c91694707a42a170dfb7f3ac719747";
pub const PROPOSAL_BYTES: usize = 64 + 8 + super::super::common_role::handover::authorization::OPENING_BYTES;
pub const MAX_BLUE_SHIFT: u64 = 1_024;
const SOURCE_LEAD_BLUE: u64 = 16;
const PANEL_ADVANCE_BLUE: u64 = 54;
const EXEC_AFTER_PANEL_READY_BLUE: u64 = 4;
const EXEC_READY_TO_CLOSE_BLUE: u64 = 24;
const PANEL_AFTER_EXEC_CLOSE_BLUE: u64 = 20;
const ROLE_DELAY_BLUE: u64 = 16;
const RELEASE_BEFORE_END_DAA: [u64; 3] = [69, 83, 32];
const GC2_UNITS: [u16; 7] = [48, 16, 16, 16, 3, 1, 1];
const GC2_OBSERVATION_BLUE: u64 = 4;

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct DefaultScheduleProposal {
    pub source_parent: Hash64,
    pub rules_version: u64,
    pub opening: ScheduleOpening,
}

pub fn rules_id() -> Hash64 {
    static ID: LazyLock<Hash64> = LazyLock::new(|| {
        let constants = (
            RULES_VERSION,
            MAX_BLUE_SHIFT,
            SOURCE_LEAD_BLUE,
            PANEL_ADVANCE_BLUE,
            EXEC_AFTER_PANEL_READY_BLUE,
            EXEC_READY_TO_CLOSE_BLUE,
            PANEL_AFTER_EXEC_CLOSE_BLUE,
            ROLE_DELAY_BLUE,
            RELEASE_BEFORE_END_DAA,
            GC2_UNITS,
            GC2_OBSERVATION_BLUE,
            ACTIVATION_DAA,
        );
        Hash64::from_bytes(Sha3_512::new()
            .chain_update(b"MISAKA/isolated/TB1/default-schedule-rules/v1")
            .chain_update(family().as_byte_slice())
            .chain_update(first_assignment().as_byte_slice())
            .chain_update(borsh::to_vec(&constants).expect("fixed default rules"))
            .chain_update(b"preserve-preparation-widths;ascending-uniform-blue-shift;native-first-fit;independent-daa;idempotent-canonical-blue;closed-adopted-lineage")
            .finalize().into())
    });
    *ID
}
pub(crate) fn rules_id_for_scope(public: Option<PublicActivationV1>) -> io::Result<Hash64> {
    let Some(activation) = public else { return Ok(rules_id()) };
    let id = activation.id().map_err(|why| io::Error::new(io::ErrorKind::InvalidData, format!("{why:?}")))?;
    Ok(Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/testnet-12/TB1/default-schedule-rules/v1")
            .chain_update(id.as_byte_slice())
            .chain_update(rules_id().as_byte_slice())
            .finalize()
            .into(),
    ))
}
pub(crate) fn rules_id_for_contract(public: Option<PublicActivationV1>, capacity: Option<IsolatedCapacityV1>) -> io::Result<Hash64> {
    let previous = rules_id_for_scope(public)?;
    let Some(capacity) = capacity else { return Ok(previous) };
    Ok(Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/TB1/default-capacity-schedule-rules/v2")
            .chain_update(previous.as_byte_slice())
            .chain_update(capacity.id().map_err(|why| io::Error::other(format!("{why:?}")))?.as_byte_slice())
            .finalize()
            .into(),
    ))
}
fn rules_version(capacity: Option<IsolatedCapacityV1>) -> u64 {
    capacity.map_or(RULES_VERSION, |_| crate::palw_gc2::capacity_v1::SCHEDULE_RULES_VERSION)
}
fn activation_daa(params: &Params) -> u64 {
    params
        .isolated_gc2_profile()
        .and_then(Gc2Profile::public_activation)
        .map_or(ACTIVATION_DAA, |activation| activation.manifest.activation_daa)
}
fn first_assignment() -> Hash64 {
    static ID: LazyLock<Hash64> = LazyLock::new(|| FIRST_ASSIGNMENT.parse().expect("adopted unsigned assignment"));
    *ID
}

/// The first adopted assignment was audited without any prior key enrollment.
/// Its descendants inherit the rule through the authenticated predecessor's
/// retained KEY06 proposal. Unrelated historical cohorts keep their contract.
/// Old tags cannot enroll the adopted assignment just before ACTIVATION_DAA;
/// the boundary gates new KEY06 signing, not a short downgrade opportunity.
pub fn required_for_assignment(params: &Params, state: &PalwChainStateV2, assignment: Hash64, daa: u64) -> io::Result<bool> {
    if !active(params, daa) {
        return Ok(false);
    }
    let Some(round) = state.tb1_current_common_handover()? else { return Ok(false) };
    let parent = state.tb1_common_handover(round)?.ok_or_else(|| invalid("missing default lineage predecessor"))?;
    let Some(selected) = state.tb1_common_role_assignment(round)? else { return Ok(false) };
    if selected.freeze != assignment || selected.round != round {
        return Ok(false);
    }
    if let Some(activation) = params.isolated_gc2_profile().and_then(Gc2Profile::public_activation) {
        if state.gc2_public_activation()? != Some(activation) {
            return Err(invalid("selected public activation row differs from configured capability"));
        }
        if parent.epoch_number == activation.rules.predecessor_generation {
            return Ok(parent.assignment == activation.rules.predecessor_assignment && assignment == activation.rules.first_assignment);
        }
        if parent.epoch_number < activation.rules.predecessor_generation {
            return Ok(false);
        }
        return Ok(state.tb1_successor_proposal(parent.assignment)?.is_some());
    }
    if let Some(capacity) = params.isolated_gc2_profile().and_then(|profile| profile.capacity_at(daa)) {
        if state.gc2_capacity()? != Some(capacity) {
            return Err(invalid("selected capacity row differs from configured capability"));
        }
        let previous_version = if parent.epoch_number > capacity.rules.predecessor_generation {
            state.tb1_successor_proposal(parent.assignment)?.map(|proposal| proposal.rules_version)
        } else {
            None
        };
        return capacity_lineage_requires_proposal(capacity, (parent.epoch_number, parent.assignment), assignment, previous_version);
    }
    if assignment == first_assignment() {
        return Ok(true);
    }
    Ok(state.tb1_successor_proposal(parent.assignment)?.is_some())
}

// The explicit adoption can name a different first successor from the earlier
// fixed default schedule. Missing versioned ancestry cannot downgrade it to KEY05.
fn capacity_lineage_requires_proposal(
    capacity: IsolatedCapacityV1,
    predecessor: (u64, Hash64),
    assignment: Hash64,
    previous_version: Option<u64>,
) -> io::Result<bool> {
    let rules = capacity.rules;
    if predecessor.0 < rules.predecessor_generation {
        return Ok(false);
    }
    if predecessor.0 == rules.predecessor_generation {
        return if predecessor.1 == rules.predecessor_assignment && assignment == rules.first_assignment {
            Ok(true)
        } else {
            Err(invalid("capacity successor differs from its adopted first assignment"))
        };
    }
    if previous_version != Some(crate::palw_gc2::capacity_v1::SCHEDULE_RULES_VERSION) {
        return Err(invalid("capacity successor is missing its retained versioned predecessor"));
    }
    Ok(true)
}

fn canonical_blue(opening: &ScheduleOpening) -> bool {
    let [exec, panel, _] = &opening.rounds;
    panel.vss_and_freeze_blue[4].checked_add(EXEC_AFTER_PANEL_READY_BLUE) == Some(exec.vss_and_freeze_blue[0])
        && exec.vss_and_freeze_blue[4].checked_add(EXEC_READY_TO_CLOSE_BLUE) == Some(exec.vss_and_freeze_blue[5])
        && exec.vss_and_freeze_blue[5].checked_add(PANEL_AFTER_EXEC_CLOSE_BLUE) == Some(panel.vss_and_freeze_blue[5])
}
fn overflow() -> io::Error {
    invalid("default successor schedule arithmetic overflow")
}
fn add(a: u64, b: u64) -> io::Result<u64> {
    a.checked_add(b).ok_or_else(overflow)
}
fn sub(a: u64, b: u64) -> io::Result<u64> {
    a.checked_sub(b).ok_or_else(overflow)
}

fn candidate(original: &ScheduleOpening, source_blue: u64, shift: u64) -> io::Result<ScheduleOpening> {
    if shift > original.blue_stride.min(MAX_BLUE_SHIFT) {
        return Err(invalid("default schedule search bound exceeded"));
    }
    let first = original.rounds.iter().map(|r| r.vss_and_freeze_blue[0]).min().ok_or_else(overflow)?;
    let mut result = original.clone();
    if canonical_blue(original) {
        // A default-shaped predecessor already carries the packing. Repeating
        // the first migration offsets would accumulate a drift each epoch.
        let delay = add(add(source_blue, SOURCE_LEAD_BLUE)?.saturating_sub(first), shift)?;
        for (purpose, round) in result.rounds.iter_mut().enumerate() {
            for cut in &mut round.vss_and_freeze_blue {
                *cut = add(*cut, delay)?;
            }
            round.release_from_daa = sub(round.deadline_exclusive_daa, RELEASE_BEFORE_END_DAA[purpose])?;
        }
        return Ok(result);
    }
    let panel_first = add(sub(first, PANEL_ADVANCE_BLUE)?.max(add(source_blue, SOURCE_LEAD_BLUE)?), shift)?;
    result.rounds[1].vss_and_freeze_blue[0] = panel_first;
    for phase in 1..5 {
        let width = sub(original.rounds[1].vss_and_freeze_blue[phase], original.rounds[1].vss_and_freeze_blue[phase - 1])?;
        result.rounds[1].vss_and_freeze_blue[phase] = add(result.rounds[1].vss_and_freeze_blue[phase - 1], width)?;
    }
    result.rounds[0].vss_and_freeze_blue[0] = add(result.rounds[1].vss_and_freeze_blue[4], EXEC_AFTER_PANEL_READY_BLUE)?;
    for phase in 1..5 {
        let width = sub(original.rounds[0].vss_and_freeze_blue[phase], original.rounds[0].vss_and_freeze_blue[phase - 1])?;
        result.rounds[0].vss_and_freeze_blue[phase] = add(result.rounds[0].vss_and_freeze_blue[phase - 1], width)?;
    }
    result.rounds[0].vss_and_freeze_blue[5] = add(result.rounds[0].vss_and_freeze_blue[4], EXEC_READY_TO_CLOSE_BLUE)?;
    result.rounds[1].vss_and_freeze_blue[5] = add(result.rounds[0].vss_and_freeze_blue[5], PANEL_AFTER_EXEC_CLOSE_BLUE)?;
    for cut in &mut result.rounds[2].vss_and_freeze_blue {
        *cut = add(*cut, add(ROLE_DELAY_BLUE, shift)?)?;
    }
    for (i, round) in result.rounds.iter_mut().enumerate() {
        round.release_from_daa = sub(original.rounds[i].deadline_exclusive_daa, RELEASE_BEFORE_END_DAA[i])?;
    }
    Ok(result)
}

/// Restoration checks the rule shape. Initial enrollment separately rederives
/// the first eligible candidate from the authenticated source state.
pub(crate) fn validate_shape(original: &ScheduleOpening, proposal: &DefaultScheduleProposal) -> io::Result<()> {
    validate_shape_for_capacity(original, proposal, None)
}
pub(crate) fn validate_shape_for_capacity(
    original: &ScheduleOpening,
    proposal: &DefaultScheduleProposal,
    capacity: Option<IsolatedCapacityV1>,
) -> io::Result<()> {
    if proposal.rules_version != rules_version(capacity) || proposal.source_parent == Hash64::default() {
        return Err(invalid("unknown default rule or missing source"));
    }
    let o = &proposal.opening;
    for (purpose, lead) in RELEASE_BEFORE_END_DAA.into_iter().enumerate() {
        if o.rounds[purpose].release_from_daa != sub(original.rounds[purpose].deadline_exclusive_daa, lead)? {
            return Err(invalid("retained schedule changes the independent DAA rule"));
        }
    }
    if canonical_blue(original) {
        let delay = sub(o.rounds[2].vss_and_freeze_blue[0], original.rounds[2].vss_and_freeze_blue[0])?;
        for purpose in 0..3 {
            for cut in 0..6 {
                if o.rounds[purpose].vss_and_freeze_blue[cut] != add(original.rounds[purpose].vss_and_freeze_blue[cut], delay)? {
                    return Err(invalid("default-shaped successor must preserve canonical blue packing"));
                }
            }
        }
        return Ok(());
    }
    let shift = sub(sub(o.rounds[2].vss_and_freeze_blue[0], original.rounds[2].vss_and_freeze_blue[0])?, ROLE_DELAY_BLUE)?;
    if shift > original.blue_stride.min(MAX_BLUE_SHIFT) {
        return Err(invalid("retained schedule exceeds candidate bound"));
    }
    let first = original.rounds.iter().map(|r| r.vss_and_freeze_blue[0]).min().ok_or_else(overflow)?;
    if o.rounds[1].vss_and_freeze_blue[0] < add(sub(first, PANEL_ADVANCE_BLUE)?, shift)? {
        return Err(invalid("retained schedule precedes the search seed"));
    }
    for purpose in 0..2 {
        for phase in 1..5 {
            if sub(o.rounds[purpose].vss_and_freeze_blue[phase], o.rounds[purpose].vss_and_freeze_blue[phase - 1])?
                != sub(original.rounds[purpose].vss_and_freeze_blue[phase], original.rounds[purpose].vss_and_freeze_blue[phase - 1])?
            {
                return Err(invalid("retained schedule changes a preparation width"));
            }
        }
    }
    if o.rounds[0].vss_and_freeze_blue[0] != add(o.rounds[1].vss_and_freeze_blue[4], EXEC_AFTER_PANEL_READY_BLUE)?
        || o.rounds[0].vss_and_freeze_blue[5] != add(o.rounds[0].vss_and_freeze_blue[4], EXEC_READY_TO_CLOSE_BLUE)?
        || o.rounds[1].vss_and_freeze_blue[5] != add(o.rounds[0].vss_and_freeze_blue[5], PANEL_AFTER_EXEC_CLOSE_BLUE)?
        || original.rounds[2]
            .vss_and_freeze_blue
            .iter()
            .zip(o.rounds[2].vss_and_freeze_blue)
            .any(|(&old, new)| old.checked_add(ROLE_DELAY_BLUE).and_then(|n| n.checked_add(shift)) != Some(new))
    {
        return Err(invalid("retained schedule differs from canonical purpose order"));
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Refusal {
    Contract,
    Native(super::super::stage_capacity::AllocationRefusal),
    Causality,
    Gc2Minima,
}
impl Refusal {
    fn reason(self) -> &'static str {
        match self {
            Self::Contract => "candidate lies outside the signed service contract",
            Self::Native(reason) => reason.reason(),
            Self::Causality => "no necessary Original/G14/GC2 ordering interval",
            Self::Gc2Minima => "GC2 wire minima exceed ordinary-protected native supply",
        }
    }
}

/// These are necessary wire minima. The real PLAN6 signed envelopes, stock,
/// funds and contextual UTXO storage remain separately checked at admission.
fn gc2_minima_fit(params: &Params, daa: u64) -> io::Result<bool> {
    use crate::palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22};
    let native = NativeCarriageMassParamsV22::from_consensus_params(params);
    let supply = shared_court_schedule::supply_for_params_at(params, daa);
    let mut remaining = [0; 6];
    for (axis, value) in remaining.iter_mut().enumerate() {
        let Some(left) = supply.total[axis].checked_sub(supply.ordinary[axis]) else { return Ok(false) };
        *value = left;
    }
    for (index, (units, payload, checks)) in super::super::stage_capacity::gc2_dealer_carrier_minima().into_iter().enumerate() {
        if GC2_UNITS[index] < units {
            return Ok(false);
        }
        let envelope =
            NativeCarrierEnvelopeV22 { max_payload_bytes: payload, ..super::super::winner_capacity::funded_control_envelope() };
        let mass = native.non_contextual_envelope(&envelope).map_err(io::Error::other)?;
        let need = [
            1,
            mass.transient_mass.div_ceil(crate::constants::TRANSIENT_BYTE_TO_MASS_FACTOR),
            mass.compute_mass,
            mass.transient_mass,
            0,
            checks,
        ];
        if need.into_iter().zip(remaining).any(|(n, available)| n > available)
            || payload > supply.io_available
            || payload > supply.transport_available
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn causal_order(params: &Params, blue: u64, daa: u64, opening: &ScheduleOpening) -> bool {
    let [exec, panel, role] = &opening.rounds;
    if super::super::qualification::check_original_window(
        exec.vss_and_freeze_blue[5],
        daa,
        exec.release_from_daa,
        exec.deadline_exclusive_daa,
        panel.vss_and_freeze_blue[5],
        true,
    )
    .is_err()
        || super::super::qualification::check_short_release_reachable(
            blue,
            daa,
            exec.release_from_daa,
            panel.vss_and_freeze_blue[5],
            params.mergeset_size_limit_history().upper_bound(),
        )
        .is_err()
        || exec.release_from_daa >= panel.release_from_daa
        || panel.release_from_daa >= role.release_from_daa
    {
        return false;
    }
    // Integer blue positions are a necessary bound, not promised blocks.
    // Per-carrier predecessor, Court and actual DAA checks remain mandatory.
    let units: u64 = GC2_UNITS.into_iter().map(u64::from).sum();
    panel.vss_and_freeze_blue[5]
        .checked_add(7)
        .and_then(|g14| g14.checked_add(GC2_OBSERVATION_BLUE))
        .and_then(|first| first.checked_add(units))
        .is_some_and(|last| last <= role.vss_and_freeze_blue[0])
}

fn review_candidate(
    params: &Params,
    state: &PalwChainStateV2,
    assignment: Hash64,
    daa: u64,
    original: &ScheduleOpening,
    opening: &ScheduleOpening,
    freeze: &CommonRoleFreeze,
    selected: &CommonRoleAssignment,
) -> io::Result<Result<(), Refusal>> {
    let point = state.last_point().ok_or_else(|| invalid("missing default schedule source point"))?;
    let Ok(effective) = proposed_role_terms(original, opening, &freeze.terms) else { return Ok(Err(Refusal::Contract)) };
    let Some(plan) = opening.plan(&effective, &selected.seats) else { return Ok(Err(Refusal::Contract)) };
    if !causal_order(params, point.blue_score, daa, opening) {
        return Ok(Err(Refusal::Causality));
    }
    if !gc2_minima_fit(params, daa)? {
        return Ok(Err(Refusal::Gc2Minima));
    }
    Ok(super::super::stage_capacity::Allocation::review_new_schedule(
        params,
        state,
        assignment,
        &plan,
        add(point.blue_score, 1)?,
        daa,
        freeze.terms.evidence_until_exclusive,
    )?
    .map(|_| ())
    .map_err(Refusal::Native))
}

pub fn derive(params: &Params, state: &PalwChainStateV2, assignment: Hash64, daa: u64) -> io::Result<DefaultScheduleProposal> {
    if daa < activation_daa(params) || !required_for_assignment(params, state, assignment, daa)? {
        return Err(invalid("default schedule is outside its adopted lineage or activation"));
    }
    let terms = unsigned(params, state, assignment, daa)?;
    if let Some(proposal) = state.tb1_successor_proposal(assignment)? {
        proposal_signing_terms(params, state, assignment, daa, &proposal, None)?;
        return Ok(proposal);
    }
    let point = state.last_point().ok_or_else(|| invalid("missing default schedule source point"))?;
    if point.block == Hash64::default() || daa != point.daa_score {
        return Err(invalid("default derivation requires the exact source clock"));
    }
    let source = state.tb1_current_common_handover()?.ok_or_else(|| invalid("missing predecessor cohort"))?;
    let parent = state.tb1_common_handover(source)?.ok_or_else(|| invalid("missing predecessor opening"))?;
    let original = parent.opening.next().ok_or_else(|| invalid("exhausted successor opening"))?;
    let freeze = state.tb1_common_role_freeze(source)?.ok_or_else(|| invalid("missing selected ROLE freeze"))?;
    let selected = state.tb1_common_role_assignment(source)?.ok_or_else(|| invalid("missing selected ROLE result"))?;
    if params.isolated_gc2_profile().and_then(Gc2Profile::public_activation).is_none() && parent.epoch_number < 4 {
        return Err(invalid("default schedule must follow held generation four"));
    }
    if !params.palw_tb1_stage_capacity_policy().is_some_and(|policy| policy.reserves_schedule_consents(freeze.terms.max_candidates)) {
        return Err(invalid("original ROLE reserve cannot retain the complete default proposal"));
    }
    if original.blue_stride == 0 || original.daa_stride == 0 {
        return Err(invalid("default schedule requires positive strides"));
    }
    let mut reason = Refusal::Contract;
    for shift in 0..=original.blue_stride.min(MAX_BLUE_SHIFT) {
        let opening = candidate(&original, point.blue_score, shift)?;
        match review_candidate(params, state, assignment, daa, &original, &opening, &freeze, &selected)? {
            Ok(()) => {
                return Ok(DefaultScheduleProposal {
                    source_parent: point.block,
                    rules_version: rules_version(terms.capacity),
                    opening,
                });
            }
            Err(why) => reason = why,
        }
    }
    Err(io::Error::new(
        io::ErrorKind::WouldBlock,
        format!(
            "no default successor schedule in {} candidates: {}; requery after selected reservations or source change",
            original.blue_stride.min(MAX_BLUE_SHIFT) + 1,
            reason.reason()
        ),
    ))
}

pub fn verify_source(
    params: &Params,
    source: &PalwChainStateV2,
    assignment: Hash64,
    proposal: &DefaultScheduleProposal,
) -> io::Result<()> {
    let point = source.last_point().ok_or_else(|| invalid("missing authenticated schedule origin"))?;
    if proposal.rules_version != rules_version(selected_terms_with_proposal(source, assignment, None)?.capacity)
        || proposal.source_parent != point.block
        || source.tb1_successor_proposal(assignment)?.is_some()
    {
        return Err(invalid("default source differs or already contains an enrolled proposal"));
    }
    let derived = derive(params, source, assignment, point.daa_score)?;
    if borsh::to_vec(&derived)? != borsh::to_vec(proposal)? {
        return Err(invalid("proposal is not the first eligible schedule at its authenticated source"));
    }
    Ok(())
}

pub(crate) fn recheck_capacity(
    params: &Params,
    state: &PalwChainStateV2,
    assignment: Hash64,
    daa: u64,
    proposal: &DefaultScheduleProposal,
) -> io::Result<()> {
    if daa < activation_daa(params) || !required_for_assignment(params, state, assignment, daa)? {
        return Err(invalid("default proposal is outside its adopted lineage or activation"));
    }
    let source = state.tb1_current_common_handover()?.ok_or_else(|| invalid("missing predecessor cohort"))?;
    let parent = state.tb1_common_handover(source)?.ok_or_else(|| invalid("missing predecessor opening"))?;
    let original = parent.opening.next().ok_or_else(|| invalid("exhausted successor opening"))?;
    let freeze = state.tb1_common_role_freeze(source)?.ok_or_else(|| invalid("missing selected ROLE freeze"))?;
    let selected = state.tb1_common_role_assignment(source)?.ok_or_else(|| invalid("missing selected ROLE result"))?;
    validate_shape_for_capacity(&original, proposal, capacity_for_history(state.gc2_capacity()?, &parent, assignment)?)?;
    review_candidate(params, state, assignment, daa, &original, &proposal.opening, &freeze, &selected)?
        .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why.reason()))
}

pub(crate) fn rules_details(public: Option<PublicActivationV1>) -> io::Result<serde_json::Value> {
    rules_details_for_contract(public, None)
}
pub(crate) fn rules_details_for_contract(
    public: Option<PublicActivationV1>,
    capacity: Option<IsolatedCapacityV1>,
) -> io::Result<serde_json::Value> {
    Ok(serde_json::json!({"version":rules_version(capacity),"id":rules_id_for_contract(public, capacity)?,
        "capacityId":capacity.map(|c| c.id()).transpose().map_err(|why| io::Error::other(format!("{why:?}")))?,
        "courtCalendar":capacity.map(|c| (c.period,c.width)),
        "scope":if public.is_some() { "public testnet-12" } else { "isolated adopted lineage" },"maxBlueShift":MAX_BLUE_SHIFT,
        "sourceLeadBlue":SOURCE_LEAD_BLUE,"panelAdvanceBlue":PANEL_ADVANCE_BLUE,
        "execAfterPanelReadyBlue":EXEC_AFTER_PANEL_READY_BLUE,"execReadyToCloseBlue":EXEC_READY_TO_CLOSE_BLUE,
        "panelAfterExecCloseBlue":PANEL_AFTER_EXEC_CLOSE_BLUE,"roleDelayBlue":ROLE_DELAY_BLUE,
        "releaseBeforeEndDaa":RELEASE_BEFORE_END_DAA,"activationDaa":public.map_or(ACTIVATION_DAA, |a| a.manifest.activation_daa),"firstAssignment":public.map_or_else(first_assignment, |a| a.rules.first_assignment),"canonicalBlueRenewal":"preserve packing without repeating initial migration offsets","gc2StageUnits":GC2_UNITS,"gc2ObservationBlue":GC2_OBSERVATION_BLUE,
        "candidateOrder":"ascending uniform blue shift within min(original blue stride, maxBlueShift)",
        "guarantee":"necessary capacity and order only; actual accepted predecessors, DAA, slot, funding and shared room remain required"}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn original() -> ScheduleOpening {
        ScheduleOpening {
            rounds: [
                RecoveryRound {
                    vss_and_freeze_blue: [5522, 5570, 5594, 5618, 5642, 5682],
                    release_from_daa: 2843,
                    deadline_exclusive_daa: 2864,
                    freeze_policy: Hash64::from_u64_word(1),
                },
                RecoveryRound {
                    vss_and_freeze_blue: [5370, 5418, 5442, 5466, 5490, 5730],
                    release_from_daa: 2869,
                    deadline_exclusive_daa: 2893,
                    freeze_policy: Hash64::from_u64_word(2),
                },
                RecoveryRound {
                    vss_and_freeze_blue: [5734, 5782, 5806, 5830, 5854, 5892],
                    release_from_daa: 2957,
                    deadline_exclusive_daa: 2989,
                    freeze_policy: Hash64::default(),
                },
            ],
            blue_stride: 680,
            daa_stride: 340,
        }
    }
    #[test]
    fn capacity_lineage_requires_version_two_without_reusing_the_fixed_first_assignment() {
        let (_, capacity) = crate::palw_gc2::capacity_v1::fixture();
        let rules = capacity.rules;
        let prior = (rules.predecessor_generation, rules.predecessor_assignment);
        assert_ne!(rules.first_assignment, first_assignment());
        assert!(capacity_lineage_requires_proposal(capacity, prior, rules.first_assignment, None).unwrap());
        assert!(capacity_lineage_requires_proposal(capacity, prior, first_assignment(), None).is_err());
        let earlier = (prior.0 - 1, Hash64::from_u64_word(87));
        assert!(!capacity_lineage_requires_proposal(capacity, earlier, earlier.1, None).unwrap());
        let later = (prior.0 + 1, rules.first_assignment);
        let next = Hash64::from_u64_word(88);
        assert!(capacity_lineage_requires_proposal(capacity, later, next, None).is_err());
        assert!(capacity_lineage_requires_proposal(capacity, later, next, Some(RULES_VERSION)).is_err());
        assert!(
            capacity_lineage_requires_proposal(capacity, later, next, Some(crate::palw_gc2::capacity_v1::SCHEDULE_RULES_VERSION))
                .unwrap()
        );
        let mut proposal = DefaultScheduleProposal {
            source_parent: Hash64::from_u64_word(89),
            rules_version: RULES_VERSION,
            opening: candidate(&original(), 5213, 0).unwrap(),
        };
        validate_shape(&original(), &proposal).unwrap();
        assert!(validate_shape_for_capacity(&original(), &proposal, Some(capacity)).is_err());
        proposal.rules_version = crate::palw_gc2::capacity_v1::SCHEDULE_RULES_VERSION;
        validate_shape_for_capacity(&original(), &proposal, Some(capacity)).unwrap();
        assert!(validate_shape(&original(), &proposal).is_err());
    }
    #[test]
    fn profile_seed_is_reproducible_without_a_clock_rate() {
        let x = candidate(&original(), 5213, 0).unwrap();
        assert_eq!(x.rounds[0].vss_and_freeze_blue, [5440, 5488, 5512, 5536, 5560, 5584]);
        assert_eq!(x.rounds[1].vss_and_freeze_blue, [5316, 5364, 5388, 5412, 5436, 5604]);
        assert_eq!(x.rounds[2].vss_and_freeze_blue, [5750, 5798, 5822, 5846, 5870, 5908]);
        assert_eq!(x.rounds.each_ref().map(|r| r.release_from_daa), [2795, 2810, 2957]);
        assert_eq!(x.rounds.each_ref().map(|r| r.deadline_exclusive_daa), [2864, 2893, 2989]);
        assert_eq!((x.blue_stride, x.daa_stride), (680, 340));
    }
    #[test]
    fn proposal_wire_binds_source_and_rule_independently_of_opening() {
        let p = DefaultScheduleProposal {
            source_parent: Hash64::from_u64_word(2),
            rules_version: RULES_VERSION,
            opening: candidate(&original(), 5213, 0).unwrap(),
        };
        let bytes = borsh::to_vec(&p).unwrap();
        assert_eq!(bytes.len(), PROPOSAL_BYTES);
        assert_eq!(PROPOSAL_BYTES, 472);
        let mut other = p.clone();
        other.source_parent = Hash64::from_u64_word(3);
        assert_ne!(bytes, borsh::to_vec(&other).unwrap());
        assert_eq!(p.opening.commitment(), other.opening.commitment());
        other.rules_version += 1;
        assert!(validate_shape(&original(), &other).is_err());
    }
    #[test]
    fn candidate_order_is_bounded_and_preserves_signed_upper_bounds() {
        let o = original();
        let a = candidate(&o, 5213, 0).unwrap();
        let b = candidate(&o, 5213, 1).unwrap();
        for purpose in 0..3 {
            for cut in 0..6 {
                assert_eq!(a.rounds[purpose].vss_and_freeze_blue[cut] + 1, b.rounds[purpose].vss_and_freeze_blue[cut]);
            }
            assert_eq!(b.rounds[purpose].deadline_exclusive_daa, o.rounds[purpose].deadline_exclusive_daa);
            assert_eq!(b.rounds[purpose].freeze_policy, o.rounds[purpose].freeze_policy);
        }
        assert!(candidate(&o, 5213, 681).is_err());
        assert!(candidate(&o, u64::MAX - 10, 0).is_err());
    }
    #[test]
    fn source_lead_and_shape_reject_retimed_carriers() {
        let o = original();
        let x = candidate(&o, 5310, 0).unwrap();
        assert_eq!(x.rounds[1].vss_and_freeze_blue[0], 5326);
        let mut p = DefaultScheduleProposal { source_parent: Hash64::from_u64_word(4), rules_version: RULES_VERSION, opening: x };
        validate_shape(&o, &p).unwrap();
        p.opening.rounds[0].vss_and_freeze_blue[2] += 1;
        assert!(validate_shape(&o, &p).is_err());
        p.opening = candidate(&o, 5213, 0).unwrap();
        p.opening.rounds[1].release_from_daa += 1;
        assert!(validate_shape(&o, &p).is_err());
    }
    #[test]
    fn canonical_successors_do_not_accumulate_blue_or_release_advance() {
        let first = candidate(&original(), 5213, 0).unwrap();
        let next = first.next().unwrap();
        let second = candidate(&next, 5213 + 680, 0).unwrap();
        assert_eq!(borsh::to_vec(&next).unwrap(), borsh::to_vec(&second).unwrap());
        let proposal =
            DefaultScheduleProposal { source_parent: Hash64::from_u64_word(9), rules_version: RULES_VERSION, opening: second };
        validate_shape(&next, &proposal).unwrap();
        let delayed = candidate(&next, 5213 + 680, 1).unwrap();
        assert_eq!(delayed.rounds[0].release_from_daa, next.rounds[0].release_from_daa);
        assert_eq!(delayed.rounds[2].vss_and_freeze_blue[0], next.rounds[2].vss_and_freeze_blue[0] + 1);
    }
    #[test]
    fn original_g14_gc2_causal_gaps_reject_too_short_schedules() {
        let params = &crate::config::params::TESTNET_PARAMS;
        let mut x = candidate(&original(), 5213, 0).unwrap();
        assert!(causal_order(params, 5213, 2606, &x));
        x.rounds[1].vss_and_freeze_blue[5] = x.rounds[0].vss_and_freeze_blue[5] + 8;
        assert!(!causal_order(params, 5213, 2606, &x));
        x = candidate(&original(), 5213, 0).unwrap();
        x.rounds[2].vss_and_freeze_blue[0] = x.rounds[1].vss_and_freeze_blue[5] + 100;
        assert!(!causal_order(params, 5213, 2606, &x));
    }
}
