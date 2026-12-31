//! **Court capacity in the fold** (audit G-07; `crate::palw_court_capacity_v1` for the design) — the per-block court budget, court
//! admission through the challenger's LG14-A reservation, the deadline-aware queue and its tickets, and the occupancy settlement. A
//! child module of `palw_state_v2`; every row it writes lives in the LG14-A dispute record (`PalwDisputeClaimV1::courts`) and goes
//! through that table's one journaled writer (delta 200), so restart, reorg, IBD and pruned import carry it unchanged.
//!
//! Below `palw_court_capacity_v1` — every block of every shipped network — every function here returns at once: `Legacy` for the
//! admission (the caller keeps int-12's concurrency cap), no charge, no sweep, no settlement.

use super::*;
use crate::palw_court_capacity_v1::*;

#[path = "palw_court_admission_workspace_v2.rs"]
mod admission_workspace;
#[path = "palw_claim_court_admission_workspace_v2.rs"]
mod claim_admission_workspace;
#[path = "palw_legacy_court_ingress_workspace_v2.rs"]
mod legacy_ingress_workspace;
#[path = "palw_winner_service_vector_fold_v1.rs"]
mod service_vector;
#[path = "palw_court_capacity_sweep_workspace_v2.rs"]
mod sweep_workspace;
pub(in crate::palw_state_v2) use service_vector::gc2_shared_phase;

#[cfg(test)]
pub(super) use service_vector::reserve_winner_service_vector;
pub(super) use service_vector::{
    CLAIM_MARKER_TURN, WINNER_MARKER_TURN, WINNER_SERVICE_VECTOR, requires_service_vector,
    reserve_winner_service_vector_with_calendar, staged_turn_covers, validate_service_vector_snapshot,
};

fn refused(why: impl Into<String>) -> PalwStateV2Error {
    PalwStateV2Error::CourtCapacityRefused(why.into())
}

/// The refusal code of a court-demanding claim whose promised retention is below its court guarantee's.
pub const PALW_COURT_RETENTION_BELOW_GUARANTEE_CODE_V1: &str = "COURT_RETENTION_BELOW_GUARANTEE";

/// Court admission's refusal while the prosecution's own row is QUEUED (it opens with its ticket).
pub const PALW_COURT_REFUSAL_QUEUED_V1: &str = "the prosecution is queued: it opens with its ticket";
/// Court admission's refusal when the challenger has no live dispute reservation on the claim yet.
pub const PALW_COURT_REFUSAL_NO_RESERVATION_V1: &str = "court admission past palw_court_capacity_v1 needs the challenger's own live dispute reservation on the claim (its claim-fixed \
     hard deadline and Final hold)";
/// Court admission's refusal when the challenger already runs a session on the claim.
pub const PALW_COURT_REFUSAL_RUNNING_V1: &str = "the reserver already runs a court session on this claim";
/// Court admission's refusal when the prosecution's ticket lapsed (its row is dropped at the next sweep; a later filing queues anew).
pub const PALW_COURT_REFUSAL_TICKET_EXPIRED_V1: &str = "the prosecution's court ticket has expired";

/// **Lane g14-court-capacity-r2: does a court-capacity refusal ask the filer to WAIT** (its row is queued, its ticket lapsed and
/// will be dropped, its reservation is not landed yet, or this block's court budget is spent) rather than to give up? A filer that
/// retries on these never files an object the fold refuses for good, and never abandons a prosecution the court will still serve.
pub fn palw_court_refusal_waits_v1(error: &PalwStateV2Error) -> bool {
    match error {
        PalwStateV2Error::CourtCapacityRefused(why) => {
            why.starts_with(PALW_COURT_REFUSAL_QUEUED_V1)
                || why.starts_with(PALW_COURT_REFUSAL_TICKET_EXPIRED_V1)
                || why.starts_with(PALW_COURT_REFUSAL_NO_RESERVATION_V1)
                || why.starts_with("the block's court budget")
        }
        _ => false,
    }
}

/// **Lane g14-court-capacity-r2: what `reserver`'s prosecution of `claim` should do now** — read off its court row, for a node's
/// filer: `None` below the fence (int-12's cap decides); else whether to file the accusation now (no row yet: it opens or queues; or
/// a live ticket), to wait (queued), or to stand aside (its session runs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PalwCourtProsecutionStepV1 {
    /// File (or re-file) the accusation now.
    File,
    /// Queued: file nothing until the row holds a ticket.
    Wait,
    /// The session runs: the court's moves, not a filing.
    Running,
}

pub fn palw_court_prosecution_step_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    claim: &Hash64,
    reserver: &PalwBondKeyV2,
    now: u64,
) -> Option<PalwCourtProsecutionStepV1> {
    params.court_capacity_at_v1(now)?;
    let row = state.legacy_disputes.get(claim).and_then(|record| record.courts.get(reserver));
    Some(match row.map(|row| row.stage) {
        None => PalwCourtProsecutionStepV1::File,
        Some(PalwCourtStageV1::Ticket { expires_daa, .. }) if now <= expires_daa => PalwCourtProsecutionStepV1::File,
        Some(PalwCourtStageV1::Ticket { .. }) | Some(PalwCourtStageV1::Queued { .. }) => PalwCourtProsecutionStepV1::Wait,
        Some(PalwCourtStageV1::Running { .. }) => PalwCourtProsecutionStepV1::Running,
    })
}

/// What court admission decided for a session about to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PalwCourtAdmissionV1 {
    /// Below the fence: the caller's int-12 concurrency cap decides.
    Legacy,
    /// Open the session now (free capacity and nobody queued, or the challenger's own ticket).
    Open,
    /// The prosecution was queued under its worst-case guarantee; no session opens in this object.
    Queued,
}

/// **The per-block court budget**: each court operation is charged its deterministic cost before its arm runs (the heavy-prompt
/// pattern: a refused operation does not refund the budget it asked for); an operation past the block's budget is refused. The
/// acceptance walk holds the same budget over the objects it admits.
pub(super) fn charge_court_op_v1(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    object: &PalwConsensusObjectV2,
) -> Result<(), PalwStateV2Error> {
    let Some((cost, one_move)) =
        crate::palw_court_transport_v1::palw_court_accounted_op_v1(&builder.state, builder.params, ctx.daa_score, object)
            .map_err(refused)?
    else {
        return Ok(());
    };
    let family = crate::palw_court_transport_v1::family_material_accounted_v2(&builder.state, builder.params, ctx.daa_score, object)
        .map_err(refused)?;
    let policy = builder
        .params
        .court_capacity_at_v1(ctx.daa_score)
        .or_else(|| family.as_ref().map(|_| crate::palw_g14_values_v1::PALW_G14_COURT_CAPACITY_POLICY_ESTIMATE_V1))
        .ok_or_else(|| refused("court operation has no active capacity budget"))?;
    let budget = if one_move { policy.one_move_budget } else { policy.block_budget };
    let already = if one_move { builder.court_one_move_spent } else { builder.court_cost_spent };
    let spent = already.checked_add(cost).ok_or_else(|| refused("the block's court budget accumulation overflows"))?;
    if !spent.fits_within(&budget) {
        return Err(refused(format!(
            "the block's court budget {budget:?} ({}) cannot take this operation ({cost:?}; {already:?} already spent)",
            if one_move { "one-move accusations" } else { "court sessions" }
        )));
    }
    if let Some((cost, service, reserved, message)) = family {
        use crate::palw_court_service_v1::ServiceCost;
        let old = builder.court_family_unreserved_service_spent_v2;
        let next = ServiceCost {
            bytes: old.bytes.checked_add(service.bytes).ok_or_else(|| refused("family source byte accumulation"))?,
            work: old.work.checked_add(service.work).ok_or_else(|| refused("family source work accumulation"))?,
            io: old.io.checked_add(service.io).ok_or_else(|| refused("family source IO accumulation"))?,
            controls: old.controls.checked_add(service.controls).ok_or_else(|| refused("family source control accumulation"))?,
        };
        builder.court_family_packing_spent_v2 =
            builder.court_family_packing_spent_v2.checked_add(cost).ok_or_else(|| refused("family packing accumulation"))?;
        builder.court_family_unreserved_service_spent_v2 = next;
        builder.court_family_charged_v2 = Some((message, service, reserved));
    }
    if one_move {
        builder.court_one_move_spent = spent;
    } else {
        builder.court_cost_spent = spent;
    }
    Ok(())
}

// ---- round 2: court-demanding claims and the bounded admission -------------------------------------------------------------------

/// **Is `claim` court-demanding** (lane g14-court-capacity-r2): a V2 Attempt of a class with fused-attention leaves (its lies are
/// adjudicated only through a court session), accepted at or past the court-capacity fence. Its first court row is its reserve row,
/// and the bounded admission counts it.
pub(super) fn palw_court_demanding_claim_v1(state: &PalwChainStateV2, from_daa: u64, claim: &PalwClaimStateV2) -> bool {
    matches!(claim.source, PalwClaimSourceV2::Attempt)
        && claim.accepted_daa >= from_daa
        && state.classes.get(&claim.class_id).is_some_and(|class| class.fused_attention)
}

/// **The bounded admission** (round 2): a new court-demanding claim (a fused-attention V2 Attempt whose trace retention is
/// `trace_retention_daa`) is admitted at `now` only while its hard-deadline bucket (`⌊hard / W⌋`) holds fewer than `M` in-flight
/// court-demanding claims — not voided, hard deadline not passed. `Ok` below the fence and for a class with no fused leaf. A pure read
/// of state (the producer's pre-check asks the same function).
pub(super) fn check_court_claim_admission_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    class_id: &Hash64,
    now: u64,
    trace_retention_daa: u64,
    span_daa: u64,
) -> Result<(), PalwStateV2Error> {
    let Some(context) = court_claim_admission_context_v2(state, params, class_id, now, trace_retention_daa, span_daa)? else {
        return Ok(());
    };
    let funded = palw_funded_court_reserve_claims_v1(state);
    check_court_claim_bucket_v2(state, params, context, &funded, now).map(|_| ())
}

#[derive(Clone, Copy)]
struct CourtClaimAdmissionContextV2 {
    from_daa: u64,
    width: u64,
    bucket: u64,
    cap: u64,
    w_disclose: u64,
    class: Hash64,
    exclude: Option<Hash64>,
}

fn court_claim_admission_context_v2(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    class_id: &Hash64,
    now: u64,
    trace_retention_daa: u64,
    span_daa: u64,
) -> Result<Option<CourtClaimAdmissionContextV2>, PalwStateV2Error> {
    let Some(mirror) = params.court_capacity_v1().filter(|m| m.active_at(now)) else { return Ok(None) };
    // **The retention a court-demanding claim promises** (user decision 2026-10-17): a fused-attention attempt must promise at least
    // the court-demanding retention, or it is not reward-bearing (option (b)'s refusal); a class that is not court-demanding may not
    // take the longer canonical value (one value per class: no second lottery draw).
    let fused = state.classes.get(class_id).is_some_and(|class| class.fused_attention);
    // RFC-0018 Gate C (user decision 2026-10-17): both canonical values carry the same certification extension (0 below its fence).
    let gate_c = crate::palw_rfc0018_v1::palw_gate_c_retention_extension_daa_v1(params, now);
    let court_retention = palw_court_demanding_retention_daa_v1(params, now).map_or(0, |r| r.saturating_add(gate_c));
    let min_retention = crate::palw_producer_v2::palw_min_trace_retention_daa_v1(params).saturating_add(gate_c);
    let promised = trace_retention_daa.saturating_sub(now);
    if fused && promised < court_retention {
        return Err(PalwStateV2Error::ClassNotRewardable {
            class: *class_id,
            code: PALW_COURT_RETENTION_BELOW_GUARANTEE_CODE_V1,
            why: format!(
                "palw_court_capacity_v1: a court-demanding (fused-attention) claim promises {promised} DAA of trace retention, below the \
                 {court_retention} its court guarantee needs (4W + W_disclose from its licence): no reward, weight or consensus credit"
            ),
        });
    }
    if !fused && court_retention > min_retention && promised == court_retention {
        return Err(PalwStateV2Error::ClassNotRewardable {
            class: *class_id,
            code: PALW_COURT_RETENTION_BELOW_GUARANTEE_CODE_V1,
            why: "palw_court_capacity_v1: only a court-demanding class promises the court retention (one canonical value per class)"
                .to_string(),
        });
    }
    if !fused {
        return Ok(None);
    }
    let policy = mirror.policy;
    let turn = params.turn_deadline_daa();
    let width = policy.admission_bucket_daa(turn, params.window_court());
    // RFC-0016 V8 (user decision 2026-10-17): past the elastic-capacity fence the bound is also the attested court capacity, derived
    // per class (`claims_per_span × bucket / span`), the minimum of the two.
    let cap = match super::palw_rfc0016_fold_v1::palw_rfc0016_court_bucket_bound_v1(state, params, class_id, now, width, span_daa) {
        Some(attested) => policy.admission_claims_per_bucket(turn).min(attested),
        None => policy.admission_claims_per_bucket(turn),
    };
    let w_disclose = palw_da_disclose_window_daa_v1(params);
    // G14 U06 (`palw_court_clock_v2`): a claim accepted past the fence is provisioned for its MAXIMAL dispute, `a + 10,000` from
    // acceptance (RFC-0026 §3.1); `now` is the new claim's acceptance. Below it: the old formula.
    let bucket = if params.court_clock_v2_from_daa().is_some_and(|from| now >= from) {
        crate::palw_court_clock_v2::palw_court_clock_v2_extended_hard(now) / width
    } else {
        trace_retention_daa.saturating_sub(w_disclose) / width
    };
    Ok(Some(CourtClaimAdmissionContextV2 {
        from_daa: mirror.from_daa,
        width,
        bucket,
        cap,
        w_disclose,
        class: *class_id,
        exclude: None,
    }))
}

