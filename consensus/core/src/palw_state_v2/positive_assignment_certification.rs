//! Actual native P fold. Private TransitionBuilder hooks, rooted C/A reads,
//! actual round anchor/global bond pool/shared N queue, literal new attestations.
//! This never calls old S/K/V/PublicCheckCertified or credits issuance/weight.
use super::*;
use super::{positive_assignment_case::NativeAssignedCaseSessionV2, positive_assignment_verifiers::AssignmentVerifierCandidatesV2};
use crate::{
    palw_kernel_route_v1::palw_kernel_bond_id_v1,
    palw_model_eligibility_v1::PalwEligibilityVerifierV1,
    palw_native_resource_v1::{NativeCoverageV1, NativeDemandLeaseV1, TirNativeRequestsV1, reserve_native_pending_requests_v1},
    palw_positive_assignment_certification_v2::{AssignmentGateCDrawEpochsV2, assignment_gate_c_draws_used_v2},
    palw_positive_assignment_material_v2::{AssignmentAdmissionMaterialV2, assignment_custody_bytes_id_v2},
    palw_positive_certification_v2::*,
    palw_positive_check_v2::CheckOutcome,
    palw_positive_court_v2::coordinator::contract::TerminalKindV2,
    palw_positive_rows_v2::PositiveRowsV2,
    palw_security_certification_v1::{
        PalwCertificationNetworkRowV1, certification_network_key_v1, palw_certification_draw_v1, palw_certification_pool_admits_v1,
        palw_certification_seed_v1,
    },
};
use borsh::{BorshDeserialize, BorshSerialize};
use misaka_palw_positive_contract::{
    assignment::{
        AssignmentId,
        open_material::AssignmentOpenPreimageKindV2,
        rows::{AssignmentRow, AssignmentStatusV2},
    },
    certification::*,
    identity::*,
    messages::{ClaimStatus, WitnessStatus},
    native::{NativeRowKey, certification_subject},
    rows::*,
};
fn refuse(why: impl std::fmt::Debug) -> PalwStateV2Error {
    PalwStateV2Error::KernelRouteRefused(format!("Positive P: {why:?}"))
}
fn unavailable(_why: &str) -> PalwStateV2Error {
    PalwStateV2Error::NativeContextUnavailable(crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable)
}
fn bond(point: NativeOutpoint) -> PalwBondKeyV2 {
    PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_bytes(point.transaction.0), point.index))
}
struct OwnedP {
    row: PositiveCertificationRowV2,
    _lease: NativeDemandLeaseV1,
}
// A private, single-use image from the actual insertion. Never serialize
// it or carry it across a rehearsal, transaction or selected-parent change.
pub(super) struct AppendedVote(OwnedP);

fn pool_workspace_bytes(count: u64) -> Result<u64, NativeCoverageV1> {
    let mut q = TirNativeRequestsV1::new();
    q.exact_v1::<PalwEligibilityVerifierV1>(count)?;
    q.vec_v1::<([u8; 64], u64)>(count)?;
    // The shared eligibility draw stably sorts its projected weights. Cover
    // a full row-length scratch buffer while both rosters are live.
    q.exact_v1::<([u8; 64], u64)>(count)?;
    Ok(q.bytes_v1())
}
pub(super) fn positive_certification_workspace_bytes_v2(m: u16, pool: u64) -> Result<u64, PalwStateV2Error> {
    if m == 0 || m > MAX_POSITIVE_DRAW_POSITIONS_V2 {
        return Err(refuse("unsupported actual P draw codec"));
    }
    // The shared N owner counts claims, not positions. Always reserve the
    // adopted75-position envelope per certification, without changing its
    // actual frozen m/k or the old queue's units.
    let positions = u64::from(MAX_POSITIVE_DRAW_POSITIONS_V2);
    let mut q = TirNativeRequestsV1::new();
    q.exact_v1::<NativeRowValue>(8).map_err(PalwStateV2Error::NativeResource)?;
    q.exact_v1::<u8>((8 * MAX_NATIVE_KEY_BYTES * 2) as u64).map_err(PalwStateV2Error::NativeResource)?;
    q.exact_v1::<PositiveCertificationRowV2>(2).map_err(PalwStateV2Error::NativeResource)?;
    q.exact_v1::<PositiveCertificationVoteV2>(2).map_err(PalwStateV2Error::NativeResource)?;
    q.vec_v1::<PositiveCertificationVoteV2>(positions).map_err(PalwStateV2Error::NativeResource)?;
    q.vec_v1::<Digest>(positions).map_err(PalwStateV2Error::NativeResource)?;
    q.vec_v1::<[u8; 64]>(positions).map_err(PalwStateV2Error::NativeResource)?;
    q.add_v1(pool_workspace_bytes(pool).map_err(PalwStateV2Error::NativeResource)?).map_err(PalwStateV2Error::NativeResource)?;
    // Exact fixed Borsh maxima: header/finality/outcome/release4823, drawmeta440,
    // 64 per draw position,8348 per literal signed vote; no encoded/RSS guess.
    let encoded = 4823u64
        .checked_add(1 + 440 + 4 + 4)
        .and_then(|n| positions.checked_mul(64 + 8348).and_then(|x| n.checked_add(x)))
        .ok_or_else(|| refuse("P codec arithmetic"))?;
    q.vec_v1::<u8>(encoded.max(1024)).map_err(PalwStateV2Error::NativeResource)?;
    Ok(q.bytes_v1())
}
fn lease(m: u16, pool: u64) -> Result<NativeDemandLeaseV1, PalwStateV2Error> {
    reserve_p_workspace(positive_certification_workspace_bytes_v2(m, pool)?)
}
pub(super) fn reserve_p_workspace(bytes: u64) -> Result<NativeDemandLeaseV1, PalwStateV2Error> {
    reserve_native_pending_requests_v1(bytes).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(|| {
        PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<PositiveCertificationRowV2>(
            "P memory owner",
            "actual checker is not armed",
        ))
    })
}
fn read(state: &PalwChainStateV2, subject: Digest, pool: u64) -> Result<OwnedP, PalwStateV2Error> {
    let bytes = positive_certification_row_bytes_v2(state, subject)
        .map_err(PalwStateV2Error::NativeResource)?
        .ok_or_else(|| refuse("missing P row"))?;
    read_encoded(subject, bytes, pool)
}
fn read_encoded(subject: Digest, bytes: &[u8], pool: u64) -> Result<OwnedP, PalwStateV2Error> {
    if bytes.len() > MAX_POSITIVE_CERTIFICATION_ROW_BYTES_V2 {
        return Err(refuse("P codec bound"));
    }
    let mut prefix = bytes;
    let fixed = PositiveCertificationFixedV2::deserialize(&mut prefix).map_err(refuse)?;
    fixed.header.validate().map_err(refuse)?;
    let owner = lease(fixed.header.policy.m, pool)?;
    let row = PositiveCertificationRowV2::decode(&positive_subject_key_v2(subject), bytes).map_err(refuse)?;
    owner.materialized_v1();
    Ok(OwnedP { row, _lease: owner })
}
/// Check the whole draw and all votes without allocating an owned P row.
/// Signature and payment authority still come from the assigned Case replay.
pub(super) fn settlement_decision_v2(
    subject: Digest,
    bytes: &[u8],
    debit: AcceptedOrigin,
) -> Result<PositiveCertificationFixedV2, PalwStateV2Error> {
    let fixed = worker_projection_at_debit_v2(&positive_subject_key_v2(subject), bytes, debit).map_err(refuse)?.fixed;
    if fixed.outcome.is_none() {
        return Err(refuse("P decision pending"));
    }
    Ok(fixed)
}

