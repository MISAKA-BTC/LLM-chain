//! Signed isolated successor contracts with a source-bound deterministic default opening.
use super::{
    common_role::{
        CommonRoleAssignment, CommonRoleFreeze, CommonRoleTerms,
        handover::{Handover, ScheduleOpening},
    },
    rebootstrap::RecoveryRound,
    split_windows::SplitWindows,
};
use crate::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_gc2::{capacity_v1::IsolatedCapacityV1, profile::Gc2Profile, public_activation::PublicActivationV1, shared_court_schedule},
    palw_state_v2::PalwChainStateV2,
};
use sha3::{Digest, Sha3_512};
use std::{io, sync::LazyLock};

pub mod default_schedule;
use default_schedule::DefaultScheduleProposal;

pub const FROM_DAA: u64 = 1_976;
pub const R12_ANCHOR: &str =
    "2766bd25c587e9d30fe341bd220af3f4999adc5af70a37e0a34fea5e7d2a40cb677786680d50dc2c7b683075023d7f259935e633d4a2c22d3260a84dd564be1e";
static ANCHOR: LazyLock<Hash64> = LazyLock::new(|| R12_ANCHOR.parse().expect("fixed R12 checkpoint"));
fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}

pub(crate) fn active_profile(profile: Gc2Profile, daa: u64) -> bool {
    profile.public_activation().is_some_and(|activation| daa >= activation.manifest.activation_daa)
        || (daa >= FROM_DAA && shared_court_schedule::active(profile, daa))
}
pub fn active(params: &Params, daa: u64) -> bool {
    params.isolated_court_schedule_active_at(daa) && params.isolated_gc2_profile_at(daa).is_some_and(|p| active_profile(p, daa))
}
pub fn history_anchor(params: &Params) -> Hash64 {
    params
        .isolated_gc2_profile()
        .and_then(Gc2Profile::public_activation)
        .map_or(*ANCHOR, |activation| activation.manifest.bootstrap.block)
}
pub fn on_held_history(params: &Params, native: &dyn ConsensusApi, parent: Hash64) -> io::Result<bool> {
    native.palw_gc2_checked_ancestor_v1(history_anchor(params), parent)
}

pub(crate) fn family() -> Hash64 {
    static FAMILY: LazyLock<Hash64> = LazyLock::new(|| {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/isolated/TB1/signed-service-windows/v1")
                .chain_update(shared_court_schedule::id().as_byte_slice())
                .chain_update(ANCHOR.as_byte_slice())
                .chain_update(FROM_DAA.to_le_bytes())
                .chain_update(b"short-freeze/release/certificate/role-handover;original-unless-four-bindings-consent")
                .chain_update(borsh::to_vec(&super::split_windows::CUT_OFFSETS).expect("fixed cuts"))
                .finalize()
                .into(),
        )
    });
    *FAMILY
}

fn public_family(activation_id: Hash64) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/testnet-12/TB1/signed-service-windows/v1")
            .chain_update(activation_id.as_byte_slice())
            .chain_update(family().as_byte_slice())
            .finalize()
            .into(),
    )
}
pub(crate) fn family_for_profile(profile: Gc2Profile) -> Hash64 {
    profile.public_activation_id().map_or_else(family, public_family)
}
fn family_for_scope(public: Option<PublicActivationV1>) -> io::Result<Hash64> {
    public.map_or_else(
        || Ok(family()),
        |activation| activation.id().map(public_family).map_err(|why| io::Error::new(io::ErrorKind::InvalidData, format!("{why:?}"))),
    )
}

fn family_for_contract(public: Option<PublicActivationV1>, capacity: Option<IsolatedCapacityV1>) -> io::Result<Hash64> {
    let previous = family_for_scope(public)?;
    let Some(capacity) = capacity else { return Ok(previous) };
    Ok(Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/TB1/prospective-capacity-consent/v1")
            .chain_update(previous.as_byte_slice())
            .chain_update(capacity.id().map_err(|why| io::Error::other(format!("{why:?}")))?.as_byte_slice())
            .finalize()
            .into(),
    ))
}