/// **G14 lane r6-d1-release (r5-original-admission open 4): the claims a funded original admission reserved court capacity for** —
/// every funded escrow row with an open, unsettled liability. Empty below `palw_tir_public_conviction_v1` (no funded row exists).
pub(super) fn palw_funded_court_reserve_claims_v1(state: &PalwChainStateV2) -> std::collections::BTreeSet<Hash64> {
    funded_court_reserve_claims_borrowed_v2(state).collect()
}

fn funded_court_reserve_claims_borrowed_v2(state: &PalwChainStateV2) -> impl Iterator<Item = Hash64> + '_ {
    state.funded_escrows_v1().values().filter(|row| row.liability_open && row.settled_by.is_none()).map(|row| row.claim)
}

/// **G14 lane r6-d1-release: the court-capacity reservation of a funded original admission** (when `palw_court_capacity_v1` is in
/// force at `now`; `Ok` and nothing reserved below it). The capacity design's per-claim reserve is the bounded admission's bucket
/// slot plus the claim's ONE reserve court row (`court_reserve_used`); a queue row (`PalwReservedCourtV1`) can only exist beside a
/// live challenger reservation, which no admission has. So the funded claim (already written by the install, `claim_id`) is counted
/// in its hard-deadline bucket exactly like a court-demanding claim, refused when the bucket is full, and — once admitted — counted
/// by every later admission ([`palw_funded_court_reserve_claims_v1`]) and given the reserve pool for its first court row.
pub(super) fn check_funded_court_reserve_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    claim_id: Hash64,
    now: u64,
) -> Result<(), PalwStateV2Error> {
    let Some(context) = funded_court_admission_context_v2(state, params, claim_id, now)? else { return Ok(()) };
    let funded = palw_funded_court_reserve_claims_v1(state);
    check_court_claim_bucket_v2(state, params, context, &funded, now).map(|_| ())
}

fn funded_court_admission_context_v2(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    claim_id: Hash64,
    now: u64,
) -> Result<Option<CourtClaimAdmissionContextV2>, PalwStateV2Error> {
    let Some(mirror) = params.court_capacity_v1().filter(|m| m.active_at(now)) else { return Ok(None) };
    let policy = mirror.policy;
    let turn = params.turn_deadline_daa();
    let width = policy.admission_bucket_daa(turn, params.window_court());
    if width == 0 {
        return Err(refused("court capacity bucket width is zero"));
    }
    let w_disclose = palw_da_disclose_window_daa_v1(params);
    let claim = state.claims.get(&claim_id).ok_or(PalwStateV2Error::MissingClaim(claim_id))?;
    let bucket = crate::palw_court_clock_v2::palw_claim_court_reserve_hard_v2(params, claim, w_disclose) / width;
    Ok(Some(CourtClaimAdmissionContextV2 {
        from_daa: mirror.from_daa,
        width,
        bucket,
        cap: policy.admission_claims_per_bucket(turn),
        w_disclose,
        class: claim.class_id,
        exclude: Some(claim_id),
    }))
}

// Keep one row per signed slot for both registration and admitted-Claim ownership.
pub(super) const WINNER_MATERIAL_BYTES: &[u8; 8] = b"G14MBYT1";
pub(super) const WINNER_COURT_SLOT: &[u8; 8] = b"G14CSLT1";

pub(super) const WINNER_STOCK_SLOT: &[u8; 8] = b"G14SSLT1";

/// Unassigned timed registration. The key has the funding deadline and reservation
/// ID, and its value contains the inclusive possible Court hard DAAs. Assignment
/// replaces it with one owned stock row and the Claim's exact HARD_DUE.
pub(super) const WINNER_SERVICE_WINDOW: &[u8; 8] = b"G14SWIN1";
pub(super) const WINNER_ORIGINAL_CUTOFF: &[u8; 8] = b"G14OCUT1";

fn original_cutoff_key(deadline: u64, reservation: Hash64) -> Vec<u8> {
    [WINNER_ORIGINAL_CUTOFF.as_slice(), &deadline.to_be_bytes(), reservation.as_byte_slice()].concat()
}

pub(super) fn record_original_cutoff(
    builder: &mut TransitionBuilder<'_>,
    deadline: u64,
    reservation: Hash64,
    cutoff_blue: u64,
) -> Result<(), PalwStateV2Error> {
    let key = original_cutoff_key(deadline, reservation);
    let route = builder.state.kernel_route.as_ref().ok_or_else(|| refused("missing staged Original window"))?;
    if cutoff_blue == 0 || route.aux.contains_key(&(super::qf1_terminal_court::TABLE, key.clone())) {
        return Err(refused("invalid or duplicate staged Original cutoff"));
    }
    builder.write_kernel_row_encoded_v1(super::qf1_terminal_court::TABLE, &key, Some(&cutoff_blue))
}

fn service_window_key(deadline: u64, reservation: Hash64) -> Vec<u8> {
    [WINNER_SERVICE_WINDOW.as_slice(), &deadline.to_be_bytes(), reservation.as_byte_slice()].concat()
}

pub(super) fn decode_service_window(key: &[u8], bytes: &[u8]) -> Result<(u64, u64), &'static str> {
    let key: &[u8; 80] = key.try_into().map_err(|_| "invalid winner service window key")?;
    let deadline = u64::from_be_bytes(key[8..16].try_into().expect("fixed deadline width"));
    let payload = service_vector::untag_owner(key, bytes)?;
    let (first, last) = borsh::from_slice::<(u64, u64)>(payload).map_err(|_| "invalid winner service window")?;
    if first > last || last > deadline {
        return Err("invalid winner service window bounds");
    }
    Ok((first, last))
}

fn service_windows(state: &PalwChainStateV2, now: u64) -> impl Iterator<Item = Result<(u64, u64), PalwStateV2Error>> + '_ {
    let table = super::qf1_terminal_court::TABLE;
    let from = [WINNER_SERVICE_WINDOW.as_slice(), &now.to_be_bytes()].concat();
    let end = service_window_key(u64::MAX, Hash64::from_bytes([255; 64]));
    state
        .kernel_route
        .iter()
        .flat_map(move |route| route.aux.range((table, from.clone())..=(table, end.clone())))
        .map(|((_, key), bytes)| decode_service_window(key, bytes).map_err(refused))
}

fn stock_slot(deadline: u64, reservation: Hash64) -> Vec<u8> {
    [WINNER_STOCK_SLOT.as_slice(), &deadline.to_be_bytes(), reservation.as_byte_slice()].concat()
}

fn winner_deadline_prefix(deadline: u64) -> Vec<u8> {
    [WINNER_COURT_SLOT.as_slice(), &deadline.to_be_bytes()].concat()
}

fn winner_court_slot(deadline: u64, reservation: Hash64) -> Vec<u8> {
    let mut key = winner_deadline_prefix(deadline);
    key.extend_from_slice(reservation.as_byte_slice());
    key
}

fn winner_slots_with_hard_deadline(state: &PalwChainStateV2, first: u64, last: u64) -> u64 {
    if first > last {
        return 0;
    }
    let Some(route) = &state.kernel_route else { return 0 };
    let table = super::qf1_terminal_court::TABLE;
    let end = winner_court_slot(last, Hash64::from_bytes([255; 64]));
    let legacy = route.aux.range((table, winner_deadline_prefix(first))..=(table, end)).count() as u64;
    let timed = super::qf1_terminal_court::HARD_DUE;
    let from = [timed.as_slice(), &first.to_be_bytes()].concat();
    let to = [timed.as_slice(), &last.to_be_bytes(), &[255; 64]].concat();
    legacy.saturating_add(route.aux.range((table, from)..=(table, to)).count() as u64)
}

/// An assigned slot can outlive its funding deadline while a timely Court
/// request or ruling is pending. It still occupies the shared service pool.
fn occupied_winner_slots(state: &PalwChainStateV2, now: u64) -> Result<u64, PalwStateV2Error> {
    let Some(route) = &state.kernel_route else { return Ok(0) };
    let table = super::qf1_terminal_court::TABLE;
    let mut occupied = winner_slots_with_hard_deadline(state, now, u64::MAX);
    for window in service_windows(state, now) {
        if window?.1 >= now {
            occupied = occupied.checked_add(1).ok_or_else(|| refused("winner service cover overflow"))?;
        }
    }
    for (_, bytes) in route.aux.range((table, winner_deadline_prefix(0))..(table, winner_deadline_prefix(now))) {
        let owner = borsh::from_slice::<Option<Hash64>>(bytes).map_err(|_| refused("invalid winner Court owner"))?;
        if owner.is_some_and(|claim| state.qf1_material_obligation_open(claim)) {
            occupied = occupied.checked_add(1).ok_or_else(|| refused("winner Court count overflow"))?;
        }
    }
    // After transfer to the winning Original, HARD_DUE counts
    // them through their hard DAA. Unresolved duties continue to occupy a seat.
    let end = stock_slot(u64::MAX, Hash64::from_bytes([255; 64]));
    for ((_, key), bytes) in route.aux.range((table, WINNER_STOCK_SLOT.to_vec())..=(table, end)) {
        let owner = decode_winner_slot_owner(key, bytes).map_err(refused)?;
        let Some(claim) = owner else { continue };
        if state.qf1_deadlines(claim).is_some_and(|clock| clock.hard_until < now) && state.qf1_material_obligation_open(claim) {
            occupied = occupied.checked_add(1).ok_or_else(|| refused("winner Court count overflow"))?;
        }
    }
    Ok(occupied)
}

/// A winner reserves a Court session even on profiles without an outsider ingress fee.
fn check_winner_and_open_session_capacity(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    now: u64,
) -> Result<(), PalwStateV2Error> {
    let occupied = (state.court_sessions.len() as u64).saturating_add(occupied_winner_slots(state, now)?);
    let turn = params.turn_deadline_daa();
    let max = palw_max_concurrent_court_sessions_v1(turn);
    if occupied >= max {
        return Err(PalwStateV2Error::CourtSessionsAtCapacity {
            open: occupied,
            max,
            turn_deadline_daa: turn,
            per_block: PALW_COURT_CLOSE_MAX_PER_BLOCK as u64,
        });
    }
    Ok(())
}

fn winner_court_admission_context(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    class: Hash64,
    now: u64,
    deadline: u64,
) -> Result<CourtClaimAdmissionContextV2, PalwStateV2Error> {
    let mirror = params
        .court_capacity_v1()
        .filter(|m| m.active_at(now))
        .ok_or_else(|| refused("winner has no active Court capacity policy"))?;
    let policy = mirror.policy;
    let turn = params.turn_deadline_daa();
    let width = policy.admission_bucket_daa(turn, params.window_court());
    if width == 0 || deadline < now {
        return Err(refused("invalid winner Court reservation window"));
    }
    let context = CourtClaimAdmissionContextV2 {
        from_daa: mirror.from_daa,
        width,
        bucket: deadline / width,
        cap: policy.admission_claims_per_bucket(turn),
        w_disclose: palw_da_disclose_window_daa_v1(params),
        class,
        exclude: None,
    };
    check_shared_court_ingress_room(state, params, &class, now, None, true)?;
    Ok(context)
}

