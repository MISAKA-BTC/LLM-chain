//! Ordinary native carrier verification, selected role reservation and expiry.
use super::super::bmr1::minimal_review as lots;
use super::*;

fn context_clock(b: &TransitionBuilder<'_>, point: &PalwBlockContextV2, lease: Hash64) -> Result<u64, PalwStateV2Error> {
    let lease = b.state.fast_cycle_lease(lease).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let carrier = b.extras.exec_carrier.as_ref().and_then(|r| r.as_ref().ok()).filter(|r| r.block() == point.block).ok_or(INVALID)?;
    lease.profile.origin_ms.checked_add(carrier.inclusion_window().rate_clock_ms).ok_or(INVALID)
}
pub(super) fn active_room(state: &PalwChainStateV2, proposed: u32) -> io::Result<bool> {
    let (count, limit) = active_load(state, proposed)?;
    Ok(count < limit)
}
pub(in crate::palw_state_v2) fn active_load(state: &PalwChainStateV2, proposed: u32) -> io::Result<(u32, u32)> {
    let Some(route) = &state.kernel_route else { return Ok((0, proposed)) };
    let mut count = 0u32;
    let mut limit = proposed;
    for ((table, k), _) in route.aux.range((TABLE, ACTIVE.to_vec())..) {
        if *table != TABLE || !k.starts_with(ACTIVE) {
            break;
        }
        let claim = Hash64::from_bytes(k[ACTIVE.len()..].try_into().map_err(|_| invalid("invalid live review key"))?);
        let work = work_from_route(route, claim)?.ok_or_else(|| invalid("active review lost source"))?;
        limit = limit.min(work.set.policy.max_active_reviews);
        count = count.checked_add(1).ok_or_else(|| invalid("active review count overflow"))?;
    }
    Ok((count, limit))
}
fn review_set(
    checked: &crate::palw_canonical_ccu_v1::VerifiedCanonicalJobWorkV1,
    snapshot: &MinimalCandidateSnapshotV1,
    original_admission: Hash64,
    result_commitment: Hash64,
    accepted: PalwBlockContextV2,
    point: PalwBlockContextV2,
) -> MinimalCandidateSetV1 {
    let s = checked.source();
    let source = SelectedMinimalWorkV1 {
        version: VERSION,
        network: s.network,
        profile: s.profile,
        original_admission,
        claim: s.claim,
        original_block: s.original_block,
        registration_id: s.registration_id,
        model: s.model,
        review_policy: snapshot.policy.id(),
        review_candidates: snapshot.commitment(),
        work_key: s.work_key,
        execution_contract: s.execution_contract,
        four_roots: s.four_roots,
        result_commitment,
        miner_operator: snapshot.miner_operator,
        work: checked.binding(),
        accepted,
    };
    MinimalCandidateSetV1 {
        version: VERSION,
        source,
        policy: snapshot.policy,
        frozen_at: point,
        original_deadline_ms: snapshot.original_deadline_ms,
        original_deadline_daa: snapshot.original_deadline_daa,
        miner_control_group: snapshot.miner_control_group,
        candidates: snapshot.candidates.clone(),
    }
}

pub(super) fn work_growth(work: &ReviewRecord) -> io::Result<u64> {
    let claim = work.set.source.claim;
    let active = frame_bytes(&key(ACTIVE, claim), &work.lease)?;
    frame_bytes(&key(WORK, claim), work)?.checked_add(active).ok_or_else(|| invalid("review admission storage overflow"))
}

