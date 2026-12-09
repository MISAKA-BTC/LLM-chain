//! Opt-in for a new isolated successor on its precommitted rolling schedule.
use super::{
    common_role::{CommonRoleAssignment, CommonRoleFreeze, handover::Handover},
    rebootstrap::RecoveryRound,
    split_windows::SplitWindows,
};
use crate::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_gc2::{profile::Gc2Profile, shared_court_schedule},
    palw_state_v2::PalwChainStateV2,
};
use sha3::{Digest, Sha3_512};
use std::{io, sync::LazyLock};

pub const FROM_DAA: u64 = 1_976;
pub const R12_ANCHOR: &str =
    "2766bd25c587e9d30fe341bd220af3f4999adc5af70a37e0a34fea5e7d2a40cb677786680d50dc2c7b683075023d7f259935e633d4a2c22d3260a84dd564be1e";
static ANCHOR: LazyLock<Hash64> = LazyLock::new(|| R12_ANCHOR.parse().expect("fixed R12 checkpoint"));
fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}

pub(crate) fn active_profile(profile: Gc2Profile, daa: u64) -> bool {
    daa >= FROM_DAA && shared_court_schedule::active(profile, daa)
}
pub fn active(params: &Params, daa: u64) -> bool {
    params.isolated_court_schedule_active_at(daa) && params.isolated_gc2_profile_at(daa).is_some_and(|p| active_profile(p, daa))
}
pub fn history_anchor() -> Hash64 {
    *ANCHOR
}
pub fn on_held_history(native: &dyn ConsensusApi, parent: Hash64) -> io::Result<bool> {
    native.palw_gc2_checked_ancestor_v1(*ANCHOR, parent)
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

pub(crate) struct Terms {
    pub(crate) digest: Hash64,
    pub(crate) windows: SplitWindows,
    generation: u64,
    predecessor: Hash64,
    opening: Hash64,
}

pub(crate) fn terms_from_history(
    parent: &Handover,
    authority: Hash64,
    freeze: &CommonRoleFreeze,
    selected: &CommonRoleAssignment,
    assignment: Hash64,
) -> io::Result<Terms> {
    let opening = parent.opening.next().ok_or_else(|| invalid("exhausted successor opening"))?;
    if parent.epoch_number < 3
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
    let opening = opening.commitment();
    let body = borsh::to_vec(&(
        family(),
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
    Ok(Terms { digest, windows, generation, predecessor: authority, opening })
}

pub(crate) fn selected_terms(state: &PalwChainStateV2, assignment: Hash64) -> io::Result<Terms> {
    let round = state.tb1_current_common_handover()?.ok_or_else(|| invalid("missing predecessor cohort"))?;
    let parent = state.tb1_common_handover(round)?.ok_or_else(|| invalid("missing predecessor opening"))?;
    let auth = state.tb1_cohort_authority(parent.assignment)?.ok_or_else(|| invalid("missing predecessor authority"))?;
    let freeze = state.tb1_common_role_freeze(round)?.ok_or_else(|| invalid("missing selected ROLE freeze"))?;
    let selected = state.tb1_common_role_assignment(round)?.ok_or_else(|| invalid("successor seats have not been selected"))?;
    terms_from_history(&parent, auth, &freeze, &selected, assignment)
}

fn unsigned(params: &Params, state: &PalwChainStateV2, assignment: Hash64, daa: u64) -> io::Result<Terms> {
    if !active(params, daa)
        || !state.last_point().is_some_and(|p| active(params, p.daa_score))
        || state.tb1_cohort_authority(assignment)?.is_some()
        || state.tb1_cohort_certificate(assignment)?.is_some()
        || state.tb1_stage_reservation(assignment)?.is_some()
    {
        return Err(invalid("split consent requires a new, uncertified successor on the active isolated profile"));
    }
    let round = state.tb1_current_common_handover()?.ok_or_else(|| invalid("missing predecessor cohort"))?;
    let freeze = state.tb1_common_role_freeze(round)?.ok_or_else(|| invalid("missing selected ROLE freeze"))?;
    if !params.palw_tb1_stage_capacity_policy().is_some_and(|p| p.reserves_split_consents(freeze.terms.max_candidates)) {
        return Err(invalid("original ROLE evidence reserve cannot hold four signed successor consents"));
    }
    selected_terms(state, assignment)
}

pub fn signing_terms(params: &Params, state: &PalwChainStateV2, assignment: Hash64, daa: u64) -> io::Result<Hash64> {
    Ok(unsigned(params, state, assignment, daa)?.digest)
}

pub fn signing_terms_details(
    params: &Params,
    state: &PalwChainStateV2,
    assignment: Hash64,
    daa: u64,
) -> io::Result<serde_json::Value> {
    let terms = unsigned(params, state, assignment, daa)?;
    Ok(serde_json::json!({
        "termsId":terms.digest, "family":family(), "generation":terms.generation, "assignment":assignment,
        "predecessorAuthority":terms.predecessor, "originalOpening":terms.opening, "fromDaa":FROM_DAA,
        "r12Anchor":R12_ANCHOR, "windows":terms.windows,
        "serviceOrder":["shortFreeze","release","certificate","nextCohortAuthorizationForRoleOnly"],
        "consent":"The original service windows apply unless all four new seats consent to these exact subwindows; unanimous consent binds the subwindows.",
        "clock":"DAA half-open; selected ancestry, funding and the original blue closes also apply"
    }))
}

/// New successors require four independent opt-ins before the predecessor
/// quorum can sign the event-mode plan commitment. Original schedule bytes
/// and all predecessor duties remain in the signed statement.
pub(crate) fn event_digest(terms: &Terms) -> io::Result<Hash64> {
    if terms.generation < 5 { return Err(invalid("event successor must follow held generation four")); }
    Ok(Hash64::from_bytes(Sha3_512::new()
        .chain_update(b"MISAKA/TB1/isolated/conditional-service-consent/v5")
        .chain_update(terms.digest.as_byte_slice())
        .chain_update(b"GC2PLAN6/funded-conditional-service-quotas/v6")
        .chain_update(b"EXEC+PANEL/original-blue-freeze/3-selected-ancestors/accepted-short-freeze/paid-release/verified-certificate")
        .chain_update(b"retry-in-free-shared-capacity/original-daa-upper/ROLE-signed-split")
        .chain_update(b"one-funded-MLDSA87-input/one-change-output/max-contextual-storage=max(compute,transient)-of-phase/v1")
        .finalize().into()))
}

pub fn event_signing_terms(params: &Params, state: &PalwChainStateV2, assignment: Hash64, daa: u64) -> io::Result<Hash64> {
    let t = unsigned(params, state, assignment, daa)?;
    let digest = event_digest(&t)?;
    state.tb1_check_event_enrollment(assignment, digest)?;
    Ok(digest)
}

pub fn event_signing_terms_details(params: &Params, state: &PalwChainStateV2, assignment: Hash64, daa: u64)
    -> io::Result<serde_json::Value> {
    let t = unsigned(params,state,assignment,daa)?;
    let digest = event_signing_terms(params,state,assignment,daa)?;
    Ok(serde_json::json!({
        "termsId":digest,"generation":t.generation,"assignment":assignment,"predecessorAuthority":t.predecessor,
        "originalOpening":t.opening,"binding":"TB1KEY05","gc2PlanVersion":6,"selectedDepthAfterFreeze":3,
        "serviceRule":"next free eligible shared block following its accepted predecessor",
        "order":["acceptedFreeze","depthCheckedShortFreeze","releaseBatch","certificate"],"deadline":"original exclusive DAA","nativeCarrier":"one funded ML-DSA-87 input and one change output","contextualStorageCap":"max of signed compute and transient Mass for each service phase"
    }))
}

/// Same fixed-size predecessor statement, distinct signed plan identity.
/// A vote over the original plan cannot be replayed for this successor.
pub(crate) fn authorized_event_plan(plan: Hash64, intent: Hash64) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/TB1/conditional-successor-plan/v5")
        .chain_update(plan.as_byte_slice()).chain_update(intent.as_byte_slice()).finalize().into())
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
        let h=Hash64::from_u64_word;
        let mut terms=Terms{digest:h(15),windows:SplitWindows::from_outer([(10,50),(60,100),(110,150)]).unwrap(),
            generation:4,predecessor:h(12),opening:h(13)};
        assert!(event_digest(&terms).is_err());
        terms.generation=5;
        let first=event_digest(&terms).unwrap();
        assert_ne!(first,terms.digest);
        assert_ne!(authorized_event_plan(h(9),first),h(9));
        terms.digest=h(16);
        let other=event_digest(&terms).unwrap();
        assert_ne!(first,other);
        assert_ne!(authorized_event_plan(h(9),first),authorized_event_plan(h(9),other));
    }
}