fn write(builder: &mut TransitionBuilder<'_>, row: &PositiveCertificationRowV2) -> Result<(), PalwStateV2Error> {
    row.validate_shape().map_err(refuse)?;
    let bytes = borsh::object_length(row).map_err(refuse)?;
    if bytes > MAX_POSITIVE_CERTIFICATION_ROW_BYTES_V2 {
        return Err(refuse("P encoded bound"));
    }
    builder.write_kernel_row_encoded_v1(136, &positive_subject_key_v2(row.fixed.header.subject), Some(row))
}
fn actual_origin(ctx: &PalwBlockContextV2, origin: AcceptedOrigin) -> Result<(), PalwStateV2Error> {
    if origin.accepting_block.0 != ctx.block.as_bytes()
        || origin.accepted_daa != ctx.daa_score
        || origin.accepted_blue_score != ctx.blue_score
    {
        return Err(refuse("foreign actual event origin"));
    }
    Ok(())
}
fn assignment(state: &PalwChainStateV2, id: AssignmentId) -> Result<AssignmentRow, PalwStateV2Error> {
    match PositiveRowsV2::new(state).read(NativeRowKey::Assignment(id)).map_err(refuse)?.map(|r| r.body) {
        Some(NativeRowBody::Assignment(a)) => Ok(a),
        _ => Err(refuse("actual Assignment missing")),
    }
}
/// Both prospective admission and actual P consumption use the epoch
/// geometry of the existing native N queue, with the frozen P policy.
fn queue_policy(
    builder: &TransitionBuilder<'_>,
    policy: &crate::palw_security_certification_v1::PalwSecurityCertificationPolicyV1,
    now: u64,
) -> Result<(), PalwStateV2Error> {
    let mirror = builder.params.rfc0018_v1().filter(|m| m.gate_c_at(now)).ok_or_else(|| refuse("actual Gate C policy unavailable"))?;
    if mirror.certification.epoch_daa != policy.epoch_daa
        || mirror.certification.draws_per_epoch != policy.draws_per_epoch
        || mirror.certification.m > MAX_POSITIVE_DRAW_POSITIONS_V2
    {
        return Err(refuse("frozen P policy conflicts with actual shared N owner"));
    }
    Ok(())
}

fn shared_network_draws_v2(
    state: &PalwChainStateV2,
    network_key: &(u8, Vec<u8>),
    epoch: u64,
    capacity: u32,
) -> Result<u32, PalwStateV2Error> {
    let route = state.kernel_route_state_v1().ok_or_else(|| unavailable("actual shared N route"))?;
    let network = match route.aux.get(network_key) {
        None => PalwCertificationNetworkRowV1::default(),
        Some(bytes) => borsh::from_slice(bytes).map_err(refuse)?,
    };
    assignment_gate_c_draws_used_v2(&network, epoch, capacity).map_err(refuse)
}

impl TransitionBuilder<'_> {
    pub(super) fn require_new_positive_draw_slot_v2(
        &self,
        policy: &crate::palw_security_certification_v1::PalwSecurityCertificationPolicyV1,
        now: u64,
    ) -> Result<(), PalwStateV2Error> {
        queue_policy(self, policy, now)?;
        let route = self.state.kernel_route_state_v1().ok_or_else(|| unavailable("actual shared N route"))?;
        // N uses the ordinary certification prefix plus a 64-byte ID.
        let _key = reserve_p_workspace((1 + size_of::<[u8; 64]>()) as u64)?;
        let key = (POSITIVE_CERTIFICATION_TABLE_V2, certification_network_key_v1());
        let used = shared_network_draws_v2(&self.state, &key, now / policy.epoch_daa, policy.draws_per_epoch)?;
        let reserved = route.positive_draw_slots_v2(now, policy.draws_per_epoch);
        if u64::from(used) + reserved >= u64::from(policy.draws_per_epoch) {
            return Err(refuse("no unreserved capacity in the actual shared N queue"));
        }
        Ok(())
    }

    /// Check both the original finite calendar and the capacity at the actual
    /// intake prefix. The Open row then holds one slot through Result intake.
    pub(super) fn check_assignment_draw_calendar_v2(
        &self,
        policy: &crate::palw_security_certification_v1::PalwSecurityCertificationPolicyV1,
        intake_daa: u64,
        result_before_daa: u64,
        max_epochs: u64,
    ) -> Result<u64, PalwStateV2Error> {
        let calendar =
            AssignmentGateCDrawEpochsV2::from_result_window(policy, intake_daa, result_before_daa, max_epochs).map_err(refuse)?;
        self.require_new_positive_draw_slot_v2(policy, intake_daa)?;
        Ok(calendar.epoch_count())
    }
}

fn case_live(state: &PalwChainStateV2, h: &PositiveCertificationHeaderV2) -> Result<bool, PalwStateV2Error> {
    let Some(value) = PositiveRowsV2::new(state).read(NativeRowKey::Case(h.case)).map_err(refuse)? else {
        return Err(unavailable("actual P Case unavailable; missing is not withdrawn"));
    };
    let NativeRowBody::Case(case) = value.body else {
        return Err(refuse("wrong native Case row"));
    };
    positive_certification_case_live_v2(h, &case).map_err(refuse)
}
/// Resolve a source requester against the draw rooted in this event's own
/// pre-state. The original cohort bounds the scan; a later vote is irrelevant.
pub(super) fn resolve_drawn_source_key_v2(
    state: &PalwChainStateV2,
    assignment: &AssignmentRow,
    result: &misaka_palw_positive_contract::messages::MinerResultCommit,
    material: &AssignmentAdmissionMaterialV2,
    origin: AcceptedOrigin,
    requester: PrincipalId,
    roster: super::positive_assignment_verifiers::AssignmentVerifierCandidatesV2<'_>,
    remaining_work: &mut u64,
) -> Result<[u8; PUBKEY_BYTES], PalwStateV2Error> {
    let subject = certification_subject(result);
    let bytes = positive_certification_row_bytes_v2(state, subject)
        .map_err(PalwStateV2Error::NativeResource)?
        .ok_or_else(|| refuse("missing source requester P row"))?;
    let schedule = &material.native_preimages.source_policy.work;
    let positions = u64::from(MAX_POSITIVE_DRAW_POSITIONS_V2);
    let scan = schedule.court_body_work(bytes.len() as u64).map_err(refuse)?;
    let votes = schedule.court_operation_work(positions, positions, 0, 0).map_err(refuse)?;
    let cost = scan.checked_mul(3).and_then(|n| n.checked_add(votes)).ok_or_else(|| refuse("source requester P work overflow"))?;
    *remaining_work = remaining_work.checked_sub(cost).ok_or_else(|| refuse("source requester P work cap"))?;
    let owned = read_encoded(subject, bytes, 0)?;
    let header = &owned.row.fixed.header;
    let draw = owned.row.draw.as_ref().ok_or_else(|| refuse("source requester has no actual P draw"))?;
    if header.assignment != assignment.id()
        || header.case != result.case_id()
        || header.result != result.id()
        || header.claim != result.claim_id()
        || header.scope != result.scope
        || header.policy != material.certification_policy
        || owned.row.fixed.outcome.is_some()
        || draw.meta.origin.daa > origin.accepted_daa
        || draw.meta.origin.blue_score > origin.accepted_blue_score
        || origin.accepted_daa > draw.meta.deadline_daa
    {
        return Err(refuse("source requester differs from the actual active P draw"));
    }
    let members =
        roster.keys().filter(|key| draw.positions.contains(&Digest(palw_kernel_bond_id_v1(key)))).filter_map(|key| state.bond(&key));
    drawn_requester_v2(members, requester)
}

/// Both the execution prefix and the retained projection intersect the
/// original cohort with physical seats. No vote is required to request data.
pub(super) fn drawn_requester_v2<'a>(
    members: impl Iterator<Item = &'a PalwBondStateV2>,
    requester: PrincipalId,
) -> Result<[u8; PUBKEY_BYTES], PalwStateV2Error> {
    let mut found = None;
    for bond in members {
        let Ok(key) = <&[u8; PUBKEY_BYTES]>::try_from(bond.pubkey.as_slice()) else {
            continue;
        };
        if principal(key) == requester {
            if found.is_some_and(|prior| prior != *key) {
                return Err(refuse("ambiguous drawn source requester"));
            }
            found = Some(*key);
        }
    }
    found.ok_or_else(|| refuse("source requester is not a drawn verifier"))
}