/// Check one proposed winner slot against the supplied state, without reserving a slot.
/// Inclusion rechecks both shared ingress and the signed quote's deadline bucket.
pub fn check_winner_court_room(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    class: Hash64,
    now: u64,
    deadline: u64,
) -> Result<(), PalwStateV2Error> {
    winner_court_bucket_room(state, params, class, now, deadline).map(|_| ())
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WinnerCourtBucketRoom {
    pub bucket: u64,
    pub width_daa: u64,
    pub legacy_claims: u64,
    pub winner_reservations: u64,
    pub capacity: u64,
}

/// Occupancy immediately before one proposed reservation, after checking shared ingress.
pub fn winner_court_bucket_room(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    class: Hash64,
    now: u64,
    deadline: u64,
) -> Result<WinnerCourtBucketRoom, PalwStateV2Error> {
    let context = winner_court_admission_context(state, params, class, now, deadline)?;
    let funded = palw_funded_court_reserve_claims_v1(state);
    check_court_claim_bucket_v2(state, params, context, &funded, now)
}

pub(super) fn reserve_winner_court_bucket(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    class: Hash64,
    deadline: u64,
    reservation: Hash64,
    material_bytes: u64,
) -> Result<(), PalwStateV2Error> {
    let now = point.daa_score;
    let context = winner_court_admission_context(&builder.state, builder.params, class, now, deadline)?;
    builder.check_court_claim_context_native_v2(context, now)?;
    super::palw_kernel_route_fold_v1::ensure_route_header(builder, point)?;
    let table = super::qf1_terminal_court::TABLE;
    let key = winner_court_slot(deadline, reservation);
    let material_key = public_material_key(reservation);
    if builder
        .state
        .kernel_route
        .as_ref()
        .is_some_and(|route| route.aux.contains_key(&(table, key.clone())) || route.aux.contains_key(&(table, material_key.to_vec())))
    {
        return Err(refused("duplicate winner Court reservation"));
    }
    if material_bytes == 0 {
        return Err(refused("empty winner material reservation"));
    }
    builder.write_kernel_row_encoded_v1(table, &material_key, Some(&material_bytes))?;
    builder.write_kernel_row_encoded_v1(table, &key, Some(&Option::<Hash64>::None))
}

/// Entries change at the start of an occupied bucket and after its inclusive
/// end. Visit actual obligations, regardless of the distance between the DAAs.
fn visit_winner_service_ranges(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    ctx: &CourtClaimAdmissionContextV2,
    funded: &std::collections::BTreeSet<Hash64>,
    now: u64,
    last_bucket: u64,
    mut visit: impl FnMut(u64, u64, bool),
) -> Result<(), PalwStateV2Error> {
    let first = (ctx.bucket * ctx.width).max(now);
    let last = (last_bucket * ctx.width).saturating_add(ctx.width - 1);
    for hard in legacy_service_deadlines(state, params, ctx, funded, now) {
        if (first..=last).contains(&hard) {
            visit(hard / ctx.width, hard / ctx.width, true);
        }
    }
    let Some(route) = &state.kernel_route else { return Ok(()) };
    let table = super::qf1_terminal_court::TABLE;
    for prefix in [WINNER_COURT_SLOT, super::qf1_terminal_court::HARD_DUE] {
        let lower = [prefix.as_slice(), &first.to_be_bytes()].concat();
        let upper = [prefix.as_slice(), &last.to_be_bytes(), &[255; 64]].concat();
        for ((_, key), _) in route.aux.range((table, lower)..=(table, upper)) {
            let key: &[u8; 80] = key.as_slice().try_into().map_err(|_| refused("invalid winner hard deadline key"))?;
            let hard = u64::from_be_bytes(key[8..16].try_into().expect("fixed deadline width"));
            visit(hard / ctx.width, hard / ctx.width, false);
        }
    }
    for window in service_windows(state, now) {
        let (lo, hi) = window?;
        if lo <= last && hi >= first {
            visit(lo.max(first) / ctx.width, hi.min(last) / ctx.width, false);
        }
    }
    Ok(())
}

type ServiceChanges = std::collections::BTreeMap<u64, (i128, i128)>;

fn add_service_range(changes: &mut ServiceChanges, lo: u64, hi: u64, last_bucket: u64, legacy: bool) {
    let start = changes.entry(lo).or_default();
    if legacy {
        start.0 += 1
    } else {
        start.1 += 1
    }
    if hi < last_bucket {
        let stop = changes.entry(hi + 1).or_default();
        if legacy { stop.0 -= 1 } else { stop.1 -= 1 }
    }
}

fn peak_service_bucket(changes: ServiceChanges, context: CourtClaimAdmissionContextV2) -> WinnerCourtBucketRoom {
    let mut room = WinnerCourtBucketRoom {
        bucket: context.bucket,
        width_daa: context.width,
        legacy_claims: 0,
        winner_reservations: 0,
        capacity: context.cap,
    };
    let (mut legacy, mut winners) = (0i128, 0i128);
    for (bucket, (dl, dw)) in changes {
        legacy += dl;
        winners += dw;
        // Every delta represents one live in-memory row, so both prefix sums
        // are nonnegative and fit the platform's row count.
        if legacy + winners > i128::from(room.legacy_claims) + i128::from(room.winner_reservations) {
            room.bucket = bucket;
            room.legacy_claims = legacy as u64;
            room.winner_reservations = winners as u64;
        }
    }
    room
}

fn check_service_range(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    context: CourtClaimAdmissionContextV2,
    funded: &std::collections::BTreeSet<Hash64>,
    now: u64,
    last_bucket: u64,
) -> Result<WinnerCourtBucketRoom, PalwStateV2Error> {
    let mut changes = ServiceChanges::new();
    visit_winner_service_ranges(state, params, &context, funded, now, last_bucket, |lo, hi, legacy| {
        add_service_range(&mut changes, lo, hi, last_bucket, legacy)
    })?;
    let room = peak_service_bucket(changes, context);
    let admitted = room.legacy_claims.saturating_add(room.winner_reservations);
    if admitted >= room.capacity {
        return Err(PalwStateV2Error::CourtClaimAdmissionFull {
            class: context.class,
            bucket: room.bucket,
            admitted,
            cap: room.capacity,
        });
    }
    Ok(room)
}

/// Check one anonymous timed service entitlement against the busiest possible
/// hard bucket. Ordinary admissions count each intersecting unassigned window.
pub fn timed_winner_court_room(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    class: Hash64,
    now: u64,
    first_hard: u64,
    last_hard: u64,
) -> Result<WinnerCourtBucketRoom, PalwStateV2Error> {
    if first_hard > last_hard {
        return Err(refused("empty winner service range"));
    }
    let context = winner_court_admission_context(state, params, class, now, first_hard)?;
    let funded = palw_funded_court_reserve_claims_v1(state);
    check_service_range(state, params, context, &funded, now, last_hard / context.width)
}

pub(super) fn reserve_winner_stock(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    class: Hash64,
    deadline: u64,
    reservation: Hash64,
    bytes: u64,
    first_hard: u64,
    last_hard: u64,
) -> Result<(), PalwStateV2Error> {
    let now = point.daa_score;
    let table = super::qf1_terminal_court::TABLE;
    let material_key = public_material_key(reservation);
    if bytes == 0
        || first_hard > last_hard
        || last_hard > deadline
        || builder.state.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(table, material_key.to_vec())))
    {
        return Err(refused("invalid or duplicate winner stock reservation"));
    }
    let context = winner_court_admission_context(&builder.state, builder.params, class, now, first_hard)?;
    if builder.native_writers_tracking_v1() {
        let quote = claim_admission_workspace::quote(&builder.state)?;
        builder.admit_native_write_v1(quote)?;
    }
    let mut funded = std::collections::BTreeSet::new();
    for id in funded_court_reserve_claims_borrowed_v2(&builder.state) {
        funded.insert(id);
    }
    let last_bucket = last_hard / context.width;
    if builder.native_writers_tracking_v1() {
        let mut rows = 0u128;
        visit_winner_service_ranges(&builder.state, builder.params, &context, &funded, now, last_bucket, |_, hi, _| {
            rows += 1 + u128::from(hi < last_bucket);
        })?;
        let mut quote = super::native_writers::NativeWriteQuoteV1::new("winner Court service deadline sweep");
        quote.member::<u64, (i128, i128)>(rows.try_into().map_err(|_| refused("winner service range count overflow"))?)?;
        builder.admit_native_write_v1(quote)?;
    }
    check_service_range(&builder.state, builder.params, context, &funded, now, last_bucket)?;
    super::palw_kernel_route_fold_v1::ensure_route_header(builder, point)?;
    builder.write_kernel_row_encoded_v1(table, &material_key, Some(&bytes))?;
    builder.write_kernel_row_encoded_v1(table, &service_window_key(deadline, reservation), Some(&(first_hard, last_hard)))
}

pub(super) fn assign_winner_stock(
    builder: &mut TransitionBuilder<'_>,
    now: u64,
    class: Hash64,
    deadline: u64,
    reservation: Hash64,
    claim: Hash64,
    hard: u64,
) -> Result<(), PalwStateV2Error> {
    let table = super::qf1_terminal_court::TABLE;
    let key = stock_slot(deadline, reservation);
    let window = service_window_key(deadline, reservation);
    let route = builder.state.kernel_route.as_ref().ok_or_else(|| refused("missing timed winner stock"))?;
    let tagged = if let Some(bytes) = route.aux.get(&(table, window.clone())) {
        let (lo, hi) = decode_service_window(&window, bytes).map_err(refused)?;
        if now > hard || hard < lo || hard > hi || route.aux.contains_key(&(table, key.clone())) {
            return Err(refused("winner exceeds reserved Court service range or already assigned"));
        }
        let tagged = requires_service_vector(&window, bytes);
        service_vector::assign(builder, deadline, reservation, now, hi, hard, claim, tagged)?;
        remove_original_cutoff(builder, deadline, reservation)?;
        builder.write_kernel_row(table, window, None)?;
        tagged
    } else {
        // Historical stock-only registrations acquired service at Original intake.
        if route.aux_row::<Option<Hash64>>(table, &key) != Some(None) {
            return Err(refused("winner stock missing or assigned"));
        }
        let context = winner_court_admission_context(&builder.state, builder.params, class, now, hard)?;
        builder.check_court_claim_context_native_v2(context, now)?;
        false
    };
    if tagged {
        builder.write_kernel_row_encoded_v1(table, &key, Some(&(Some(claim), true)))
    } else {
        builder.write_kernel_row_encoded_v1(table, &key, Some(&Some(claim)))
    }
}

pub(super) fn public_material_key(reservation: Hash64) -> [u8; 72] {
    let mut key = [0; 72];
    key[..8].copy_from_slice(WINNER_MATERIAL_BYTES);
    key[8..].copy_from_slice(reservation.as_byte_slice());
    key
}

pub(super) fn decode_winner_slot_owner(key: &[u8], bytes: &[u8]) -> Result<Option<Hash64>, &'static str> {
    if key.starts_with(WINNER_SERVICE_WINDOW) {
        decode_service_window(key, bytes)?;
        Ok(None)
    } else {
        borsh::from_slice::<Option<Hash64>>(service_vector::untag_owner(key, bytes)?).map_err(|_| "invalid winner slot owner")
    }
}

