//! New post-Original Panel/GateC scopes carried by the existing bounded BGW
//! state machine. Their row namespace and plan version cannot alias EXEC.
use super::*;
use crate::{
    palw_minimal_randomness_v1::ReviewRandomnessScopeV1,
    palw_minimal_review_v1::{MinimalRandomnessV1, ReviewRoleV1},
};
pub(super) const SCOPE: &[u8] = b"FastVss/v1/review-scope-v2/";

impl PalwChainStateV2 {
    pub fn fast_vss_review_scope(&self, cycle: Hash64) -> io::Result<Option<ReviewRandomnessScopeV1>> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key(SCOPE, cycle)))) else {
            return Ok(None);
        };
        let scope: ReviewRandomnessScopeV1 = borsh::from_slice(raw)?;
        scope.validate().map_err(invalid)?;
        if scope.cycle_id() != cycle {
            return Err(invalid("review scope changes its independent cycle identity"));
        }
        Ok(Some(scope))
    }
    /// A role sees only the certificate for its original independent fresh
    /// round. No EXEC or other role certificate can be projected into this API.
    pub fn minimal_review_randomness(
        &self,
        claim: Hash64,
        role: ReviewRoleV1,
        candidate_set_id: Hash64,
    ) -> io::Result<Option<MinimalRandomnessV1>> {
        let Some(scope) = derive_scope(self, claim)? else { return Ok(None) };
        if scope.candidate_set != candidate_set_id {
            return Err(invalid("review randomness substitutes the fixed candidate snapshot"));
        }
        if self.fast_vss_review_scope(scope.cycle_id())? != Some(scope) {
            return Ok(None);
        }
        let lease = self.fast_cycle_lease(scope.lease)?.ok_or_else(|| invalid("review lost lease"))?;
        let reserved = lease.lease.independent() && role == ReviewRoleV1::G14;
        let id = if reserved { cycle_id(scope.lease, scope.cycle_sequence) } else { scope.cycle_id() };
        let purpose = if reserved { 1 } else { role.index() };
        let Some(row) = self.fast_vss_cycle(id)? else {
            return Err(invalid("review randomness scope lost native preparation"));
        };
        let round = row.round_refs(self)?[purpose];
        let Some(certificate) = self.fast_vss_certificate(round.id())? else { return Ok(None) };
        let freeze =
            self.fast_vss_freeze(round.id())?.ok_or_else(|| invalid("review certificate lost its native candidate freeze"))?;
        if reserved && independent_panel(self, &row, &freeze)? != scope {
            return Err(invalid("reserved PANEL does not bind this Original"));
        }
        if certificate.cycle != id
            || certificate.round != round.id()
            || usize::from(certificate.purpose) != purpose
            || certificate.freeze != freeze.freeze
            || freeze.consumer_root != scope.candidate_set
            || certificate.accepted.blue_score <= scope.frozen_at.blue_score
            || certificate.accepted.daa_score >= scope.original_deadline_daa
            || certificate.accepted.clock_ms >= scope.original_deadline_ms
            || (!reserved && certificate.accepted.clock_ms > scope.bounds().map_err(invalid)?[8])
        {
            return Err(invalid("review certificate is not independently accepted after the fixed snapshot"));
        }
        Ok(Some(MinimalRandomnessV1 {
            version: crate::palw_minimal_review_v1::VERSION,
            role,
            candidate_set: scope.candidate_set,
            round: round.id(),
            certificate: certificate.accepted.block,
            commitment: certificate.freeze,
            seed: certificate.seed,
            accepted: PalwBlockContextV2 {
                block: certificate.accepted.block,
                blue_score: certificate.accepted.blue_score,
                daa_score: certificate.accepted.daa_score,
                subsidy: 0,
            },
        }))
    }
}
fn derive_scope(state: &PalwChainStateV2, claim: Hash64) -> io::Result<Option<ReviewRandomnessScopeV1>> {
    let Some(set) = state.minimal_review_candidate_set(claim)? else { return Ok(None) };
    let offer =
        state.minimal_review_original_offer(claim)?.ok_or_else(|| invalid("review preparation lost original signed job offer"))?;
    let frozen_clock =
        state.minimal_review_frozen_clock(claim)?.ok_or_else(|| invalid("review preparation lost actual candidate freeze clock"))?;
    let scope = ReviewRandomnessScopeV1::from_candidate(&set, offer.id(), offer.offer.lease, offer.offer.cycle_sequence, frozen_clock)
        .map_err(invalid)?;
    let lease = state.fast_cycle_lease(scope.lease)?.ok_or_else(|| invalid("review preparation lost originally funded ROLE lease"))?;
    if lease.profile.review != Some(set.policy)
        || scope.profile != lease.profile.id()
        || offer.accepted.blue_score >= set.source.accepted.blue_score
        || offer.accepted.daa_score > set.source.accepted.daa_score
    {
        return Err(invalid("review scope differs from its original offer and signed review profile"));
    }
    scope.round_refs(&lease.lease, &lease.profile).map_err(invalid)?;
    Ok(Some(scope))
}
pub(super) fn check_scope(state: &PalwChainStateV2, row: &CycleVssStateV1) -> io::Result<ReviewRandomnessScopeV1> {
    let scope = state.fast_vss_review_scope(row.id())?.ok_or_else(|| invalid("review cycle has no explicit native scope"))?;
    if row.plan.version != 2
        || scope.plan() != row.plan
        || derive_scope(state, scope.claim)? != Some(scope)
        || state.fast_cycle_lease(scope.lease)?.is_none_or(|l| l.profile != row.profile)
    {
        return Err(invalid("review cycle changes its authenticated Original, offer, candidates, or policy"));
    }
    Ok(scope)
}
pub(super) fn initialize_due(
    builder: &mut TransitionBuilder<'_>,
    point: PalwBlockContextV2,
    elapsed: u64,
) -> Result<(), PalwStateV2Error> {
    // Existing FastVss native active capacity bounds this batch as well. A
    // candidate admission reserves this same capacity before it can be used.
    for set in builder.state.minimal_pending_reviews_after(None, 256).map_err(|_| INVALID)? {
        let scope = derive_scope(&builder.state, set.source.claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
        let id = scope.cycle_id();
        let lease = builder.state.fast_cycle_lease(scope.lease).map_err(|_| INVALID)?.ok_or(INVALID)?;
        if builder.state.fast_vss_cycle(id).map_err(|_| INVALID)?.is_some() {
            // An early Original can precede the first eligible PANEL point.
            // Revisit the same reservation only, never derive a replacement.
            if lease.lease.independent() && !lease.closed() && point.daa_score < lease.lease.original_service_until_exclusive_daa {
                release::freeze_reserved_panel(builder, &scope, point, lease.elapsed_clock(elapsed).map_err(|_| INVALID)?)?;
            }
            continue;
        }
        let clock = lease.elapsed_clock(elapsed).map_err(|_| INVALID)?;
        if point.blue_score <= scope.frozen_at.blue_score || clock.0 < scope.frozen_clock_ms {
            return Err(INVALID);
        }
        if lease.closed()
            || point.daa_score >= lease.lease.original_service_until_exclusive_daa
            || builder.state.fast_vss_active().map_err(|_| INVALID)?.len() >= 256
        {
            return Err(INVALID);
        }
        // Charge every scope, round pointer, state and packet to the original
        // lease's actual stock; a second review receives no new resource grant.
        transition::write(builder, scope.lease, key(SCOPE, id), Some(&scope))?;
        if lease.lease.independent() {
            release::freeze_reserved_panel(builder, &scope, point, clock)?;
        }
        let mut row = CycleVssStateV1 {
            plan: scope.plan(),
            profile: lease.profile,
            initialized: PhaseCutV1::at(point, clock),
            cuts: [None; 5],
            outcome: None,
            reclaimed_at: None,
        };
        transition::project_cuts(&builder.state, &mut row, point, clock).map_err(|_| INVALID)?;
        transition::finalize(&builder.state, &mut row, point, clock).map_err(|_| INVALID)?;
        let refs = row.round_refs(&builder.state).map_err(|_| INVALID)?;
        transition::write(builder, scope.lease, key(CYCLE, id), Some(&row))?;
        for (purpose, round) in refs.iter().enumerate() {
            let k = key(ROUND, round.id());
            if builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE, k.clone())) {
                return Err(INVALID);
            }
            transition::write(builder, scope.lease, k, Some(&(id, purpose as u8)))?;
        }
        transition::write(builder, scope.lease, key(ACTIVE, id), Some(&scope.lease))?;
    }
    Ok(())
}
pub(super) fn freeze_due(
    builder: &mut TransitionBuilder<'_>,
    row: &CycleVssStateV1,
    point: PalwBlockContextV2,
    clock: ConsensusTimeMs,
) -> Result<(), PalwStateV2Error> {
    if row.plan.version != 2 || row.reclaimed_at.is_some() {
        return Ok(());
    }
    let Some(ready) = row.ready() else { return Ok(()) };
    let scope = check_scope(&builder.state, row).map_err(|_| INVALID)?;
    let set = builder.state.minimal_review_candidate_set(scope.claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let parent = *builder.state.last_point().ok_or(INVALID)?;
    let bounds = scope.bounds().map_err(|_| INVALID)?;
    if ready.accepted.blue_score >= point.blue_score || clock.0 > bounds[6] || point.daa_score >= scope.original_deadline_daa {
        return Ok(());
    }
    for (purpose, round) in row.round_refs(&builder.state).map_err(|_| INVALID)?.iter().enumerate() {
        // Minimal GateC remains independently bound to the Original. There is
        // no post-Original substitute for a missed preassigned G14 draw.
        if purpose == 0 && builder.state.fast_cycle_lease(scope.lease).map_err(|_| INVALID)?.ok_or(INVALID)?.lease.independent() {
            continue;
        }
        if builder.state.fast_vss_freeze(round.id()).map_err(|_| INVALID)?.is_some() {
            continue;
        }
        let mut freeze = FastRoundFreezeReceiptV1 {
            cycle: row.id(),
            purpose: purpose as u8,
            round: round.id(),
            close: PhaseCutV1::at(point, clock),
            selected_parent: parent.block,
            preparation: ready.accepted.block,
            qual_root: ready.rounds[purpose].qual_root,
            freeze: Hash64::default(),
            consumer_root: scope.candidate_set,
            policy_root: set.policy.id(),
        };
        freeze.freeze = freeze_commitment(
            freeze.cycle,
            freeze.purpose,
            freeze.round,
            freeze.selected_parent,
            freeze.preparation,
            freeze.qual_root,
            freeze.consumer_root,
            freeze.policy_root,
        );
        release::bind_review_freeze(builder, point, freeze)?;
    }
    Ok(())
}

/// Reconstruct from retained payment, never a worker-provided claim or
/// whatever happens to be first in the current pending-review list.
pub(super) fn independent_panel(
    state: &PalwChainStateV2,
    row: &CycleVssStateV1,
    freeze: &FastRoundFreezeReceiptV1,
) -> io::Result<ReviewRandomnessScopeV1> {
    let queue = state
        .fast_cycle_queue(row.plan.lease, row.plan.cycle_sequence)?
        .ok_or_else(|| invalid("reserved PANEL lacks a frozen Job"))?;
    let [id] = queue.inner_offer_ids.as_slice() else { return Err(invalid("ambiguous PANEL consumer")) };
    let job = state.fast_cycle_offer(*id)?.ok_or_else(|| invalid("missing PANEL Job"))?;
    let tx = job.original_fee_paid.ok_or_else(|| invalid("unpaid PANEL Original"))?;
    let paid = state.fast_job_original_payment(tx)?.ok_or_else(|| invalid("missing Original payment"))?;
    let scope = derive_scope(state, paid.claim())?.ok_or_else(|| invalid("PANEL requires signed Original"))?;
    let set = state.minimal_review_candidate_set(scope.claim)?.ok_or_else(|| invalid("missing candidates"))?;
    if row.plan.version != CyclePlanV1::INDEPENDENT
        || freeze.purpose != 1
        || freeze.cycle != row.id()
        || freeze.round != row.round_refs(state)?[1].id()
        || paid.offer() != *id
        || scope.offer != *id
        || scope.lease != row.plan.lease
        || scope.cycle_sequence != row.plan.cycle_sequence
        || !state.fast_job_original_payment_matches(*id, scope.claim)?
        || state.fast_vss_review_scope(scope.cycle_id())? != Some(scope)
        || freeze.consumer_root != scope.candidate_set
        || freeze.policy_root != set.policy.id()
        || freeze.close.blue_score <= scope.frozen_at.blue_score
        || freeze.close.clock_ms < scope.frozen_clock_ms
        || freeze.close.daa_score >= scope.original_deadline_daa
        || freeze.close.clock_ms >= scope.original_deadline_ms
    {
        return Err(invalid("PANEL changes Original, candidates, assignment or deadline"));
    }
    Ok(scope)
}