pub(super) fn live_verifiers<'a>(
    state: &'a PalwChainStateV2,
    policy: &'a crate::palw_security_certification_v1::PalwSecurityCertificationPolicyV1,
    commit_daa: u64,
    worker_operator: Digest,
    keys: impl Iterator<Item = PalwBondKeyV2> + 'a,
) -> impl Iterator<Item = PalwEligibilityVerifierV1> + 'a {
    keys.filter_map(move |key| {
        let bond = state.bonds.get(&key)?;
        let operator = bond.operator_id.as_bytes();
        palw_certification_pool_admits_v1(
            policy,
            commit_daa,
            &worker_operator.0,
            matches!(bond.status, PalwBondStatusV2::Active),
            bond.registered_daa,
            bond.collateral,
            &operator,
        )
        .then(|| PalwEligibilityVerifierV1 { bond: palw_kernel_bond_id_v1(&key), operator, stake: bond.collateral })
    })
}
impl TransitionBuilder<'_> {
    /// Call INSIDE the C install checkpoint, after exact aux151 Result/Case/Use
    /// and actual fresh C funds/reservation admission. Original C is the commit.
    pub(super) fn begin_positive_certification_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        id: AssignmentId,
        material: &AssignmentAdmissionMaterialV2,
        installed: &crate::palw_positive_rows_v2::PositiveRowBundleV2,
    ) -> Result<(), PalwStateV2Error> {
        let a = assignment(&self.state, id)?;
        material.check_row(&a).map_err(refuse)?;
        let AssignmentStatusV2::Consumed { case, result } = a.status else {
            return Err(refuse("unconsumed Assignment has no P subject"));
        };
        // This is still the op9 checkpoint. Read back all four actual
        // rows, including the live legs, before committing the draw slot.
        let bundle = PositiveRowsV2::new(&self.state).installed_bundle(installed).map_err(refuse)?;
        if bundle.case.case != case || bundle.result.result.id() != result {
            return Err(refuse("C/Result binding"));
        }
        actual_origin(ctx, bundle.result.origin)?;
        let worker = self.state.bonds.get(&bond(a.bundle.terms.worker)).ok_or_else(|| refuse("actual worker bond missing"))?;
        if worker.pubkey.as_slice() != a.worker_key.as_slice() {
            return Err(refuse("worker key changed"));
        }
        let subject = certification_subject(&bundle.result.result);
        if positive_certification_row_bytes_v2(&self.state, subject).map_err(PalwStateV2Error::NativeResource)?.is_some() {
            return Err(refuse("P begin is once only, never resets its clock"));
        }
        let h = PositiveCertificationHeaderV2 {
            version: 2,
            revision: 1,
            assignment: id,
            subject,
            claim: bundle.result.result.claim_id(),
            result,
            case,
            scope: bundle.result.result.scope,
            policy: material.certification_policy,
            policy_id: positive_certification_policy_id_v2(&material.certification_policy),
            commit_origin: bundle.result.origin,
            committed_span: self.state.round_seed_anchor.as_ref().map(|a| a.span),
            worker: a.bundle.terms.worker,
            worker_operator: Digest(worker.operator_id.as_bytes()),
            worker_key: a.worker_key,
            worker_gain: a.bundle.terms.worker_reward,
            liability: bundle.case.liability,
        };
        h.validate().map_err(refuse)?;
        // The same Case-install checkpoint already changed A to Consumed.
        // Replacing that slot with the new undrawn P cannot book a second one.
        self.require_new_positive_draw_slot_v2(&h.policy, ctx.daa_score)?;
        let _owner = lease(h.policy.m, 0)?;
        write(
            self,
            &PositiveCertificationRowV2 {
                fixed: PositiveCertificationFixedV2 { header: h, finality: None, outcome: None, liability_release: None },
                draw: None,
                votes: Vec::new(),
            },
        )
    }
    pub(in crate::palw_state_v2) fn draw_from_committed_positive_case_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        subject: Digest,
        backing: &NativeCommittedAssignedCaseV2,
    ) -> Result<(), PalwStateV2Error> {
        let owned = read(&self.state, subject, 0)?;
        let row = &owned.row;
        let h = &row.fixed.header;
        if row.fixed.outcome.is_some() || row.draw.is_some() || !case_live(&self.state, h)? {
            return Ok(());
        }
        if h.assignment != backing.assignment().id() || h.case != backing.pin().case || h.result != backing.pin().result {
            return Err(refuse("draw archive differs from the committed subject"));
        }
        let earliest = h.committed_span.unwrap_or(0).checked_add(h.policy.anchor_delay_spans.max(1));
        if self.state.round_seed_anchor.is_none_or(|a| earliest.is_none_or(|s| a.span < s))
            || queue_policy(self, &h.policy, ctx.daa_score).is_err()
        {
            return Ok(());
        }
        let network_key = (POSITIVE_CERTIFICATION_TABLE_V2, certification_network_key_v1());
        let epoch = ctx.daa_score / h.policy.epoch_daa;
        if shared_network_draws_v2(&self.state, &network_key, epoch, h.policy.draws_per_epoch)? >= h.policy.draws_per_epoch {
            return Ok(());
        }
        drop(owned);
        let roster = super::positive_assignment_case::original_verifier_roster_bytes_v2(backing)?;
        self.draw_positive_certification_v2(ctx, subject, backing.material(), roster)
    }

    /// Draw with the actual later seed and live global bond state. The
    /// original reservation preimage bounds which keys need to be looked up.
    fn draw_positive_certification_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        subject: Digest,
        material: &AssignmentAdmissionMaterialV2,
        reservation_preimage: &[u8],
    ) -> Result<(), PalwStateV2Error> {
        let origin = PositiveCertificationDrawOriginV2 {
            block: NativeHash64(ctx.block.as_bytes()),
            daa: ctx.daa_score,
            blue_score: ctx.blue_score,
        };
        let mut owned = read(&self.state, subject, 0)?;
        let row = &mut owned.row;
        if row.fixed.outcome.is_some() || row.draw.is_some() {
            return Err(refuse("P draw already fixed"));
        }
        let h = &row.fixed.header;
        queue_policy(self, &h.policy, ctx.daa_score)?;
        let last = h.commit_origin.accepted_daa.checked_add(h.policy.certify_by_daa).ok_or_else(|| refuse("draw clock overflow"))?;
        if ctx.daa_score > last {
            return Err(refuse("P draw deadline elapsed"));
        }
        let anchor = self.state.round_seed_anchor.ok_or_else(|| refuse("actual later execution seed unavailable"))?;
        let earliest = h
            .committed_span
            .unwrap_or(0)
            .checked_add(h.policy.anchor_delay_spans.max(1))
            .ok_or_else(|| refuse("seed span overflow"))?;
        if anchor.span < earliest {
            return Err(refuse("seed existed too early"));
        }
        let network_key = (POSITIVE_CERTIFICATION_TABLE_V2, certification_network_key_v1());
        let epoch = ctx.daa_score / h.policy.epoch_daa;
        let draws = shared_network_draws_v2(&self.state, &network_key, epoch, h.policy.draws_per_epoch)?;
        let route = self.state.kernel_route_state_v1().ok_or_else(|| unavailable("actual shared N route"))?;
        let reserved = route.positive_draw_slots_v2(ctx.daa_score, h.policy.draws_per_epoch);
        if !route.owns_undrawn_p_slot_v2(last, Hash64::from_bytes(subject.0))
            || u64::from(draws) + reserved > u64::from(h.policy.draws_per_epoch)
        {
            return Err(refuse("P draw requires its protected shared N slot"));
        }
        let network = PalwCertificationNetworkRowV1 { epoch, draws: draws + 1 };
        let a = assignment(&self.state, h.assignment)?;
        material.check_row(&a).map_err(refuse)?;
        if a.status != (AssignmentStatusV2::Consumed { case: h.case, result: h.result }) || material.certification_policy != h.policy {
            return Err(refuse("P draw differs from the original Assignment and Case"));
        }
        if reservation_preimage.len() as u64 > material.money.usage.retained_bytes.min(material.money.usage.replay_bytes)
            || assignment_custody_bytes_id_v2(reservation_preimage)
                != material.custody.preimage_bytes[AssignmentOpenPreimageKindV2::ReservationCustody as usize]
        {
            return Err(unavailable("original P reservation preimage unavailable or corrupted"));
        }
        let candidates = AssignmentVerifierCandidatesV2::decode(reservation_preimage)
            .map_err(|_| unavailable("invalid retained verifier candidates"))?;
        let keys = candidates.keys();
        let count = keys.len();
        let pool_lease = reserve_p_workspace(pool_workspace_bytes(count as u64).map_err(PalwStateV2Error::NativeResource)?)?;
        let mut pool = Vec::new();
        let allocation = || {
            PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<PalwEligibilityVerifierV1>(
                "P eligible roster",
                "allocation did not fit the leased capacity",
            ))
        };
        pool.try_reserve_exact(count).map_err(|_| allocation())?;
        if pool.capacity() > count {
            return Err(allocation());
        }
        pool_lease.materialized_v1();
        pool.extend(live_verifiers(&self.state, &h.policy, h.commit_origin.accepted_daa, h.worker_operator, keys));
        pool.sort_unstable_by_key(|member| member.bond);
        struct Roster<'a>(&'a [PalwEligibilityVerifierV1]);
        impl BorshSerialize for Roster<'_> {
            fn serialize<W: std::io::Write>(&self, w: &mut W) -> std::io::Result<()> {
                (2u16, 1u16, self.0.len() as u64).serialize(w)?;
                for p in self.0 {
                    (p.bond, p.operator, p.stake).serialize(w)?;
                }
                Ok(())
            }
        }
        let roster = p_hash(b"misaka/positive/certification-roster/v2/r1", &Roster(&pool));
        let roster_stake =
            pool.iter().try_fold(0u128, |n, p| n.checked_add(u128::from(p.stake))).ok_or_else(|| refuse("roster stake overflow"))?;
        let seed = Digest(palw_certification_seed_v1(&subject.0, anchor.span, &anchor.execution_key.as_bytes()));
        let positions = if pool.is_empty() {
            Vec::new()
        } else {
            palw_certification_draw_v1(&seed.0, &subject.0, &pool, h.policy.m)
                .ok_or_else(|| refuse("actual nonempty pool draw failed"))?
                .into_iter()
                .map(Digest)
                .collect()
        };
        let mut draw = PositiveCertificationDrawV2 {
            meta: PositiveCertificationDrawMetaV2 {
                roster,
                roster_count: pool.len() as u64,
                roster_stake,
                seed,
                anchor_span: anchor.span,
                anchor_block: NativeHash64(anchor.block.as_bytes()),
                execution_key: NativeHash64(anchor.execution_key.as_bytes()),
                origin,
                deadline_daa: ctx.daa_score.checked_add(h.policy.attest_window_daa).ok_or_else(|| refuse("attest clock overflow"))?,
                id: Digest([0; 64]),
            },
            positions,
        };
        draw.meta.id = draw.expected_id(h);
        if draw.positions.is_empty() {
            row.fixed.outcome = Some((PositiveCertificationOutcomeV2::NoPopulation, ctx.daa_score));
        }
        row.draw = Some(draw);
        let checkpoint = self.try_checkpoint()?;
        let result = (|| {
            write(self, row)?;
            self.write_kernel_row_encoded_v1(network_key.0, &network_key.1, Some(&network))
        })();
        if result.is_err() {
            self.restore(checkpoint)
        }
        result
    }
    /// New op7 only. A positive vote additionally requires the concrete fresh
    /// native replay/closed-topology session before installing real collateral.
    pub(super) fn attest_positive_certification_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        signer: &PalwBondKeyV2,
        statement: &PositiveCourtAttestationV2,
        signature: &[u8; SIGNATURE_BYTES],
        origin: AcceptedOrigin,
        session: &NativeAssignedCaseSessionV2,
    ) -> Result<AppendedVote, PalwStateV2Error> {
        actual_origin(ctx, origin)?;
        let mut owned = read(&self.state, statement.subject, 0)?;
        let row = &mut owned.row;
        check_session(&self.state, ctx, row, session)?;
        let fact = session.checked_terminal().ok_or_else(|| refuse("native checked Court terminal missing"))?;
        let finish = session.positive_final_origin().ok_or_else(|| refuse("actual Finish origin missing"))?;
        let finality = PositiveCertificationFinalV2 { origin: finish, witness: fact.witness(), material: session.court_material() };
        if row.fixed.finality.is_some_and(|old| old != finality) {
            return Err(refuse("P Final/material cannot be rebound"));
        }
        row.fixed.finality = Some(finality);
        let h = &row.fixed.header;
        if row.fixed.outcome.is_some() {
            return Err(refuse("P already decided"));
        }
        let draw = row.draw.as_ref().ok_or_else(|| refuse("P not drawn"))?;
        if ctx.daa_score > draw.meta.deadline_daa {
            return Err(refuse("P attestation deadline elapsed"));
        }
        let verifier = Digest(palw_kernel_bond_id_v1(signer));
        if !draw.positions.contains(&verifier) || row.votes.iter().any(|v| v.statement.verifier_bond == verifier) {
            return Err(refuse("not drawn or duplicate bond vote"));
        }
        let record = self.state.bonds.get(signer).ok_or(PalwStateV2Error::MissingBond(*signer))?;
        if !palw_certification_pool_admits_v1(
            &h.policy,
            h.commit_origin.accepted_daa,
            &h.worker_operator.0,
            matches!(record.status, PalwBondStatusV2::Active),
            record.registered_daa,
            record.collateral,
            &record.operator_id.as_bytes(),
        ) {
            return Err(refuse("actual verifier eligibility changed"));
        }
        let key: &[u8; PUBKEY_BYTES] = record.pubkey.as_slice().try_into().map_err(refuse)?;
        // check_session bound the current header, worker and original
        // signed Result, and authenticated every prior physical vote.
        statement
            .authenticate(
                session.result(),
                &PositiveAttestationExpectationsV2 {
                    scope: h.scope,
                    policy: h.policy_id,
                    draw_anchor: draw.meta.id,
                    witness: finality.witness,
                    verifier_bond: verifier,
                    verifier: principal(key),
                    checked_material: finality.material.digest,
                },
                key,
                signature,
            )
            .map_err(refuse)?;
        let liability_amount = if statement.verdict == PositiveCourtVerdictV2::PositiveChecked {
            let amount = crate::palw_g14_lane_closure_v1::palw_kernel_signer_lock_amount_v1(h.worker_gain, h.policy.k as u8);
            let free = u128::from(record.collateral)
                .checked_sub(self.committed_at(signer, ctx.daa_score)?)
                .ok_or_else(|| refuse("verifier already overcommitted"))?;
            if u128::from(amount) > free {
                return Err(refuse("verifier cannot back P liability"));
            }
            amount
        } else {
            0
        };
        let vote = PositiveCertificationVoteV2 {
            bond: NativeOutpoint { transaction: NativeHash64(signer.0.transaction_id.as_bytes()), index: signer.0.index },
            key: *key,
            statement: *statement,
            signature: *signature,
            origin,
            liability_amount,
        };
        row.votes.push(vote);
        if let Some(outcome) = positive_certification_failure_v2(row, ctx.daa_score, true) {
            row.fixed.outcome = Some((outcome, ctx.daa_score));
        }
        let checkpoint = self.try_checkpoint()?;
        let result = write(self, row).and_then(|()| self.note_kernel_bond(signer).map(|_| ()));
        if result.is_err() {
            self.restore(checkpoint)
        }
        result?;
        Ok(AppendedVote(owned))
    }
    /// Compare the installed bytes under the insertion lease. All its previous
    /// votes and the new statement have just been authenticated. Require
    /// literal equality before sharing that work with the new live session.
    pub(super) fn advance_appended_certification_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        session: &NativeAssignedCaseSessionV2,
        appended: AppendedVote,
    ) -> Result<(), PalwStateV2Error> {
        let mut owned = appended.0;
        let row = &mut owned.row;
        let bytes = positive_certification_row_bytes_v2(&self.state, certification_subject(session.result()))
            .map_err(PalwStateV2Error::NativeResource)?
            .ok_or_else(|| unavailable("installed P vote missing"))?;
        if !crate::palw_positive_funding_relay_v2::canonical_equal(row, bytes) {
            return Err(refuse("P vote, draw or liability changed during insertion"));
        }
        let case = check_bound_terminal(&self.state, ctx, row, session)?;
        self.advance_checked_certification_v2(ctx, session, row, case)
    }

    /// The actual Finish receipt and checked terminal come from a fresh concrete
    /// native session. Saved Passed/Matched, DTO flags and local replay cannot
    /// call this hook. It can pin Final before sufficient P votes exist.
    pub(super) fn advance_positive_certification_session_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        session: &NativeAssignedCaseSessionV2,
    ) -> Result<(), PalwStateV2Error> {
        let subject = certification_subject(session.result());
        let mut owned = read(&self.state, subject, 0)?;
        let row = &mut owned.row;
        let case = check_session(&self.state, ctx, row, session)?;
        self.advance_checked_certification_v2(ctx, session, row, case)
    }

    fn advance_checked_certification_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        session: &NativeAssignedCaseSessionV2,
        row: &mut PositiveCertificationRowV2,
        case: CaseRow,
    ) -> Result<(), PalwStateV2Error> {
        let fact = session.checked_terminal().ok_or_else(|| refuse("native checked Court terminal missing"))?;
        let origin = session.positive_final_origin().ok_or_else(|| refuse("actual Finish origin missing"))?;
        let finality = PositiveCertificationFinalV2 { origin, witness: fact.witness(), material: session.court_material() };
        if row.fixed.finality.is_some_and(|old| old != finality) {
            return Err(refuse("P Final/material cannot be rebound"));
        }
        row.fixed.finality = Some(finality);
        if row.fixed.outcome.is_none()
            && row.positive_positions() >= u32::from(row.fixed.header.policy.k)
            && !(row.fixed.header.policy.veto > 0 && row.negative_positions() >= u32::from(row.fixed.header.policy.veto))
        {
            let prosecution = origin
                .accepted_daa
                .checked_add(row.fixed.header.policy.prosecution_window_daa)
                .ok_or_else(|| refuse("Final prosecution overflow"))?;
            if ctx.daa_score >= prosecution && ctx.daa_score >= case.maturity_daa {
                row.fixed.outcome = Some((PositiveCertificationOutcomeV2::Certified, ctx.daa_score));
            }
        }
        write(self, row)
    }
    /// Apply the actual Case termination and withdraw its exact certification
    /// in one checkpoint. Collateral and previous accepted votes remain rooted.
    pub(super) fn write_terminal_assigned_case_and_withdraw_v2(
        &mut self,
        key: &[u8],
        value: &NativeRowValue,
        case: &CaseRow,
    ) -> Result<(), PalwStateV2Error> {
        let _result_workspace = reserve_p_workspace((size_of::<NativeRowValue>() + 2 * MAX_NATIVE_KEY_BYTES) as u64)?;
        let stored = PositiveRowsV2::new(&self.state).read(NativeRowKey::Result(case.result)).map_err(refuse)?;
        let Some(NativeRowBody::Result(result)) = stored.map(|row| row.body) else {
            return Err(unavailable("terminal assigned Case has no original Result"));
        };
        let subject = certification_subject(&result.result);
        let mut owned = read(&self.state, subject, 0)?;
        let row = &mut owned.row;
        check_positive_certification_result_links_v2(&row.fixed.header, &result, case).map_err(refuse)?;
        let at = case.last_event.accepted_daa;
        if at < row.fixed.header.commit_origin.accepted_daa || row.fixed.outcome.is_some_and(|(_, decided)| at < decided) {
            return Err(refuse("Case termination precedes rooted P history"));
        }
        let checkpoint = self.try_checkpoint()?;
        let update = (|| {
            self.write_kernel_row_encoded_v1(misaka_palw_positive_contract::native::KERNEL_AUX_TABLE, key, Some(value))?;
            let change = positive_certification_failure_v2(row, at, false);
            if let Some(outcome) = change {
                row.fixed.outcome = Some((outcome, at));
            }
            row.fixed.check_case_withdrawal_v2(case).map_err(refuse)?;
            row.fixed.check_case_release_v2(case).map_err(refuse)?;
            if change.is_some() {
                write(self, row)?;
            }
            Ok(())
        })();
        if update.is_err() {
            self.restore(checkpoint);
        }
        update
    }

    /// Draw expiry, insufficient votes and veto are decided from rooted P
    /// and Case rows. A k-positive subject still needs its native session.
    pub(super) fn decide_due_positive_certification_failures_v2(&mut self, ctx: &PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
        while let Some(subject) =
            self.state.kernel_route.as_ref().and_then(|route| route.due_positive_certification_subjects_v2(ctx.daa_score).next())
        {
            // The canonical P write removes this subject from the index.
            self.fail_positive_certification_v2(ctx, Digest(subject.as_bytes()))?;
        }
        Ok(())
    }

    /// Failure decisions require no fake complete Session. Never converts
    /// k-positive pending-fraud/unknown-Final into NotCertified after a TTL.
    pub(super) fn fail_positive_certification_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        subject: Digest,
    ) -> Result<(), PalwStateV2Error> {
        let mut owned = read(&self.state, subject, 0)?;
        let row = &mut owned.row;
        let live = case_live(&self.state, &row.fixed.header)?;
        if !live {
            return Err(refuse("P withdrawal requires the original Case transition"));
        }
        let failure = positive_certification_failure_v2(row, ctx.daa_score, live)
            .ok_or_else(|| refuse("no P failure transition at this clock"))?;
        row.fixed.outcome = Some((failure, ctx.daa_score));
        write(self, row)
    }
}
#[derive(Default)]
pub(super) struct PositiveCertificationSweepReportV2 {
    pub draws: u64,
    pub failures: u64,
    pub deferred_queue_or_seed: u64,
    pub waiting_native_session: u64,
}
impl TransitionBuilder<'_> {
    /// Draw protected Cases whose original archive is still at the selected parent.
    pub(super) fn draw_due_positive_cases_v2(
        &mut self,
        parent: &PalwChainStateV2,
        ctx: &PalwBlockContextV2,
        input: &mut PositiveCaseReplayInputV2<'_>,
    ) -> Result<(), PalwStateV2Error> {
        let Some(route) = parent.kernel_route_state_v1() else { return Ok(()) };
        if route.undrawn_positive_certification_subjects_v2(ctx.daa_score).take(input.live_case_cap.saturating_add(1)).count()
            > input.live_case_cap
        {
            return Err(refuse("undrawn Positive Cases exceed native live capacity"));
        }
        let mut parent_root = None;
        let histories = &self.extras.positive_decision_histories;
        let mut prepared = histories.iter();
        for subject in route.undrawn_positive_certification_subjects_v2(ctx.daa_score) {
            let subject = Digest(subject.as_bytes());
            let Some((case, result)) =
                crate::palw_positive_certification_v2::undrawn_positive_certification_case_v2(&self.state, subject)?
            else {
                continue;
            };
            let loaded;
            let backing = if histories.is_empty() {
                // A direct replay owner that did not preload any decisions
                // still owes the same original archive, exactly once.
                loaded = (input.load)(case, result)?;
                let NativeAssignedCaseBackingV2::Committed(b) = &loaded else {
                    return Err(unavailable("missing original Case for protected draw"));
                };
                b
            } else {
                prepared.find(|item| item.0.pin().case == case).ok_or_else(|| unavailable("missing selected draw archive"))?.0.as_ref()
            };
            if backing.parent() != input.selected_parent
                || backing.parent_state_root() != *parent_root.get_or_insert_with(|| parent.state_root())
                || backing.pin().case != case
                || backing.pin().result != result
            {
                return Err(refuse("protected draw archive differs from the selected parent Case"));
            }
            self.draw_from_committed_positive_case_v2(ctx, subject, backing)?;
        }
        Ok(())
    }

    /// Run after the legacy sweep so both use the SAME actual N claim-unit
    /// owner. A full queue/missinglaterseed defers; after certify_by the original
    /// frozen clock expires. No fallback policy or synthetic seed is supplied.
    pub(super) fn sweep_positive_certification_v2<'a>(
        &mut self,
        ctx: &PalwBlockContextV2,
        mut original_reservation: impl FnMut(AssignmentId) -> Result<(&'a AssignmentAdmissionMaterialV2, &'a [u8]), PalwStateV2Error>,
    ) -> Result<PositiveCertificationSweepReportV2, PalwStateV2Error> {
        let count = self.state.kernel_route.as_ref().map_or(0, |route| {
            route.aux.range((136, Vec::new())..(137, Vec::new())).filter(|((_, key), _)| key.first() == Some(&b'P')).count()
        });
        // Existing chains with no P rows perform no P allocation and do not
        // require a resource owner merely to preserve their legacy sweep.
        if count == 0 {
            return Ok(PositiveCertificationSweepReportV2::default());
        }
        let mut q = TirNativeRequestsV1::new();
        q.vec_v1::<Digest>(count as u64).map_err(PalwStateV2Error::NativeResource)?;
        let keys_owner =
            reserve_native_pending_requests_v1(q.bytes_v1()).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(|| {
                PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<Vec<Digest>>(
                    "P sweep keys",
                    "actual checker not armed",
                ))
            })?;
        let mut subjects = Vec::new();
        subjects.try_reserve_exact(count).map_err(|_| {
            PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<Vec<Digest>>("P sweep keys", "allocator refusal"))
        })?;
        if subjects.capacity() > count {
            return Err(PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<Vec<Digest>>(
                "P sweep keys",
                "capacity exceeds quote",
            )));
        }
        keys_owner.materialized_v1();
        if let Some(route) = self.state.kernel_route.as_ref() {
            for ((_, key), _) in route.aux.range((136, Vec::new())..(137, Vec::new())) {
                if key.first() != Some(&b'P') {
                    continue;
                }
                if key.len() != 65 {
                    return Err(refuse("malformed P key"));
                }
                subjects.push(Digest(key[1..].try_into().map_err(refuse)?));
            }
        }
        let mut report = PositiveCertificationSweepReportV2::default();
        for subject in subjects {
            let owned = read(&self.state, subject, 0)?;
            let row = &owned.row;
            if positive_certification_failure_v2(row, ctx.daa_score, case_live(&self.state, &row.fixed.header)?).is_some() {
                drop(owned);
                self.fail_positive_certification_v2(ctx, subject)?;
                report.failures += 1;
                continue;
            }
            if row.fixed.outcome.is_some() {
                continue;
            }
            if row.draw.is_some() {
                report.waiting_native_session += 1;
                continue;
            }
            let h = &row.fixed.header;
            let earliest = h.committed_span.unwrap_or(0).checked_add(h.policy.anchor_delay_spans.max(1));
            let later = self.state.round_seed_anchor.is_some_and(|a| earliest.is_some_and(|s| a.span >= s));
            let policy_ok = queue_policy(self, &h.policy, ctx.daa_score).is_ok();
            if !later || !policy_ok {
                report.deferred_queue_or_seed += 1;
                continue;
            }
            let network_key = (POSITIVE_CERTIFICATION_TABLE_V2, certification_network_key_v1());
            let epoch = ctx.daa_score / h.policy.epoch_daa;
            let draws = shared_network_draws_v2(&self.state, &network_key, epoch, h.policy.draws_per_epoch)?;
            if draws == h.policy.draws_per_epoch {
                report.deferred_queue_or_seed += 1;
                continue;
            }
            let (material, reservation_preimage) = original_reservation(h.assignment)?;
            drop(owned);
            self.draw_positive_certification_v2(ctx, subject, material, reservation_preimage)?;
            report.draws += 1;
        }
        Ok(report)
    }
    /// Release only the P attestors' computation-liability slice after an actual
    /// fully replayed closed native boundary. This does not release source/join
    /// capital or service dues. A Refuted/Revoked claim needs a separate actual
    /// native deterministic charge owner; it NEVER falls through to release.
    pub(super) fn release_positive_certification_liability_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        session: &NativeAssignedCaseSessionV2,
    ) -> Result<(), PalwStateV2Error> {
        let closed = session.pending_fraud_bound();
        if closed.has_pending() || ctx.daa_score <= closed.latest_decision_daa() {
            return Err(refuse("actual P liability/fraud boundary remains live"));
        }
        let subject = certification_subject(session.result());
        let mut owned = read(&self.state, subject, 0)?;
        let row = &mut owned.row;
        // Only PositiveChecked votes can incur this reservation. They
        // require the exact current PositivePassed session, even when the
        // P outcome itself is negative. Replays verify all signed votes.
        let case = check_session(&self.state, ctx, row, session)?;
        let finish = session.court_material();
        let expected = PositiveCertificationFinalV2 {
            origin: finish.origin,
            witness: session.checked_terminal().ok_or_else(|| refuse("missing P Finish"))?.witness(),
            material: finish,
        };
        if row.fixed.finality != Some(expected)
            || row.fixed.liability_release.is_some()
            || !row.votes.iter().any(|v| v.liability_amount > 0)
            || ctx.daa_score < case.maturity_daa
            || row.fixed.liability_due_at_v2().is_none_or(|at| ctx.daa_score < at)
        {
            return Err(refuse("no due P liability for this exact Finish"));
        }
        let decision = row.fixed.outcome.ok_or_else(|| refuse("P decision missing"))?;
        if decision.0 == PositiveCertificationOutcomeV2::Certified {
            if decision.1 < case.maturity_daa
                || decision.1 < closed.latest_decision_daa()
                || (row.fixed.header.policy.veto > 0 && row.negative_positions() >= u32::from(row.fixed.header.policy.veto))
            {
                return Err(refuse("inconsistent positive decision at liability release"));
            }
        } else {
            recheck_failed_p_v2(row, case.status, finish, ctx.daa_score)?;
            row.fixed.outcome = Some(decision);
        }
        row.fixed.liability_release = Some(PositiveCertificationLiabilityReleaseV2 {
            point: PositiveCertificationDrawOriginV2 {
                block: NativeHash64(ctx.block.as_bytes()),
                daa: ctx.daa_score,
                blue_score: ctx.blue_score,
            },
            closed_material: session.court_material(),
            latest_decision_daa: closed.latest_decision_daa(),
        });
        write(self, row)
    }
}