impl PalwChainStateV2 {
    /// Funding preflight only. No reservation, vote or admission can be derived
    /// from this preview. Native verification repeats all checks at inclusion.
    pub fn minimal_review_funding_room(
        &self,
        checked: &crate::palw_canonical_ccu_v1::VerifiedCanonicalJobWorkV1,
        admission: &MinimalMinerAdmissionV1,
    ) -> io::Result<bool> {
        let claim = checked.source().claim;
        if self.minimal_failed_review(claim)?.is_some() || self.minimal_work_record(claim)?.is_some() {
            return Ok(false);
        }
        let offer = self.minimal_review_original_offer(claim)?.ok_or_else(|| invalid("review funding lost original offer"))?;
        let terms = offer.offer.review.as_ref().ok_or_else(|| invalid("review funding lost terms"))?;
        let snapshot = self
            .minimal_review_candidate_snapshot(terms.candidate_snapshot)?
            .ok_or_else(|| invalid("review funding lost candidates"))?;
        let lease = self.fast_cycle_lease(snapshot.lease)?.ok_or_else(|| invalid("review funding lost lease"))?;
        let parent = *self.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        let now = lease
            .profile
            .origin_ms
            .checked_add(self.selected_rate_clock_ms()?.ok_or(io::ErrorKind::WouldBlock)?)
            .ok_or_else(|| invalid("review funding clock overflow"))?;
        if lease.closed()
            || parent.daa_score > snapshot.original_deadline_daa
            || now.checked_add(snapshot.policy.randomness.certificate_end_ms).is_none_or(|n| n >= snapshot.original_deadline_ms)
            || !active_room(self, snapshot.policy.max_active_reviews)?
            || !self.fast_review_owns_court(offer.id(), claim)?
            || !super::super::minimal_review_fee::claim_room(self, offer.id(), claim)?
        {
            return Ok(false);
        }
        // Fixed-width points and hash stand in only for lengths. Candidates,
        // execution facts and signed bytes have their actual Borsh lengths.
        let work = ReviewRecord {
            lease: snapshot.lease,
            offer: offer.id(),
            snapshot: snapshot.id(),
            frozen_clock_ms: now,
            set: review_set(checked, &snapshot, Hash64::default(), claim, parent, parent),
            facts: admission.facts.clone(),
            miner_signed: admission.signed_statement.clone(),
        };
        can_retain(self, snapshot.lease, &snapshot.policy, work_growth(&work)?)
    }
}
pub fn verify_admission(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    payload: &[u8],
) -> io::Result<VerifiedMinimalUpdateV1> {
    let parent = *state.last_point().ok_or_else(|| invalid("minimal review requires selected parent state"))?;
    if point.block == Hash64::default() || point.blue_score <= parent.blue_score || point.daa_score < parent.daa_score {
        return Err(invalid("minimal review acceptance does not follow selected parent"));
    }
    let update = if payload.starts_with(miner::MINER_ADMISSION_TAG) {
        let profile = params
            .palw_fast_final600_at(point.daa_score)
            .filter(|p| p.review.is_some())
            .ok_or_else(|| invalid("no adopted minimal review profile"))?;
        let admission = MinimalMinerAdmissionV1::decode(
            payload,
            profile.meter.ok_or_else(|| invalid("minimal review has no meter"))?.max_facts_bytes,
        )?;
        let hint = admission.unverified_statement()?;
        if state.minimal_failed_review(hint.claim)?.is_some() || state.minimal_work_record(hint.claim)?.is_some() {
            return Err(invalid("duplicate Original facts admission"));
        }
        let offer =
            state.minimal_review_original_offer(hint.claim)?.ok_or_else(|| invalid("Miner facts have no exact native Job offer"))?;
        let terms = offer.offer.review.as_ref().ok_or_else(|| invalid("legacy Original cannot enter minimal review"))?;
        let snapshot = state
            .minimal_review_candidate_snapshot(terms.candidate_snapshot)?
            .ok_or_else(|| invalid("Miner lost pre-EXEC native candidate snapshot"))?;
        snapshot::check_retained_snapshot(state, &snapshot)?;
        let lease = state.fast_cycle_lease(snapshot.lease)?.ok_or_else(|| invalid("Miner lost original service lease"))?;
        let now = super::super::fast_jobs::inclusion_clock(params, native, state, &lease.profile)?.0;
        let original = state.gc2_original_source(hint.claim)?.ok_or_else(|| invalid("Miner facts precede the natural Original"))?;
        let header = native.get_header(original.original_block).map_err(io::Error::other)?;
        if crate::hashing::header::hash(&header) != original.original_block {
            return Err(invalid("Original header differs from native inclusion"));
        }
        let accepted = PalwBlockContextV2 {
            block: original.original_block,
            daa_score: header.daa_score,
            blue_score: header.blue_score,
            subsidy: 0,
        };
        let checked = state.verify_canonical_job_work(params, hint.claim, &admission.facts)?;
        let statement = miner::verify_miner_work(&admission.signed_statement, &offer.offer.job.owner)?;
        statement.check_node_work(&checked)?;
        let liability = state
            .qf1_miner_ccu_liability(hint.claim)
            .map_err(io::Error::other)?
            .ok_or_else(|| invalid("Miner CCU admission lacks an actual consented liability lot"))?;
        if liability.0 != snapshot.miner_operator || liability.2 != snapshot.miner_bond || liability.1 != snapshot.miner_operator {
            return Err(invalid("Miner CCU statement is not the actual funded owner"));
        }
        if offer.offer.lease != snapshot.lease
            || offer.offer.job.id() != snapshot.job_scope
            || offer.offer.job.class_id != snapshot.model
            || offer.offer.job.gc2.rule != snapshot.execution_contract
            || terms.snapshot_parent != snapshot.parent.block
            || terms.miner_bond != snapshot.miner_bond
            || statement.miner_operator != snapshot.miner_operator
            || statement.result_commitment != statement.claim
            || state.qf1_original_producer(hint.claim, original.original_block) != Some(snapshot.miner_bond)
            || now >= snapshot.original_deadline_ms
            || point.daa_score > snapshot.original_deadline_daa
            || !active_room(state, snapshot.policy.max_active_reviews)?
            || now.checked_add(snapshot.policy.randomness.certificate_end_ms).is_none_or(|n| n >= snapshot.original_deadline_ms)
        {
            return Err(invalid("Miner facts change the frozen Job, native producer, result or finite review capacity"));
        }
        let original_admission =
            digest(b"MISAKA/PALW/MinimalGC2/native-original-admission/v2", &(original, offer.id(), snapshot.id(), statement.id()));
        let set = review_set(&checked, &snapshot, original_admission, statement.result_commitment, accepted, point);
        set.validate()?;
        MinimalUpdate::Work(ReviewRecord {
            lease: snapshot.lease,
            offer: offer.id(),
            snapshot: snapshot.id(),
            frozen_clock_ms: now,
            set,
            facts: admission.facts,
            miner_signed: admission.signed_statement,
        })
    } else if payload.starts_with(APPROVAL_TAG) {
        let (hint, _) = decode_approval(payload)?;
        let work = state.minimal_work_record(hint.claim)?.ok_or_else(|| invalid("replay has no natively frozen candidates"))?;
        validate_work(state, &work)?;
        let a = state
            .minimal_review_allocation(hint.claim, hint.role)?
            .ok_or_else(|| invalid("replay role has no actual funded assignment"))?;
        validate_allocation(state, &work, &a)?;
        if state.minimal_work_fault(hint.claim)?.is_some() || state.minimal_review_signed_approval(hint.claim, hint.role)?.is_some() {
            return Err(invalid("duplicate replay role statement"));
        }
        let c = work
            .set
            .candidates
            .iter()
            .find(|c| Some(c.panel_id) == a.selected())
            .ok_or_else(|| invalid("replay selected actor absent"))?;
        let signed = verify_approval(payload, &c.signing_key)?;
        let checked = state.verify_canonical_job_work(params, hint.claim, &work.facts)?;
        let lease = state.fast_cycle_lease(work.lease)?.ok_or_else(|| invalid("replay service lease absent"))?;
        let now = super::super::fast_jobs::inclusion_clock(params, native, state, &lease.profile)?.0;
        let allocation_record: AllocationRecord =
            read(state.kernel_route.as_ref().ok_or_else(|| invalid("replay state absent"))?, key(ALLOCATION, a.id()))?
                .ok_or_else(|| invalid("replay allocation timing absent"))?;
        if !signed.matches_source(&work.set.source)
            || signed.work != checked.binding()
            || signed.allocation != a.id()
            || signed.panel_id != c.panel_id
            || signed.operator_id != c.operator_id
            || signed.selected_position != a.position
            || signed.verdict != ReplayVerdictV1::Matches
            || point.blue_score <= a.accepted.blue_score
            || now >= work.set.original_deadline_ms
            || point.daa_score > work.set.original_deadline_daa
            || now
                >= allocation_record
                    .allocated_ms
                    .checked_add(work.set.policy.response_timeout_ms)
                    .ok_or_else(|| invalid("role timeout overflows"))?
        {
            return Err(invalid("replay does not approve the exact original CCU before its unchanged role deadline"));
        }
        MinimalUpdate::Replay(ReplayRecord {
            lease: work.lease,
            claim: hint.claim,
            role: hint.role,
            allocation: a.id(),
            signed: payload.to_vec(),
            accepted: point,
            accepted_ms: now,
        })
    } else if payload.starts_with(crate::palw_minimal_review_v1::court::WORK_FAULT_TAG) {
        MinimalUpdate::Fault(fault::verify(params, native, state, point, payload)?)
    } else {
        return Err(invalid("unknown minimal review native carrier"));
    };
    Ok(VerifiedMinimalUpdateV1 { parent: parent.block, update })
}
pub(in crate::palw_state_v2) fn bind(
    b: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    proof: &VerifiedMinimalUpdateV1,
) -> Result<(), PalwStateV2Error> {
    if b.state.last_point().map(|p| p.block) != Some(proof.parent) {
        return Err(INVALID);
    }
    match &proof.update {
        MinimalUpdate::Work(row) => {
            if row.set.frozen_at != *point
                || context_clock(b, point, row.lease)? != row.frozen_clock_ms
                || b.state.minimal_work_record(row.set.source.claim).map_err(|_| INVALID)?.is_some()
                || !active_room(&b.state, row.set.policy.max_active_reviews).map_err(|_| INVALID)?
            {
                return Err(INVALID);
            }
            validate_work(&b.state, row).map_err(|_| INVALID)?;
            write(b, row.lease, key(WORK, row.set.source.claim), Some(row))?;
            super::super::minimal_review_fee::bind_claim(b, row.offer, row.set.source.claim)?;
            write(b, row.lease, key(ACTIVE, row.set.source.claim), Some(&row.lease))?;
        }
        MinimalUpdate::Fault(row) => fault::bind(b, point, row)?,
        MinimalUpdate::Replay(row) => {
            if row.accepted != *point
                || context_clock(b, point, row.lease)? != row.accepted_ms
                || b.state.minimal_work_fault(row.claim).map_err(|_| INVALID)?.is_some()
                || b.state.minimal_review_signed_approval(row.claim, row.role).map_err(|_| INVALID)?.is_some()
                || b.state.minimal_review_allocation(row.claim, row.role).map_err(|_| INVALID)?.map(|a| a.id()) != Some(row.allocation)
            {
                return Err(INVALID);
            }
            write(b, row.lease, role_key(REPLAY, row.claim, row.role), Some(row))?;
        }
    }
    Ok(())
}
/// Uses the accepting parent's authenticated inclusion cursor supplied by the
/// normal carrier. It never samples local time or extends an original deadline.
pub(in crate::palw_state_v2) fn advance(b: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    let ids = b.state.minimal_pending_reviews_after(None, u32::MAX).map_err(|_| INVALID)?;
    for set in ids {
        let work = b.state.minimal_work_record(set.source.claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
        let now = context_clock(b, point, work.lease)?;
        if now >= set.original_deadline_ms
            || point.daa_score > set.original_deadline_daa
            || b.state.minimal_work_fault(set.source.claim).map_err(|_| INVALID)?.is_some()
        {
            // An uncompleted Job grants no Final/credit. Evidence and every
            // already allocated lot remain retained for objective adjudication.
            write::<Hash64>(b, work.lease, key(ACTIVE, set.source.claim), None)?;
            continue;
        }
        for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
            if b.state.minimal_review_signed_approval(set.source.claim, role).map_err(|_| INVALID)?.is_some() {
                continue;
            }
            // Freeze G14's completed actor before applying Gate C's independent
            // permutation. This keeps replacement from changing the other
            // role's exclusion set after that role starts work.
            let excluded = if role == ReviewRoleV1::GateC {
                if b.state.minimal_review_signed_approval(set.source.claim, ReviewRoleV1::G14).map_err(|_| INVALID)?.is_none() {
                    continue;
                }
                let g = b.state.minimal_review_allocation(set.source.claim, ReviewRoleV1::G14).map_err(|_| INVALID)?.ok_or(INVALID)?;
                Some(set.candidates.iter().find(|c| Some(c.panel_id) == g.selected()).ok_or(INVALID)?.control_group)
            } else {
                None
            };
            let Some(randomness) = b.state.minimal_review_randomness(set.source.claim, role, set.id()).map_err(|_| INVALID)? else {
                continue;
            };
            if randomness.accepted.blue_score >= point.blue_score {
                continue;
            }
            let prior = b.state.minimal_review_allocation(set.source.claim, role).map_err(|_| INVALID)?;
            let prior_record = prior
                .as_ref()
                .map(|a| {
                    read::<AllocationRecord>(
                        b.state.kernel_route.as_ref().ok_or_else(|| invalid("missing review route"))?,
                        key(ALLOCATION, a.id()),
                    )
                })
                .transpose()
                .map_err(|_| INVALID)?
                .flatten();
            let Some(position) = scheduled_position(&b.state, &work, role, prior_record.as_ref(), now).map_err(|_| INVALID)? else {
                continue;
            };
            let order = candidate_order(&set, &randomness, excluded).map_err(|_| INVALID)?;
            let Some(selected) = order.get(position as usize) else { continue };
            let candidate = set.candidates.iter().find(|c| c.panel_id == *selected).ok_or(INVALID)?;
            let amount = set.policy.role_liability_sompi[role.index()];
            if !lots::available(b, candidate, amount, point.daa_score)? {
                continue;
            }
            let a = MinimalAllocationV1 {
                version: VERSION,
                claim: set.source.claim,
                original_admission: set.source.original_admission,
                role,
                candidate_set: set.id(),
                randomness,
                ordered_candidates: order,
                position,
                original_deadline_ms: set.original_deadline_ms,
                original_deadline_daa: set.original_deadline_daa,
                accepted: *point,
                liability_lot: lots::next_index(&b.state, candidate.responsibility_source)?,
                responsibility_source: candidate.responsibility_source,
            };
            let previous = prior.as_ref().map(|p| p.id());
            if let Some(prior) = prior {
                check_replacement_scope(&set.policy, &prior, &a).map_err(|_| INVALID)?;
            }
            let row = AllocationRecord { lease: work.lease, allocated_ms: now, previous, allocation: a };
            let mut growth = frame_bytes(&key(ALLOCATION, row.allocation.id()), &row).map_err(|_| INVALID)?;
            if previous.is_none() {
                growth = growth
                    .checked_add(frame_bytes(&role_key(CURRENT, set.source.claim, role), &row.allocation.id()).map_err(|_| INVALID)?)
                    .ok_or(INVALID)?;
            }
            if !can_retain(&b.state, work.lease, &set.policy, growth).map_err(|_| INVALID)? {
                continue;
            }
            lots::reserve(b, &row.allocation, candidate, amount)?;
            write(b, work.lease, key(ALLOCATION, row.allocation.id()), Some(&row))?;
            write(b, work.lease, role_key(CURRENT, set.source.claim, role), Some(&row.allocation.id()))?;
        }
        let signed = [ReviewRoleV1::G14, ReviewRoleV1::GateC].map(|r| b.state.minimal_review_signed_approval(set.source.claim, r));
        let [g, c] = signed;
        if let (Some(g), Some(c)) = (g.map_err(|_| INVALID)?, c.map_err(|_| INVALID)?) {
            let ga = b.state.minimal_review_allocation(set.source.claim, ReviewRoleV1::G14).map_err(|_| INVALID)?.ok_or(INVALID)?;
            let ca = b.state.minimal_review_allocation(set.source.claim, ReviewRoleV1::GateC).map_err(|_| INVALID)?.ok_or(INVALID)?;
            let checked = b.state.verify_retained_canonical_job_work(set.source.claim, &work.facts).map_err(|_| INVALID)?;
            let receipt = calculate_provisional_approval(&set, &[ga, ca], [&g, &c], *point, now, &checked).map_err(|_| INVALID)?;
            let approved = ApprovalRecord { lease: work.lease, receipt, clock_ms: now };
            let growth = frame_bytes(&key(APPROVED, set.source.claim), &approved)
                .map_err(|_| INVALID)?
                .checked_add(frame_bytes(&key(supply::SUPPLY_ACTIVE, set.source.claim), &work.lease).map_err(|_| INVALID)?)
                .ok_or(INVALID)?;
            if !can_retain(&b.state, work.lease, &set.policy, growth).map_err(|_| INVALID)? {
                continue;
            }
            write(b, work.lease, key(APPROVED, set.source.claim), Some(&approved))?;
            write(b, work.lease, key(supply::SUPPLY_ACTIVE, set.source.claim), Some(&work.lease))?;
            write::<Hash64>(b, work.lease, key(ACTIVE, set.source.claim), None)?;
        }
    }
    Ok(())
}