impl PalwChainStateV2 {
    pub(super) fn has_winner_service_window(&self, deadline: u64, reservation: Hash64) -> bool {
        let table = super::qf1_terminal_court::TABLE;
        self.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(table, service_window_key(deadline, reservation))))
    }

    pub fn winner_work_material_bytes(&self, reservation: Hash64) -> Option<u64> {
        self.kernel_route.as_ref()?.aux_row(super::qf1_terminal_court::TABLE, &public_material_key(reservation))
    }

    fn elapsed_winner_material_retained(
        &self,
        reservation: Hash64,
        owner: Option<Hash64>,
        now: u64,
    ) -> Result<bool, PalwStateV2Error> {
        if let Some((claim, until)) = self.moe3_consumed_slot(reservation)? {
            if owner != Some(claim) {
                return Err(PalwStateV2Error::DeltaMismatch("winner permit and capacity owners differ"));
            }
            if now <= until {
                return Ok(true);
            }
        }
        let Some(claim) = owner else { return Ok(false) };
        self.winner_material_retained(claim, now)
    }

    /// Canonical work material on the selected state, split by whether the
    /// pre-EXEC slot has been assigned to a Claim. After the inclusive hard DAA,
    /// a Court obligation, held or liable lot, or scheduled retirement review retains it.
    pub fn winner_work_material_totals(&self, now: u64) -> Result<(u128, u128), &'static str> {
        let Some(route) = &self.kernel_route else { return Ok((0, 0)) };
        let table = super::qf1_terminal_court::TABLE;
        let end = winner_court_slot(u64::MAX, Hash64::from_bytes([255; 64]));
        let (mut registered, fast_assigned) = self.fast_court_reserved_stock().map_err(|_| "invalid native ms Court stock")?;
        // The first accepted Fault has taken over one funded slot. Its
        // retained frame keeps occupying capacity after the Claim expires.
        let mut assigned = fast_assigned
            + u128::from(super::gc2_fault_receipt::permanent_stock(route).map_err(|_| "invalid permanent Court stock")?)
            + u128::from(super::gc2_panel_v2::permanent_stock(route).map_err(|_| "invalid permanent P2 signer recovery stock")?);
        let stock_start = [WINNER_STOCK_SLOT.as_slice(), &0u64.to_be_bytes()].concat();
        let stock_end = stock_slot(u64::MAX, Hash64::from_bytes([255; 64]));
        for ((_, key), owner_bytes) in
            route
                .aux
                .range((table, winner_deadline_prefix(0))..=(table, end))
                .chain(route.aux.range((table, stock_start)..=(table, stock_end)))
                .chain(route.aux.range(
                    (table, WINNER_SERVICE_WINDOW.to_vec())..=(table, service_window_key(u64::MAX, Hash64::from_bytes([255; 64]))),
                ))
        {
            let deadline = key
                .get(8..16)
                .and_then(|bytes| bytes.try_into().ok())
                .map(u64::from_be_bytes)
                .ok_or("invalid winner slot deadline")?;
            let owner = decode_winner_slot_owner(key, owner_bytes)?;
            let id = key.get(16..).and_then(|bytes| bytes.try_into().ok()).ok_or("invalid winner slot key")?;
            let reservation = Hash64::from_bytes(id);
            if owner.is_some_and(|claim| self.fast_final_contract_exists(claim).unwrap_or(false))
                || self.fast_court_owns_reservation(reservation).map_err(|_| "invalid prior ms Court reservation")?
            {
                continue;
            }
            if deadline < now
                && !self
                    .elapsed_winner_material_retained(reservation, owner, now)
                    .map_err(|_| "invalid winner material retention state")?
            {
                continue;
            }
            let size = self.winner_work_material_bytes(reservation).ok_or("missing winner material quantity")?;
            if size == 0 {
                return Err("empty winner material quantity");
            }
            let total = if owner.is_some() { &mut assigned } else { &mut registered };
            *total = total.checked_add(u128::from(size)).ok_or("winner material total overflow")?;
        }
        Ok((registered, assigned))
    }

    /// Check the whole close before booking any slot. Both assigned and free
    /// slots retain the same canonical material entitlement until the hard DAA.
    pub fn check_winner_material_stock(
        &self,
        now: u64,
        demand: impl Iterator<Item = u64>,
        limit: Option<u64>,
    ) -> Result<(), &'static str> {
        if self.winner_material_shortfall(now, demand, limit)? > 0 {
            return Err("insufficient winner material stock");
        }
        Ok(())
    }

    pub(crate) fn winner_material_shortfall(
        &self,
        now: u64,
        demand: impl Iterator<Item = u64>,
        limit: Option<u64>,
    ) -> Result<u128, &'static str> {
        let cap = u128::from(limit.ok_or("winner material stock has no adopted capacity")?);
        let (registered, assigned) = self.winner_work_material_totals(now)?;
        let mut total = registered.checked_add(assigned).ok_or("winner material total overflow")?;
        for bytes in demand {
            if bytes == 0 {
                return Err("empty winner material reservation");
            }
            total = total.checked_add(u128::from(bytes)).ok_or("winner material total overflow")?;
        }
        Ok(total.saturating_sub(cap))
    }

    pub(super) fn winner_court_owned_by(&self, deadline: u64, reservation: Hash64, claim: Hash64) -> Result<bool, &'static str> {
        Ok(self.winner_court_owner(deadline, reservation)? == Some(Some(claim)))
    }

    /// A missing slot and an unassigned, reserved slot encode different admission rights.
    fn winner_court_owner(&self, deadline: u64, reservation: Hash64) -> Result<Option<Option<Hash64>>, &'static str> {
        let table = super::qf1_terminal_court::TABLE;
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let mut owner = None;
        for key in
            [winner_court_slot(deadline, reservation), stock_slot(deadline, reservation), service_window_key(deadline, reservation)]
        {
            if let Some(((_, key), bytes)) = route.aux.get_key_value(&(table, key)) {
                if owner.is_some() {
                    return Err("duplicate winner Court reservation owner");
                }
                owner = Some(decode_winner_slot_owner(key, bytes)?);
            }
        }
        Ok(owner)
    }

    pub(crate) fn check_unassigned_winner_slot(&self, deadline: u64, reservation: Hash64) -> Result<(), &'static str> {
        if self.winner_court_owner(deadline, reservation)? != Some(None) {
            return Err("winner Court reservation missing or assigned");
        }
        if self.winner_work_material_bytes(reservation).unwrap_or(0) == 0 {
            return Err("winner Court reservation has no material capacity");
        }
        Ok(())
    }

    /// An EXEC reservation remains the funding key after transfer. A selected
    /// winner's reservation can only be used under its admitted Claim ID.
    pub(crate) fn check_winner_court_owner(&self, deadline: u64, reservation: Hash64, claim: Hash64) -> Result<(), &'static str> {
        if self.winner_court_owner(deadline, reservation)?.flatten().is_some_and(|id| id != claim) {
            return Err("Court reservation belongs to another winner");
        }
        Ok(())
    }
}

pub(super) fn assign_winner_court_bucket(
    builder: &mut TransitionBuilder<'_>,
    deadline: u64,
    reservation: Hash64,
    claim: Hash64,
) -> Result<(), PalwStateV2Error> {
    let table = super::qf1_terminal_court::TABLE;
    let key = winner_court_slot(deadline, reservation);
    if builder.state.kernel_route.as_ref().and_then(|r| r.aux_row::<Option<Hash64>>(table, &key)) != Some(None) {
        return Err(refused("winner Court reservation missing or assigned"));
    }
    builder.write_kernel_row_encoded_v1(table, &key, Some(&Some(claim)))
}

fn remove_original_cutoff(builder: &mut TransitionBuilder<'_>, deadline: u64, reservation: Hash64) -> Result<(), PalwStateV2Error> {
    let table = super::qf1_terminal_court::TABLE;
    let key = original_cutoff_key(deadline, reservation);
    if builder.state.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(table, key.clone()))) {
        builder.write_kernel_row(table, key, None)?;
    }
    Ok(())
}

/// A staged slot that cannot accept an Original has no Claim or Court duty.
/// Return its unused reward and capacity in the same selected-branch delta.
pub(super) fn expire_unassigned_winner_slots(builder: &mut TransitionBuilder<'_>, blue: u64) -> Result<(), PalwStateV2Error> {
    use super::palw_bond_budget_fold_v1::PalwBudgetGrowthV1;
    use std::ops::Bound::{Excluded, Included, Unbounded};
    let table = super::qf1_terminal_court::TABLE;
    let mut start = Included((table, WINNER_ORIGINAL_CUTOFF.to_vec()));
    while let Some(route) = &builder.state.kernel_route {
        let Some(((found, key), raw)) = route.aux.range((start, Unbounded)).next() else { break };
        if *found != table || !key.starts_with(WINNER_ORIGINAL_CUTOFF) {
            break;
        }
        start = Excluded((table, key.clone()));
        let cutoff = read_original_cutoff(raw).map_err(refused)?;
        if blue < cutoff {
            continue;
        }
        let (deadline, reservation) = decode_original_cutoff_key(key).map_err(refused)?;
        let window = check_staged_original_binding(route, deadline, reservation).map_err(refused)?;
        builder
            .bond_budget_op(PalwBudgetGrowthV1::point(), |budget, _, journal| {
                budget.expire_unawarded_exec_reward(&reservation, journal)
            })?
            .ok_or(PalwStateV2Error::DeltaMismatch("staged Original cutoff has no bond budget"))?
            .map_err(|why| PalwStateV2Error::BondBudgetRefused(format!("staged Original expiry: {why:?}")))?;
        service_vector::release(builder, deadline, reservation)?;
        builder.write_kernel_row(table, public_material_key(reservation).to_vec(), None)?;
        builder.write_kernel_row(table, window, None)?;
        remove_original_cutoff(builder, deadline, reservation)?;
    }
    Ok(())
}

fn read_original_cutoff(raw: &[u8]) -> Result<u64, &'static str> {
    let cutoff = borsh::from_slice(raw).map_err(|_| "malformed staged Original cutoff")?;
    if cutoff == 0 {
        return Err("zero staged Original cutoff");
    }
    Ok(cutoff)
}

fn check_staged_original_binding(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    deadline: u64,
    reservation: Hash64,
) -> Result<Vec<u8>, &'static str> {
    let window = service_window_key(deadline, reservation);
    if !route.aux.get(&(super::qf1_terminal_court::TABLE, window.clone())).is_some_and(|raw| requires_service_vector(&window, raw))
        || !service_vector::has_staged_marker_booking(route, deadline, reservation)?
    {
        return Err("staged Original cutoff has no unassigned service window");
    }
    Ok(window)
}

fn decode_original_cutoff_key(key: &[u8]) -> Result<(u64, Hash64), &'static str> {
    let raw: &[u8; 80] = key.try_into().map_err(|_| "malformed staged Original cutoff key")?;
    let deadline = u64::from_be_bytes(raw[8..16].try_into().expect("fixed deadline"));
    let reservation = Hash64::from_bytes(raw[16..].try_into().expect("fixed reservation"));
    Ok((deadline, reservation))
}

pub(super) fn check_original_cutoff_snapshot(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1) -> Result<(), &'static str> {
    let table = super::qf1_terminal_court::TABLE;
    for ((_, key), raw) in route
        .aux
        .range((table, WINNER_ORIGINAL_CUTOFF.to_vec())..)
        .take_while(|((found, key), _)| *found == table && key.starts_with(WINNER_ORIGINAL_CUTOFF))
    {
        let (deadline, reservation) = decode_original_cutoff_key(key)?;
        read_original_cutoff(raw)?;
        check_staged_original_binding(route, deadline, reservation)?;
    }
    Ok(())
}