fn capacity_for_history(
    capacity: Option<IsolatedCapacityV1>,
    parent: &Handover,
    assignment: Hash64,
) -> io::Result<Option<IsolatedCapacityV1>> {
    let Some(capacity) = capacity else { return Ok(None) };
    if parent.epoch_number < capacity.rules.predecessor_generation {
        return Ok(None);
    }
    if parent.epoch_number == capacity.rules.predecessor_generation
        && (parent.assignment != capacity.rules.predecessor_assignment || assignment != capacity.rules.first_assignment)
    {
        return Err(invalid("capacity successor differs from its adopted first assignment"));
    }
    Ok(Some(capacity))
}

/// A retained public row cannot reinterpret an older signed cohort. Its first
/// new cohort has one exact predecessor; each later caller must prove the
/// retained predecessor proposal before using this scope.
fn scope_for_history(
    public: Option<PublicActivationV1>,
    parent: &Handover,
    assignment: Hash64,
) -> io::Result<Option<PublicActivationV1>> {
    let Some(activation) = public else { return Ok(None) };
    if parent.epoch_number < activation.rules.predecessor_generation {
        return Ok(None);
    }
    if parent.epoch_number == activation.rules.predecessor_generation
        && (parent.assignment != activation.rules.predecessor_assignment || assignment != activation.rules.first_assignment)
    {
        return Err(invalid("public successor differs from its adopted first selection"));
    }
    Ok(Some(activation))
}

pub(crate) struct Terms {
    pub(crate) digest: Hash64,
    pub(crate) windows: SplitWindows,
    generation: u64,
    predecessor: Hash64,
    opening: Hash64,
    pub(crate) amendment: Option<Hash64>,
    public: Option<PublicActivationV1>,
    capacity: Option<IsolatedCapacityV1>,
}

pub(crate) fn terms_from_history(
    parent: &Handover,
    authority: Hash64,
    freeze: &CommonRoleFreeze,
    selected: &CommonRoleAssignment,
    assignment: Hash64,
    proposed: Option<&DefaultScheduleProposal>,
    public: Option<PublicActivationV1>,
) -> io::Result<Terms> {
    terms_from_history_with_capacity(parent, authority, freeze, selected, assignment, proposed, public, None)
}

pub(crate) fn terms_from_history_with_capacity(
    parent: &Handover,
    authority: Hash64,
    freeze: &CommonRoleFreeze,
    selected: &CommonRoleAssignment,
    assignment: Hash64,
    proposed: Option<&DefaultScheduleProposal>,
    public: Option<PublicActivationV1>,
    capacity: Option<IsolatedCapacityV1>,
) -> io::Result<Terms> {
    let public = scope_for_history(public, parent, assignment)?;
    let capacity = capacity_for_history(capacity, parent, assignment)?;
    let opening = parent.opening.next().ok_or_else(|| invalid("exhausted successor opening"))?;
    if (public.is_none() && parent.epoch_number < 3)
        || parent.round() != freeze.round
        || freeze.id() != assignment
        || selected.round != freeze.round
        || selected.freeze != assignment
        || freeze.terms.next_schedule != opening.commitment()
        || opening.successor(&freeze.terms).is_none()
    {
        return Err(invalid("split consent differs from precommitted successor"));
    }
    let generation = parent.epoch_number.checked_add(1).ok_or_else(|| invalid("generation overflow"))?;
    let windows = SplitWindows::from_rounds(&opening.rounds)?;
    let original = opening;
    let opening = original.commitment();
    let body = borsh::to_vec(&(
        family_for_contract(public, capacity)?,
        authority,
        parent.assignment,
        generation,
        assignment,
        freeze.terms.policy_root(),
        selected.marker(),
        opening,
        &windows,
    ))?;
    let digest = Hash64::from_bytes(
        Sha3_512::new().chain_update(b"MISAKA/TB1/new-cohort/split-service-consent/v1").chain_update(body).finalize().into(),
    );
    let mut terms = Terms { digest, windows, generation, predecessor: authority, opening, amendment: None, public, capacity };
    if let Some(proposal) = proposed {
        let proposed = &proposal.opening;
        default_schedule::validate_shape_for_capacity(&original, proposal, capacity)?;
        proposed_role_terms(&original, proposed, &freeze.terms)?;
        terms.windows = SplitWindows::from_rounds(&proposed.rounds)?;
        terms.digest = Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/TB1/new-cohort/selected-schedule-consent/v6")
                .chain_update(terms.digest.as_byte_slice())
                .chain_update(borsh::to_vec(&original)?)
                .chain_update(borsh::to_vec(proposed)?)
                .chain_update(default_schedule::rules_id_for_contract(public, capacity)?.as_byte_slice())
                .chain_update(proposal.source_parent.as_byte_slice())
                .chain_update(proposal.rules_version.to_le_bytes())
                .finalize()
                .into(),
        );
        terms.amendment = Some(proposed.commitment());
    }
    Ok(terms)
}

