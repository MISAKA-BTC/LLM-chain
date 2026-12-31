//! Pre-EXEC snapshot admission and retained signed source authentication.
use super::*;
use crate::palw_fast_final600::offer::JobOfferV1;

pub fn derive_candidate_snapshot(
    params: &Params,
    state: &PalwChainStateV2,
    offer: &JobOfferV1,
) -> io::Result<MinimalCandidateSnapshotV1> {
    let parent = *state.last_point().ok_or_else(|| invalid("candidate snapshot has no selected parent"))?;
    let terms = offer.review.as_ref().ok_or_else(|| invalid("job has no minimal review terms"))?;
    let lease = state.fast_cycle_lease(offer.lease)?.ok_or_else(|| invalid("candidate snapshot has no native service lease"))?;
    let policy = lease.profile.review.ok_or_else(|| invalid("original profile has no minimal review policy"))?;
    offer.job.validate()?;
    terms.check_policy(&policy)?;
    let clock =
        lease.elapsed_clock(state.selected_rate_clock_ms()?.ok_or_else(|| invalid("candidate snapshot has no native clock"))?)?.0;
    if offer.profile != lease.profile.id()
        || offer.network != lease.profile.network
        || params.palw_fast_final600_at(parent.daa_score).map(|p| p.id()) != Some(offer.profile)
        || offer.source_anchor != parent.block
        || terms.snapshot_parent != parent.block
        || terms.original_deadline_daa > offer.job.quote.deadline
        || terms.original_deadline_daa >= lease.lease.original_evidence_until_exclusive_daa
        || lease.profile.court.stages(terms.original_deadline_ms).map_err(invalid)?.inclusion_end_ms > lease.lease.coverage_until_ms
        || u64::from(policy.supply.probes_per_tree)
            .checked_mul(4)
            .and_then(|n| n.checked_mul(lease.profile.court.claim_service_interval_ms().ok()?))
            .is_none_or(|n| n >= policy.supply.startup_timeout_ms)
        || terms.original_deadline_ms
            <= clock
                .checked_add(policy.randomness.certificate_end_ms)
                .and_then(|n| n.checked_add(policy.response_timeout_ms))
                .ok_or_else(|| invalid("review deadline overflows"))?
    {
        return Err(invalid("candidate snapshot changes its parent, original profile, deadline or protected service contract"));
    }
    let (miner_operator, miner_control_group, candidates) = state.minimal_review_native_candidates(
        params,
        offer.job.class_id,
        offer.job.gc2.rule,
        terms.miner_bond,
        offer.job.owner,
        parent,
    )?;
    let miner_signing_key = state
        .bond(&terms.miner_bond)
        .ok_or_else(|| invalid("snapshot Miner has no native Bond"))?
        .pubkey
        .as_slice()
        .try_into()
        .map_err(|_| invalid("Miner Bond is not ML-DSA-87"))?;
    let row = MinimalCandidateSnapshotV1 {
        version: VERSION,
        network: offer.network,
        profile: offer.profile,
        lease: offer.lease,
        job_scope: offer.job.id(),
        miner_signing_key,
        miner_owner_key: offer.job.owner,
        model: offer.job.class_id,
        execution_contract: offer.job.gc2.rule,
        policy,
        parent,
        miner_bond: terms.miner_bond,
        miner_operator,
        miner_control_group,
        original_deadline_ms: terms.original_deadline_ms,
        original_deadline_daa: terms.original_deadline_daa,
        candidates,
    };
    row.validate()?;
    Ok(row)
}
pub fn verify_candidate_snapshot(
    params: &Params,
    state: &PalwChainStateV2,
    offer: &JobOfferV1,
) -> io::Result<MinimalCandidateSnapshotV1> {
    let row = derive_candidate_snapshot(params, state, offer)?;
    let terms = offer.review.as_ref().ok_or_else(|| invalid("missing signed review terms"))?;
    terms.validate()?;
    if row.id() != terms.candidate_snapshot {
        return Err(invalid("signed candidate commitment differs from selected-parent native registrations"));
    }
    Ok(row)
}
pub(super) fn snapshot_from_route(route: &PalwKernelRouteStateV1, id: Hash64) -> io::Result<Option<MinimalCandidateSnapshotV1>> {
    let Some(raw) = route.aux.get(&(TABLE, key(SNAPSHOT, id))) else {
        return Ok(None);
    };
    let row: MinimalCandidateSnapshotV1 = borsh::from_slice(raw)?;
    row.validate()?;
    if row.id() != id {
        return Err(invalid("candidate snapshot key differs from immutable contents"));
    }
    Ok(Some(row))
}
impl PalwChainStateV2 {
    pub fn minimal_review_candidate_snapshot(&self, id: Hash64) -> io::Result<Option<MinimalCandidateSnapshotV1>> {
        self.kernel_route.as_ref().map(|r| snapshot_from_route(r, id)).transpose().map(Option::flatten)
    }
    pub fn minimal_review_original_offer(&self, claim: Hash64) -> io::Result<Option<super::super::fast_jobs::AcceptedJobOfferV1>> {
        let Some((terms, _)) = self.fast_final_cycle_terms(claim)? else {
            return Ok(None);
        };
        self.fast_cycle_offer_for_terms(&terms)
    }
}
/// Exact accepted-snapshot row growth used by the original Job preflight.
pub(in crate::palw_state_v2) fn candidate_snapshot_row_growth(
    state: &PalwChainStateV2,
    row: &MinimalCandidateSnapshotV1,
) -> io::Result<u64> {
    row.validate()?;
    if let Some(old) = state.minimal_review_candidate_snapshot(row.id())? {
        return if old == *row { Ok(0) } else { Err(invalid("candidate snapshot changes an existing commitment")) };
    }
    frame_bytes(&key(SNAPSHOT, row.id()), row)
}
pub(in crate::palw_state_v2) fn retain_candidate_snapshot(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    row: &MinimalCandidateSnapshotV1,
    expected_parent: Hash64,
) -> Result<(), PalwStateV2Error> {
    row.validate().map_err(|_| INVALID)?;
    // Only the sealed Job admission calls this after reopening the signed
    // source on the selected branch. Binding still requires its exact checked tip.
    let parent = builder.state.last_point().ok_or(INVALID)?;
    if parent.block != expected_parent
        || row.parent.blue_score > parent.blue_score
        || row.parent.daa_score > parent.daa_score
        || row.parent.blue_score == parent.blue_score && row.parent != *parent
        || point.blue_score <= parent.blue_score
        || point.daa_score < parent.daa_score
    {
        return Err(INVALID);
    }
    check_retained_snapshot(&builder.state, row).map_err(|_| INVALID)?;
    if let Some(old) = builder.state.minimal_review_candidate_snapshot(row.id()).map_err(|_| INVALID)? {
        return if old == *row { Ok(()) } else { Err(INVALID) };
    }
    write(builder, row.lease, key(SNAPSHOT, row.id()), Some(row))
}
pub(super) fn check_retained_snapshot(state: &PalwChainStateV2, row: &MinimalCandidateSnapshotV1) -> io::Result<()> {
    row.validate()?;
    let lease = state.fast_cycle_lease(row.lease)?.ok_or_else(|| invalid("snapshot lost native profile lease"))?;
    if row.network != lease.profile.network
        || row.profile != lease.profile.id()
        || lease.profile.review != Some(row.policy)
        || row.parent.blue_score > state.last_point().ok_or_else(|| invalid("missing selected state point"))?.blue_score
    {
        return Err(invalid("candidate snapshot changes its historical native scope"));
    }
    state.verify_retained_minimal_candidates(row)
}