fn bound_session_case(
    state: &PalwChainStateV2,
    ctx: &PalwBlockContextV2,
    row: &PositiveCertificationRowV2,
    session: &NativeAssignedCaseSessionV2,
) -> Result<CaseRow, PalwStateV2Error> {
    let (assignment, bundle) = session.ensure_current(state, ctx)?;
    if session.assignment() != row.fixed.header.assignment {
        return Err(refuse("P Assignment differs from the native checked session"));
    }
    check_assigned_certification_links_v2(&row.fixed, &bundle.result, &bundle.case, &assignment, session.certification_policy())
        .map_err(refuse)?;
    Ok(bundle.case)
}

fn check_session(
    state: &PalwChainStateV2,
    ctx: &PalwBlockContextV2,
    row: &PositiveCertificationRowV2,
    session: &NativeAssignedCaseSessionV2,
) -> Result<CaseRow, PalwStateV2Error> {
    let case = check_bound_terminal(state, ctx, row, session)?;
    row.authenticate_votes(session.result()).map_err(refuse)?;
    Ok(case)
}

fn check_bound_terminal(
    state: &PalwChainStateV2,
    ctx: &PalwBlockContextV2,
    row: &PositiveCertificationRowV2,
    session: &NativeAssignedCaseSessionV2,
) -> Result<CaseRow, PalwStateV2Error> {
    let case = bound_session_case(state, ctx, row, session)?;
    let h = &row.fixed.header;
    let fact = session.checked_terminal().ok_or_else(|| refuse("native full checked terminal missing"))?;
    if fact.terminal_kind() != TerminalKindV2::PositivePassed
        || fact.terminal().outcome() != CheckOutcome::Matched
        || fact.result() != h.result
        || fact.case() != h.case
        || fact.scope() != h.scope
    {
        return Err(refuse("native full Court did not pass"));
    }
    if case.positive_witness != Some(fact.witness())
        || case.coverage != fact.terminal().descriptor()
        || case.witness_status != WitnessStatus::Complete
        || case.status != ClaimStatus::PositivePassed
    {
        return Err(refuse("current exact Case/coverage differs from checked session"));
    }
    // Calling this getter requires a factory-authenticated closed initial
    // topology and actual pending state, not unresolved_fraud==0 as a shortcut.
    let closed = session.pending_fraud_bound();
    if closed.has_pending() || case.unresolved_fraud != 0 {
        return Err(refuse("native case has pending fraud"));
    }
    Ok(case)
}