/// Validate the complete new opening against the predecessor's immutable
/// contract. The isolated default rule derives blue cuts and release starts
/// inside the same interval. Every original upper bound and stride is kept.
pub(crate) fn proposed_role_terms(
    original: &ScheduleOpening,
    proposed: &ScheduleOpening,
    terms: &CommonRoleTerms,
) -> io::Result<CommonRoleTerms> {
    if original.commitment() != terms.next_schedule
        || original.blue_stride != proposed.blue_stride
        || original.daa_stride != proposed.daa_stride
        || original.rounds.iter().zip(&proposed.rounds).any(|(old, new)| {
            old.deadline_exclusive_daa != new.deadline_exclusive_daa
                || old.freeze_policy != new.freeze_policy
                || new.vss_and_freeze_blue.windows(2).any(|cuts| cuts[0] >= cuts[1])
        })
    {
        return Err(invalid("selected schedule changes an original upper bound, stride or freeze policy"));
    }
    let mut selected = terms.clone();
    selected.next_schedule = proposed.commitment();
    if proposed.successor(&selected).is_none() {
        return Err(invalid("selected schedule is outside its signed service interval"));
    }
    Ok(selected)
}

pub(crate) fn selected_terms(state: &PalwChainStateV2, assignment: Hash64) -> io::Result<Terms> {
    let proposed = state.tb1_successor_proposal(assignment)?;
    selected_terms_with_proposal(state, assignment, proposed.as_ref())
}

pub(crate) fn selected_terms_with_proposal(
    state: &PalwChainStateV2,
    assignment: Hash64,
    proposed: Option<&DefaultScheduleProposal>,
) -> io::Result<Terms> {
    let round = state.tb1_current_common_handover()?.ok_or_else(|| invalid("missing predecessor cohort"))?;
    let parent = state.tb1_common_handover(round)?.ok_or_else(|| invalid("missing predecessor opening"))?;
    let auth = state.tb1_cohort_authority(parent.assignment)?.ok_or_else(|| invalid("missing predecessor authority"))?;
    let freeze = state.tb1_common_role_freeze(round)?.ok_or_else(|| invalid("missing selected ROLE freeze"))?;
    let selected = state.tb1_common_role_assignment(round)?.ok_or_else(|| invalid("successor seats have not been selected"))?;
    let public = state.gc2_public_activation()?;
    if public.is_some_and(|a| parent.epoch_number > a.rules.predecessor_generation)
        && state.tb1_successor_proposal(parent.assignment)?.is_none()
    {
        return Err(invalid("public successor is missing its retained KEY06 predecessor"));
    }
    let capacity = state.gc2_capacity()?;
    if capacity.is_some_and(|c| parent.epoch_number > c.rules.predecessor_generation)
        && state
            .tb1_successor_proposal(parent.assignment)?
            .is_none_or(|proposal| proposal.rules_version != crate::palw_gc2::capacity_v1::SCHEDULE_RULES_VERSION)
    {
        return Err(invalid("capacity successor is missing its retained versioned predecessor"));
    }
    terms_from_history_with_capacity(&parent, auth, &freeze, &selected, assignment, proposed, public, capacity)
}