/// The fee quote's hard DAA is inclusive. Retire only this capacity index
/// once the owning Claim has also discharged all accepted material and Court obligations.
pub(super) fn release_elapsed_winner_buckets(builder: &mut TransitionBuilder<'_>, now: u64) -> Result<(), PalwStateV2Error> {
    let table = super::qf1_terminal_court::TABLE;
    use std::ops::Bound::{Excluded, Included};
    let mut released_service = false;
    for prefix in [WINNER_COURT_SLOT, WINNER_STOCK_SLOT, WINNER_SERVICE_WINDOW] {
        let mut start = Included((table, prefix.to_vec()));
        let end = (table, [prefix.as_slice(), &now.to_be_bytes()].concat());
        while let Some(route) = builder.state.kernel_route.as_ref() {
            let Some(((_, key), bytes)) = route.aux.range((start, Excluded(end.clone()))).next() else { break };
            let owner = decode_winner_slot_owner(key, bytes).map_err(refused)?;
            let tagged = requires_service_vector(key, bytes);
            start = Excluded((table, key.clone()));
            let key: [u8; 80] = key.as_slice().try_into().map_err(|_| refused("invalid winner Court reservation key"))?;
            let reservation = Hash64::from_bytes(key[16..].try_into().expect("fixed winner slot key"));
            if builder.state.elapsed_winner_material_retained(reservation, owner, now)?
                || owner.is_some_and(|claim| builder.state.qf1_unresolved_post_final_duty(claim))
            {
                continue;
            }
            if let Some(claim) = owner {
                super::qf1_terminal_court::compact_closed_material(builder, claim, now)?;
            }
            if tagged {
                let deadline = u64::from_be_bytes(key[8..16].try_into().expect("fixed winner slot key"));
                service_vector::release(builder, deadline, reservation)?;
                released_service = true;
            }
            if builder.state.winner_work_material_bytes(reservation).is_some() {
                builder.write_kernel_row_encoded_v1::<u64>(table, &public_material_key(reservation), None)?;
            }
            if prefix == WINNER_SERVICE_WINDOW {
                remove_original_cutoff(builder, u64::from_be_bytes(key[8..16].try_into().expect("fixed deadline")), reservation)?;
                builder.write_kernel_row_encoded_v1::<(u64, u64)>(table, &key, None)?;
            } else {
                builder.write_kernel_row_encoded_v1::<Option<Hash64>>(table, &key, None)?;
            }
        }
    }
    if released_service && let Some(route) = builder.state.kernel_route.as_ref() {
        service_vector::validate_service_vector_snapshot(route).map_err(PalwStateV2Error::DeltaMismatch)?;
    }
    Ok(())
}

fn legacy_service_deadlines<'a>(
    state: &'a PalwChainStateV2,
    params: &'a PalwStateParamsV2,
    context: &'a CourtClaimAdmissionContextV2,
    funded: &'a std::collections::BTreeSet<Hash64>,
    now: u64,
) -> impl Iterator<Item = u64> + 'a {
    state.claims.iter().filter_map(move |(id, claim)| {
        if Some(*id) == context.exclude
            || matches!(claim.phase, PalwClaimPhaseV2::Voided { .. })
            || !(palw_court_demanding_claim_v1(state, context.from_daa, claim)
                || (claim.accepted_daa >= context.from_daa && funded.contains(id)))
        {
            return None;
        }
        let hard = crate::palw_court_clock_v2::palw_claim_court_reserve_hard_v2(params, claim, context.w_disclose);
        (hard >= now).then_some(hard)
    })
}

fn check_court_claim_bucket_v2(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    context: CourtClaimAdmissionContextV2,
    funded: &std::collections::BTreeSet<Hash64>,
    now: u64,
) -> Result<WinnerCourtBucketRoom, PalwStateV2Error> {
    let legacy_claims = legacy_service_deadlines(state, params, &context, funded, now)
        .filter(|hard| hard / context.width == context.bucket)
        .count() as u64;
    let first = (context.bucket * context.width).max(now);
    let last = (context.bucket * context.width).saturating_add(context.width - 1);
    let mut winner_reservations = winner_slots_with_hard_deadline(state, first, last);
    for window in service_windows(state, now) {
        let (lo, hi) = window?;
        if first <= last && lo <= last && hi >= first {
            winner_reservations = winner_reservations.checked_add(1).ok_or_else(|| refused("winner service cover overflow"))?;
        }
    }
    let admitted = legacy_claims.saturating_add(winner_reservations);
    if admitted >= context.cap {
        return Err(PalwStateV2Error::CourtClaimAdmissionFull {
            class: context.class,
            bucket: context.bucket,
            admitted,
            cap: context.cap,
        });
    }
    Ok(WinnerCourtBucketRoom {
        bucket: context.bucket,
        width_daa: context.width,
        legacy_claims,
        winner_reservations,
        capacity: context.cap,
    })
}

/// **One pool's occupancy** (round 2): its occupants' worst-case releases, its outstanding tickets, its queue — guaranteed entries
/// and best-effort ones apart.
#[derive(Default)]
struct PalwCourtPoolV1 {
    releases: Vec<u64>,
    running: u64,
    tickets: u64,
    guaranteed: Vec<PalwCourtQueuedV1>,
    best_effort: Vec<PalwCourtQueuedV1>,
}

impl PalwCourtPoolV1 {
    fn occupied(&self) -> u64 {
        self.running + self.tickets
    }
    fn queued(&self) -> usize {
        self.guaranteed.len() + self.best_effort.len()
    }
}

/// **Both pools' occupancy, from state alone** (round 2): every open court session occupies a slot until its backstop
/// (`deadline_daa`) — a reserve row's session on the reserve pool, every other session on the spare pool, whoever opened it; a ticket
/// occupies one from its grant for its ticket window plus the session it may open, on its row's pool.
fn court_pools_v1(state: &PalwChainStateV2, ticket_window: u64) -> (PalwCourtPoolV1, PalwCourtPoolV1) {
    let mut reserve = PalwCourtPoolV1::default();
    let mut spare = PalwCourtPoolV1::default();
    let mut reserve_sessions = std::collections::BTreeSet::new();
    for (claim, record) in &state.legacy_disputes {
        for (reserver, row) in &record.courts {
            let pool = if row.reserve { &mut reserve } else { &mut spare };
            match row.stage {
                PalwCourtStageV1::Ticket { granted_daa, .. } => {
                    pool.tickets += 1;
                    pool.releases.push(granted_daa.saturating_add(ticket_window).saturating_add(row.service_daa));
                }
                PalwCourtStageV1::Queued { enqueued_daa } => {
                    let entry = PalwCourtQueuedV1 {
                        key: PalwCourtQueueKeyV1 {
                            deadline_daa: record.hard_deadline_daa,
                            enqueued_daa,
                            claim: *claim,
                            reserver: *reserver,
                        },
                        service_daa: row.service_daa,
                    };
                    if row.guaranteed { pool.guaranteed.push(entry) } else { pool.best_effort.push(entry) }
                }
                PalwCourtStageV1::Running { session, .. } => {
                    if row.reserve {
                        reserve_sessions.insert(session);
                    }
                }
            }
        }
    }
    for (id, session) in state.court_sessions.iter() {
        let pool = if reserve_sessions.contains(id) { &mut reserve } else { &mut spare };
        pool.running += 1;
        pool.releases.push(session.deadline_daa);
    }
    (reserve, spare)
}

/// **G14 F03 (lane g14p/court-owner): how many FOLLOW-ON sessions the unchanged network cap may hold** — a follow-on is a session on
/// a claim that already has a running session. `⌊(cap − 1) / 2⌋`: at least `cap − ⌊(cap − 1) / 2⌋ ≥ 1` slots stay for first
/// sessions (one per distinct claim), so stacking decoy dissections on one claim can never fill the cap. A pure function of the cap.
pub fn palw_court_outsider_lane_followon_cap_v1(cap: u64) -> u64 {
    cap.saturating_sub(1) / 2
}

/// **The legacy concurrency cap** (int-12, audit A M-1), and past `palw_court_outsider_lane_v1` its claim-diverse split (G14 F03).
///
/// Below the fence, byte for byte the old rule: `open >= cap` refuses with `CourtSessionsAtCapacity`. Past it the cap is the SAME
/// number (total concurrency, hence the per-block slot's rung guarantee, is unchanged) but follow-on sessions — a second or later
/// session on a claim that already has one running — may hold at most [`palw_court_outsider_lane_followon_cap_v1`] of it. So a
/// coalition that stacks Sybil dissections on its own decoy claim (G-07 residual) leaves room for every other claim's first
/// session: an outsider pursuing a different (lying) claim opens. The rule reads no owner, opener order or identity — only the set
/// of claims with running sessions — so it is not a first-come exclusive occupancy (ADR-0199): every claim's first session competes
/// for the first-session room on equal terms, and that room can be exhausted only by `≥ cap − F` DISTINCT claims under dispute,
/// each a licensed claim whose decoy accusation costs its accuser the claim's reserve when it fails (residual, see the lane notes).
pub(super) fn legacy_court_cap_admits_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    claim_id: Hash64,
    opener: PalwBondKeyV2,
    direct_evidence: bool,
    now: u64,
) -> Result<(), PalwStateV2Error> {
    let open_sessions = state.court_sessions.len() as u64;
    let max_sessions = palw_max_concurrent_court_sessions_v1(params.turn_deadline_daa());
    let at_capacity = || PalwStateV2Error::CourtSessionsAtCapacity {
        open: open_sessions,
        max: max_sessions,
        turn_deadline_daa: params.turn_deadline_daa(),
        per_block: PALW_COURT_CLOSE_MAX_PER_BLOCK as u64,
    };
    if open_sessions >= max_sessions {
        return Err(at_capacity());
    }
    // Round 2 (requirement): a DIRECT accusation that already carries its evidence (the IR / generative cone accusations, whose
    // proof is the whole refutation) is never refused by the follow-on share — only by the overall cap above, exactly as before
    // the fence. So nothing admitted below the fence on that route is refused past it.
    if direct_evidence || !params.court_outsider_lane_active_v1(now) {
        return Ok(());
    }
    if court_outsider_lane_is_followon_v1(state, claim_id, opener)
        && court_outsider_lane_followons_v1(state) >= palw_court_outsider_lane_followon_cap_v1(max_sessions)
    {
        return Err(at_capacity());
    }
    Ok(())
}

/// **Round 2 (risk 2): the claim's own side.** The bonds the chain records as the claim's accused/colluding side: its producer
/// (`claim.bond`) and the bonds of its panel's seats (`panels[claim].seats[].bond`). Rooted facts only — the claim and panel rows of
/// the chain state. A missing claim or panel contributes nothing.
///
/// **audit B-07 (fix-b): and every bond the state LINKS to that side** — one whose recorded operator id (derived from its key at
/// registration) or payout payload (where its rewards are paid) equals the producer's or a seat's. Such a bond is the same
/// operator / funding destination, so it is not an outsider and cannot take the outside-first slot. A Sybil that shares neither is
/// indistinguishable from an honest outsider on chain; that residual is bounded only by cost (the floor collateral, the failed
/// accusation's charge and, once adopted, the paid ingress).
fn court_outsider_lane_inside_v1(state: &PalwChainStateV2, claim_id: Hash64, bond: &PalwBondKeyV2) -> bool {
    if court_outsider_side_borrowed_v2(state, claim_id).any(|key| key == *bond) {
        return true;
    }
    let Some(record) = state.bonds.get(bond) else { return false };
    court_outsider_side_borrowed_v2(state, claim_id)
        .filter_map(|key| state.bonds.get(&key))
        .any(|s| s.operator_id == record.operator_id || s.payout_payload == record.payout_payload)
}

fn court_outsider_side_borrowed_v2(state: &PalwChainStateV2, claim: Hash64) -> impl Iterator<Item = PalwBondKeyV2> + '_ {
    state
        .claims
        .get(&claim)
        .map(|row| row.bond)
        .into_iter()
        .chain(state.panels.get(&claim).into_iter().flat_map(|panel| panel.seats.iter().map(|seat| seat.bond)))
}

/// A session opened by `opener` on `claim_id` is a FOLLOW-ON iff the claim already has a running session opened from the same side
/// (inside = producer/seat, outside = any other bond). So a colluder (seat or producer) holding the claim's first session does not
/// turn the outsider into a follow-on: the outsider's session is the outside side's first and counts against the first-session room.
/// The record read is `PalwCourtSessionStateV2::challenger_bond` — the opener the state records.
pub(super) fn court_outsider_lane_is_followon_v1(state: &PalwChainStateV2, claim_id: Hash64, opener: PalwBondKeyV2) -> bool {
    let inside = court_outsider_lane_inside_v1(state, claim_id, &opener);
    state
        .court_sessions
        .values()
        .any(|s| s.claim == claim_id && court_outsider_lane_inside_v1(state, claim_id, &s.challenger_bond) == inside)
}

/// Follow-on sessions now running: per claim, every session beyond the first of each side (at most two firsts per claim: one inside,
/// one outside). Consistent with [`court_outsider_lane_is_followon_v1`].
pub(super) fn court_outsider_lane_followons_v1(state: &PalwChainStateV2) -> u64 {
    let mut firsts = std::collections::BTreeSet::new();
    let mut followons = 0u64;
    for session in state.court_sessions.values() {
        let side = court_outsider_lane_inside_v1(state, session.claim, &session.challenger_bond);
        if !firsts.insert((session.claim, side)) {
            followons += 1;
        }
    }
    followons
}