/// Resolve only the destination. A reward decision and the original
/// accepted Result prefix remain separate prerequisites at both callers.
pub(super) fn worker_recipient_at_result_v2(
    accepted_prefix: &PalwChainStateV2,
    worker: NativeOutpoint,
    signer: &[u8; PUBKEY_BYTES],
) -> Result<Digest, PalwStateV2Error> {
    let key = bond(worker);
    let original = accepted_prefix.bond(&key).ok_or(PalwStateV2Error::MissingBond(key))?;
    if original.pubkey.as_slice() != signer.as_slice() {
        return Err(refuse("original worker payout bond differs from the Assignment signer"));
    }
    Ok(Digest(original.payout_payload.as_bytes()))
}

/// Re-evaluate a failed decision at its own clock, never at the later
/// withdrawal height. The owned row is disposable, not the consensus image.
fn recheck_failed_p_v2(
    row: &mut PositiveCertificationRowV2,
    status: ClaimStatus,
    receipt: AcceptedMaterial,
    now: u64,
) -> Result<(), PalwStateV2Error> {
    let (outcome, at) = row.fixed.outcome.take().ok_or_else(|| refuse("P is still pending"))?;
    let live = match status {
        ClaimStatus::PositivePassed => true,
        ClaimStatus::EndedUnverified if at == receipt.origin.accepted_daa && row.fixed.finality.is_none() => false,
        _ => return Err(refuse("no refundable terminal and P decision")),
    };
    if at < row.fixed.header.commit_origin.accepted_daa
        || at > now
        || row.draw.as_ref().is_some_and(|d| d.meta.origin.daa > at)
        || row.votes.iter().any(|v| v.origin.accepted_daa > at)
        || positive_certification_failure_v2(row, at, live) != Some(outcome)
    {
        return Err(refuse("failed P decision differs from its original evidence or clock"));
    }
    Ok(())
}