fn unsigned(params: &Params, state: &PalwChainStateV2, assignment: Hash64, daa: u64) -> io::Result<Terms> {
    if !active(params, daa)
        || !state.last_point().is_some_and(|p| active(params, p.daa_score))
        || state.tb1_cohort_authority(assignment)?.is_some()
        || state.tb1_cohort_certificate(assignment)?.is_some()
        || state.tb1_stage_reservation(assignment)?.is_some()
    {
        return Err(invalid("split consent requires a new, uncertified successor on the active adopted profile"));
    }
    let round = state.tb1_current_common_handover()?.ok_or_else(|| invalid("missing predecessor cohort"))?;
    let freeze = state.tb1_common_role_freeze(round)?.ok_or_else(|| invalid("missing selected ROLE freeze"))?;
    if !params.palw_tb1_stage_capacity_policy().is_some_and(|p| p.reserves_split_consents(freeze.terms.max_candidates)) {
        return Err(invalid("original ROLE evidence reserve cannot hold four signed successor consents"));
    }
    selected_terms(state, assignment)
}

pub fn signing_terms(params: &Params, state: &PalwChainStateV2, assignment: Hash64, daa: u64) -> io::Result<Hash64> {
    let terms = unsigned(params, state, assignment, daa)?;
    if terms.amendment.is_some() {
        return Err(invalid("selected successor schedule requires TB1KEY06 consent"));
    }
    Ok(terms.digest)
}

pub fn signing_terms_details(
    params: &Params,
    state: &PalwChainStateV2,
    assignment: Hash64,
    daa: u64,
) -> io::Result<serde_json::Value> {
    let terms = unsigned(params, state, assignment, daa)?;
    if terms.amendment.is_some() {
        return Err(invalid("selected successor schedule requires TB1KEY06 consent"));
    }
    Ok(serde_json::json!({
        "termsId":terms.digest, "family":family_for_contract(terms.public, terms.capacity)?, "generation":terms.generation, "assignment":assignment,
        "predecessorAuthority":terms.predecessor, "originalOpening":terms.opening,
        "fromDaa":terms.public.map_or(FROM_DAA, |a| a.manifest.activation_daa),
        "historyAnchor":history_anchor(params), "windows":terms.windows,
        "serviceOrder":["shortFreeze","release","certificate","nextCohortAuthorizationForRoleOnly"],
        "consent":"The original service windows apply unless all four new seats consent to these exact subwindows; unanimous consent binds the subwindows.",
        "clock":"DAA half-open; selected ancestry, funding and the original blue closes also apply"
    }))
}

/// New successors require four independent opt-ins before the predecessor
/// quorum can sign the event-mode plan commitment. Original schedule bytes
/// and all predecessor duties remain in the signed statement.
pub(crate) fn event_digest(terms: &Terms) -> io::Result<Hash64> {
    if terms.public.is_none() && terms.generation < 5 {
        return Err(invalid("event successor must follow held generation four"));
    }
    Ok(Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(if terms.public.is_some() {
                b"MISAKA/testnet-12/TB1/selected-schedule-service-consent/v6".as_slice()
            } else if terms.amendment.is_some() {
                b"MISAKA/TB1/isolated/selected-schedule-service-consent/v6".as_slice()
            } else {
                b"MISAKA/TB1/isolated/conditional-service-consent/v5".as_slice()
            })
            .chain_update(terms.digest.as_byte_slice())
            .chain_update(b"GC2PLAN6/funded-conditional-service-quotas/v6")
            .chain_update(
                b"EXEC+PANEL/original-blue-freeze/3-selected-ancestors/accepted-short-freeze/paid-release/verified-certificate",
            )
            .chain_update(b"retry-in-free-shared-capacity/original-daa-upper/ROLE-signed-split")
            .chain_update(b"one-funded-MLDSA87-input/one-change-output/max-contextual-storage=max(compute,transient)-of-phase/v1")
            .finalize()
            .into(),
    ))
}