// ---- lane r5-f03-ingress (G14 item 3): the paid public ingress and the per-claim outside reservation --------------------------
//
// Dormant unless `palw_court_outsider_lane_v1` is in force AND the ingress fee schedule resolves
// (`crate::palw_court_paid_ingress_v1::palw_court_ingress_schedule_v1`, typed-missing in every non-test build). With the schedule
// missing every function below reduces to the court-owner lane's rule above, byte for byte.

/// The paid ingress's schedule at `now`: `Some` only past the outsider lane fence and with an adopted (test-injected) schedule.
pub(super) fn court_ingress_schedule_at_v1(
    params: &PalwStateParamsV2,
    now: u64,
) -> Option<crate::palw_court_paid_ingress_v1::PalwCourtIngressScheduleV1> {
    if !params.court_outsider_lane_active_v1(now) {
        return None;
    }
    crate::palw_court_paid_ingress_v1::palw_court_ingress_schedule_v1().ok()
}

/// **The once-only court ingress fee the fold burns from a session's opener at `now`** — `None` while the paid ingress is dormant
/// (below `palw_court_outsider_lane_v1`, or the schedule typed-missing: every shipped build). For a node's filer, which pays it
/// only when its operator opted in (`--palw-court-paid-ingress`).
pub fn palw_court_ingress_fee_due_v1(params: &PalwStateParamsV2, now: u64) -> Option<u64> {
    court_ingress_schedule_at_v1(params, now).map(|schedule| schedule.fee_sompi_per_session)
}

/// **In-flight claims that the ingress counts** at `now`: accepted at or past the lane fence, still in a reservable phase (not
/// Final, not voided), hard deadline not passed. Ordered by `(accepted_daa, claim id)` — the admission order, which every node
/// derives alike. Rooted facts only (the claim rows and the params' clock).
fn court_ingress_inflight_v1(state: &PalwChainStateV2, params: &PalwStateParamsV2, now: u64) -> Vec<(u64, Hash64)> {
    if params.court_outsider_lane_from_daa().is_none() {
        return Vec::new();
    }
    let mut inflight: Vec<_> = court_ingress_inflight_borrowed_v2(state, params, now).collect();
    inflight.sort_unstable();
    inflight
}

fn court_ingress_inflight_borrowed_v2<'a>(
    state: &'a PalwChainStateV2,
    params: &'a PalwStateParamsV2,
    now: u64,
) -> impl Iterator<Item = (u64, Hash64)> + 'a {
    let from = params.court_outsider_lane_from_daa();
    let w_disclose = palw_da_disclose_window_daa_v1(params);
    state
        .claims
        .iter()
        .filter(move |(_, claim)| {
            from.is_some_and(|at| claim.accepted_daa >= at)
                && crate::palw_legacy_public_filer_v1::palw_dispute_phase_reservable_v1(&claim.phase, false)
                && crate::palw_court_clock_v2::palw_claim_court_reserve_hard_v2(params, claim, w_disclose) >= now
        })
        .map(|(id, claim)| (claim.accepted_daa, *id))
}

/// **The claims that hold an outside-side reservation at `now`** (ADR-0192 advance reservation): the first
/// `R = ⌊cap / 2⌋` in-flight claims in admission order. With the admission coordinator calling
/// [`palw_court_ingress_claim_admits_v1`] no more than `R` are ever in flight, so every admitted claim holds one.
pub(super) fn court_ingress_reserved_claims_v1(state: &PalwChainStateV2, params: &PalwStateParamsV2, now: u64) -> Vec<Hash64> {
    let cap = palw_max_concurrent_court_sessions_v1(params.turn_deadline_daa());
    let mut inflight = court_ingress_inflight_v1(state, params, now);
    inflight.truncate(crate::palw_court_paid_ingress_v1::palw_court_ingress_reserved_claims_cap_v1(cap) as usize);
    inflight.into_iter().map(|(_, id)| id).collect()
}

/// Does `claim_id` have a running OUTSIDE-side session (opener neither its producer nor a panel seat)? That session holds the
/// claim's reservation.
pub(super) fn court_ingress_outside_running_v1(state: &PalwChainStateV2, claim_id: Hash64) -> bool {
    state.court_sessions.values().any(|s| s.claim == claim_id && !court_outsider_lane_inside_v1(state, claim_id, &s.challenger_bond))
}

/// **The admission coordinator's call at ORIGINAL admission** (G14 item 3, court-owner risk 1): may a new claim (of `class_id`)
/// be admitted at `now` with its outside reservation? `Ok` when the paid ingress is dormant (fence or schedule missing). Past it, a
/// new claim is admitted only while fewer than `R = ⌊cap / 2⌋` claims are in flight — so a coalition filling the first-session
/// room with its OWN distinct claims cannot take the target claim's reservation: each claim's reservation is its own, and the
/// count of claims is what is bounded (the round-2 bounded-admission pattern of `palw_court_capacity_v1`, structural `R`). A
/// refusal is `CourtClaimAdmissionFull` (no claim, no reward — liveness degrades, safety does not). A pure read of state.
pub fn palw_court_ingress_claim_admits_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    class_id: &Hash64,
    now: u64,
) -> Result<(), PalwStateV2Error> {
    court_ingress_claim_admits_excluding_v1(state, params, class_id, now, None)
}

/// [`palw_court_ingress_claim_admits_v1`] for an admission path that has ALREADY written the new claim's row before the check
/// (the RFC-0035 A funded install): the claim itself is not counted among the in-flight claims it competes with. `None` is the
/// ordinary pre-write check (the attempt fold and the producer's pre-check). rfcgap-c (RFC-0014 2026-10-19 E / RFC-0026 §3.2 F03):
/// the coordinator call the r5-f03-ingress lane exposed.
pub(super) fn court_ingress_claim_admits_excluding_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    class_id: &Hash64,
    now: u64,
    exclude: Option<Hash64>,
) -> Result<(), PalwStateV2Error> {
    check_shared_court_ingress_room(state, params, class_id, now, exclude, false)
}

fn check_shared_court_ingress_room(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    class_id: &Hash64,
    now: u64,
    exclude: Option<Hash64>,
    new_winner_slot: bool,
) -> Result<(), PalwStateV2Error> {
    if court_ingress_schedule_at_v1(params, now).is_none() {
        return if new_winner_slot { check_winner_and_open_session_capacity(state, params, now) } else { Ok(()) };
    }
    let cap = palw_max_concurrent_court_sessions_v1(params.turn_deadline_daa());
    let reserved_cap = crate::palw_court_paid_ingress_v1::palw_court_ingress_reserved_claims_cap_v1(cap);
    let admitted = court_ingress_inflight_borrowed_v2(state, params, now).filter(|(_, id)| Some(*id) != exclude).count() as u64;
    let winners = occupied_winner_slots(state, now)?;
    let admitted = admitted.saturating_add(winners);
    if admitted >= reserved_cap {
        return Err(PalwStateV2Error::CourtClaimAdmissionFull { class: *class_id, bucket: 0, admitted, cap: reserved_cap });
    }
    // Follow-on sessions already running when a slot is registered keep their
    // place. Count a legacy claim using its own first session only once.
    if (new_winner_slot || winners != 0) && !state.court_sessions.is_empty() {
        let occupied_own = court_ingress_inflight_borrowed_v2(state, params, now)
            .filter(|(_, id)| Some(*id) != exclude && court_ingress_outside_running_v1(state, *id))
            .count() as u64;
        let running = state.court_sessions.len() as u64;
        if running.saturating_add(admitted.saturating_sub(occupied_own)) >= cap {
            return Err(PalwStateV2Error::CourtSessionsAtCapacity {
                open: running,
                max: cap,
                turn_deadline_daa: params.turn_deadline_daa(),
                per_block: PALW_COURT_CLOSE_MAX_PER_BLOCK as u64,
            });
        }
    }
    Ok(())
}

/// **The concurrency cap under the paid ingress** (past the lane fence, schedule adopted). The overall cap is unchanged. A claim's
/// FIRST outside-side session opens on its claim's own reservation (it never competes with any other session). Every other
/// session competes for the non-reserved room `cap − #reserved claims` (a reserved claim's slot counts as taken whether or not its
/// outside session runs), and then keeps the court-owner lane's follow-on share (`legacy_court_cap_admits_v1`).
///
/// Design decision (flagged): a direct evidence-carrying accusation stays exempt from the follow-on share (court-owner round 2), but
/// NOT from the reserved room — otherwise cone accusations could fill the reserved slots and the per-claim guarantee would not hold.
pub(super) fn paid_court_cap_admits_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    claim_id: Hash64,
    opener: PalwBondKeyV2,
    direct_evidence: bool,
    now: u64,
) -> Result<(), PalwStateV2Error> {
    let open_sessions = state.court_sessions.len() as u64;
    let max_sessions = palw_max_concurrent_court_sessions_v1(params.turn_deadline_daa());
    let at_capacity = || PalwStateV2Error::CourtSessionsAtCapacity {
        open: open_sessions,
        max: max_sessions,
        turn_deadline_daa: params.turn_deadline_daa(),
        per_block: PALW_COURT_CLOSE_MAX_PER_BLOCK as u64,
    };
    if open_sessions >= max_sessions {
        return Err(at_capacity());
    }
    let reserved = court_ingress_reserved_claims_v1(state, params, now);
    let outside = !court_outsider_lane_inside_v1(state, claim_id, &opener);
    if outside && reserved.contains(&claim_id) && !court_ingress_outside_running_v1(state, claim_id) {
        // The claim's own reservation: no other session can hold it.
        return Ok(());
    }
    let reserved_in_use = reserved.iter().filter(|c| court_ingress_outside_running_v1(state, **c)).count() as u64;
    let non_reserved_open = open_sessions.saturating_sub(reserved_in_use);
    // Registered winner slots reserve service for their own QF1 Court. They
    // never grant a legacy session to an unsubmitted slot or its beneficiary.
    let occupied = non_reserved_open.saturating_add(reserved.len() as u64).saturating_add(occupied_winner_slots(state, now)?);
    if occupied >= max_sessions {
        return Err(at_capacity());
    }
    legacy_court_cap_admits_v1(state, params, claim_id, opener, direct_evidence, now)
}

/// **Court admission through the paid ingress** — what the session-opening sites call (`CourtOpened`, the named-leaf dissection).
/// Below the lane fence or with the schedule missing: exactly `court_admission_v1` then, on `Legacy`, the court-owner lane's cap.
/// Past both: the same, with [`paid_court_cap_admits_v1`] in place of the legacy cap, and the ingress fee burned ONCE from the
/// opener — at the session's admission on the legacy path; past `palw_court_capacity_v1` when its court row is created (the
/// deadline-aware queue then decides, queued honest prosecution first, G-07), never again when its ticket opens it. A refused
/// admission writes nothing (the fold's object is atomic), so a refused try is never charged.
pub(super) fn court_ingress_admission_v1(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    claim_id: Hash64,
    opener: PalwBondKeyV2,
    direct_evidence: bool,
    session_window: u64,
) -> Result<PalwCourtAdmissionV1, PalwStateV2Error> {
    let now = ctx.daa_score;
    let schedule = court_ingress_schedule_at_v1(builder.params, now);
    let had_row = builder.state.legacy_disputes.get(&claim_id).is_some_and(|record| record.courts.contains_key(&opener));
    let admission = court_admission_v1(builder, ctx, claim_id, opener, session_window)?;
    let charge = match admission {
        PalwCourtAdmissionV1::Legacy => {
            builder.reserve_legacy_court_ingress_workspace_v2(opener, direct_evidence, now)?;
            if schedule.is_some() {
                paid_court_cap_admits_v1(&builder.state, builder.params, claim_id, opener, direct_evidence, now)?;
            } else {
                check_winner_and_open_session_capacity(&builder.state, builder.params, now)?;
                legacy_court_cap_admits_v1(&builder.state, builder.params, claim_id, opener, direct_evidence, now)?;
            }
            schedule.is_some()
        }
        PalwCourtAdmissionV1::Open | PalwCourtAdmissionV1::Queued => schedule.is_some() && !had_row,
    };
    if charge && let Some(schedule) = schedule {
        charge_court_ingress_fee_v1(builder, opener, schedule.fee_sompi_per_session, now)?;
    }
    Ok(admission)
}