/// The original draw and all votes must be visible at the chosen block.
/// Do not constrain a later collateral release to the earlier payment.
fn worker_evidence_at_v2(
    row: &PositiveCertificationRowV2,
    block: NativeHash64,
    daa: u64,
    blue: u64,
    debit: Option<AcceptedOrigin>,
) -> Result<(), PalwStateV2Error> {
    let tip = PositiveCertificationDrawOriginV2 { block, daa, blue_score: blue };
    let Some(draw) = row.draw.as_ref() else {
        return if row.votes.is_empty() { Ok(()) } else { Err(refuse("worker votes without draw")) };
    };
    if !draw.meta.origin.visible_at_v2(block, daa, blue) {
        return Err(refuse("worker payment precedes its selected P draw"));
    }
    let mut prior = row.fixed.finality.map(|f| f.origin);
    for vote in &row.votes {
        let prev = prior.ok_or_else(|| refuse("worker vote without Finish"))?;
        check_positive_vote_position_v2(prev, draw.meta.origin, vote.origin, tip, debit).map_err(refuse)?;
        prior = Some(vote.origin);
    }
    Ok(())
}

fn check_worker_assignment_v2(
    h: &PositiveCertificationHeaderV2,
    backing: &NativeCommittedAssignedCaseV2,
) -> Result<(), PalwStateV2Error> {
    let a = backing.assignment();
    if h.policy != backing.material().certification_policy
        || h.assignment != a.id()
        || h.case != backing.pin().case
        || h.result != backing.pin().result
        || h.worker != a.bundle.terms.worker
        || h.worker_key != a.worker_key
        || h.worker_gain != a.bundle.terms.worker_reward
    {
        return Err(refuse("P differs from original Assignment or selected Result"));
    }
    Ok(())
}