/// Each elapsed unavailable slot advances only within the original frozen
/// permutation. A skipped slot creates neither a duty lot nor actor liability.
pub(super) fn scheduled_position(
    state: &PalwChainStateV2,
    work: &ReviewRecord,
    role: ReviewRoleV1,
    prior: Option<&AllocationRecord>,
    now: u64,
) -> io::Result<Option<u16>> {
    let base = work
        .frozen_clock_ms
        .checked_add(work.set.policy.randomness.certificate_end_ms)
        .ok_or_else(|| invalid("review certificate deadline overflow"))?;
    let (start, position) = if let Some(old) = prior {
        let Some(position) = old.allocation.position.checked_add(1) else { return Ok(None) };
        (
            old.allocated_ms
                .checked_add(work.set.policy.response_timeout_ms)
                .ok_or_else(|| invalid("review response deadline overflow"))?,
            position,
        )
    } else if role == ReviewRoleV1::GateC {
        let Some(route) = &state.kernel_route else { return Ok(None) };
        let Some(g): Option<ReplayRecord> = read(route, role_key(REPLAY, work.set.source.claim, ReviewRoleV1::G14))? else {
            return Ok(None);
        };
        (base.max(g.accepted_ms), 0)
    } else {
        (base, 0)
    };
    bounded_position(start, position, work.set.policy.response_timeout_ms, work.set.policy.max_replacements, now)
}
fn bounded_position(start: u64, position: u16, timeout: u64, maximum: u16, now: u64) -> io::Result<Option<u16>> {
    if now < start {
        return Ok(None);
    }
    let skipped = (now - start).checked_div(timeout).ok_or_else(|| invalid("zero review response timeout"))?;
    let next = u64::from(position).checked_add(skipped).ok_or_else(|| invalid("review replacement position overflow"))?;
    Ok((next <= u64::from(maximum)).then_some(next as u16))
}
#[cfg(test)]
mod scheduling_tests {
    use super::*;
    #[test]
    fn absent_candidates_advance_only_at_original_response_boundaries() {
        assert_eq!(bounded_position(100, 0, 20, 2, 99).unwrap(), None);
        assert_eq!(bounded_position(100, 0, 20, 2, 100).unwrap(), Some(0));
        assert_eq!(bounded_position(100, 0, 20, 2, 119).unwrap(), Some(0));
        assert_eq!(bounded_position(100, 0, 20, 2, 120).unwrap(), Some(1));
        assert_eq!(bounded_position(100, 0, 20, 2, 159).unwrap(), Some(2));
        assert_eq!(bounded_position(100, 0, 20, 2, 160).unwrap(), None);
        assert_eq!(bounded_position(100, 1, 20, 2, 120).unwrap(), Some(2));
        assert_eq!(bounded_position(100, 1, 20, 2, 140).unwrap(), None);
        assert!(bounded_position(100, 0, 0, 2, 100).is_err());
        assert!(bounded_position(0, 1, 1, u16::MAX, u64::MAX).is_err());
    }
}