pub fn event_signing_terms(params: &Params, state: &PalwChainStateV2, assignment: Hash64, daa: u64) -> io::Result<Hash64> {
    let t = unsigned(params, state, assignment, daa)?;
    if t.amendment.is_some() {
        return Err(invalid("selected successor schedule requires TB1KEY06 consent"));
    }
    let digest = event_digest(&t)?;
    state.tb1_check_event_enrollment(assignment, digest)?;
    Ok(digest)
}

pub fn event_signing_terms_details(
    params: &Params,
    state: &PalwChainStateV2,
    assignment: Hash64,
    daa: u64,
) -> io::Result<serde_json::Value> {
    let t = unsigned(params, state, assignment, daa)?;
    let digest = event_signing_terms(params, state, assignment, daa)?;
    Ok(serde_json::json!({
        "termsId":digest,"generation":t.generation,"assignment":assignment,"predecessorAuthority":t.predecessor,
        "originalOpening":t.opening,"binding":"TB1KEY05","gc2PlanVersion":6,"selectedDepthAfterFreeze":3,
        "serviceRule":"next free eligible shared block following its accepted predecessor",
        "order":["acceptedFreeze","depthCheckedShortFreeze","releaseBatch","certificate"],"deadline":"original exclusive DAA","nativeCarrier":"one funded ML-DSA-87 input and one change output","contextualStorageCap":"max of signed compute and transient Mass for each service phase"
    }))
}

fn reviewed_proposal(
    params: &Params,
    state: &PalwChainStateV2,
    assignment: Hash64,
    daa: u64,
    proposal: &DefaultScheduleProposal,
    source: Option<&PalwChainStateV2>,
) -> io::Result<Terms> {
    unsigned(params, state, assignment, daa)?;
    let terms = selected_terms_with_proposal(state, assignment, Some(proposal))?;
    let digest = event_digest(&terms)?;
    state.tb1_check_proposal_enrollment(assignment, proposal, digest)?;
    let enrolled = state.tb1_successor_proposal(assignment)?;
    if enrolled.is_none() {
        let source = source
            .or_else(|| state.last_point().filter(|point| point.block == proposal.source_parent).map(|_| state))
            .ok_or_else(|| invalid("missing authenticated default schedule source state"))?;
        default_schedule::verify_source(params, source, assignment, proposal)?;
    }
    let round = state.tb1_current_common_handover()?.ok_or_else(|| invalid("missing predecessor cohort"))?;
    let freeze = state.tb1_common_role_freeze(round)?.ok_or_else(|| invalid("missing selected ROLE freeze"))?;
    if !params.palw_tb1_stage_capacity_policy().is_some_and(|policy| policy.reserves_schedule_consents(freeze.terms.max_candidates)) {
        return Err(invalid("original ROLE reserve cannot retain the complete default proposal"));
    }
    default_schedule::recheck_capacity(params, state, assignment, daa, proposal)?;
    Ok(terms)
}

/// Reproduce at the authenticated origin, then recheck capacity at the actual
/// accepting parent. Later seats retain the first enrolled proposal verbatim.
pub fn proposal_signing_terms(
    params: &Params,
    state: &PalwChainStateV2,
    assignment: Hash64,
    daa: u64,
    proposal: &DefaultScheduleProposal,
    source: Option<&PalwChainStateV2>,
) -> io::Result<Hash64> {
    event_digest(&reviewed_proposal(params, state, assignment, daa, proposal, source)?)
}

fn opening_details(opening: &ScheduleOpening) -> serde_json::Value {
    let rounds: Vec<_> = opening
        .rounds
        .iter()
        .map(|round| {
            serde_json::json!({
                "vssAndFreezeBlue":round.vss_and_freeze_blue,
                "releaseFromDaa":round.release_from_daa,
                "deadlineExclusiveDaa":round.deadline_exclusive_daa,
                "freezePolicy":round.freeze_policy,
            })
        })
        .collect();
    serde_json::json!({
        "commitment":opening.commitment(), "rounds":rounds,
        "blueStride":opening.blue_stride, "daaStride":opening.daa_stride,
    })
}