/// Burn the once-only ingress fee from `opener`'s bond. Never clamps: a bond that cannot pay it in full is refused.
fn charge_court_ingress_fee_v1(
    builder: &mut TransitionBuilder<'_>,
    opener: PalwBondKeyV2,
    fee: u64,
    now: u64,
) -> Result<(), PalwStateV2Error> {
    if fee == 0 {
        return Ok(());
    }
    let collateral = builder.state.bonds.get(&opener).ok_or(PalwStateV2Error::MissingBond(opener))?.collateral;
    if collateral < fee {
        return Err(refused(format!("the court ingress fee {fee} exceeds the opener's collateral {collateral}")));
    }
    let held = fee_reserved_principal_v1(builder, &opener, now)?;
    if u128::from(collateral).saturating_sub(held) < u128::from(fee) {
        return Err(refused("the court ingress fee exceeds the opener free principal"));
    }
    if builder.slash_bond(opener, u128::from(fee))? != fee {
        return Err(refused("the court ingress fee was not debited in full"));
    }
    Ok(())
}

/// Principal unavailable to a fee burn or prepaid service debit. A-1 omits
/// A-6, including a capacity row installed by the current object. Before
/// R-core+, only classic court/DA exposure is already inside A-1; newer
/// legacy-dispute and staged deposits still need protecting separately.
/// Read the same rooted rows/indexes as A-6 without allocating a projection.
pub(super) fn fee_reserved_principal_v1(
    builder: &TransitionBuilder<'_>,
    bond: &PalwBondKeyV2,
    now: u64,
) -> Result<u128, PalwStateV2Error> {
    let mut accuser = builder.read().accuser_ledger_v1(bond, now);
    if !builder.params.rcore_plus_active_at(now) {
        let s = &builder.state;
        let courts = s
            .courts_by_challenger
            .range((*bond, ZERO_HASH64)..)
            .take_while(|(challenger, _)| challenger == bond)
            .filter_map(|(_, session)| s.court_sessions.get(session))
            .filter_map(|session| s.claims.get(&session.claim))
            .try_fold(0u128, |sum, claim| sum.checked_add(claim.reserved))
            .ok_or(PalwStateV2Error::Overflow("fee classic court principal"))?;
        let da = s
            .da_by_accuser
            .range((*bond, ZERO_HASH64)..)
            .take_while(|(accuser, _)| accuser == bond)
            .try_fold(0u128, |sum, (_, claim)| {
                let open = s.da_sessions.get(&(*claim, *bond)).map_or(0, |row| row.exposure);
                let held = s.da_claims.get(claim).map_or(Some(0), |row| {
                    row.refuted_held
                        .iter()
                        .filter(|(accuser, _)| accuser == bond)
                        .try_fold(0u128, |total, (_, amount)| total.checked_add(*amount))
                })?;
                sum.checked_add(open)?.checked_add(held)
            })
            .ok_or(PalwStateV2Error::Overflow("fee classic DA principal"))?;
        accuser = accuser
            .checked_sub(courts.checked_add(da).ok_or(PalwStateV2Error::Overflow("fee duplicated classic principal"))?)
            .ok_or_else(|| refused("fee classic principal exceeds the accuser ledger"))?;
    }
    builder.committed_at(bond, now)?.checked_add(accuser).ok_or(PalwStateV2Error::Overflow("fee reserved principal"))
}

/// **Court admission** where a court session is about to open (`open_dissection_at_named_leaf_v1`, `CourtOpened`). Past the fence:
/// the challenger's own live LG14-A reservation on the claim (its claim-fixed hard deadline, its Final hold), an Active bond at or
/// above the floor, and the occupancy escrow (ρ × (ticket window + `session_window`) × weight × the claim's row count, round 2) on its
/// free half; a session opened now and held to `session_window` must still end by the claim's hard deadline (lateness, not capacity).
/// Then (round 2):
/// * its own ticket opens (its guarantee was proven, or its best effort granted, when it queued);
/// * the claim's FIRST court row — on a court-demanding claim — is its reserve row: it opens on a free reserve slot when nobody waits
///   for one, else it queues on the reserve pool; **never refused for capacity** (the bounded admission is its guarantee);
/// * any other row is a spare row: it opens on a free spare slot when nobody waits for one; else it queues GUARANTEED when the
///   worst-case service accounting shows that its session, and that of every guaranteed spare entry already queued, still ends by its
///   claim's hard deadline — and otherwise BEST-EFFORT, behind every guaranteed entry. **Never refused for capacity.**
pub(super) fn court_admission_v1(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    claim_id: Hash64,
    challenger: PalwBondKeyV2,
    session_window: u64,
) -> Result<PalwCourtAdmissionV1, PalwStateV2Error> {
    let now = ctx.daa_score;
    let Some(mirror) = builder.params.court_capacity_v1().filter(|m| m.active_at(now)) else {
        return Ok(PalwCourtAdmissionV1::Legacy);
    };
    let policy = mirror.policy;
    let record = builder
        .state
        .legacy_disputes
        .get(&claim_id)
        .filter(|record| record.live.contains_key(&challenger))
        .ok_or_else(|| refused(PALW_COURT_REFUSAL_NO_RESERVATION_V1))?;
    let bond = builder.state.bonds.get(&challenger).ok_or(PalwStateV2Error::MissingBond(challenger))?;
    if !matches!(bond.status, PalwBondStatusV2::Active) {
        return Err(PalwStateV2Error::BondNotActive(challenger));
    }
    let floor = builder.params.min_collateral_sompi();
    if bond.collateral < floor {
        return Err(PalwStateV2Error::BondBelowFloor { bond: challenger, collateral: bond.collateral, floor });
    }
    let turn = builder.params.turn_deadline_daa();
    let ticket_window = policy.ticket_window(turn);
    // An existing row: its own ticket opens; a queued or running prosecution files nothing more on this claim.
    if let Some(row) = record.courts.get(&challenger) {
        return match row.stage {
            PalwCourtStageV1::Ticket { expires_daa, .. } if now <= expires_daa => Ok(PalwCourtAdmissionV1::Open),
            PalwCourtStageV1::Ticket { .. } => Err(refused(PALW_COURT_REFUSAL_TICKET_EXPIRED_V1)),
            PalwCourtStageV1::Queued { .. } => Err(refused(PALW_COURT_REFUSAL_QUEUED_V1)),
            PalwCourtStageV1::Running { .. } => Err(refused(PALW_COURT_REFUSAL_RUNNING_V1)),
        };
    }
    if now.saturating_add(session_window) > record.hard_deadline_daa {
        return Err(refused(
            "a court session opened now could outlast the claim's hard deadline: its verdict must land inside it (the court term of \
             LG14-A's hard-deadline envelope)",
        ));
    }
    let claim = builder.state.claims.get(&claim_id).ok_or(PalwStateV2Error::MissingClaim(claim_id))?;
    // G14 lane r6-d1-release: a funded original admitted under the capacity fence took its reserve at admission
    // (`check_funded_court_reserve_v1`); its first court row runs on it.
    let reserve = !record.court_reserve_used
        && (palw_court_demanding_claim_v1(&builder.state, mirror.from_daa, claim)
            || (claim.accepted_daa >= mirror.from_daa
                && funded_court_reserve_claims_borrowed_v2(&builder.state).any(|id| id == claim_id)));
    // Round 2 (limit 2): the j-th concurrent court row on one claim pays j × the occupancy rate.
    let weight = policy.weight().saturating_mul(1 + record.courts.len() as u64);
    let escrow = policy.fee(ticket_window.saturating_add(session_window), weight);
    if escrow > 0 {
        builder.check_accuser_room(challenger, escrow, "court occupancy escrow", now)?;
    }
    // All preceding admission checks borrow state only. Admit the clone, pool
    // construction and scheduler before their first allocation or row write.
    builder.reserve_court_admission_workspace_v2(claim_id, challenger, now)?;
    let mut record = builder.state.legacy_disputes.get(&claim_id).expect("checked reservation, unchanged by admission quote").clone();
    let (reserve_pool, spare_pool) = court_pools_v1(&builder.state, ticket_window);
    let (pool, slots) = if reserve { (reserve_pool, policy.reserve_slots(turn)) } else { (spare_pool, policy.spare_slots(turn)) };
    let row = |stage, guaranteed| PalwReservedCourtV1 {
        stage,
        escrow,
        rho_sompi: policy.rho_sompi,
        weight,
        service_daa: session_window,
        reserve,
        guaranteed,
        admitted_daa: now,
    };
    record.court_reserve_used |= reserve;
    if pool.occupied() < slots && pool.queued() == 0 {
        // The session opens in this object; `court_opened_v1` names it.
        record.courts.insert(challenger, row(PalwCourtStageV1::Running { session: ZERO_HASH64, started_daa: now }, true));
        builder.write_legacy_dispute(claim_id, Some(record))?;
        return Ok(PalwCourtAdmissionV1::Open);
    }
    let guaranteed = reserve || {
        let mut queue = pool.guaranteed.clone();
        queue.push(PalwCourtQueuedV1 {
            key: PalwCourtQueueKeyV1 {
                deadline_daa: record.hard_deadline_daa,
                enqueued_daa: now,
                claim: claim_id,
                reserver: challenger,
            },
            service_daa: session_window,
        });
        let mut releases = pool.releases.clone();
        releases.sort_unstable();
        palw_court_schedule_v1(now, slots, &releases, &queue, ticket_window).is_ok()
    };
    record.courts.insert(challenger, row(PalwCourtStageV1::Queued { enqueued_daa: now }, guaranteed));
    builder.write_legacy_dispute(claim_id, Some(record))?;
    Ok(PalwCourtAdmissionV1::Queued)
}

/// **The session admitted for `challenger` opened as `session`**: its row runs, metered from its grant (a ticket) or its opening.
pub(super) fn court_opened_v1(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    claim_id: Hash64,
    challenger: PalwBondKeyV2,
    session: Hash64,
) -> Result<(), PalwStateV2Error> {
    if builder.params.court_capacity_at_v1(ctx.daa_score).is_none() {
        return Ok(());
    }
    builder.reserve_court_opened_workspace_v2(claim_id)?;
    let Some(mut record) = builder.state.legacy_disputes.get(&claim_id).cloned() else { return Ok(()) };
    let Some(row) = record.courts.get_mut(&challenger) else { return Ok(()) };
    let started_daa = match row.stage {
        PalwCourtStageV1::Ticket { granted_daa, .. } => granted_daa,
        PalwCourtStageV1::Running { started_daa, .. } => started_daa,
        PalwCourtStageV1::Queued { .. } => return Err(refused("a queued prosecution opened without its ticket")),
    };
    row.stage = PalwCourtStageV1::Running { session, started_daa };
    builder.write_legacy_dispute(claim_id, Some(record))
}

/// **One court row settles at `now`**: the occupancy fee (ρ × held DAA × weight, never more than the escrow) is burned; on an
/// objective outcome against the producer (`convicted`: a conviction or a DA default) it is taken from the producer's collateral first
/// and only what the producer cannot cover falls on the reserver. The escrow leaves the A-6 ledger with the row (the caller drops it).
/// `held_until`: the DAA the occupancy is charged to (a session still open when its reservation lapses is charged to its backstop).
pub(super) fn settle_court_row_v1(
    builder: &mut TransitionBuilder<'_>,
    claim_id: &Hash64,
    reserver: PalwBondKeyV2,
    row: &PalwReservedCourtV1,
    held_until: u64,
    convicted: bool,
) -> Result<(), PalwStateV2Error> {
    let fee = row.fee_at(held_until);
    if fee == 0 {
        return Ok(());
    }
    let mut owed = fee;
    if convicted
        && let Some(producer) = builder.state.claims.get(claim_id).map(|claim| claim.bond)
        && builder.state.bonds.contains_key(&producer)
    {
        let paid = u128::from(builder.slash_bond(producer, fee)?);
        owed = owed.saturating_sub(paid);
    }
    if owed > 0 && builder.state.bonds.contains_key(&reserver) {
        builder.slash_bond(reserver, owed)?;
    }
    Ok(())
}