/// Validate the historical decision with the original policy and vote
/// order, not with the clock of this re-read. No release is implied.
pub(super) fn check_replayed_worker_decision_v2(
    state: &PalwChainStateV2,
    backing: &NativeCommittedAssignedCaseV2,
    bundle: &crate::palw_positive_rows_v2::PositiveRowBundleV2,
    receipt: AcceptedMaterial,
    debit: AcceptedOrigin,
    success: bool,
) -> Result<(), PalwStateV2Error> {
    let mut owned = read(state, certification_subject(&bundle.result.result), 0)?;
    let row = &mut owned.row;
    check_worker_assignment_v2(&row.fixed.header, backing)?;
    check_worker_debit_decision_v2(&row.fixed, &bundle.result, &bundle.case, receipt, debit, success).map_err(refuse)?;
    worker_evidence_at_v2(row, debit.accepting_block, debit.accepted_daa, debit.accepted_blue_score, Some(debit))?;
    row.authenticate_votes(&bundle.result.result).map_err(refuse)?;
    if !success {
        recheck_failed_p_v2(row, bundle.case.status, receipt, debit.accepted_daa)?;
    }
    Ok(())
}

/// Called only after replay of the complete selected Case. A failed P
/// disposes of the success leg only. It says nothing about Panel fault,
/// earned service, collateral release or any independent Case account.
/// None is a verified failure. Missing material or pending P is an error.
pub(super) fn worker_due_v2(
    state: &PalwChainStateV2,
    ctx: &PalwBlockContextV2,
    backing: &NativeCommittedAssignedCaseV2,
    bundle: &crate::palw_positive_rows_v2::PositiveRowBundleV2,
    receipt: AcceptedMaterial,
    session: Option<&NativeAssignedCaseSessionV2>,
    debit: Option<AcceptedOrigin>,
) -> Result<Option<crate::palw_positive_assignment_funds_v2::AssignmentAuthorizedDueV2>, PalwStateV2Error> {
    use crate::palw_positive_assignment_funds_v2::AssignmentAuthorizedDueV2;
    use misaka_palw_positive_contract::assignment::rows::AssignmentSettlementLegV2;
    let mut owned = read(state, certification_subject(&bundle.result.result), 0)?;
    let row = &mut owned.row;
    check_worker_assignment_v2(&row.fixed.header, backing)?;
    let success = matches!(row.fixed.outcome, Some((PositiveCertificationOutcomeV2::Certified, _)));
    let block = NativeHash64(ctx.block.as_bytes());
    if let Some(origin) = debit {
        actual_origin(ctx, origin)?;
        check_worker_debit_decision_v2(&row.fixed, &bundle.result, &bundle.case, receipt, origin, success).map_err(refuse)?;
    } else {
        let finish = receipt.origin;
        let point = PositiveCertificationDrawOriginV2 {
            block: finish.accepting_block,
            daa: finish.accepted_daa,
            blue_score: finish.accepted_blue_score,
        };
        if !point.visible_at_v2(block, ctx.daa_score, ctx.blue_score) {
            return Err(refuse("worker Finish outside selected prefix"));
        }
        check_worker_terminal_v2(&row.fixed, &bundle.result, &bundle.case, receipt, ctx.daa_score, success).map_err(refuse)?;
    }
    worker_evidence_at_v2(row, block, ctx.daa_score, ctx.blue_score, debit)?;
    if bundle.case.status == ClaimStatus::PositivePassed {
        check_session(state, ctx, row, session.ok_or_else(|| refuse("P requires actual Finish"))?)?;
    } else {
        row.authenticate_votes(&bundle.result.result).map_err(refuse)?;
    }
    if !success {
        recheck_failed_p_v2(row, bundle.case.status, receipt, ctx.daa_score)?;
        return Ok(None);
    }
    let session = session.ok_or_else(|| refuse("missing positive worker session"))?;
    if ctx.daa_score <= session.pending_fraud_bound().latest_decision_daa() {
        return Err(refuse("actual native liability/fraud bound is not closed"));
    }
    let expected_final = session.positive_final_origin().ok_or_else(|| refuse("actual native Finish missing"))?;
    let fact = session.checked_terminal().ok_or_else(|| refuse("full checked session missing"))?;
    if row.fixed.finality
        != Some(PositiveCertificationFinalV2 { origin: expected_final, witness: fact.witness(), material: session.court_material() })
    {
        return Err(refuse("P Final/material differs from current session"));
    }
    let a = assignment(state, row.fixed.header.assignment)?;
    if a.status != (AssignmentStatusV2::Consumed { case: row.fixed.header.case, result: row.fixed.header.result }) {
        return Err(refuse("Assignment one-use target changed"));
    }
    let original = backing.records().first().ok_or_else(|| unavailable("missing Result"))?.carriage();
    let prefix = original.prefix_state().map_err(|_| unavailable("missing Result prefix"))?;
    let recipient = worker_recipient_at_result_v2(prefix, a.bundle.terms.worker, &a.worker_key)?;
    Ok(Some(AssignmentAuthorizedDueV2 {
        source_leg: 0,
        kind: AssignmentSettlementLegV2::WorkerPayment,
        party: principal(&a.worker_key),
        recipient,
        amount: a.bundle.terms.worker_reward,
        receipt,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_native_resource_v1::{NativeSnapshotResourceLimitsV1, arm_native_logical_limits_v1},
        palw_positive_rows_v2::tests::{empty_route, signed_bundle},
        palw_security_certification_v1::PalwSecurityCertificationPolicyV1,
    };

    #[test]
    fn worker_reward_uses_the_result_bond_payout_even_when_the_service_key_is_unchanged() {
        let (a, ..) = crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture();
        let worker = a.bundle.terms.worker;
        let key = bond(worker);
        let signer = a.worker_key;
        let mut prefix = PalwChainStateV2::genesis();
        let read = |state: &PalwChainStateV2| worker_recipient_at_result_v2(state, worker, &signer);
        assert!(read(&prefix).is_err());
        let original = Hash64::from_u64_word(301);
        prefix.bonds.insert(
            key,
            PalwBondStateV2 {
                pubkey: signer.to_vec(),
                operator_id: palw_operator_id_v2(&signer),
                collateral: 100,
                slashed: 0,
                status: PalwBondStatusV2::Active,
                registered_daa: 1,
                payout_payload: original,
                capable_classes: Default::default(),
            },
        );
        let mut later = prefix.clone();
        later.bonds.get_mut(&key).unwrap().payout_payload = Hash64::from_u64_word(302);
        let expected = Digest(original.as_bytes());
        assert_eq!(read(&prefix).unwrap(), expected);
        assert_ne!(read(&later).unwrap(), expected);
        assert_ne!(expected, Digest(kaspa_hashes::blake2b_512_address_payload(&signer).as_bytes()));
        later.bonds.get_mut(&key).unwrap().pubkey[0] ^= 1;
        assert!(read(&later).is_err());
    }

    #[test]
    fn terminal_assigned_case_withdraws_exact_p_and_rolls_back_together() {
        const CHILD: &str = "MISAKA_TERMINAL_ASSIGNED_CASE_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let module = module_path!().split_once("::").unwrap().1;
            let selector = format!("{module}::terminal_assigned_case_withdraws_exact_p_and_rolls_back_together");
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &selector, "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        arm_native_logical_limits_v1(Some(NativeSnapshotResourceLimitsV1 { memory_bytes: 64 << 20, database_bytes: 0 }));
        let (_, result, mut case, ..) = signed_bundle();
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_u64_word(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1::default();
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(empty_route());
        let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        builder.write_assignment_aux_v2(NativeRowBody::Case(case.clone())).unwrap();
        let subject = certification_subject(&result.result);
        let policy = PalwSecurityCertificationPolicyV1 {
            m: 1,
            k: 1,
            certify_by_daa: 7,
            attest_window_daa: 5,
            draws_per_epoch: 4,
            epoch_daa: 11,
            ..Default::default()
        };
        let p = PositiveCertificationRowV2 {
            fixed: PositiveCertificationFixedV2 {
                header: PositiveCertificationHeaderV2 {
                    version: 2,
                    revision: 1,
                    assignment: AssignmentId(result.role_assignment.digest),
                    subject,
                    claim: result.result.claim_id(),
                    result: result.result.id(),
                    case: case.case,
                    scope: result.result.scope,
                    policy,
                    policy_id: positive_certification_policy_id_v2(&policy),
                    commit_origin: result.origin,
                    committed_span: Some(2),
                    worker: NativeOutpoint { transaction: NativeHash64([82; 64]), index: 0 },
                    worker_operator: Digest([83; 64]),
                    worker_key: result.miner_key,
                    worker_gain: 100,
                    liability: case.liability,
                },
                finality: None,
                outcome: None,
                liability_release: None,
            },
            draw: None,
            votes: Vec::new(),
        };
        builder.write_assignment_aux_v2(NativeRowBody::Result(result)).unwrap();
        write(&mut builder, &p).unwrap();
        let mut before = builder.state.clone();
        let boundary = builder.entries.len();
        let prior = case.last_event;
        case.status = ClaimStatus::Revoked;
        case.last_event = AcceptedOrigin {
            accepting_block: NativeHash64([41; 64]),
            carrier_transaction: NativeHash64([42; 64]),
            accepted_tx_ordinal: 1,
            event_ordinal: 0,
            accepted_daa: prior.accepted_daa + 1,
            accepted_blue_score: prior.accepted_blue_score + 1,
            ..prior
        };
        let mut foreign = case.clone();
        foreign.liability.digest.0[0] ^= 1;
        assert!(builder.write_assignment_aux_v2(NativeRowBody::Case(foreign)).is_err());
        assert_eq!(builder.entries.len(), boundary);
        assert_eq!(builder.state.state_root(), before.state_root());

        builder.write_assignment_aux_v2(NativeRowBody::Case(case.clone())).unwrap();
        let withdrawn = read(&builder.state, subject, 0).unwrap().row;
        assert_eq!(withdrawn.fixed.outcome, Some((PositiveCertificationOutcomeV2::Withdrawn, case.last_event.accepted_daa)));
        // The old prefix-only check would also accept a missing vote
        // count, trailing bytes or a NoPopulation decision with no draw.
        let mut selected = borsh::to_vec(&withdrawn).unwrap();
        let decision = |bytes: &[u8]| settlement_decision_v2(subject, bytes, case.last_event);
        assert_eq!(decision(&selected).unwrap(), withdrawn.fixed);
        assert!(decision(&selected[..selected.len() - 1]).is_err());
        assert!(decision(&borsh::to_vec(&withdrawn.fixed).unwrap()).is_err());
        selected.push(0);
        assert!(decision(&selected).is_err());
        assert!(decision(&borsh::to_vec(&p).unwrap()).is_err());
        let mut undecidable = withdrawn.clone();
        undecidable.fixed.outcome = Some((PositiveCertificationOutcomeV2::NoPopulation, case.last_event.accepted_daa));
        assert!(decision(&borsh::to_vec(&undecidable).unwrap()).is_err());
        let receipt = AcceptedMaterial { origin: case.last_event, digest: case.liability.digest };
        let now = case.last_event.accepted_daa;
        assert!(recheck_failed_p_v2(&mut withdrawn.clone(), ClaimStatus::EndedUnverified, receipt, now).is_ok());
        assert!(recheck_failed_p_v2(&mut withdrawn.clone(), ClaimStatus::PositivePassed, receipt, now).is_err());
        assert!(recheck_failed_p_v2(&mut withdrawn.clone(), ClaimStatus::Revoked, receipt, now).is_err());
        assert!(recheck_failed_p_v2(&mut p.clone(), ClaimStatus::PositivePassed, receipt, now).is_err());
        let mut bad_time = withdrawn.clone();
        bad_time.fixed.outcome = Some((PositiveCertificationOutcomeV2::Withdrawn, now + 1));
        assert!(recheck_failed_p_v2(&mut bad_time, ClaimStatus::EndedUnverified, receipt, now + 2).is_err());
        let deadline = p.fixed.header.commit_origin.accepted_daa + policy.certify_by_daa;
        let mut failed = p.clone();
        failed.fixed.outcome = Some((PositiveCertificationOutcomeV2::Expired, deadline));
        assert!(recheck_failed_p_v2(&mut failed, ClaimStatus::PositivePassed, receipt, deadline + 1).is_err());
        failed.fixed.outcome = Some((PositiveCertificationOutcomeV2::Expired, deadline + 1));
        assert!(recheck_failed_p_v2(&mut failed, ClaimStatus::PositivePassed, receipt, deadline + 1).is_ok());
        assert_eq!(withdrawn.fixed.liability_release, None);
        assert_eq!(builder.state.kernel_route_state_v1().unwrap().positive_draw_slots_v2(case.last_event.accepted_daa, 4), 0);
        let after = builder.state.state_root();
        let entries = &builder.entries[boundary..];
        assert_eq!(entries.len(), 2);
        let point = PalwBlockContextV2 {
            block: Hash64::from_bytes(case.last_event.accepting_block.0),
            daa_score: now,
            blue_score: case.last_event.accepted_blue_score,
            subsidy: 0,
        };
        let route = builder.state.kernel_route_state_v1().unwrap();
        check_released_p_snapshot_v2(route, Some(Some(&point))).unwrap();
        let other = PalwBlockContextV2 { block: ZERO_HASH64, ..point };
        assert!(check_released_p_snapshot_v2(route, Some(Some(&other))).is_err());
        assert!(check_released_p_snapshot_v2(route, Some(None)).is_err());

        let head = |origin, sequence, previous, next| {
            NativeRowValue::new(NativeRowBody::JournalHead(JournalHeadRow {
                case: case.case,
                sequence,
                previous: Digest([previous; 64]),
                head: Digest([next; 64]),
                history: AcceptedMaterial { origin, digest: Digest([17; 64]) },
            }))
            .unwrap()
            .encode()
            .unwrap()
        };
        let mut group = entries.to_vec();
        group.push(PalwDeltaEntryV2::KernelRouteRow {
            table: misaka_palw_positive_contract::native::KERNEL_AUX_TABLE,
            key: NativeRowKey::JournalHead(case.case).encode(),
            old: Some(head(prior, 7, 15, 16)),
            new: Some(head(case.last_event, 8, 16, 18)),
        });
        let check = |rows: &[PalwDeltaEntryV2]| {
            crate::palw_state_v2::positive_assignment_funds::settlement::check_selected_entries(&before, point, rows)
        };
        check(&group).unwrap();
        assert!(check(&group[1..2]).is_err());
        let mut missing = group.clone();
        missing.remove(1);
        assert!(check(&missing).is_err());
        for mutation in 0..5 {
            let mut changed = group.clone();
            let PalwDeltaEntryV2::KernelRouteRow { key, old, new: Some(raw), .. } = &mut changed[1] else { unreachable!() };
            match mutation {
                0 => key[1] ^= 1,
                1 => *raw = borsh::to_vec(&bad_time).unwrap(),
                2 => *old = Some(raw.clone()),
                3 => *raw = borsh::to_vec(&withdrawn.fixed).unwrap(),
                _ => {
                    let mut foreign = withdrawn.clone();
                    foreign.fixed.header.worker_gain += 1;
                    *raw = borsh::to_vec(&foreign).unwrap();
                }
            }
            assert!(check(&changed).is_err(), "withdrawal mutation {mutation}");
        }
        for entry in entries {
            apply_delta_entry(&mut before, entry, false).unwrap();
        }
        assert_eq!(before.state_root(), after);
        for entry in entries.iter().rev() {
            apply_delta_entry(&mut before, entry, true).unwrap();
        }
        assert_eq!(read(&before, subject, 0).unwrap().row, p);
        assert_eq!(before.kernel_route_state_v1().unwrap().positive_draw_slots_v2(case.last_event.accepted_daa, 4), 1);
    }
}