pub fn proposal_signing_terms_details(
    params: &Params,
    state: &PalwChainStateV2,
    assignment: Hash64,
    daa: u64,
    proposal: &DefaultScheduleProposal,
    source: Option<&PalwChainStateV2>,
) -> io::Result<serde_json::Value> {
    let terms = reviewed_proposal(params, state, assignment, daa, proposal, source)?;
    let round = state.tb1_current_common_handover()?.ok_or_else(|| invalid("missing predecessor cohort"))?;
    let parent = state.tb1_common_handover(round)?.ok_or_else(|| invalid("missing predecessor opening"))?;
    let original = parent.opening.next().ok_or_else(|| invalid("exhausted successor opening"))?;
    let freeze = state.tb1_common_role_freeze(round)?.ok_or_else(|| invalid("missing selected ROLE freeze"))?;
    Ok(serde_json::json!({
        "termsId":event_digest(&terms)?, "generation":terms.generation, "assignment":assignment,
        "predecessorAuthority":terms.predecessor, "binding":"TB1KEY06", "gc2PlanVersion":6,
        "sourceParent":proposal.source_parent, "rulesVersion":proposal.rules_version,
        "defaultRules":default_schedule::rules_details_for_contract(terms.public, terms.capacity)?,
        "proposalBytes":default_schedule::PROPOSAL_BYTES,
        "proposalHex":faster_hex::hex_string(&borsh::to_vec(proposal)?),
        "originalOpening":opening_details(&original), "proposedOpening":opening_details(&proposal.opening),
        "serviceFromDaa":freeze.terms.service_from_daa,
        "serviceUntilExclusiveDaa":freeze.terms.service_until_exclusive,
        "evidenceUntilExclusiveDaa":freeze.terms.evidence_until_exclusive,
        "enrolled":state.tb1_successor_proposal(assignment)?.is_some(),
        "nativeAllocationReview":"passed at the next selected position from this parent",
        "conditionalChecks":"native GC2 wire minima and necessary Original/G14 order; actual claim envelopes, GC2 signed budget, storage and free carrier positions remain checked by ordinary admission",
        "activationRequires":"four identical owner and worker proposals, predecessor quorum certificate, funded duties and live allocation",
        "clock":"independent blue and DAA; no future progress or delivery guarantee",
        "fundsCommitted":false,
    }))
}

/// Same fixed-size predecessor statement, distinct signed plan identity.
/// A vote over the original plan cannot be replayed for this successor.
pub(crate) fn authorized_event_plan(plan: Hash64, intent: Hash64) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/TB1/conditional-successor-plan/v5")
            .chain_update(plan.as_byte_slice())
            .chain_update(intent.as_byte_slice())
            .finalize()
            .into(),
    )
}

pub(crate) fn compare_windows(terms: &Terms, rounds: &[RecoveryRound; 3]) -> io::Result<()> {
    if terms.windows != SplitWindows::from_rounds(rounds)? {
        return Err(invalid("consented windows differ from proposed reservation"));
    }
    Ok(())
}

#[cfg(test)]
mod event_tests {
    use super::*;
    #[test]
    fn future_generation_terms_change_the_predecessor_vote_and_cannot_reuse_a_held_digest() {
        let h = Hash64::from_u64_word;
        let mut terms = Terms {
            digest: h(15),
            windows: SplitWindows::from_outer([(10, 50), (60, 100), (110, 150)]).unwrap(),
            generation: 4,
            predecessor: h(12),
            opening: h(13),
            amendment: None,
            public: None,
            capacity: None,
        };
        assert!(event_digest(&terms).is_err());
        terms.generation = 5;
        let first = event_digest(&terms).unwrap();
        assert_ne!(first, terms.digest);
        assert_ne!(authorized_event_plan(h(9), first), h(9));
        terms.digest = h(16);
        let other = event_digest(&terms).unwrap();
        assert_ne!(first, other);
        assert_ne!(authorized_event_plan(h(9), first), authorized_event_plan(h(9), other));
    }
}