/// The DAA a row's occupancy is charged to when its reservation ends at `now` without the claim's court outcome: an open session to
/// its backstop (the slot stays held for it), anything else to `now`.
pub(super) fn court_row_held_until_v1(state: &PalwChainStateV2, row: &PalwReservedCourtV1, now: u64) -> u64 {
    match row.stage {
        PalwCourtStageV1::Running { session, .. } => state.court_sessions.get(&session).map_or(now, |s| s.deadline_daa.max(now)),
        _ => now,
    }
}

/// **The court-capacity sweep** (every block, right after the dispute-reservation sweep, in the fold and in the pre-object base, so
/// it runs before any object of the block): a running row whose session has ended while its reservation lives is settled to `now`
/// (no conviction voided the claim — a conviction or default would have released the reservation and settled there); an expired
/// ticket is settled for the DAA it held and dropped; then the capacity left free is granted, as tickets, to the queue in key order.
pub(super) fn sweep_court_capacity_v1(builder: &mut TransitionBuilder<'_>, ctx: &PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    let now = ctx.daa_score;
    let Some(policy) = builder.params.court_capacity_at_v1(now) else { return Ok(()) };
    builder.reserve_court_capacity_sweep_workspace_v2()?;
    let turn = builder.params.turn_deadline_daa();
    let ticket_window = policy.ticket_window(turn);
    // 1–2. Ended sessions and expired tickets.
    let mut ended: Vec<(Hash64, PalwBondKeyV2, PalwReservedCourtV1)> = Vec::new();
    for (claim, record) in &builder.state.legacy_disputes {
        for (reserver, row) in &record.courts {
            let done = match row.stage {
                PalwCourtStageV1::Running { session, .. } => !builder.state.court_sessions.contains_key(&session),
                PalwCourtStageV1::Ticket { expires_daa, .. } => now > expires_daa,
                PalwCourtStageV1::Queued { .. } => false,
            };
            if done {
                ended.push((*claim, *reserver, *row));
            }
        }
    }
    for (claim, reserver, row) in ended {
        let held_until = match row.stage {
            PalwCourtStageV1::Ticket { expires_daa, .. } => expires_daa,
            _ => now,
        };
        settle_court_row_v1(builder, &claim, reserver, &row, held_until, false)?;
        if let Some(mut record) = builder.state.legacy_disputes.get(&claim).cloned() {
            record.courts.remove(&reserver);
            builder.write_legacy_dispute(claim, Some(record))?;
        }
    }
    // 3. Grants (round 2): each pool's free slots, earliest claim deadline first — the reserve queue on the reserve slots; on the
    //    spare slots every guaranteed entry before any best-effort one.
    let (reserve, spare) = court_pools_v1(&builder.state, ticket_window);
    let reserve_free = policy.reserve_slots(turn).saturating_sub(reserve.occupied());
    let spare_free = policy.spare_slots(turn).saturating_sub(spare.occupied());
    let mut grants: Vec<PalwCourtQueuedV1> = Vec::new();
    let mut reserve_queue = reserve.guaranteed;
    reserve_queue.extend(reserve.best_effort);
    reserve_queue.sort_by_key(|entry| entry.key);
    grants.extend(reserve_queue.into_iter().take(reserve_free as usize));
    let mut guaranteed = spare.guaranteed;
    guaranteed.sort_by_key(|entry| entry.key);
    let mut best_effort = spare.best_effort;
    best_effort.sort_by_key(|entry| entry.key);
    grants.extend(guaranteed.into_iter().chain(best_effort).take(spare_free as usize));
    for entry in grants {
        let Some(mut record) = builder.state.legacy_disputes.get(&entry.key.claim).cloned() else { continue };
        let Some(row) = record.courts.get_mut(&entry.key.reserver) else { continue };
        row.stage = PalwCourtStageV1::Ticket { granted_daa: now, expires_daa: now.saturating_add(ticket_window) };
        builder.write_legacy_dispute(entry.key.claim, Some(record))?;
    }
    Ok(())
}

/// **The unserved-claim rule** (round 2): does `record` — a claim whose reservations lapse at `now` — hold a live reservation whose
/// court row is still WAITING (queued or ticketed) though it was admitted at least one service window (ticket + session) before the
/// hard deadline? Then the court did not serve a prosecution it had time to serve, and the claim (pre-Final) is voided
/// `PanelUnavailable` instead of released: it earns nothing. `false` below the fence (no court row exists there).
pub(super) fn court_unserved_at_lapse_v1(
    params: &PalwStateParamsV2,
    record: &crate::palw_legacy_public_filer_v1::PalwDisputeClaimV1,
    now: u64,
) -> bool {
    let Some(policy) = params.court_capacity_at_v1(now) else { return false };
    let ticket_window = policy.ticket_window(params.turn_deadline_daa());
    record.courts.iter().any(|(reserver, row)| {
        record.live.contains_key(reserver)
            && row.waiting()
            && row.admitted_daa.saturating_add(ticket_window).saturating_add(row.service_daa) <= record.hard_deadline_daa
    })
}

#[cfg(test)]
pub(super) fn observe_claim_membership_admission_v2(observer: Option<Box<dyn Fn()>>) {
    claim_admission_workspace::set_observer(observer);
}

impl TransitionBuilder<'_> {
    fn check_court_claim_context_native_v2(
        &mut self,
        context: CourtClaimAdmissionContextV2,
        now: u64,
    ) -> Result<(), PalwStateV2Error> {
        if self.native_writers_tracking_v1() {
            let quote = claim_admission_workspace::quote(&self.state)?;
            #[cfg(test)]
            claim_admission_workspace::observe_before_admission();
            self.admit_native_write_v1(quote)?;
        }
        // Insert directly: FromIterator's bulk collection/sorting workspace is
        // unnecessary. At most F memberships for F qualifying input rows; D<=F.
        let mut funded = std::collections::BTreeSet::new();
        for claim in funded_court_reserve_claims_borrowed_v2(&self.state) {
            funded.insert(claim);
        }
        check_court_claim_bucket_v2(&self.state, self.params, context, &funded, now).map(|_| ())
    }

    pub(super) fn check_attempt_court_admission_native_v2(
        &mut self,
        class: &Hash64,
        now: u64,
        retention: u64,
        span: u64,
    ) -> Result<(), PalwStateV2Error> {
        if let Some(context) = court_claim_admission_context_v2(&self.state, self.params, class, now, retention, span)? {
            self.check_court_claim_context_native_v2(context, now)?;
        }
        palw_court_ingress_claim_admits_v1(&self.state, self.params, class, now)
    }

    pub(super) fn check_funded_original_court_admission_native_v2(&mut self, claim: Hash64, now: u64) -> Result<(), PalwStateV2Error> {
        if let Some(context) = funded_court_admission_context_v2(&self.state, self.params, claim, now)? {
            self.check_court_claim_context_native_v2(context, now)?;
        }
        let class = self.state.claims.get(&claim).map(|row| row.class_id).ok_or(PalwStateV2Error::MissingClaim(claim))?;
        court_ingress_claim_admits_excluding_v1(&self.state, self.params, &class, now, Some(claim))
    }

    pub(super) fn reserve_legacy_court_ingress_workspace_v2(
        &mut self,
        opener: PalwBondKeyV2,
        direct_evidence: bool,
        now: u64,
    ) -> Result<(), PalwStateV2Error> {
        if !self.native_writers_tracking_v1() {
            return Ok(());
        }
        let quote = legacy_ingress_workspace::quote(&self.state, self.params, opener, direct_evidence, now)?;
        self.admit_native_write_v1(quote)
    }

    pub(super) fn reserve_court_admission_workspace_v2(
        &mut self,
        claim: Hash64,
        challenger: PalwBondKeyV2,
        now: u64,
    ) -> Result<(), PalwStateV2Error> {
        if !self.native_writers_tracking_v1() {
            return Ok(());
        }
        let quote = admission_workspace::quote(&self.state, self.params, claim, challenger, now)?;
        self.admit_native_write_v1(quote)
    }

    pub(super) fn reserve_court_opened_workspace_v2(&mut self, claim: Hash64) -> Result<(), PalwStateV2Error> {
        if !self.native_writers_tracking_v1() {
            return Ok(());
        }
        let mut quote = native_writers::NativeWriteQuoteV1::new("court admitted session row handoff");
        if let Some(record) = self.state.legacy_disputes.get(&claim) {
            quote.copy(record)?;
        }
        self.admit_native_write_v1(quote)
    }

    pub(super) fn reserve_court_capacity_sweep_workspace_v2(&mut self) -> Result<(), PalwStateV2Error> {
        if !self.native_writers_tracking_v1() {
            return Ok(());
        }
        self.admit_native_write_v1(sweep_workspace::quote(&self.state)?)
    }
}

#[cfg(test)]
mod winner_permit_tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};

    #[test]
    fn overlapping_service_windows_peak_without_adding_disjoint_obligations() {
        let context = CourtClaimAdmissionContextV2 {
            from_daa: 0,
            width: 1,
            bucket: 0,
            cap: 8,
            w_disclose: 0,
            class: Hash64::from_u64_word(1),
            exclude: None,
        };
        let mut changes = ServiceChanges::new();
        add_service_range(&mut changes, 0, 10, u64::MAX, false);
        add_service_range(&mut changes, 10, 11, u64::MAX, false);
        add_service_range(&mut changes, 10, 10, u64::MAX, true);
        add_service_range(&mut changes, u64::MAX, u64::MAX, u64::MAX, true);
        let room = peak_service_bucket(changes, context);
        assert_eq!((room.bucket, room.legacy_claims, room.winner_reservations), (10, 1, 2));
    }

    #[test]
    fn overlapping_claims_share_material_stock_until_the_cap() {
        let id = Hash64::from_u64_word;
        let table = super::super::qf1_terminal_court::TABLE;
        let bytes = 9_939_228u64;
        let cap = 67_108_864u64;
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(3), id(4)), None, Default::default());
        for (deadline, reservation) in [(20u64, id(5)), (21, id(6))] {
            route.aux.insert((table, service_window_key(deadline, reservation)), borsh::to_vec(&(5u64, 9u64, true)).unwrap());
            route.aux.insert((table, public_material_key(reservation).to_vec()), borsh::to_vec(&bytes).unwrap());
        }
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route);
        assert_eq!(state.winner_work_material_totals(5).unwrap(), (u128::from(bytes) * 2, 0));
        let room = cap - bytes * 2;
        assert!(state.check_winner_material_stock(5, std::iter::once(room), Some(cap)).is_ok());
        assert_eq!(
            state.check_winner_material_stock(5, std::iter::once(room + 1), Some(cap)),
            Err("insufficient winner material stock"),
        );
    }

    #[test]
    fn empty_or_overfunding_service_windows_are_invalid() {
        let key = service_window_key(30, Hash64::from_u64_word(1));
        for (lo, hi) in [(30u64, 29u64), (29, 31)] {
            assert!(decode_service_window(&key, &borsh::to_vec(&(lo, hi)).unwrap()).is_err());
        }
        assert_eq!(decode_service_window(&key, &borsh::to_vec(&(30u64, 30u64)).unwrap()), Ok((30, 30)));
    }

    #[test]
    fn winner_stock_counts_its_consumed_permit_through_the_certified_horizon() {
        let id = Hash64::from_u64_word;
        let claim = id(1);
        let slot = id(2);
        let table = super::super::qf1_terminal_court::TABLE;
        let mut state = PalwChainStateV2::genesis();
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(3), id(4)), None, Default::default());
        route.aux.insert((table, winner_court_slot(10, slot)), borsh::to_vec(&Some(claim)).unwrap());
        route.aux.insert((table, public_material_key(slot).to_vec()), borsh::to_vec(&12u64).unwrap());
        let permit = (table, super::super::moe3_award::row(b'G', slot.as_byte_slice()));
        route.aux.insert(permit.clone(), borsh::to_vec(&(claim, 20u64)).unwrap());
        state.kernel_route = Some(route);
        assert_eq!(state.winner_work_material_totals(20), Ok((0, 12)));
        assert_eq!(state.winner_work_material_totals(21), Ok((0, 0)));
        assert_eq!(state.moe3_consumed_slot(slot), Ok(Some((claim, 20))));
        state.kernel_route.as_mut().unwrap().aux.insert(permit, borsh::to_vec(&(id(5), 20u64)).unwrap());
        assert!(state.winner_work_material_totals(21).is_err());
    }
}
