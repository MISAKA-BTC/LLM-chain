//! Concrete assigned Case native owner. Local A1 facts remain local until the
//! complete native archive/current prefix, original immutable admission inputs,
//! exact Case projections and the closed initial fraud topology are rebound.
//! No serialized progress, saved Pass bit, public environment or trait object
//! can construct the two capabilities in this child.
use super::*;
use crate::{
    palw_native_resource_v1::{NativeCoverageV1, NativeDemandLeaseV1, TirNativeRequestsV1, reserve_native_pending_requests_v1},
    palw_positive_assignment_case_material_v2::assigned_case_native_carrier_matches_v2,
    palw_positive_assignment_funds_v2::assignment_tx_precedes_v2,
    palw_positive_assignment_material_v2::AssignmentAdmissionMaterialV2,
    palw_positive_common_replay_v2::LocalCheckedCourtFactV2,
    palw_positive_contract_v2::PreparedCheck,
    palw_positive_court_v2::coordinator::{
        carrier::{PanelFrameAuthorityV2, PanelSignatureVerifierV2},
        contract::{ContractCourtV2, TerminalKindV2},
        tir_checker::TirCourtCheckerV2,
    },
    palw_positive_funding_relay_v2::canonical_equal,
    palw_positive_journal_chain_v2::{CaseJournalPinV2, CaseJournalSourceV2},
    palw_positive_rows_v2::{PositiveRowBundleV2, PositiveRowsV2},
    palw_security_certification_v1::PalwSecurityCertificationPolicyV1,
};
use misaka_palw_positive_contract::{
    assignment::{
        AssignmentId,
        rows::{AssignmentRow, AssignmentStatusV2},
    },
    identity::{CaseId, Digest, PUBKEY_BYTES, PrincipalId, ResultId},
    journal::{CaseJournalLimits, CaseJournalRecordView},
    messages::{MinerResultCommit, PanelWitnessCommit},
    native::NativeRowKey,
    rows::{AcceptedMaterial, AcceptedOrigin, AggregateUsage, CaseRow, CoverageRow, JournalHeadRow, NativeRowBody, PacketReceiptRow},
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

mod closing;
pub(super) use closing::{CaseEndV2, CaseServicesV2, case_at_assignment_close_v2};
pub(super) mod source;
pub(super) mod source_read;

fn refuse(why: impl std::fmt::Debug) -> PalwStateV2Error {
    PalwStateV2Error::KernelRouteRefused(format!("assigned Case: {why:?}"))
}
fn missing() -> PalwStateV2Error {
    PalwStateV2Error::NativeContextUnavailable(crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable)
}
fn required_row_error(why: crate::palw_positive_rows_v2::PositiveRowErrorV2) -> PalwStateV2Error {
    use crate::palw_positive_rows_v2::PositiveRowErrorV2;
    match why {
        PositiveRowErrorV2::MissingRequiredRow => missing(),
        other => refuse(other),
    }
}
fn required(state: &PalwChainStateV2, key: NativeRowKey) -> Result<NativeRowBody, PalwStateV2Error> {
    PositiveRowsV2::new(state).read(key).map_err(refuse)?.map(|row| row.body).ok_or_else(missing)
}
fn assignment(state: &PalwChainStateV2, id: AssignmentId) -> Result<AssignmentRow, PalwStateV2Error> {
    match required(state, NativeRowKey::Assignment(id))? {
        NativeRowBody::Assignment(row) => Ok(row),
        _ => Err(refuse("Assignment key/value")),
    }
}
fn rooted_bundle(
    state: &PalwChainStateV2,
    id: AssignmentId,
) -> Result<(AssignmentRow, AssignedCaseAnchorV2, CaseJournalPinV2), PalwStateV2Error> {
    let (a, bundle, pin) = linked_bundle(state, id, None)?;
    Ok((a, AssignedCaseAnchorV2 { id, pin, bundle }, pin))
}

fn linked_bundle(
    state: &PalwChainStateV2,
    id: AssignmentId,
    selected: Option<&PositiveRowBundleV2>,
) -> Result<(AssignmentRow, PositiveRowBundleV2, CaseJournalPinV2), PalwStateV2Error> {
    let a = assignment(state, id)?;
    let AssignmentStatusV2::Consumed { case, result } = a.status else {
        return Err(refuse("Case requires consumed Assignment"));
    };
    let NativeRowBody::Result(result_row) = required(state, NativeRowKey::Result(result))? else {
        return Err(refuse("Result row"));
    };
    let rows = PositiveRowsV2::new(state);
    let claim = result_row.result.claim_id();
    let bundle = match selected {
        Some(original) => rows.prefix_bundle(claim, original),
        None => rows.bundle(claim),
    }
    .map_err(required_row_error)?;
    let NativeRowBody::AssignmentUse(use_row) = required(state, NativeRowKey::AssignmentUse(id))? else {
        return Err(refuse("Use row"));
    };
    let NativeRowBody::JournalHead(head) = required(state, NativeRowKey::JournalHead(case))? else {
        return Err(refuse("Case journal"));
    };
    if bundle.case.case != case
        || bundle.result.result.id() != result
        || use_row.assignment != id
        || use_row.case != case
        || use_row.result != result
        || use_row.origin != bundle.result.origin
        || bundle.result.role_assignment != (AcceptedMaterial { origin: a.origin, digest: id.0 })
        || bundle.result.dependencies != a.dependencies
        || head.case != case
        || head.sequence == 0
        || head.history.origin != bundle.case.last_event
    {
        return Err(refuse("actual Assignment/Use/Result/Case/head links"));
    }
    let pin = CaseJournalPinV2 { scope: bundle.result.result.scope, case, result, head };
    Ok((a, bundle, pin))
}

/// A single archive walk's authenticated identity. No serialized or
/// caller-provided rows can stand in for the selected parent's bundle.
pub struct AssignedCaseAnchorV2 {
    id: AssignmentId,
    pin: CaseJournalPinV2,
    bundle: PositiveRowBundleV2,
}
// Read-only. In particular a caller cannot substitute a different miner
// or signature between checking the bundle and reconstructing the Court.
impl std::ops::Deref for AssignedCaseAnchorV2 {
    type Target = PositiveRowBundleV2;
    fn deref(&self) -> &Self::Target {
        &self.bundle
    }
}

/// Compare the accepted op9 itself, without materializing another pair
/// of signatures. These fields are immutable even when the Case advances,
/// the initial funding coin has been spent or a prover has retired.
pub(super) fn same_bind_literal(
    id: AssignmentId,
    origin: AcceptedOrigin,
    worker: &[u8; PUBKEY_BYTES],
    result: &misaka_palw_positive_contract::rows::ResultRow,
    case: &CaseRow,
    funding: &misaka_palw_positive_contract::rows::FundingRow,
    body: &[u8],
) -> bool {
    result.origin == origin
        && funding.funding_origin == origin
        && &result.miner_key == worker
        && canonical_equal(
            &(
                2u16,
                1u16,
                9u8,
                id,
                &result.result,
                &result.miner_signature,
                &case.service,
                &funding.basis,
                &funding.consent,
                &funding.payer_signature,
            ),
            body,
        )
}

impl AssignmentControlBoundaryV2 {
    /// Literal cold replay. The rooted originals must agree before any
    /// assignment visitor receives a control. This does not authorize a
    /// new result or replace role, input or signature verification.
    pub fn matches_retained_bind_v2(
        h: &misaka_palw_positive_contract::assignment::journal::AssignmentJournalHeaderV2,
        a: &AssignmentRow,
        used: &misaka_palw_positive_contract::assignment::rows::AssignmentUseRow,
        body: &[u8],
        mut read: impl FnMut(NativeRowKey) -> Option<NativeRowBody>,
    ) -> bool {
        use crate::palw_positive_assignment_funds_v2::{
            assignment_result_matches_v2, distinct_case_source_v2, matches_poster_open_v2, within_original_case_bounds_v2,
        };
        use misaka_palw_positive_contract::assignment::journal::AssignmentJournalEventKindV2 as Kind;
        if h.kind != Kind::BindResult
            || h.assignment != used.assignment
            || !assignment_tx_precedes_v2(a.origin, h.origin)
            || h.origin != used.origin
            || used.binding.origin != h.origin
            || used.binding.digest != h.id()
            || a.status != (AssignmentStatusV2::Consumed { case: used.case, result: used.result })
        {
            return false;
        }
        let Some(NativeRowBody::Result(r)) = read(NativeRowKey::Result(used.result)) else { return false };
        let Some(NativeRowBody::Case(c)) = read(NativeRowKey::Case(used.case)) else { return false };
        let Some(NativeRowBody::Funding(f)) = read(NativeRowKey::Funding(used.case)) else { return false };
        let Some(NativeRowBody::AssignmentFunding(poster)) = read(NativeRowKey::AssignmentFunding(used.assignment)) else {
            return false;
        };
        r.result.id() == used.result
            && c.result == used.result
            && c.case == used.case
            && f.consent.case == used.case
            && f.original_outpoint.transaction == used.origin.carrier_transaction
            && f.original_outpoint.index == f.consent.funding_output_index
            && poster.assignment == used.assignment
            && matches_poster_open_v2(a, &poster)
            && distinct_case_source_v2(&poster, &f.payer_key, f.original_outpoint)
            && assignment_result_matches_v2(a, &r, &c)
            && within_original_case_bounds_v2(&a.bundle, &c, &f)
            && same_bind_literal(used.assignment, used.origin, &a.worker_key, &r, &c, &f, body)
    }
}

// This comparison is separate from fee and liability reconciliation.
// It must cover all arguments of the miner and funding verifiers.
pub(super) fn same_bind_signatures(
    b: &PositiveRowBundleV2,
    payload: &crate::palw_positive_court_v2::coordinator::assignment_body::AssignedResultPayloadV2,
    miner: &[u8; PUBKEY_BYTES],
    payer: &[u8; PUBKEY_BYTES],
    origin: AcceptedOrigin,
) -> bool {
    b.result.origin == origin
        && b.funding.funding_origin == origin
        && b.result.result == payload.result
        && &b.result.miner_key == miner
        && b.result.miner_signature == payload.miner_signature
        && b.case.service == payload.service
        && b.funding.consent == payload.consent
        && b.funding.basis == payload.basis
        && &b.funding.payer_key == payer
        && b.funding.payer_signature == payload.payer_signature
}

impl AssignedCaseAnchorV2 {
    pub(super) fn pin(&self) -> &CaseJournalPinV2 {
        &self.pin
    }

    // Re-read the actual state at each use. The signature preimages and
    // head must match, but fees, funding, liability and role checks still
    // belong to the consumer running at this prefix.
    fn reopen(&self, state: &PalwChainStateV2, id: AssignmentId) -> Result<(AssignmentRow, Self, CaseJournalPinV2), PalwStateV2Error> {
        self.reopen_if_current(state, id)?.ok_or_else(missing)
    }

    // Only a scheduled replay can defer a changed journal until the
    // next selected parent. A transaction must still match the exact head.
    fn reopen_if_current(
        &self,
        state: &PalwChainStateV2,
        id: AssignmentId,
    ) -> Result<Option<(AssignmentRow, Self, CaseJournalPinV2)>, PalwStateV2Error> {
        if id != self.id {
            return Err(refuse("foreign Assignment archive"));
        }
        let (a, bundle, pin) = linked_bundle(state, id, Some(&self.bundle))?;
        Ok((pin == self.pin).then_some((a, Self { id, pin, bundle }, pin)))
    }

    pub fn subject(&self) -> (AssignmentId, CaseJournalPinV2) {
        (self.id, self.pin)
    }

    pub fn predecessor(&self, prefix: &PalwChainStateV2) -> Result<CaseJournalPinV2, PalwStateV2Error> {
        linked_bundle(prefix, self.id, Some(&self.bundle)).map(|(_, _, pin)| pin)
    }
}

impl PalwChainStateV2 {
    /// Resolve a follow-up against the committed selected parent's actual
    /// Assignment consumption, signed Result, Case and journal head.
    pub fn assigned_case_journal_pin_v2(
        &self,
        case: CaseId,
        expected_result: Option<ResultId>,
    ) -> Result<Option<(AssignmentId, CaseJournalPinV2)>, PalwStateV2Error> {
        Ok(self.assigned_case_anchor_v2(case, expected_result)?.map(|a| a.subject()))
    }

    pub fn assigned_case_anchor_v2(
        &self,
        case: CaseId,
        expected_result: Option<ResultId>,
    ) -> Result<Option<AssignedCaseAnchorV2>, PalwStateV2Error> {
        use crate::palw_positive_rows_v2::PositiveRowErrorV2;
        let rows = PositiveRowsV2::new(self);
        let case_row = match rows.read(NativeRowKey::Case(case)) {
            Ok(Some(value)) => match value.body {
                NativeRowBody::Case(row) => row,
                _ => return Err(refuse("Case key/value")),
            },
            Ok(None) | Err(PositiveRowErrorV2::MissingKernelRoute) => return Ok(None),
            Err(why) => return Err(refuse(why)),
        };
        if expected_result.is_some_and(|result| result != case_row.result) {
            return Ok(None);
        }
        let NativeRowBody::Result(result) = required(self, NativeRowKey::Result(case_row.result))? else {
            return Err(refuse("Case Result key/value"));
        };
        let assignment = AssignmentId(result.role_assignment.digest);
        if rows.read(NativeRowKey::Assignment(assignment)).map_err(refuse)?.is_none() {
            return Ok(None);
        }
        let (_, bundle, pin) = rooted_bundle(self, assignment)?;
        if pin.case != case || pin.result != case_row.result {
            return Err(refuse("Case and original Assignment refer to different subjects"));
        }
        Ok(Some(bundle))
    }
}

/// No constructor outside this child. The current counter is cross-checked
/// after full replay, exact empty dependency preimage and all alias routes.
/// This is the INITIAL closed-ingress topology, never generic fraud clearance.
pub(super) struct ClosedAssignedFraudV2 {
    latest_decision_daa: u64,
    pending: bool,
}
impl ClosedAssignedFraudV2 {
    pub(super) fn has_pending(&self) -> bool {
        self.pending
    }
    pub(super) fn latest_decision_daa(&self) -> u64 {
        self.latest_decision_daa
    }
}

/// Actual retained nonserialized machine. Native writer owns this map and drops
/// it on checkpoint rollback/DB failure/reorg. `root` is refreshed only AFTER
/// successful native row/journal writes; mismatches require one cold full replay.
/// `ContractCourtV2` and `PreparedCheck` have no Deserialize path.
pub(super) struct NativeAssignedCaseCacheV2 {
    root: Hash64,
    context: PalwBlockContextV2,
    assignment: AssignmentRow,
    material: AssignmentAdmissionMaterialV2,
    pin: CaseJournalPinV2,
    checker: NativeAssignedCourtV2,
    _lease: NativeDemandLeaseV1,
}

/// Journal slots, encoded bytes and replay work owed to accepted requests.
pub(super) struct AssignedSourceJournalReserveV2 {
    pub(super) frames: u64,
    pub(super) bytes: u64,
    capacity: misaka_palw_positive_contract::reservations::RemainingCapacity,
}

impl AssignedSourceJournalReserveV2 {
    pub(super) const EMPTY: Self = Self {
        frames: 0,
        bytes: 0,
        capacity: misaka_palw_positive_contract::reservations::RemainingCapacity {
            transmitted_bytes: 0,
            retained_bytes: 0,
            additional_work: 0,
        },
    };

    fn protect_work(&self, remaining_work: u64) -> Result<(), PalwStateV2Error> {
        if self.capacity.additional_work > remaining_work {
            return Err(refuse("Case operation would consume outstanding source work"));
        }
        Ok(())
    }

    // Historical usage retains the original wire convention. Record bodies
    // are metered separately from signed frames in the admission horizon.
    // Both share transport capacity with outstanding response bodies.
    fn protect(
        &self,
        mut used: AggregateUsage,
        budget: &misaka_palw_positive_contract::messages::AggregateBudget,
        records: u64,
        remaining_work: u64,
    ) -> Result<(), PalwStateV2Error> {
        self.protect_work(remaining_work)?;
        used.transmitted_bytes =
            used.transmitted_bytes.checked_add(records).ok_or_else(|| refuse("Case record transport overflow"))?;
        self.capacity.check(&used, budget).map_err(refuse)
    }

    pub(super) fn check_journal_v2(
        &self,
        material: &AssignmentAdmissionMaterialV2,
        frames: u64,
        bytes: u64,
    ) -> Result<(), PalwStateV2Error> {
        if frames.checked_add(self.frames).is_none_or(|n| n > u64::from(material.assignment_policy.max_history_frames))
            || bytes.checked_add(self.bytes).is_none_or(|n| n > material.positive_policy.max_case_journal_bytes)
        {
            return Err(refuse("Case journal must retain capacity for its outstanding responses"));
        }
        Ok(())
    }
}

/// Arithmetic replay keeps the checked state and its native allocation owner
/// together. Source charges and Gate C votes have separate replay owners.
struct NativeAssignedCourtV2 {
    original_service: super::positive_assignment::inventory::OriginalServiceV2,
    original_prover: misaka_palw_positive_contract::assignment::rows::AssignmentRoleRow,
    prepared: PreparedCheck,
    record_limits: crate::palw_positive_contract_v2::record::RecordLimits,
    authority: NativeAssignedPanelAuthorityV2,
    prover_usage: Option<ProverUsage>,
    court: ContractCourtV2<TirCourtCheckerV2, PanelSignatureVerifierV2<NativeAssignedPanelAuthorityV2>>,
    facts: Vec<LocalCheckedCourtFactV2>,
    accepted_finish: Option<AcceptedMaterial>,
    // Derived solely from the opener and charged frames. Never refresh this
    // from a later prefix, even across an unrelated source spend or vote.
    active_coverage: Option<CoverageRow>,
    check_limits: crate::palw_positive_check_v2::CheckLimits,
    source: crate::palw_positive_assignment_resources_v2::ReservedAssignmentSourceGeometryV2,
    source_requests:
        BTreeMap<misaka_palw_positive_contract::identity::RequestId, crate::palw_positive_source_v2::RetainedSourceRequestV2>,
    source_responses: BTreeMap<Digest, source::CheckedAssignedSourceResponseV2>,
    source_ledger: Option<crate::palw_positive_source_v2::NativeSourceLedgerV2>,
    services: closing::ServiceReplayV2,
    fee_reserve: source::CaseFeeReserve,
    settled_source_fee: u64,
    source_reserve: AssignedSourceJournalReserveV2,
    derived_heap: u64,
    checker_heap: u64,
    available_heap: u64,
    remaining_work: u64,
    relay_envelope: Option<(u64, u32)>,
    candidate_heap: u64,
    candidate_lease: Option<NativeDemandLeaseV1>,
    _lease: NativeDemandLeaseV1,
}
/// Private current-step role cursor. It contains an actually resolved current
/// role, never a caller pass flag or a reused admission-time author.
struct NativeAssignedPanelStepV2 {
    result: misaka_palw_positive_contract::identity::ResultId,
    author: PrincipalId,
    key: [u8; PUBKEY_BYTES],
    max_signed_bytes: u64,
    limits: ProverLimits,
    admission: AcceptedMaterial,
    origin: AcceptedOrigin,
}

/// Personal terms follow the signed admission, including after retirement.
/// Live execution and retained-journal replay must price the same bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ProverLimits {
    pub(super) before_daa: u64,
    pub(super) max_attempts: u32,
    pub(super) max_submitted_bytes: u64,
}

impl ProverLimits {
    pub(super) fn initial(c: &misaka_palw_positive_contract::assignment::consents::AssignmentProverConsentV2) -> Self {
        Self { before_daa: c.build_before_daa, max_attempts: c.max_attempts, max_submitted_bytes: c.max_submitted_bytes }
    }

    pub(super) fn joined(j: &misaka_palw_positive_contract::assignment::role_actions::AssignmentProverJoinV2) -> Self {
        Self { before_daa: j.service_before_daa, max_attempts: j.max_attempts, max_submitted_bytes: j.max_submitted_bytes }
    }

    pub(super) fn packet_limit(self, max_frame_bytes: u64) -> Option<u64> {
        max_frame_bytes
            .checked_add(misaka_palw_positive_contract::identity::SIGNATURE_BYTES as u64)
            .filter(|n| *n <= self.max_submitted_bytes)
    }
}

/// Rebuilt in native order. Only one candidate can be live and a retired
/// admission cannot start another one. A handover does not reset an
/// unfinished candidate's counters or move its frames to the successor.
#[derive(Clone, Copy)]
pub(super) struct ProverUsage {
    limits: ProverLimits,
    admission: AcceptedMaterial,
    opened: AcceptedOrigin,
    attempts: u32,
    submitted: u64,
    // Freeze the prefix at the next actual opening. Late signed frames
    // still belong to the original attempt even after a Join.
    prior_attempts: u32,
    prior_submitted: u64,
}

impl ProverUsage {
    pub(super) fn case_totals(self) -> Option<(u32, u64)> {
        Some((self.prior_attempts.checked_add(self.attempts)?, self.prior_submitted.checked_add(self.submitted)?))
    }

    pub(super) fn open(
        previous: Option<Self>,
        limits: ProverLimits,
        admission: AcceptedMaterial,
        origin: AcceptedOrigin,
        record_bytes: u64,
    ) -> Option<Self> {
        use crate::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2 as before;
        if origin.accepted_daa >= limits.before_daa || record_bytes == 0 || !before(admission.origin, origin) {
            return None;
        }
        let (attempts, submitted, prior_attempts, prior_submitted) = match previous {
            Some(p) if !before(p.opened, origin) => return None,
            Some(p) if p.admission == admission && p.limits != limits => return None,
            Some(p) if p.admission == admission => (p.attempts, p.submitted, p.prior_attempts, p.prior_submitted),
            Some(p) if !before(p.opened, admission.origin) => return None,
            Some(p) => {
                let (prior_attempts, prior_submitted) = p.case_totals()?;
                (0, 0, prior_attempts, prior_submitted)
            }
            None => (0, 0, 0, 0),
        };
        Some(ProverUsage {
            prior_attempts,
            prior_submitted,
            limits,
            admission,
            opened: origin,
            attempts: attempts.checked_add(1).filter(|n| *n <= limits.max_attempts)?,
            submitted: submitted.checked_add(record_bytes).filter(|n| *n <= limits.max_submitted_bytes)?,
        })
    }

    // The caller checks the signature and individual packet cap against
    // the opening witness. Account even a charged, rejected final frame.
    pub(super) fn submit(self, origin: AcceptedOrigin, signed_bytes: u64) -> Option<Self> {
        if !assignment_tx_precedes_v2(self.opened, origin)
            || origin.accepted_daa >= self.limits.before_daa
            || self.attempts > self.limits.max_attempts
            || signed_bytes == 0
        {
            return None;
        }
        let submitted = self.submitted.checked_add(signed_bytes).filter(|n| *n <= self.limits.max_submitted_bytes)?;
        Some(Self { submitted, ..self })
    }
}

impl NativeAssignedPanelStepV2 {
    fn opening(&self, previous: Option<ProverUsage>, record_bytes: u64) -> Option<ProverUsage> {
        ProverUsage::open(previous, self.limits, self.admission, self.origin, record_bytes)
    }

    fn frame(&self, usage: ProverUsage, original: AcceptedMaterial, opened: AcceptedOrigin, signed_bytes: u64) -> Option<ProverUsage> {
        if original != usage.admission
            || original != self.admission
            || opened != usage.opened
            || self.limits != usage.limits
            || signed_bytes > self.max_signed_bytes
        {
            return None;
        }
        usage.submit(self.origin, signed_bytes)
    }
}

#[derive(Clone)]
struct NativeAssignedPanelAuthorityV2 {
    step: Rc<RefCell<Option<NativeAssignedPanelStepV2>>>,
}
impl NativeAssignedPanelAuthorityV2 {
    fn finish_step(&self) -> Option<NativeAssignedPanelStepV2> {
        self.step.borrow_mut().take()
    }
}
impl PanelFrameAuthorityV2 for NativeAssignedPanelAuthorityV2 {
    type Error = PalwStateV2Error;
    fn authorize(&self, result: &MinerResultCommit, witness: &PanelWitnessCommit) -> Result<u64, Self::Error> {
        let step = self.step.borrow();
        let step = step.as_ref().ok_or_else(missing)?;
        if step.result != result.id()
            || step.author != witness.author
            || step.origin.accepted_daa >= step.limits.before_daa
            || misaka_palw_positive_contract::identity::principal(&step.key) != witness.author
        {
            return Err(refuse("actual historical/current prover role"));
        }
        Ok(step.max_signed_bytes)
    }
}

/// Borrowed native capability, only extracted from this child's actual machine
/// after full source/Court replay and closed-topology checks. A later native
/// mutation invalidates the complete root pin, including same-block ordering.
pub(super) struct NativeAssignedCaseSessionV2<'a> {
    root: Hash64,
    context: PalwBlockContextV2,
    assignment: AssignmentId,
    result: &'a MinerResultCommit,
    original: &'a AssignedCaseAnchorV2,
    case: CaseRow,
    head: JournalHeadRow,
    policy: &'a PalwSecurityCertificationPolicyV1,
    terminal: Option<&'a LocalCheckedCourtFactV2>,
    material: AcceptedMaterial,
    positive_final: Option<AcceptedOrigin>,
    closed: ClosedAssignedFraudV2,
}
impl NativeAssignedCaseSessionV2<'_> {
    pub(super) fn ensure_current(
        &self,
        state: &PalwChainStateV2,
        ctx: &PalwBlockContextV2,
    ) -> Result<(AssignmentRow, PositiveRowBundleV2), PalwStateV2Error> {
        if state.state_root() != self.root || *ctx != self.context {
            return Err(refuse("stale native Case session"));
        }
        let (a, bundle, pin) = self.original.reopen(state, self.assignment)?;
        if bundle.result.result != *self.result
            || bundle.case != self.case
            || pin.head != self.head
            || a.id() != self.assignment
            || a.bundle.terms.branch_anchor.0 != self.result.scope.branch.0
        {
            return Err(refuse("native Case session lineage or before-row changed"));
        }
        reject_legacy_aliases(state, &a, self.result)?;
        Ok((a, bundle.bundle))
    }
    pub(super) fn result(&self) -> &MinerResultCommit {
        self.result
    }
    pub(super) fn assignment(&self) -> AssignmentId {
        self.assignment
    }
    pub(super) fn checked_terminal(&self) -> Option<&LocalCheckedCourtFactV2> {
        self.terminal
    }
    pub(super) fn positive_final_origin(&self) -> Option<AcceptedOrigin> {
        self.positive_final
    }
    pub(super) fn court_material(&self) -> AcceptedMaterial {
        self.material
    }
    pub(super) fn certification_policy(&self) -> &PalwSecurityCertificationPolicyV1 {
        self.policy
    }
    pub(super) fn pending_fraud_bound(&self) -> &ClosedAssignedFraudV2 {
        &self.closed
    }
}

/// Probe each existing staged namespace by its ordered subject prefix.
/// A large unrelated archive cannot enlarge this into a full key walk.
fn has_legacy_staged_alias_v2<V>(
    rows: &std::collections::BTreeMap<crate::palw_staged_court_state_v1::PalwStagedCourtKeyV1, V>,
    subject: Hash64,
) -> bool {
    use crate::palw_staged_court_state_v1::PalwStagedCourtKeyV1 as K;
    let exact = [
        K::Claim(subject),
        K::Inventory(subject),
        K::TirRawChunk(subject),
        K::TirAcceptedBody(subject),
        K::TirClaim(subject),
        K::PublicTfp1FrameV1(subject),
        K::CourtDutyClock(subject),
        K::CourtSharedContext(subject),
        K::CourtSharedQuery(subject),
        K::CourtSharedIds(subject),
        K::CourtSharedStream(subject),
        K::CourtSharedRound(subject),
        K::CourtSharedBottom(subject),
        K::CourtEndArchive(subject),
    ];
    if exact.iter().any(|key| rows.contains_key(key)) {
        return true;
    }
    let low = Hash64::from_bytes([0; 64]);
    let high = Hash64::from_bytes([u8::MAX; 64]);
    let first_bond = PALW_BOND_KEY_V2_MIN;
    let last_bond = PalwBondKeyV2(TransactionOutpoint::new(high, u32::MAX));
    let first_side = PalwCourtSideV1::Challenger;
    let last_side = PalwCourtSideV1::Executor;
    [
        (K::Owner(subject, first_bond), K::Owner(subject, last_bond)),
        (K::InventoryOpen(subject, first_bond), K::InventoryOpen(subject, last_bond)),
        (K::TirAcquisition(subject, first_bond, low), K::TirAcquisition(subject, last_bond, high)),
        (K::TirPreparation(subject, low), K::TirPreparation(subject, high)),
        (K::TirWitness(subject, first_bond), K::TirWitness(subject, last_bond)),
        (K::CourtSharedChunk(subject, 0), K::CourtSharedChunk(subject, u64::MAX)),
        (K::CourtSharedResponse(subject, first_bond), K::CourtSharedResponse(subject, last_bond)),
        (K::CourtCloseReceipt(subject, first_side), K::CourtCloseReceipt(subject, last_side)),
        (K::CourtSharedRoot(subject, 0), K::CourtSharedRoot(subject, u64::MAX)),
        (K::CourtArchiveProgress(subject, first_side), K::CourtArchiveProgress(subject, last_side)),
        (K::CourtMaterialDraft(subject, low), K::CourtMaterialDraft(subject, high)),
        (K::CourtMaterial(subject, low), K::CourtMaterial(subject, high)),
        (K::CourtMaterialLedger(subject, first_bond), K::CourtMaterialLedger(subject, last_bond)),
    ]
    .into_iter()
    .any(|(first, last)| rows.range(first..=last).next().is_some())
}

impl TransitionBuilder<'_> {
    pub(super) fn reject_positive_job_alias_v2(&self, job: Hash64) -> Result<(), PalwStateV2Error> {
        if self
            .state
            .kernel_route
            .as_ref()
            .is_some_and(|route| route.contains_positive_job_v2(job) || route.contains_open_assignment_job_v2(job))
        {
            return Err(refuse("legacy ingress overlaps a rooted Positive job"));
        }
        Ok(())
    }

    /// The Open row protects this job against old ingress until Bind or close.
    pub(super) fn require_unowned_assignment_job_v2(&self, job: Hash64) -> Result<(), PalwStateV2Error> {
        self.reject_positive_job_alias_v2(job)?;
        let route = self.state.kernel_route_state_v1().ok_or_else(missing)?;
        if self.state.has_claim_for_job_v2(job)
            || has_legacy_staged_alias_v2(&self.state.staged_courts, job)
            || route
                .has_legacy_case_alias_v2(None, &job.as_bytes())
                .map_err(|why| crate::palw_kernel_route_v1::kernel_ledger_projection_state_error_v1(why, |_| missing()))?
        {
            return Err(refuse("Assignment job already belongs to a legacy claim or Court"));
        }
        Ok(())
    }

    /// A rooted Positive claim index owns this claim identity. Check at the
    /// legacy writer before it allocates or publishes a new row.
    pub(super) fn reject_positive_claim_alias_v2(&self, claim: Hash64) -> Result<(), PalwStateV2Error> {
        use crate::palw_native_resource_v1::reserve_native_requests_v1;
        use misaka_palw_positive_contract::{CONTRACT_REVISION, CONTRACT_VERSION, identity::ClaimId, native::KERNEL_AUX_TABLE};

        let Some(route) = self.state.kernel_route.as_ref() else {
            return Ok(());
        };
        if route.aux.range((KERNEL_AUX_TABLE, Vec::new())..(KERNEL_AUX_TABLE + 1, Vec::new())).next().is_none() {
            return Ok(());
        }
        let key = (CONTRACT_VERSION, CONTRACT_REVISION, NativeRowKey::ClaimIndex(ClaimId(Digest(claim.as_bytes()))));
        let len = borsh::object_length(&key).map_err(refuse)?;
        let _lease = reserve_native_requests_v1(len as u64).map_err(PalwStateV2Error::NativeResource)?;
        let mut encoded = Vec::new();
        encoded.try_reserve_exact(len).map_err(|_| {
            PalwStateV2Error::NativeResource(crate::palw_native_resource_v1::NativeCoverageV1::unsupported::<NativeRowKey>(
                "legacy claim alias key",
                "allocator refused the fixed key",
            ))
        })?;
        borsh::to_writer(&mut encoded, &key).map_err(refuse)?;
        if route.aux.contains_key(&(KERNEL_AUX_TABLE, encoded)) {
            return Err(refuse("legacy ingress overlaps a rooted Positive claim"));
        }
        Ok(())
    }
}

/// Exact native aliases must be absent in EVERY old entry surface. A zero
/// unresolved counter alone is deliberately not accepted as evidence of this.
pub(super) fn reject_legacy_aliases(
    state: &PalwChainStateV2,
    a: &AssignmentRow,
    result: &MinerResultCommit,
) -> Result<(), PalwStateV2Error> {
    let claim = Hash64::from_bytes(result.claim_id().0.0);
    let job = Hash64::from_bytes(result.job.0);
    if state.claims.contains_key(&claim)
        || state.has_claim_for_job_v2(job)
        || state.panels.contains_key(&claim)
        || state.court_sessions.contains_key(&claim)
        || state.legacy_disputes.contains_key(&claim)
        || state.panel_liabilities.contains_key(&claim)
        || state.staged_tir_by_claim.contains_key(&claim)
        || state.staged_court_service_by_claim.contains_key(&claim)
        || state.open_courts_by_claim.get(&claim).is_some_and(|n| *n != 0)
        || state.has_funded_escrow_for_claim_v1(claim)
    {
        return Err(refuse("legacy claim/TFO/service/funds alias is not closed initial topology"));
    }
    if has_legacy_staged_alias_v2(&state.staged_courts, claim) || has_legacy_staged_alias_v2(&state.staged_courts, job) {
        return Err(refuse("actual staged native alias"));
    }
    let route = state.kernel_route_state_v1().ok_or_else(missing)?;
    if route
        .has_legacy_case_alias_v2(Some(&claim.as_bytes()), &job.as_bytes())
        .map_err(|why| crate::palw_kernel_route_v1::kernel_ledger_projection_state_error_v1(why, |_| missing()))?
    {
        return Err(refuse("kernel job/claim/OPV alias"));
    }
    if a.bundle.terms.empty_dependencies_id() != a.dependencies.digest {
        return Err(refuse("initial assigned topology requires exact empty dependencies"));
    }
    Ok(())
}

impl NativeAssignedCourtV2 {
    fn certification_session<'a>(
        &'a self,
        state: &PalwChainStateV2,
        ctx: &PalwBlockContextV2,
        backing: &'a NativeCommittedAssignedCaseV2,
    ) -> Result<NativeAssignedCaseSessionV2<'a>, PalwStateV2Error> {
        // The archive owns the authenticated Result and consent, never
        // a verdict. Re-read the entire live bundle on both sides of a vote.
        let original = backing.anchor();
        let (a, bundle, pin) = original.reopen(state, backing.assignment().id())?;
        let admission = backing.material();
        admission.check_row(&a).map_err(refuse)?;
        if &a != backing.assignment()
            || &pin != backing.pin()
            || self.court.result() != &bundle.result.result
            || bundle.case.unresolved_fraud != 0
        {
            return Err(refuse("actual replay before rows disagree"));
        }
        check_replayed_court_projection_v2(state, &bundle.case, self)?;
        let terminal = self.facts.last();
        let material = self.accepted_finish.ok_or_else(missing)?;
        let fact = terminal.ok_or_else(missing)?;
        if fact.case() != pin.case
            || fact.result() != pin.result
            || fact.scope() != pin.scope
            || fact.terminal().descriptor() != bundle.case.coverage
            || bundle.case.positive_witness != (fact.terminal_kind() == TerminalKindV2::PositivePassed).then_some(fact.witness())
        {
            return Err(refuse("actual checked terminal/coverage links"));
        }
        let origin = material.origin;
        if origin.accepted_daa > ctx.daa_score || origin.accepted_blue_score > ctx.blue_score {
            return Err(refuse("Finish material/origin"));
        }
        let latest = origin
            .accepted_daa
            .checked_add(admission.certification_policy.prosecution_window_daa)
            .ok_or_else(|| refuse("finite actual Final prosecution"))?;
        // The native release path starts strictly after the last decision.
        // Preserve the entire original refund window after that point.
        let refund_before = latest
            .checked_add(1)
            .and_then(|daa| daa.max(bundle.case.maturity_daa).checked_add(admission.assignment_policy.refund_window_daa))
            .ok_or_else(|| refuse("finite actual Final refund window"))?;
        if refund_before > a.bundle.terms.reserve_until_daa {
            return Err(refuse("actual Final exceeds original liability and refund reservation"));
        }
        let session = NativeAssignedCaseSessionV2 {
            root: state.state_root(),
            context: *ctx,
            assignment: a.id(),
            result: self.court.result(),
            original,
            case: bundle.case,
            head: pin.head,
            policy: &admission.certification_policy,
            terminal,
            material,
            positive_final: Some(origin),
            closed: ClosedAssignedFraudV2 { latest_decision_daa: latest, pending: false },
        };
        session.ensure_current(state, ctx)?;
        Ok(session)
    }
}

fn snapshot(
    court: &ContractCourtV2<TirCourtCheckerV2, PanelSignatureVerifierV2<NativeAssignedPanelAuthorityV2>>,
) -> crate::palw_positive_common_replay_v2::LocalCourtSnapshotV2 {
    crate::palw_positive_common_replay_v2::LocalCourtSnapshotV2 {
        status: court.status(),
        attempts: court.attempts(),
        cursor: court.cursor(),
        last_attempt: court.last_attempt(),
        charged_wire_bytes: court.charged_wire_bytes(),
        charged_elements: court.charged_elements(),
        charged_terms: court.charged_terms(),
        reserved_receipt_bytes: court.reserved_receipt_bytes(),
    }
}
struct NativeAssignedCourtAdvanceV2 {
    // The verifier only borrows this capability during the operation.
    // The accepted event owns its exact resolved author for row projection.
    panel: Option<NativeAssignedPanelStepV2>,
    before: crate::palw_positive_common_replay_v2::LocalCourtSnapshotV2,
    after: crate::palw_positive_common_replay_v2::LocalCourtSnapshotV2,
    outcome: crate::palw_positive_common_replay_v2::LocalCourtOutcomeV2,
}

impl NativeAssignedCourtAdvanceV2 {
    // Only the authenticated checker can end one attempt without ending the
    // Claim. A clock, carrier error or unadjudicable check cannot do so.
    fn rejected_attempt(&self) -> bool {
        use misaka_palw_positive_contract::messages::{ClaimStatus, WitnessStatus};
        let Some(mut attempt) = self.before.last_attempt else { return false };
        if attempt.status != WitnessStatus::Checking {
            return false;
        }
        attempt.status = WitnessStatus::Rejected;
        self.before.status == ClaimStatus::Pending
            && self.after.status == ClaimStatus::Pending
            && self.before.attempts == self.after.attempts
            && self.before.cursor == self.after.cursor
            && self.after.last_attempt == Some(attempt)
    }

    fn rejected_frame(&self) -> bool {
        use crate::{
            palw_positive_check_v2::CheckError,
            palw_positive_common_replay_v2::{LocalCourtErrorV2, LocalCourtOutcomeV2},
            palw_positive_contract_v2::AdapterError,
        };
        matches!(
            self.outcome,
            LocalCourtOutcomeV2::SemanticError(LocalCourtErrorV2::Check(AdapterError::Check(
                CheckError::PanelEvidence | CheckError::Binding | CheckError::Wire | CheckError::Order
            )))
        ) && self.rejected_attempt()
            && self.after.charged_wire_bytes > self.before.charged_wire_bytes
    }

    fn rejected_finish(&self) -> bool {
        matches!(self.outcome, crate::palw_positive_common_replay_v2::LocalCourtOutcomeV2::Finished(TerminalKindV2::WitnessRejected))
            && self.rejected_attempt()
            && self.after.charged_wire_bytes == self.before.charged_wire_bytes
    }

    fn project_usage(
        &self,
        usage: AggregateUsage,
        budget: &misaka_palw_positive_contract::messages::AggregateBudget,
    ) -> Result<AggregateUsage, PalwStateV2Error> {
        let next = crate::palw_positive_common_source_replay_v2::CourtUsageDeltaV2::between(Some(self.before), self.after)
            .and_then(|delta| delta.apply_to(usage))
            .map_err(refuse)?;
        next.validate(budget).map_err(refuse)?;
        Ok(next)
    }
}

pub(super) fn assigned_prover_rows_v2(
    aux: &std::collections::BTreeMap<(u8, Vec<u8>), Vec<u8>>,
    prefix: Vec<u8>,
) -> impl Iterator<Item = (&[u8], &[u8])> {
    use misaka_palw_positive_contract::native::KERNEL_AUX_TABLE;

    aux.range((KERNEL_AUX_TABLE, prefix.clone())..)
        .take_while(move |((table, key), _)| *table == KERNEL_AUX_TABLE && key.starts_with(&prefix))
        .map(|((_, key), bytes)| (key.as_slice(), bytes.as_slice()))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AssignedProverUseV2<'a> {
    Witness,
    Frame(&'a AcceptedMaterial),
    SourceRequest,
}

impl AssignedProverUseV2<'_> {
    // Multiple registered bonds may have the same signing key. The
    // authenticated opening owns subsequent frames, even after retirement.
    // Only the incumbent can take on new work.
    fn selects(self, retired: bool, admission: &AcceptedMaterial) -> bool {
        match self {
            Self::Frame(original) => original == admission,
            Self::Witness | Self::SourceRequest => !retired,
        }
    }
}

fn same_initial_prover(
    a: &AssignmentRow,
    original: &misaka_palw_positive_contract::assignment::rows::AssignmentRoleRow,
    current: &misaka_palw_positive_contract::assignment::rows::AssignmentRoleRow,
) -> bool {
    let mut expected = original.clone();
    expected.retired = current.retired;
    expected == *current && expected.assignment == a.id() && expected.bundle == a.bundle.id() && expected.origin == a.origin
}

/// Resolve the literal original or accepted funded op13 role in the ACTUAL
/// prefix. Historical replay calls with carriage.prefix_state(), never a later
/// state, and a retired actor cannot buy a replacement global Court budget.
fn find_prover_step(
    state: &PalwChainStateV2,
    a: &AssignmentRow,
    material: &AssignmentAdmissionMaterialV2,
    author: PrincipalId,
    origin: AcceptedOrigin,
    purpose: AssignedProverUseV2<'_>,
    original: &misaka_palw_positive_contract::assignment::rows::AssignmentRoleRow,
) -> Result<Option<NativeAssignedPanelStepV2>, PalwStateV2Error> {
    use misaka_palw_positive_contract::assignment::{AssignmentRoleV2, rows::AssignmentRoleAuthorizationV2};
    use misaka_palw_positive_contract::rows::NativeRowValue;

    let route = state.kernel_route_state_v1().ok_or_else(missing)?;
    let assignment = a.id();
    let mut resolved = None;
    let mut count = 0u32;
    let mut requests = TirNativeRequestsV1::new();
    requests.exact_v1::<u8>(1024).map_err(PalwStateV2Error::NativeResource)?;
    requests
        .exact_v1::<u8>(misaka_palw_positive_contract::rows::MAX_NATIVE_KEY_BYTES as u64)
        .map_err(PalwStateV2Error::NativeResource)?;
    let range_owner =
        reserve_native_pending_requests_v1(requests.bytes_v1()).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(|| {
            PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<NativeRowKey>(
                "assigned Case prover role range",
                "actual checker is not armed",
            ))
        })?;
    let mut prefix = NativeRowKey::AssignmentRole { assignment, role: AssignmentRoleV2::Prover, bond: a.bundle.terms.prover }.encode();
    range_owner.materialized_v1();
    // The canonical last field is the outpoint (64-byte txid and u32 index).
    // Keep AssignmentId AND role in the prefix before entering the ordered map.
    prefix.truncate(prefix.len() - (64 + 4));
    let mut head = crate::palw_positive_rows_v2::assignment::ProverHead::default();
    for (key, bytes) in assigned_prover_rows_v2(&route.aux, prefix) {
        count = count.checked_add(1).ok_or_else(|| refuse("role count overflow"))?;
        if count > material.assignment_policy.max_role_candidates {
            return Err(refuse("bounded native role candidates"));
        }
        let value = NativeRowValue::decode(key, bytes).map_err(refuse)?;
        let NativeRowBody::AssignmentRole(role) = value.body else {
            return Err(refuse("role key/value"));
        };
        if role.assignment != assignment || role.role != AssignmentRoleV2::Prover {
            return Err(refuse("foreign native prover role key/value"));
        }
        head.observe(&role, a.origin).map_err(refuse)?;
        if misaka_palw_positive_contract::identity::principal(&role.key) != author {
            continue;
        }
        if role.bond == a.bundle.terms.prover {
            // The selected Open verified all three signatures. Require
            // exactly that signed image at this event, including the key,
            // reservation, admission and lease. Only retirement may differ.
            if !same_initial_prover(a, original, &role) {
                return Err(refuse("changed original prover at Case event"));
            }
        } else {
            role.authenticate(a).map_err(refuse)?;
        }
        if !assignment_tx_precedes_v2(role.origin, origin) {
            return Err(refuse("role begins after the actual event prefix"));
        }
        // Authenticate all matching role originals before narrowing the
        // choice. This preserves the historical signature count.
        if !purpose.selects(role.retired, &role.admission) {
            continue;
        }
        let registered = state
            .bond(&PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_bytes(role.bond.transaction.0), role.bond.index)))
            .ok_or_else(missing)?;
        if registered.pubkey.as_slice() != role.key.as_slice() {
            return Err(refuse("actual registered work key differs"));
        }
        let limits = match &role.authorization {
            AssignmentRoleAuthorizationV2::Initial => ProverLimits::initial(&a.prover_consent),
            AssignmentRoleAuthorizationV2::Joined(join) => {
                let NativeRowBody::AssignmentProverFunding(funding) =
                    required(state, NativeRowKey::AssignmentProverFunding { assignment: a.id(), prover: role.bond })?
                else {
                    return Err(refuse("joined prover has no actual separate purpose account"));
                };
                crate::palw_positive_assignment_funds_v2::check_join_owner_v2(a, &role, &funding).map_err(refuse)?;
                if !matches!(purpose, AssignedProverUseV2::Frame(_)) && material.funding_relay.requires_relay() {
                    let end = super::positive_assignment_funds::successor::join_refund_before(
                        a.source_consent.budget.retention_until,
                        material.assignment_policy.refund_window_daa,
                        a.bundle.terms.reserve_until_daa,
                    )
                    .ok_or_else(missing)?;
                    super::positive_assignment_funds::successor::selected_join_capital(
                        &PositiveRowsV2::new(state),
                        a,
                        end,
                        &role,
                        &funding,
                    )
                    .ok_or_else(missing)?;
                }
                if !matches!(purpose, AssignedProverUseV2::Frame(_)) && funding.current_outpoint.is_none() {
                    return Err(refuse("drained prover account cannot accept new work"));
                }
                ProverLimits::joined(join)
            }
        };
        let before_daa = limits.before_daa;
        let max_signed_bytes = limits
            .packet_limit(material.positive_policy.max_frame_bytes)
            .ok_or_else(|| refuse("original signed prover packet cap"))?;
        if origin.accepted_daa >= before_daa && purpose == AssignedProverUseV2::SourceRequest {
            continue;
        }
        if origin.accepted_daa >= before_daa || resolved.is_some() {
            return Err(refuse("prover opportunity/ambiguous registered author"));
        }
        resolved = Some(NativeAssignedPanelStepV2 {
            result: match a.status {
                AssignmentStatusV2::Consumed { result, .. } => result,
                _ => return Err(refuse("unconsumed role")),
            },
            author,
            key: role.key,
            max_signed_bytes,
            limits,
            admission: role.admission,
            origin,
        });
    }
    let active = head.finish().map_err(refuse)?;
    if !assignment_tx_precedes_v2(active, origin) {
        return Err(refuse("active prover is outside the actual Case event prefix"));
    }
    Ok(resolved)
}

impl NativeAssignedCaseCacheV2 {
    /// Advances the SAME real global Court, with A1 authentication/evaluation.
    /// Caller must own event work/heap, exact current root/head and native raw
    /// acceptance. Any failure after mutation drops this cache and restores the
    /// enclosing native checkpoint; there is no reusable prepared-row DTO.
    fn advance_court(
        &mut self,
        state: &PalwChainStateV2,
        ctx: &PalwBlockContextV2,
        action: &PositiveAssignmentRawActionV2,
        body: &crate::palw_positive_court_v2::coordinator::native_body::PositiveNativeBodyV2,
    ) -> Result<NativeAssignedCourtAdvanceV2, PalwStateV2Error> {
        if state.state_root() != self.root
            || self.context != *ctx
            || action.origin().accepting_block.0 != ctx.block.as_bytes()
            || action.origin().accepted_daa != ctx.daa_score
            || action.origin().accepted_blue_score != ctx.blue_score
            || !canonical_equal(body, action.transaction().payload.get(3..).ok_or_else(missing)?)
        {
            return Err(refuse("actual native Case current prefix/raw operation"));
        }
        self.checker.advance(state, (&self.assignment, &self.material, self.pin), action.origin(), body, None)
    }
}

impl NativeAssignedCourtV2 {
    fn advance(
        &mut self,
        state: &PalwChainStateV2,
        (assignment, material, pin): (&AssignmentRow, &AssignmentAdmissionMaterialV2, CaseJournalPinV2),
        origin: AcceptedOrigin,
        body: &crate::palw_positive_court_v2::coordinator::native_body::PositiveNativeBodyV2,
        retained: Option<&crate::palw_positive_contract_v2::RetainedWitnessSignature>,
    ) -> Result<NativeAssignedCourtAdvanceV2, PalwStateV2Error> {
        use crate::palw_positive_common_replay_v2::{LocalCourtErrorV2, LocalCourtOutcomeV2 as Outcome};
        use crate::palw_positive_court_v2::coordinator::{
            carrier::PanelPacketSignatureV2,
            contract::{CandidateOpenV2, CourtErrorV2},
            native_body::PositiveNativeOperationV2 as Op,
            record_ingress::preflight_witness_record_v2,
        };
        use misaka_palw_positive_contract::wire::EvidenceFrame;
        let before = snapshot(&self.court);
        let semantic = |error| -> Result<Outcome, PalwStateV2Error> {
            let error = match error {
                CourtErrorV2::Check(error) => LocalCourtErrorV2::Check(error),
                CourtErrorV2::Contract(error) => LocalCourtErrorV2::Contract(error),
                CourtErrorV2::Closed => LocalCourtErrorV2::Closed,
                other => return Err(refuse(other)),
            };
            Ok(Outcome::SemanticError(error))
        };
        let outcome = match &body.operation {
            Op::WitnessCommit { witness, panel_signature, .. } => {
                let NativeRowBody::Case(current) = required(state, NativeRowKey::Case(pin.case))? else {
                    return Err(missing());
                };
                crate::palw_positive_assignment_funds_v2::remaining_assignment_attempts_v2(
                    assignment.prover_consent.max_attempts,
                    assignment.source_consent.budget.witness_attempts,
                    current.service.budget.witness_attempts.min(material.positive_policy.max_attempts),
                    current.usage.witness_attempts,
                )
                .map_err(refuse)?;
                let step = find_prover_step(
                    state,
                    assignment,
                    material,
                    witness.author,
                    origin,
                    AssignedProverUseV2::Witness,
                    &self.original_prover,
                )?
                .ok_or_else(missing)?;
                let limits = self.record_limits;
                let record = preflight_witness_record_v2(self.court.result(), body, limits.max_record_bytes).map_err(refuse)?;
                let usage = step
                    .opening(self.prover_usage, record.record_bytes().len() as u64)
                    .ok_or_else(|| refuse("witness exceeds the original prover's attempt or submission limit"))?;
                let key = step.key;
                *self.authority.step.borrow_mut() = Some(step);
                let context = self
                    .prepared
                    .authenticate_record_at(witness.clone(), record.record_bytes(), limits, &key, panel_signature, retained)
                    .map_err(refuse)?;
                match self.court.open_prepared_candidate(witness.clone(), &key, panel_signature, context, origin.accepted_daa) {
                    Ok(CandidateOpenV2::Opened) => {
                        self.prover_usage = Some(usage);
                        Outcome::CandidateOpened
                    }
                    Ok(CandidateOpenV2::AlreadyActive) => {
                        return Err(refuse("fully idempotent candidate has no new journal event"));
                    }
                    Err(error) => semantic(error)?,
                }
            }
            Op::ExactFrame { frame, panel_signature } => {
                let frame = EvidenceFrame::decode(frame, material.positive_policy.max_frame_bytes).map_err(refuse)?;
                let header = frame.header();
                let active = self.court.last_attempt().ok_or_else(|| refuse("frame without active candidate"))?;
                if header.case != pin.case
                    || header.result != pin.result
                    || header.witness != active.witness
                    || header.relation_count != 1
                    || header.first_relation != self.court.cursor()
                {
                    return Err(refuse("foreign/future/repeated exact frame"));
                }
                let NativeRowBody::Witness(witness) = required(state, NativeRowKey::Witness(active.witness))? else {
                    return Err(refuse("actual witness row"));
                };
                if !self.court.matches_opened_witness(&witness.witness, &witness.panel_key, &witness.panel_signature) {
                    return Err(refuse("frame changed the authenticated opening witness"));
                }
                let opened = self.prover_usage.ok_or_else(missing)?;
                if witness.role_assignment != opened.admission || witness.origin != opened.opened {
                    return Err(refuse("frame differs from the accepted prover or opening position"));
                }
                let step = find_prover_step(
                    state,
                    assignment,
                    material,
                    witness.witness.author,
                    origin,
                    AssignedProverUseV2::Frame(&opened.admission),
                    &self.original_prover,
                )?
                .ok_or_else(missing)?;
                if step.key != witness.panel_key
                    || witness.witness.id() != active.witness
                    || witness.witness.author != active.author
                    || witness.witness.attempt != active.ordinal
                {
                    return Err(refuse("exact frame work key or original candidate substitution"));
                }
                let usage = step
                    .frame(opened, witness.role_assignment, witness.origin, frame.signed_wire_bytes())
                    .ok_or_else(|| refuse("frame differs from original prover admission, start or submission limit"))?;
                let signature = PanelPacketSignatureV2 { key: step.key, signature: *panel_signature };
                *self.authority.step.borrow_mut() = Some(step);
                let result = match self.court.submit_frame(frame, &signature, origin.accepted_daa) {
                    Ok(()) => Outcome::FrameChecked,
                    Err(error) => semantic(error)?,
                };
                // Keep the submission charge even if this signed frame
                // ends the attempt. observe rejects all other refusals.
                if self.court.charged_wire_bytes() > before.charged_wire_bytes {
                    self.prover_usage = Some(usage);
                }
                result
            }
            Op::Finish { case, result, witness } => {
                if *case != pin.case || *result != pin.result || self.court.last_attempt().map(|a| a.witness) != Some(*witness) {
                    return Err(refuse("Finish exact active candidate"));
                }
                match self.court.finish(origin.accepted_daa) {
                    Ok(fact) => {
                        if self.facts.len() as u64 >= u64::from(material.positive_policy.max_attempts)
                            || self.facts.len() == self.facts.capacity()
                        {
                            return Err(refuse("actual finite fact capacity"));
                        }
                        let kind = fact.terminal_kind();
                        self.facts.push(fact);
                        Outcome::Finished(kind)
                    }
                    Err(error) => semantic(error)?,
                }
            }
            Op::Expire { case, result } => {
                if *case != pin.case || *result != pin.result {
                    return Err(refuse("Expire Case identity"));
                }
                match self.court.expire_pending_v2(origin.accepted_daa) {
                    Ok(()) => Outcome::Expired,
                    Err(error) => semantic(error)?,
                }
            }
            Op::SourceRequest { request, .. } => {
                if request.case != pin.case {
                    return Err(refuse("source request Case"));
                }
                Outcome::External
            }
            Op::SourceResponse { case, .. } => {
                if *case != pin.case {
                    return Err(refuse("source response Case"));
                }
                Outcome::External
            }
            Op::ResultAdmission { .. } => {
                return Err(refuse("assigned admission must be genuine op9"));
            }
            Op::PositiveCourtAttestation { .. } => {
                return Err(refuse("P owner handles actual op7"));
            }
        };
        let panel = self.authority.finish_step();
        let after = snapshot(&self.court);
        if matches!(outcome, Outcome::SemanticError(_)) && before == after {
            return Err(refuse("uncharged checker refusal is not a native event"));
        }
        let event = NativeAssignedCourtAdvanceV2 { panel, before, after, outcome };
        self.services.observe(&event, &body.operation, origin)?;
        self.check_service_reserve(assignment, material)?;
        Ok(event)
    }
}

/// Borrowed index over real committed archive bytes. This validates native
/// boundary/input provenance BEFORE the generic local journal checker. It never
/// treats absent/pruned data as an empty Case, and never clones global states.
struct NativeAssignedArchiveV2<'a> {
    backing: &'a NativeCommittedAssignedCaseV2,
    records: Vec<(Digest, usize)>,
    limits: CaseJournalLimits,
    _index_lease: NativeDemandLeaseV1,
}
impl<'a> NativeAssignedArchiveV2<'a> {
    fn new(
        current: &PalwChainStateV2,
        backing: &'a NativeCommittedAssignedCaseV2,
        rooted: &PositiveRowBundleV2,
        limits: CaseJournalLimits,
    ) -> Result<Self, PalwStateV2Error> {
        limits.validate().map_err(refuse)?;
        backing.material().check_row(backing.assignment()).map_err(refuse)?;
        let count = backing.records().len() as u64;
        if count == 0
            || count != backing.pin().head.sequence
            || count > u64::from(backing.material().assignment_policy.max_history_frames)
        {
            return Err(refuse("missing/noncomplete native Case archive"));
        }
        let mut q = TirNativeRequestsV1::new();
        q.exact_v1::<(Digest, usize)>(count).map_err(PalwStateV2Error::NativeResource)?;
        let lease = reserve_native_pending_requests_v1(q.bytes_v1()).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(|| {
            PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<Self>(
                "assigned Case archive",
                "actual native replay index lease is absent",
            ))
        })?;
        let mut records = Vec::new();
        records.try_reserve_exact(backing.records().len()).map_err(|_| refuse("native Case index allocation"))?;
        if records.capacity() > backing.records().len() {
            return Err(PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<Self>(
                "assigned Case archive",
                "actual replay index exceeds preflight",
            )));
        }
        lease.materialized_v1();
        let mut last: Option<CaseJournalPinV2> = None;
        let mut total = 0u64;
        for (index, archived) in backing.records().iter().enumerate() {
            total = total
                .checked_add(archived.raw().len() as u64)
                .filter(|n| *n <= backing.material().positive_policy.max_case_journal_bytes)
                .ok_or_else(|| refuse("actual full native Case archive bytes"))?;
            let record = CaseJournalRecordView::decode(archived.raw(), limits).map_err(refuse)?;
            let header = record.header();
            if header.sequence != index as u64 + 1
                || header.previous != last.map_or(Digest([0; 64]), |p| p.head.head)
                || header.scope != backing.pin().scope
                || header.case != backing.pin().case
                || header.result != backing.pin().result
                || header.origin != archived.carriage().origin()
            {
                return Err(refuse("actual native archive scope/link/origin"));
            }
            if let Some(prior) = last.map(|p| p.head.history.origin) {
                if !assignment_tx_precedes_v2(prior, header.origin) {
                    return Err(refuse("archive actual accepted-prefix ordering"));
                }
            }
            if index > 0 && record.aux_count() != 1 {
                return Err(refuse("unexpected auxiliary material after BindResult"));
            }
            Self::check_carriage(current, backing, rooted, record, archived.carriage(), last.as_ref())?;
            let pin = CaseJournalPinV2::from_record(record);
            records.push((pin.head.head, index));
            last = Some(pin);
            if index + 1 == backing.records().len() && &pin != backing.pin() {
                return Err(refuse("native archive latest pin"));
            }
        }
        records.sort_unstable_by_key(|(head, _)| *head);
        if records.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(refuse("native Case record identity collision/duplicate"));
        }
        Ok(Self { backing, records, limits, _index_lease: lease })
    }
    fn check_carriage(
        current: &PalwChainStateV2,
        backing: &NativeCommittedAssignedCaseV2,
        rooted: &PositiveRowBundleV2,
        record: CaseJournalRecordView<'_>,
        carriage: &NativeAcceptedCaseCarriageV2,
        previous: Option<&CaseJournalPinV2>,
    ) -> Result<(), PalwStateV2Error> {
        use crate::palw_positive_assignment_case_material_v2::{AssignmentCaseBoundaryV2, initial_assigned_case_bind_header_v2};
        let tx = carriage.transaction();
        let h = record.header();
        if !tx.id_is_current()
            || crate::hashing::tx::id(tx).as_bytes() != h.origin.carrier_transaction.0
            || h.origin.event_ordinal != 0
            || !assigned_case_native_carrier_matches_v2(tx, record)
        {
            return Err(refuse("literal native carrier/origin"));
        }
        let mut boundary = None;
        for aux in record.aux() {
            // A bounded fixed decode is safe before choosing the exact semantic
            // domain. Arbitrary equal-length data cannot match its committed id.
            if let Ok(value) = AssignmentCaseBoundaryV2::decode(aux.preimage())
                && value.material() == aux.material()
                && value.case == h.case
                && value.origin == h.origin
                && boundary.replace(value).is_some()
            {
                return Err(refuse("duplicate native Case boundary"));
            }
        }
        let boundary = boundary.ok_or_else(missing)?;
        let prefix = carriage.prefix_state().map_err(|_| missing())?;
        if boundary.pre_event_root.0 != prefix.state_root().as_bytes()
            || boundary.selected_parent.0 != carriage.selected_parent().as_bytes()
        {
            return Err(refuse("native actual executed-prefix boundary root/lineage"));
        }
        boundary.check_populated_data(tx, carriage.entries(), carriage.fee()).map_err(refuse)?;
        if h.sequence == 1 {
            let id = backing.assignment().id();
            let NativeRowBody::AssignmentUse(use_row) = required(current, NativeRowKey::AssignmentUse(id))? else {
                return Err(refuse("actual initial Case has no AssignmentUse row"));
            };
            let bind = initial_assigned_case_bind_header_v2(record, boundary, &use_row).map_err(refuse)?;
            let NativeRowBody::AssignmentJournalFrame(frame) =
                required(current, NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal: bind.ordinal })?
            else {
                return Err(refuse("actual initial Case has no BindResult frame"));
            };
            if frame.header != bind {
                return Err(refuse("initial Case differs from the rooted BindResult frame"));
            }
            // The current pre-event Assignment can be cancelled/consumed only
            // after this exact op9; a final saved Use is not historical authority.
            let bind_prefix = backing.original_result_prefix_v2(current, bind, boundary)?;
            let a = assignment(bind_prefix, backing.assignment().id())?;
            if a.status != AssignmentStatusV2::Open
                || a.bundle != backing.assignment().bundle
                || PositiveRowsV2::new(prefix).read(NativeRowKey::Case(h.case)).map_err(refuse)?.is_some()
                || PositiveRowsV2::new(prefix).read(NativeRowKey::AssignmentUse(a.id())).map_err(refuse)?.is_some()
            {
                return Err(refuse("original op9 pre-event Assignment/Case state"));
            }
        } else {
            let (_, bundle, pin) = linked_bundle(prefix, backing.assignment().id(), Some(rooted))?;
            if Some(&pin) != previous
                || pin.head.head != h.previous
                || pin.head.sequence.checked_add(1) != Some(h.sequence)
                || bundle.result.result.id() != h.result
            {
                return Err(refuse("actual historical event prefix differs from linked Case"));
            }
        }
        Ok(())
    }
    fn archived(&self, head: Digest) -> Result<&NativeCommittedCaseRecordV2, PalwStateV2Error> {
        let at = self.records.binary_search_by_key(&head, |(id, _)| *id).map_err(|_| missing())?;
        self.backing.records().get(self.records[at].1).ok_or_else(missing)
    }
}
impl CaseJournalSourceV2 for NativeAssignedArchiveV2<'_> {
    type Error = PalwStateV2Error;
    fn with_record<T>(&self, head: Digest, max_bytes: u64, visit: impl FnOnce(&[u8]) -> T) -> Result<T, Self::Error> {
        let record = self.archived(head)?;
        if record.raw().len() as u64 > max_bytes || max_bytes > self.limits.max_record_bytes {
            return Err(refuse("native Case source byte cap"));
        }
        Ok(visit(record.raw()))
    }
}

// The selected binding may add exactly one field to the pair from the
// funding transaction's executed prefix. Each account checks its own
// purpose, reservation and horizon before sharing signature verification.
enum RelayOrigin<'a> {
    Poster(&'a PalwChainStateV2),
    JoinRotation(&'a PalwChainStateV2),
    InitialCase(&'a NativeCommittedAssignedCaseV2),
}

#[inline(never)]
fn check_recovered_relay_v2(
    state: &PalwChainStateV2,
    origin: RelayOrigin<'_>,
    funding: misaka_palw_positive_contract::rows::NativeOutpoint,
    (maximum_heap, maximum_work): (u64, u64),
    schedule: &crate::palw_positive_assignment_resources_v2::AssignmentWorkScheduleV2,
    check: impl FnOnce(
        &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayAuthorizationRowV2,
        &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayCustodyRowV2,
    ) -> Result<(), PalwStateV2Error>,
) -> Result<u64, PalwStateV2Error> {
    use crate::palw_positive_funding_relay_v2::{FundingRelayBodyErrorV2, verify_funding_relay_package_signatures_v2};
    use misaka_palw_positive_contract::{
        assignment::funding_relay::FundingRelayRegistrationBodyV2,
        rows::{MAX_NATIVE_KEY_BYTES, NativeRowValue},
    };
    let unavailable = || {
        PalwStateV2Error::NativeContextUnavailable(
            crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::CapacityUnavailable,
        )
    };
    let mut quote = TirNativeRequestsV1::new();
    quote.exact_v1::<NativeRowValue>(4).map_err(PalwStateV2Error::NativeResource)?;
    quote.exact_v1::<FundingRelayRegistrationBodyV2>(1).map_err(PalwStateV2Error::NativeResource)?;
    quote.exact_v1::<u8>((2 * MAX_NATIVE_KEY_BYTES) as u64).map_err(PalwStateV2Error::NativeResource)?;
    let scratch = quote.bytes_v1();
    let signature_heap = maximum_heap.checked_sub(scratch).ok_or_else(unavailable)?;
    let lease = reserve_native_pending_requests_v1(scratch).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(unavailable)?;
    // C is always read from this archive's immutable first carriage.
    // Never share an R2 or the Poster registration via this slot.
    use misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2;
    let (purpose, bind_prefix, original) = match origin {
        RelayOrigin::Poster(prefix) => (RelayFundingPurposeV2::PosterA, prefix, None),
        RelayOrigin::JoinRotation(prefix) => (RelayFundingPurposeV2::ProverJoin, prefix, None),
        RelayOrigin::InitialCase(backing) => {
            if funding != backing.anchor().funding.original_outpoint {
                return Err(refuse("foreign Case relay original"));
            }
            let bind = backing.records().first().ok_or_else(missing)?.carriage();
            (RelayFundingPurposeV2::CaseC, bind.prefix_state().map_err(|_| missing())?, Some(&backing.signatures().case_relay))
        }
    };
    let authorization = NativeRowKey::FundingRelayAuthorization { funding, purpose };
    let custody = NativeRowKey::FundingRelayCustody { funding, purpose };
    let NativeRowBody::FundingRelayAuthorization(auth) = required(bind_prefix, authorization)? else {
        return Err(missing());
    };
    let NativeRowBody::FundingRelayCustody(pending) = required(bind_prefix, custody)? else {
        return Err(missing());
    };
    let NativeRowBody::FundingRelayAuthorization(current_auth) = required(state, authorization)? else {
        return Err(missing());
    };
    let NativeRowBody::FundingRelayCustody(mut current) = required(state, custody)? else {
        return Err(missing());
    };

    check(&current_auth, &current)?;
    if current.binding.take().is_none() || current != pending || current_auth != auth {
        return Err(refuse("recovered funding relay differs from the literal pending pair"));
    }
    let body = pending.registration_body(&auth);
    lease.materialized_v1();
    let work = schedule
        .court_body_work(scratch)
        .and_then(|decode| {
            schedule.court_operation_work(2, 4, 0, 0).and_then(|check| {
                decode.checked_add(check).ok_or(crate::palw_positive_assignment_resources_v2::AssignmentResourceErrorV2::Budget)
            })
        })
        .map_err(refuse)?;
    let remaining_work = maximum_work.checked_sub(work).ok_or_else(|| match purpose {
        RelayFundingPurposeV2::CaseC => refuse("Case relay replay work cap"),
        _ => unavailable(),
    })?;
    let maximum = signature_heap.min(auth.quote.usage.heap_bytes);
    let fault = |why| match why {
        FundingRelayBodyErrorV2::Native(why) => PalwStateV2Error::NativeResource(why),
        FundingRelayBodyErrorV2::Contract(why) => refuse(why),
    };
    // Always compare both selected rows with the immutable pending pair
    // above. Keep the full work and workspace limits on every pass.
    if original.and_then(|slot| slot.get()) == Some(&funding) {
        drop(crate::palw_positive_funding_relay_v2::funding_relay_signature_workspace_v2(maximum).map_err(fault)?);
    } else {
        verify_funding_relay_package_signatures_v2(&body, &auth.payer_key, maximum).map_err(fault)?;
        if let Some(slot) = original {
            let _ = slot.set(funding);
        }
    }
    Ok(remaining_work)
}

/// A paid J may have rotated again. Reopen the pending package at the
/// debit, its actual binding before the next Assignment control, and the
/// same pair at its next spend (or the selected tip for the last payment).
pub(super) fn check_recovered_join_rotation_v2(
    (prefix, installed, post): (&PalwChainStateV2, &PalwChainStateV2, &PalwChainStateV2),
    assignment: &AssignmentRow,
    current: &misaka_palw_positive_contract::assignment::rows::AssignmentProverFundingRow,
    predecessor: misaka_palw_positive_contract::rows::NativeOutpoint,
    refund_before: u64,
    limits: (u64, u64),
    schedule: &crate::palw_positive_assignment_resources_v2::AssignmentWorkScheduleV2,
) -> Result<u64, PalwStateV2Error> {
    let next = current.current_outpoint.ok_or_else(missing)?;
    let last = current.last_settlement.ok_or_else(missing)?;
    if !std::ptr::eq(installed, post) {
        super::positive_assignment_funds::settlement::archive::retained_pair(
            &installed.kernel_route_state_v1().ok_or_else(missing)?.aux,
            &post.kernel_route_state_v1().ok_or_else(missing)?.aux,
            next,
            misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::ProverJoin,
            true,
        )?;
    }
    check_recovered_relay_v2(installed, RelayOrigin::JoinRotation(prefix), next, limits, schedule, |auth, custody| {
        super::positive_assignment_funds::successor::check_bound_join_relay_v2(
            assignment,
            current,
            auth,
            custody,
            Some(refund_before),
        )
        .map_err(refuse)?;
        let binding = custody.binding.ok_or_else(missing)?;
        if binding.origin != last.origin || binding.predecessor != Some(predecessor) || next == predecessor {
            return Err(refuse("personal R2 differs from its actual debit"));
        }
        Ok(())
    })
}

/// Rebind the original C relay against both its pending pre-op9 rows and
/// the current account. The pending pair comes from the committed F prefix.
fn check_recovered_case_relay_v2(
    state: &PalwChainStateV2,
    backing: &NativeCommittedAssignedCaseV2,
    assignment: &AssignmentRow,
    bundle: &PositiveRowBundleV2,
    minimum_service_cutoff: u64,
    (maximum_heap, maximum_work): (u64, u64),
    schedule: &crate::palw_positive_assignment_resources_v2::AssignmentWorkScheduleV2,
) -> Result<u64, PalwStateV2Error> {
    use misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayBindingV2;
    let account = &bundle.funding;
    let funding = account.original_outpoint;
    check_recovered_relay_v2(
        state,
        RelayOrigin::InitialCase(backing),
        funding,
        (maximum_heap, maximum_work),
        schedule,
        |auth, current| {
            current.check_pair(auth).map_err(refuse)?;
            if current.binding
                != Some(FundingRelayBindingV2 {
                    origin: account.funding_origin,
                    original_funding: funding,
                    predecessor: None,
                    original_contract: account.consent.id().0,
                    reservation: bundle.case.reservation,
                })
                || auth.payer_key != account.payer_key
                || !crate::palw_positive_assignment_funds_v2::relay_covers_refund_v2(
                    current.covered_until_daa(auth),
                    auth.policy.rollback_margin_daa,
                    assignment.source_consent.budget.retention_until,
                    Some(minimum_service_cutoff),
                )
            {
                return Err(refuse("recovered Case relay differs from the original binding or service horizon"));
            }
            crate::palw_positive_assignment_funds_v2::check_bound_initial_case_relay_v2(
                auth,
                assignment,
                bundle.result.result.id(),
                account,
            )
            .map_err(refuse)
        },
    )
}

impl AssignmentAdmissionMaterialV2 {
    /// The archive reader selects Open or the last actual A payment, never
    /// the last control (which can be a Join). Closed accounts need no R2.
    pub fn check_recovered_poster_relay_v2(
        &self,
        state: &PalwChainStateV2,
        assignment: &AssignmentRow,
        current: &misaka_palw_positive_contract::assignment::rows::AssignmentFundingRow,
        creator: &NativeAcceptedCaseCarriageV2,
        (heap, work): (u64, u64),
    ) -> Result<u64, PalwStateV2Error> {
        if !self.funding_relay.requires_relay() {
            return Ok(work);
        }
        use super::positive_assignment_funds::settlement::{poster_package, poster_progress, poster_relay_cursor};
        if self.assignment != assignment.id() || assignment.origin != self.origin {
            return Err(refuse("poster differs from the selected Open"));
        }
        let Some(funding) = poster_relay_cursor(assignment, current, creator.origin()).map_err(refuse)? else {
            return Ok(work);
        };
        let prefix = creator.prefix_state().map_err(|_| missing())?;
        let schedule = &self.native_preimages.source_policy.work;
        let (before, work) = if current.last_settlement.is_some() {
            let work = work.checked_sub(schedule.per_control).ok_or_else(source::capacity)?;
            let NativeRowBody::AssignmentFunding(prior) = required(prefix, NativeRowKey::AssignmentFunding(self.assignment))? else {
                return Err(refuse("poster predecessor is not an Assignment account"));
            };
            if !poster_progress(&prior, current) {
                return Err(refuse("poster rotation changed the original funding source"));
            }
            (Some(prior), work)
        } else {
            (None, work)
        };
        check_recovered_relay_v2(state, RelayOrigin::Poster(prefix), funding, (heap, work), schedule, |auth, custody| {
            if !poster_package(assignment, current, before.as_ref(), auth, custody).map_err(refuse)? {
                return Err(refuse("poster cursor has only pending custody"));
            }
            Ok(())
        })
    }
}

// The original op8 roles and pre-Bind C pair are immutable. This has no public
// writer, is not serialized, and is dropped with its immutable archive.
// Every read below derives the job and checks the original keys, terms
// and prefix from that same archive. Never retain a Court or spend verdict.
#[derive(Default)]
pub(super) struct OriginalSignaturesV2 {
    roles: std::sync::OnceLock<Result<(), crate::palw_positive_assignment_v2::AssignmentBindingErrorV2>>,
    case_relay: std::sync::OnceLock<misaka_palw_positive_contract::rows::NativeOutpoint>,
}

/// Authenticate the same initial checker that a cold Case replay will use.
/// The derivation uses the original registered program and job inputs before
/// op8, while payer identity comes from the actual state immediately before
/// op9. A stored coverage descriptor is only a comparison target.
fn prepare_initial_case_checker_v2(
    state: &PalwChainStateV2,
    backing: &NativeCommittedAssignedCaseV2,
    bundle: &AssignedCaseAnchorV2,
) -> Result<NativeAssignedCourtV2, PalwStateV2Error> {
    use crate::{
        palw_native_resource_v1::{NativeHeapV1, preflight_native_value_v1},
        palw_positive_assignment_material_v2::AssignmentSourceQuoteDescriptorV2,
        palw_positive_assignment_resources_v2::{AssignmentResourceErrorV2, ReservedAssignmentDerivedResourcesV2},
        palw_positive_court_v2::coordinator::assignment_body::{
            PositiveAssignmentNativeOperationV2 as Op, decode_assignment_body_v2, scan_assignment_body_v2,
        },
        palw_tir_class_v1::PalwTirLayoutV1,
    };

    let capacity = || {
        PalwStateV2Error::NativeContextUnavailable(
            crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::CapacityUnavailable,
        )
    };
    let reserve = |bytes| reserve_native_pending_requests_v1(bytes).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(capacity);
    let material = backing.material();
    let row = backing.assignment();
    let policy = &material.assignment_policy;
    let positive = &material.positive_policy;
    let physical = &material.native_preimages;
    let max_heap = positive.max_case_heap_bytes.min(policy.max_heap_bytes).min(physical.physical.max_heap_bytes);
    let retained = backing.native_heap_v1("retained initial Case archive");
    let retained = retained.bytes().ok_or(PalwStateV2Error::NativeResource(retained))?;
    let mut heap = max_heap.checked_sub(retained).ok_or_else(capacity)?;
    let rules = NativeAssignmentRulesV2::from_original_material_data_v2(row, material).map_err(refuse)?;
    let limits = rules.body_limits().map_err(refuse)?;
    let open = backing.open_carriage();
    let first = backing.records().first().ok_or_else(missing)?.carriage();
    let native_body = |tx: &crate::tx::Transaction| {
        tx.payload.get(..3) == Some(&[1, 0, 176]) && tx.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
    };
    if !native_body(open.transaction())
        || !native_body(first.transaction())
        || open.origin() != row.origin
        || first.origin() != bundle.result.origin
        || backing.pin().scope != bundle.result.result.scope
    {
        return Err(refuse("initial Case carrier origins and scope"));
    }
    let open_raw = &open.transaction().payload[3..];
    let bind_raw = &first.transaction().payload[3..];
    let open_shape = scan_assignment_body_v2(open_raw, limits).map_err(refuse)?;
    let bind_shape = scan_assignment_body_v2(bind_raw, limits).map_err(refuse)?;
    let decode_heap = open_shape
        .heap
        .checked_add(bind_shape.heap)
        .and_then(|n| n.checked_add((2 * size_of::<misaka_palw_positive_contract::rows::NativeRowValue>()) as u64))
        .ok_or_else(capacity)?;
    heap = heap.checked_sub(decode_heap).ok_or_else(capacity)?;
    let decode_lease = reserve(decode_heap)?;
    let open_body = decode_assignment_body_v2(open_raw, limits).map_err(refuse)?;
    let bind_body = decode_assignment_body_v2(bind_raw, limits).map_err(refuse)?;
    decode_lease.materialized_v1();
    let Op::AcceptCanonicalAssignment { bundle: signed, source, prover, signatures, layout } = &open_body.operation else {
        return Err(refuse("original op8 body"));
    };
    let Op::AdmitAssignedResult { assignment: id, payload } = &bind_body.operation else {
        return Err(refuse("original op9 body"));
    };
    if signed != &row.bundle
        || source != &row.source_consent
        || prover != &row.prover_consent
        || *id != row.id()
        || payload.result.case_id() != backing.pin().case
        || payload.result.id() != backing.pin().result
    {
        return Err(refuse("initial Case and original Assignment identities"));
    }
    let bind_prefix = first.prefix_state().map_err(|_| missing())?;
    let prior = assignment(bind_prefix, *id)?;
    if prior.status != AssignmentStatusV2::Open
        || prior.bundle != row.bundle
        || prior.admission_material != row.admission_material
        || prior.worker_key != row.worker_key
    {
        return Err(refuse("original op9 did not consume the same open Assignment"));
    }
    let NativeRowBody::AssignmentFunding(funding) = required(bind_prefix, NativeRowKey::AssignmentFunding(*id))? else {
        return Err(refuse("original Case payer row"));
    };
    if funding.authorization != row.bundle.funding || funding.funding_origin != row.origin {
        return Err(refuse("original Case payer identity"));
    }
    if !same_bind_signatures(bundle, payload, &row.worker_key, &funding.payer_key, first.origin()) {
        return Err(refuse("original Case signatures differ from the selected miner or payer"));
    }
    let qualified = crate::palw_positive_assignment_funds_v2::qualify_accepted_case_funding_output_v2(
        &prior,
        &funding,
        &payload.result,
        &payload.service,
        &payload.basis,
        &payload.consent,
        &funding.payer_key,
        first.transaction(),
        first.origin().accepted_daa,
    )
    .map_err(refuse)?;
    let rooted_funding = &bundle.funding;
    let [_, fee, capital, surplus] = qualified.initial_legs();
    if rooted_funding.original_outpoint != qualified.outpoint()
        || rooted_funding.initial_locked != qualified.amount()
        || [rooted_funding.fee.initial, rooted_funding.capital.initial, rooted_funding.surplus.initial]
            != [fee.initial, capital.initial, surplus.initial]
        || rooted_funding.liability != prior.liability
        || prior.liability != row.liability
        || bundle.case.liability != prior.liability
    {
        return Err(refuse("rooted Case funds differ from the actual accepted C output"));
    }
    // Verify accepted changes of prover before the checker consumes
    // Case events or derives any payable response from the selected tip.
    let mut remaining_work = positive.max_case_work.min(policy.max_replay_work);
    rules.check_prover_history_v2(state, backing, heap, &mut remaining_work)?;
    let layout_quote = preflight_native_value_v1::<PalwTirLayoutV1>(layout.as_slice(), layout.len() as u64).map_err(refuse)?;
    let layout_heap = layout_quote.logical_requests_v1();
    heap = heap.checked_sub(layout_heap).ok_or_else(capacity)?;
    let layout_lease = reserve(layout_heap)?;
    let layout: PalwTirLayoutV1 = borsh::from_slice(layout).map_err(refuse)?;
    layout_lease.materialized_v1();
    let open_prefix = open.prefix_state().map_err(|_| missing())?;
    let registered = open_prefix.tir_class_v1(&Hash64::from_bytes(row.bundle.terms.registered_class.0)).ok_or_else(missing)?;
    let prompt_form = registered.facts.prompt_ids_form(material.network_prompt_form);
    if prompt_form != material.class_prompt_form {
        return Err(refuse("original Case prompt commitment form"));
    }
    let reserved = ReservedAssignmentDerivedResourcesV2::derive(
        open_prefix,
        signed.terms,
        &layout,
        policy,
        positive,
        &physical.source_policy,
        material.network_prompt_form,
        heap,
    )
    .map_err(|why| match why {
        AssignmentResourceErrorV2::Native(why) => PalwStateV2Error::NativeResource(why),
        AssignmentResourceErrorV2::MissingNativeLease | AssignmentResourceErrorV2::ConstructionCap { .. } => capacity(),
        other => refuse(other),
    })?;
    let resources = reserved.resources();
    let binding = resources.binding();
    material.job.check_native(binding.job()).map_err(refuse)?;
    // signed, signatures and open_prefix come exclusively from the sealed
    // carriage above. No current-state argument participates in this check.
    (*backing.signatures().roles.get_or_init(|| binding.authenticate_bundle_roles(open_prefix, signed, signatures)))
        .map_err(refuse)?;
    // Rejoin the original A lock as well as C. Only the prover may
    // retire between Open and replay. No replacement acquires this payee.
    // Six role and bond lookups, two nonce reads and the selected A.
    // The archived transaction is hashed again when checking the lock.
    // Existing signature checks are not charged a second time.
    let schedule = &physical.source_policy.work;
    let controls = schedule.court_operation_work(0, 9, 0, 0).map_err(refuse)?;
    let bytes = u64::try_from(borsh::object_length(open.transaction()).map_err(refuse)?).map_err(refuse)?;
    let read = schedule.court_body_work(bytes).map_err(refuse)?;
    remaining_work = remaining_work.checked_sub(controls).and_then(|work| work.checked_sub(read)).ok_or_else(capacity)?;
    let NativeRowBody::AssignmentFunding(current) = required(state, NativeRowKey::AssignmentFunding(*id))? else {
        return Err(refuse("selected poster funding row"));
    };
    current.validate_shape().map_err(refuse)?;
    if !super::positive_assignment::inventory::same_poster_source_v2(&funding, &current) {
        return Err(refuse("selected poster differs from the original Case payer"));
    }
    super::positive_assignment::check_poster_open_v2(bind_prefix, open, row, &funding)?;
    crate::palw_positive_assignment_funds_v2::check_archived_assignment_funding_v2(
        signed,
        &funding,
        open.transaction(),
        &material.money,
    )
    .map_err(refuse)?;
    let (original_service, original_prover) =
        super::positive_assignment::inventory::selected_service_v2(state, open_prefix, row, &funding, signatures.as_flattened())?;
    binding.check_result(&payload.result).map_err(refuse)?;
    if material.source != AssignmentSourceQuoteDescriptorV2::from(resources.source_quote())
        || payload.basis.source_catalog != material.source.digest
        || payload.basis.policy != row.positive_policy
        || payload.basis.schedule != policy.case_fee_schedule
    {
        return Err(refuse("original Case source and policy"));
    }
    let (horizon, source_ledger) =
        super::positive_assignment::assignment_horizon_v2(&rules, signed, source, prover, resources, row.origin.accepted_daa)?;
    if bundle.case.reservation
        != crate::palw_positive_assignment_material_v2::assigned_case_reservation_v2(
            row,
            first.origin(),
            &bundle.case,
            &bundle.funding,
        )
    {
        return Err(refuse("recovered Case reservation differs from the actual Assignment, Result and original coin"));
    }
    let accepted_daa = first.origin().accepted_daa;
    let gate_c = rules.gate_c_clock(accepted_daa).map_err(refuse)?;
    horizon
        .check_case_source_floor_v2(
            &payload.service,
            &gate_c,
            policy.refund_window_daa,
            positive.max_attempts,
            resources.all_attempt_signed_frame_bytes_v2().map_err(refuse)?,
            source_ledger,
        )
        .map_err(refuse)?;
    horizon.check_case_maturity_v2(accepted_daa, bundle.case.maturity_daa, policy.refund_window_daa).map_err(refuse)?;
    if material.funding_relay.requires_relay() {
        remaining_work = check_recovered_case_relay_v2(
            state,
            backing,
            row,
            bundle,
            horizon.retention_until_daa,
            (heap, remaining_work),
            &physical.source_policy.work,
        )?;
    }
    if bundle.funding.basis != payload.basis
        || payload.basis.required_fee < horizon.case_money.fee
        || payload.basis.required_capital < horizon.case_money.capital
    {
        return Err(refuse("recovered Case funding or maturity differs from its original envelope"));
    }
    // The preparation retains another class, job, and plan while the original
    // derivation is still live. Reuse the typed program/StepSpace quote for
    // that second owner and reserve it before authenticating the Result.
    let derived_heap = reserved.allocation_quote().total_requests;
    let checker_heap = derived_heap.checked_add(size_of::<PreparedCheck>() as u64).ok_or_else(capacity)?;
    let fact_count = usize::try_from(positive.max_attempts.min(payload.service.budget.witness_attempts)).map_err(|_| capacity())?;
    let fact_heap = (fact_count as u64).checked_mul(size_of::<LocalCheckedCourtFactV2>() as u64).ok_or_else(capacity)?;
    let checker_heap = checker_heap
        .checked_add(fact_heap)
        .and_then(|n| n.checked_add(size_of::<NativeAssignedCourtV2>() as u64))
        .ok_or_else(capacity)?;
    if heap.checked_sub(derived_heap).is_none_or(|left| checker_heap > left) {
        return Err(capacity());
    }
    let lease = reserve(checker_heap)?;
    let prepared = PreparedCheck::for_assigned_case(
        binding.admission(),
        resources.class(),
        Hash64::from_bytes(binding.admission().artifact.0),
        binding.job(),
        prompt_form,
        resources.check_limits(),
        bundle,
    )
    .map_err(refuse)?;
    let coverage = prepared.descriptor();
    if coverage != bundle.case.coverage
        || coverage.mandatory_relations != payload.basis.mandatory_relations
        || coverage.profile != payload.basis.profile
    {
        return Err(refuse("independently prepared Case coverage differs from initial and rooted coverage"));
    }
    use crate::palw_positive_court_v2::coordinator::contract::CourtLimitsV2;
    let receipt_bytes = coverage.mandatory_relations.checked_mul(64).ok_or_else(capacity)?;
    let max_generated_heap_bytes = u64::from(payload.result.decode) * size_of::<u32>() as u64;
    let record_limits = crate::palw_positive_contract_v2::record::RecordLimits {
        max_record_bytes: positive
            .max_case_journal_bytes
            .min(crate::palw_positive_court_v2::coordinator::native_body::MAX_OPAQUE_BYTES_V2),
        max_generated_heap_bytes,
    };
    let authority = NativeAssignedPanelAuthorityV2 { step: Rc::new(RefCell::new(None)) };
    let court = ContractCourtV2::for_assigned_case(
        TirCourtCheckerV2,
        PanelSignatureVerifierV2::new(authority.clone()),
        binding.admission(),
        bundle,
        CourtLimitsV2 {
            max_attempts: fact_count as u32,
            max_total_wire_bytes: positive.max_all_attempt_bytes,
            max_part_bytes: positive.max_frame_bytes,
            max_receipt_bytes: receipt_bytes,
            max_reserved_elements: positive.max_all_attempt_elements,
            max_reserved_terms: positive.max_all_attempt_terms,
            deadline: horizon.court_before_daa,
        },
        first.origin().accepted_daa,
    )
    .map_err(refuse)?;
    let mut facts = Vec::new();
    facts.try_reserve_exact(fact_count).map_err(|_| capacity())?;
    if facts.capacity() > fact_count {
        return Err(capacity());
    }
    let check_limits = resources.check_limits();
    let source = reserved.into_source_geometry_v2(&payload.result).map_err(refuse)?;
    let checker_heap = checker_heap.checked_add(source.heap_bytes()).ok_or_else(capacity)?;
    lease.materialized_v1();
    Ok(NativeAssignedCourtV2 {
        original_service,
        original_prover,
        prepared,
        record_limits,
        authority,
        prover_usage: None,
        court,
        facts,
        accepted_finish: None,
        active_coverage: None,
        check_limits,
        source,
        source_requests: BTreeMap::new(),
        source_responses: BTreeMap::new(),
        source_ledger: None,
        services: closing::ServiceReplayV2::default(),
        fee_reserve: source::CaseFeeReserve::new(horizon.case_money.fee, source_ledger.first_receipt_fees())?,
        settled_source_fee: 0,
        source_reserve: AssignedSourceJournalReserveV2::EMPTY,
        derived_heap,
        checker_heap,
        available_heap: max_heap - retained,
        remaining_work,
        relay_envelope: match &material.funding_relay {
            crate::config::params::AssignmentFundingRelayProfileV2::RequiresRelayV2 { policy, .. } => {
                Some((horizon.retention_until_daa, policy.max_account_continuations))
            }
            crate::config::params::AssignmentFundingRelayProfileV2::CooperativeV1 => None,
        },
        candidate_heap: 0,
        candidate_lease: None,
        _lease: lease,
    })
}

impl NativeAssignedCourtV2 {
    fn opened_witness_rows_v2(
        &self,
        prefix: &PalwChainStateV2,
        prior: &CaseRow,
        body: &crate::palw_positive_court_v2::coordinator::native_body::PositiveNativeBodyV2,
        event: &NativeAssignedCourtAdvanceV2,
        origin: AcceptedOrigin,
    ) -> Result<(misaka_palw_positive_contract::rows::WitnessRow, misaka_palw_positive_contract::rows::CoverageRow), PalwStateV2Error>
    {
        use crate::palw_positive_assignment_case_material_v2::assigned_witness_record_materials_v2;
        use misaka_palw_positive_contract::rows::{CoverageRow, CoverageState, WitnessRow};
        let result = self.court.result();
        let checked = crate::palw_positive_court_v2::coordinator::record_ingress::preflight_witness_record_v2(
            result,
            body,
            self.record_limits.max_record_bytes,
        )
        .map_err(refuse)?;
        let record = checked.execution_record();
        let [record_header, generated_tokens] =
            assigned_witness_record_materials_v2(&record.header(), record.generated_bytes(), result.id(), result.decode, origin)
                .map_err(refuse)?;
        let witness = checked.witness();
        let role = event.panel.as_ref().ok_or_else(missing)?;
        if role.origin != origin || role.result != result.id() || role.author != witness.author {
            return Err(refuse("witness role and accepted operation differ"));
        }
        let witness_id = witness.id();
        if witness.plan != prior.coverage.plan
            || event.after.cursor != 0
            || event.after.last_attempt.is_none_or(|attempt| attempt.witness != witness_id)
            || PositiveRowsV2::new(prefix).read(NativeRowKey::Witness(witness_id)).map_err(refuse)?.is_some()
            || PositiveRowsV2::new(prefix).read(NativeRowKey::Coverage(witness_id)).map_err(refuse)?.is_some()
        {
            return Err(refuse("checked witness differs from the Case plan or existing attempt"));
        }
        let coverage = CoverageRow {
            witness: witness_id,
            case: prior.case,
            result: prior.result,
            plan: witness.plan,
            mandatory_relations: prior.coverage.mandatory_relations,
            next_relation: 0,
            frame_bytes: 0,
            signatures: 0,
            elements: 0,
            terms: 0,
            state: CoverageState::Checking,
            last_event: origin,
        };
        let witness = WitnessRow {
            witness: witness.clone(),
            panel_key: role.key,
            panel_signature: *checked.panel_signature(),
            origin,
            record_header,
            generated_tokens,
            role_assignment: role.admission,
        };
        Ok((witness, coverage))
    }
}

fn exact_frame_rows_v2(
    mut coverage: CoverageRow,
    checked: Option<misaka_palw_positive_contract::identity::EvidencePartId>,
    event: &NativeAssignedCourtAdvanceV2,
    frame_bytes: u64,
    origin: AcceptedOrigin,
) -> Result<(CoverageRow, Option<PacketReceiptRow>), PalwStateV2Error> {
    use misaka_palw_positive_contract::{identity::SIGNATURE_BYTES, messages::WitnessStatus, rows::CoverageState};

    let active = event.before.last_attempt.ok_or_else(missing)?;
    let step = event.panel.as_ref().ok_or_else(missing)?;
    let rejected = event.rejected_frame();
    let advanced = matches!(event.outcome, crate::palw_positive_common_replay_v2::LocalCourtOutcomeV2::FrameChecked)
        && event.after.last_attempt == Some(active)
        && event.before.cursor.checked_add(1) == Some(event.after.cursor);
    if checked.is_some() != advanced
        || (!advanced && !rejected)
        || active.status != WitnessStatus::Checking
        || active.author != step.author
        || step.origin != origin
        || step.result != coverage.result
        || coverage.state != CoverageState::Checking
        || coverage.witness != active.witness
        || coverage.next_relation != event.before.cursor
        || event.before.cursor >= coverage.mandatory_relations
    {
        return Err(refuse("exact frame Coverage predecessor differs"));
    }
    let delta =
        crate::palw_positive_common_source_replay_v2::CourtUsageDeltaV2::between(Some(event.before), event.after).map_err(refuse)?;
    if frame_bytes.checked_add(SIGNATURE_BYTES as u64) != Some(delta.signed_wire_bytes) {
        return Err(refuse("packet length differs from authenticated frame charge"));
    }
    let packet = checked.map(|frame| PacketReceiptRow {
        witness: active.witness,
        first_relation: event.before.cursor,
        frame,
        author: active.author,
        signed_bytes: delta.signed_wire_bytes,
        origin,
    });
    if rejected {
        coverage.state = CoverageState::EndedUnverified;
    }
    coverage.next_relation = event.after.cursor;
    coverage.frame_bytes = coverage.frame_bytes.checked_add(frame_bytes).ok_or_else(missing)?;
    coverage.signatures = coverage.signatures.checked_add(1).ok_or_else(missing)?;
    coverage.elements = coverage.elements.checked_add(delta.elements).ok_or_else(missing)?;
    coverage.terms = coverage.terms.checked_add(delta.terms).ok_or_else(missing)?;
    coverage.last_event = origin;
    Ok((coverage, packet))
}

impl NativeAssignedCourtV2 {
    fn checked_frame_rows(
        &self,
        prefix: &PalwChainStateV2,
        event: &NativeAssignedCourtAdvanceV2,
        frame_bytes: u64,
        origin: AcceptedOrigin,
    ) -> Result<(CoverageRow, Option<PacketReceiptRow>), PalwStateV2Error> {
        let witness = event.before.last_attempt.ok_or_else(missing)?.witness;
        let previous = self.active_coverage.ok_or_else(|| refuse("checked frame requires rooted Coverage"))?;
        let frame = self.court.checked_frame_id(witness, event.before.cursor);
        let (coverage, packet) = exact_frame_rows_v2(previous, frame, event, frame_bytes, origin)?;
        let key = NativeRowKey::PacketReceipt { witness, first_relation: event.before.cursor };
        if PositiveRowsV2::new(prefix).read(key).map_err(refuse)?.is_some() {
            return Err(refuse("cannot overwrite a checked packet"));
        }
        Ok((coverage, packet))
    }
}

/// A retired attempt is immutable, including the costs of an authenticated
/// rejection that produced no PacketReceipt. Check both its first persisted
/// image and the selected image after retries, payments and handovers.
fn check_retired_attempt_v2(
    after: &PalwChainStateV2,
    selected: &PalwChainStateV2,
    expected: CoverageRow,
) -> Result<(), PalwStateV2Error> {
    let key = NativeRowKey::Coverage(expected.witness);
    let first = required(after, key)?;
    let last = if std::ptr::eq(after, selected) { None } else { Some(required(selected, key)?) };
    check_attempt_images_v2(expected, &first, last.as_ref())
}

fn check_attempt_images_v2(
    expected: CoverageRow,
    first: &NativeRowBody,
    last: Option<&NativeRowBody>,
) -> Result<(), PalwStateV2Error> {
    if !matches!(first, NativeRowBody::Coverage(row) if *row == expected) || last.is_some_and(|row| row != first) {
        return Err(refuse("replayed Coverage differs from accepted work or origin"));
    }
    Ok(())
}

// A newly committed Result has no candidate yet. Only this state is
// equivalent to the initial Pending projection of the native Court.
pub(super) fn assignment_claim_status_v2(row: &CaseRow) -> misaka_palw_positive_contract::messages::ClaimStatus {
    use misaka_palw_positive_contract::messages::ClaimStatus;
    if row.status == ClaimStatus::ResultCommitted && row.usage.witness_attempts == 0 {
        ClaimStatus::Pending
    } else {
        row.status
    }
}

fn check_replayed_court_projection_v2(
    state: &PalwChainStateV2,
    row: &CaseRow,
    machine: &NativeAssignedCourtV2,
) -> Result<(), PalwStateV2Error> {
    use misaka_palw_positive_contract::{
        messages::{ClaimStatus, WitnessStatus},
        rows::CoverageState,
    };
    let checked = snapshot(&machine.court);
    let witness =
        if checked.status == ClaimStatus::PositivePassed { Some(checked.last_attempt.ok_or_else(missing)?.witness) } else { None };
    if checked.status != assignment_claim_status_v2(row)
        || checked.attempts != row.usage.witness_attempts
        || checked.last_attempt.map_or(WitnessStatus::Building, |attempt| attempt.status) != row.witness_status
        || witness != row.positive_witness
    {
        return Err(refuse("replayed arithmetic outcome differs from rooted Case"));
    }
    if checked.status == ClaimStatus::PositivePassed {
        let fact = machine.facts.last().ok_or_else(missing)?;
        if fact.terminal_kind() != TerminalKindV2::PositivePassed
            || fact.case() != row.case
            || fact.result() != row.result
            || Some(fact.witness()) != witness
            || fact.terminal().descriptor() != row.coverage
        {
            return Err(refuse("replayed Finish differs from rooted terminal coverage"));
        }
    }
    if let Some(active) = checked.last_attempt.filter(|attempt| attempt.status == WitnessStatus::Checking) {
        let coverage = machine.active_coverage.ok_or_else(|| refuse("unopened active Coverage"))?;
        check_attempt_images_v2(coverage, &required(state, NativeRowKey::Coverage(active.witness))?, None)?;
        if coverage.witness != active.witness
            || coverage.case != row.case
            || coverage.result != row.result
            || coverage.plan != row.coverage.plan
            || coverage.mandatory_relations != row.coverage.mandatory_relations
            || coverage.next_relation != checked.cursor
            || coverage.state != CoverageState::Checking
        {
            return Err(refuse("replayed active cursor differs from rooted Coverage"));
        }
    } else if machine.active_coverage.is_some() {
        return Err(refuse("retired witness retained active Coverage"));
    }
    Ok(())
}

fn original_verifier_roster_v2<'a>(
    backing: &'a NativeCommittedAssignedCaseV2,
    remaining_work: &mut u64,
) -> Result<super::positive_assignment_verifiers::AssignmentVerifierCandidatesV2<'a>, PalwStateV2Error> {
    let schedule = &backing.material().native_preimages.source_policy.work;
    let roster = metered_verifier_roster_bytes_v2(backing, remaining_work)?.ok_or_else(|| refuse("source roster wire work"))?;
    super::positive_assignment_verifiers::AssignmentVerifierCandidatesV2::decode_with_work_bound_v2(
        roster,
        schedule.per_control,
        remaining_work,
    )
}

fn metered_verifier_roster_bytes_v2<'a>(
    backing: &'a NativeCommittedAssignedCaseV2,
    remaining_work: &mut u64,
) -> Result<Option<&'a [u8]>, PalwStateV2Error> {
    let schedule = &backing.material().native_preimages.source_policy.work;
    let quote = schedule.court_body_work(backing.open_raw().len() as u64).map_err(refuse)?;
    let quote = quote.checked_mul(2).ok_or_else(|| refuse("source roster wire work overflow"))?;
    let Some(left) = remaining_work.checked_sub(quote) else { return Ok(None) };
    *remaining_work = left;
    original_verifier_roster_bytes_v2(backing).map(Some)
}

pub(super) fn original_verifier_roster_bytes_v2(backing: &NativeCommittedAssignedCaseV2) -> Result<&[u8], PalwStateV2Error> {
    use misaka_palw_positive_contract::assignment::{
        control_material::AssignmentControlViewV2,
        journal::{AssignmentJournalEventKindV2, AssignmentJournalRecordViewV2},
        open_material::{AssignmentOpenLimitsV2, AssignmentOpenPreimageKindV2, AssignmentOpenViewV2},
    };
    let material = backing.material();
    let assignment = backing.assignment();
    let raw = backing.open_raw();
    let open = AssignmentJournalRecordViewV2::decode(raw, material.native_assignment_journal_storage_limit_v2()).map_err(refuse)?;
    let header = open.header();
    if header.kind != AssignmentJournalEventKindV2::Open || header.assignment != assignment.id() || header.origin != assignment.origin
    {
        return Err(refuse("source roster must belong to the original Open"));
    }
    let cap = material.assignment_policy.max_frame_bytes;
    let envelope = AssignmentControlViewV2::decode(open.payload(), cap).map_err(refuse)?;
    let open = AssignmentOpenViewV2::decode(envelope.inner(), AssignmentOpenLimitsV2::within_payload(cap)).map_err(refuse)?;
    let roster = open.preimage(AssignmentOpenPreimageKindV2::ReservationCustody);
    let expected = material.custody.preimage_bytes[AssignmentOpenPreimageKindV2::ReservationCustody as usize];
    if crate::palw_positive_assignment_material_v2::assignment_custody_bytes_id_v2(roster) != expected {
        return Err(refuse("source requester roster differs from original custody"));
    }
    Ok(roster)
}

impl NativeAssignedCourtV2 {
    /// Authenticate the source request against its exact Case and pre-event role.
    // Resolve the historical signer only. Before either caller advances
    // the Court or writes any rows, NativeSourceLedgerV2::prepare_request
    // checks the literal body and authenticates the request with this key,
    // even on an overlap or a duplicate. A resolved key grants no authority.
    fn source_request_key_v2(
        &mut self,
        backing: &NativeCommittedAssignedCaseV2,
        state: &PalwChainStateV2,
        assignment: &AssignmentRow,
        prior: &CaseRow,
        origin: AcceptedOrigin,
        body: &crate::palw_positive_court_v2::coordinator::native_body::PositiveNativeBodyV2,
    ) -> Result<Option<[u8; PUBKEY_BYTES]>, PalwStateV2Error> {
        use crate::palw_positive_court_v2::coordinator::native_body::PositiveNativeOperationV2;

        let PositiveNativeOperationV2::SourceRequest { request, requester, .. } = &body.operation else {
            return Ok(None);
        };
        let result = self.court.result();
        let material = backing.material();
        if prior.case != result.case_id()
            || prior.result != result.id()
            || prior.service.id() != result.service_contract
            || origin.accepted_daa >= prior.service.deadline.min(assignment.source_consent.service_before_daa)
        {
            return Err(refuse("source request differs from the accepted Case duty"));
        }
        let geometry = &self.source.geometry;
        geometry.validate_request(request).map_err(refuse)?;

        let schedule = &material.native_preimages.source_policy.work;
        let role_work =
            schedule.court_operation_work(1, u64::from(material.assignment_policy.max_role_candidates), 0, 0).map_err(refuse)?;
        self.remaining_work = self.remaining_work.checked_sub(role_work).ok_or_else(|| refuse("source role lookup work"))?;
        let key = if let Some(step) = find_prover_step(
            state,
            assignment,
            material,
            *requester,
            origin,
            AssignedProverUseV2::SourceRequest,
            &self.original_prover,
        )? {
            step.key
        } else {
            let roster = original_verifier_roster_v2(backing, &mut self.remaining_work)?;
            super::positive_assignment_certification::resolve_drawn_source_key_v2(
                state,
                assignment,
                result,
                material,
                origin,
                *requester,
                roster,
                &mut self.remaining_work,
            )?
        };
        if misaka_palw_positive_contract::identity::principal(&key) != *requester {
            return Err(refuse("actual source requester key"));
        }
        Ok(Some(key))
    }

    /// Admit this exact operation before decoding or applying it. A candidate's
    /// allocation lease travels with the machine across cold and current steps.
    fn reserve_operation_v2(
        &mut self,
        body_bytes: &[u8],
        material: &AssignmentAdmissionMaterialV2,
    ) -> Result<NativeDemandLeaseV1, PalwStateV2Error> {
        use crate::{
            palw_positive_assignment_resources_v2::ASSIGNED_COURT_ROLE_SIGNATURES_V2,
            palw_positive_court_v2::coordinator::native_body::{PositiveNativeBodyV2, scan_native_body_v2},
        };
        let capacity = || {
            PalwStateV2Error::NativeContextUnavailable(
                crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::CapacityUnavailable,
            )
        };
        let policy = &material.positive_policy;
        let bytes = body_bytes.len() as u64;
        let schedule = &material.native_preimages.source_policy.work;
        let codec_work = schedule.court_body_work(bytes).map_err(refuse)?;
        self.remaining_work = self.remaining_work.checked_sub(codec_work).ok_or_else(|| refuse("Case replay codec work"))?;
        let shape = scan_native_body_v2(body_bytes, case_replay_body_limits_v2(policy)).map_err(refuse)?;
        let is_witness = shape.kind == 1;
        let is_frame = shape.kind == 2;
        let check = self.check_limits;
        let authentication_work = schedule
            .court_operation_work(
                shape.signatures + u64::from(is_witness || is_frame) * ASSIGNED_COURT_ROLE_SIGNATURES_V2,
                if is_frame {
                    crate::palw_positive_assignment_resources_v2::assigned_frame_reads_v2(
                        material.assignment_policy.max_role_candidates,
                    )
                } else if is_witness {
                    u64::from(material.assignment_policy.max_role_candidates)
                } else {
                    0
                },
                if is_frame { check.max_elements_per_leaf } else { 0 },
                if is_frame { check.max_terms_per_leaf } else { 0 },
            )
            .map_err(refuse)?;
        self.remaining_work =
            self.remaining_work.checked_sub(authentication_work).ok_or_else(|| refuse("Case replay operation work"))?;
        if is_witness && self.candidate_lease.is_none() {
            // A new candidate can coexist with the old context and progress.
            // Quote both pairs plus the temporary authentication copy.
            self.candidate_heap = self
                .derived_heap
                .checked_mul(5)
                .and_then(|n| self.record_limits.max_generated_heap_bytes.checked_mul(5).and_then(|g| n.checked_add(g)))
                .and_then(|n| self.prepared.descriptor().mandatory_relations.checked_mul(128).and_then(|r| n.checked_add(r)))
                .ok_or_else(capacity)?;
            if self.available_heap.checked_sub(self.checker_heap).is_none_or(|left| self.candidate_heap > left) {
                return Err(capacity());
            }
            self.candidate_lease = Some(
                reserve_native_pending_requests_v1(self.candidate_heap)
                    .map_err(PalwStateV2Error::NativeResource)?
                    .ok_or_else(capacity)?,
            );
        }
        let body_heap = shape
            .opaque_bytes
            .checked_mul(2)
            .and_then(|n| n.checked_add(size_of::<PositiveNativeBodyV2>() as u64))
            .and_then(|n| n.checked_add((4 * size_of::<misaka_palw_positive_contract::rows::NativeRowValue>()) as u64))
            .and_then(|n| n.checked_add(if is_frame { policy.max_part_heap } else { 0 }))
            .ok_or_else(capacity)?;
        let role_heap =
            if is_witness || is_frame { (1024 + misaka_palw_positive_contract::rows::MAX_NATIVE_KEY_BYTES) as u64 } else { 0 };
        if self
            .available_heap
            .checked_sub(self.checker_heap)
            .and_then(|left| left.checked_sub(self.candidate_heap))
            .and_then(|left| left.checked_sub(role_heap))
            .is_none_or(|left| body_heap > left)
        {
            return Err(capacity());
        }
        reserve_native_pending_requests_v1(body_heap).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(capacity)
    }
}

pub(super) fn case_replay_body_limits_v2(
    policy: &crate::config::params::PositiveCourtPolicyV2,
) -> crate::palw_positive_court_v2::coordinator::native_body::NativeBodyLimitsV2 {
    use crate::palw_positive_court_v2::coordinator::native_body::{
        MAX_BODY_BYTES_V2, MAX_EXACT_RELATIONS_V2, MAX_OPAQUE_BYTES_V2, MAX_SIGNATURES_V2, NativeBodyLimitsV2,
    };
    NativeBodyLimitsV2 {
        max_body_bytes: policy.max_case_journal_bytes.min(MAX_BODY_BYTES_V2),
        max_opaque_bytes: policy.max_case_journal_bytes.min(MAX_OPAQUE_BYTES_V2),
        max_exact_relations: MAX_EXACT_RELATIONS_V2,
        max_signatures: MAX_SIGNATURES_V2,
    }
}

/// The source-service payee and the worker reward payee have different
/// origins. Re-read the latter from the bond in the Result prefix.
fn check_replayed_worker_receipt_v2(
    state: &PalwChainStateV2,
    backing: &NativeCommittedAssignedCaseV2,
    bundle: &PositiveRowBundleV2,
    finish: Option<AcceptedMaterial>,
) -> Result<(), PalwStateV2Error> {
    use crate::palw_positive_assignment_funds_v2::relay_origin_precedes_v2;
    use misaka_palw_positive_contract::assignment::rows::{AssignmentSettlementFundingV2, AssignmentSettlementLegV2};
    let a = backing.assignment();
    let id = a.id();
    let NativeRowBody::AssignmentFunding(f) = required(state, NativeRowKey::AssignmentFunding(id))? else {
        return Err(refuse("missing poster funding"));
    };
    if f.worker.refunded != 0 || f.surplus.refunded != 0 {
        // This is the r1 failed-worker return. Match its actual accepted
        // Finish even when the Case has since appended payment events.
        use misaka_palw_positive_contract::{native::KERNEL_AUX_TABLE, rows::NativeRowValue};
        let finish = finish.ok_or_else(missing)?;
        let route = state.kernel_route_state_v1().ok_or_else(missing)?;
        let mut prefix = NativeRowKey::AssignmentSettlement {
            assignment: id,
            leg: AssignmentSettlementLegV2::Refund,
            party: f.authorization.payer,
            ordinal: 0,
        }
        .encode();
        prefix.truncate(prefix.len() - 8);
        let mut returned = crate::palw_positive_assignment_funds_v2::FailedPosterReturnV2::default();
        for ((table, key), value) in route.aux.range((KERNEL_AUX_TABLE, prefix.clone())..) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            let NativeRowBody::AssignmentSettlement(s) = NativeRowValue::decode(key, value).map_err(refuse)?.body else {
                return Err(refuse("wrong worker return row"));
            };
            if s.funding != AssignmentSettlementFundingV2::Poster {
                continue;
            }
            super::validate_assignment_once_reference_v2(&route.aux, &s).map_err(refuse)?;
            returned.observe(&f, &s).map_err(refuse)?;
        }
        let debit = returned.complete(&f).map_err(refuse)?.ok_or_else(missing)?;
        if debit.receipt != finish || !relay_origin_precedes_v2(finish.origin, debit.origin) {
            return Err(refuse("failed worker refund differs from replayed Finish"));
        }
        super::positive_assignment_certification::check_replayed_worker_decision_v2(
            state,
            backing,
            bundle,
            finish,
            debit.origin,
            false,
        )?;
    }
    let party = misaka_palw_positive_contract::identity::principal(&a.worker_key);
    let key = NativeRowKey::AssignmentSettlement { assignment: id, leg: AssignmentSettlementLegV2::WorkerPayment, party, ordinal: 0 };
    let Some(value) = PositiveRowsV2::new(state).read(key).map_err(refuse)? else {
        return if f.worker.paid == 0 { Ok(()) } else { Err(missing()) };
    };
    let NativeRowBody::AssignmentSettlement(s) = value.body else { return Err(refuse("worker settlement key")) };
    let original = backing.records().first().ok_or_else(missing)?.carriage().prefix_state().map_err(|_| missing())?;
    let recipient =
        super::positive_assignment_certification::worker_recipient_at_result_v2(original, a.bundle.terms.worker, &a.worker_key)
            .map_err(|e| match e {
                PalwStateV2Error::MissingBond(_) => missing(),
                other => other,
            })?;
    let route = state.kernel_route_state_v1().ok_or_else(missing)?;
    super::validate_assignment_once_reference_v2(&route.aux, &s).map_err(refuse)?;
    if s.funding != AssignmentSettlementFundingV2::Poster
        || s.recipient != recipient
        || s.amount != a.bundle.terms.worker_reward
        || s.amount != f.worker.paid
        || Some(s.receipt) != finish
        || !relay_origin_precedes_v2(s.receipt.origin, s.origin)
    {
        return Err(refuse("settled worker differs from Result payout or replayed Finish"));
    }
    super::positive_assignment_certification::check_replayed_worker_decision_v2(state, backing, bundle, s.receipt, s.origin, true)
}

// Reconstruct the only two permitted C transitions in the assigned r1
// archive: the original funding and the payment of first responses. The
// Case journal can advance for many other reasons between those spends.
fn matches_source_cursor(
    f: &misaka_palw_positive_contract::rows::FundingRow,
    original: &misaka_palw_positive_contract::rows::FundingRow,
    paid: u64,
    payment: Option<(AcceptedMaterial, u32)>,
) -> bool {
    use misaka_palw_positive_contract::rows::NativeOutpoint;
    let Some(remaining) = original.initial_locked.checked_sub(paid) else { return false };
    let expected = match payment {
        None if paid == 0 => Some(original.original_outpoint),
        Some((event, outputs)) if paid != 0 && outputs != 0 => {
            (remaining > 0).then_some(NativeOutpoint { transaction: event.origin.carrier_transaction, index: outputs })
        }
        _ => return false,
    };
    f.funding_origin == original.funding_origin
        && f.original_outpoint == original.original_outpoint
        && f.initial_locked == original.initial_locked
        && f.consent == original.consent
        && f.basis == original.basis
        && f.payer_key == original.payer_key
        && f.payer_signature == original.payer_signature
        && f.liability == original.liability
        && f.capital.initial == original.capital.initial
        && f.capital.remaining == f.capital.initial
        && f.surplus.initial == original.surplus.initial
        && f.surplus.remaining == f.surplus.initial
        && f.fee.initial == original.fee.initial
        && f.fee.paid == paid
        && f.fee.remaining.checked_add(paid) == Some(f.fee.initial)
        && f.current_outpoint == expected
        && f.last_settlement == payment.map(|(event, _)| event)
}

/// Replay the arithmetic projection in event order against actual native
/// pre-event role state. Source and certification reconcile separately.
fn replay_assigned_court_history_v2(
    state: &PalwChainStateV2,
    backing: &NativeCommittedAssignedCaseV2,
    rooted: &AssignedCaseAnchorV2,
) -> Result<NativeAssignedCourtV2, PalwStateV2Error> {
    replay_assigned_court_and_sources_v2(state, backing, rooted).map(|(machine, _)| machine)
}

// Return the totals established by the actual selected receipt check.
// Do not store a second balance or infer deliveries from the current coin.
fn replay_assigned_court_and_sources_v2(
    state: &PalwChainStateV2,
    backing: &NativeCommittedAssignedCaseV2,
    rooted: &AssignedCaseAnchorV2,
) -> Result<(NativeAssignedCourtV2, closing::SourceTotals), PalwStateV2Error> {
    use crate::palw_positive_court_v2::coordinator::native_body::{PositiveNativeOperationV2 as Op, decode_native_body_v2};
    // Every consumer uses the same complete sequence, including the first
    // BindResult, intermediate native carriers and their actual prefixes.
    closing::check_case_archive(state, backing, rooted)?;
    let mut machine = prepare_initial_case_checker_v2(state, backing, rooted)?;
    let mut last_payment = None;
    // BindResult starts with zero usage. Never refresh a reconstructed
    // counter from an unchecked prefix, even between two source events.
    let mut usage = AggregateUsage::default();
    let material = backing.material();
    let pin = *backing.pin();
    let limits = case_replay_body_limits_v2(&material.positive_policy);
    let mut retained = backing.records().first().ok_or_else(missing)?.raw().len() as u64;
    for (index, record) in backing.records().iter().enumerate().skip(1) {
        retained = retained.checked_add(record.raw().len() as u64).ok_or_else(missing)?;
        let frames = index as u64 + 1;
        let carriage = record.carriage();
        let prefix = carriage.prefix_state().map_err(|_| missing())?;
        let a = assignment(prefix, backing.assignment().id())?;
        if a.bundle != backing.assignment().bundle
            || a.admission_material != backing.assignment().admission_material
            || a.status != (AssignmentStatusV2::Consumed { case: pin.case, result: pin.result })
        {
            return Err(refuse("archived Court Assignment prefix differs"));
        }
        let NativeRowBody::Case(prior) = required(prefix, NativeRowKey::Case(pin.case))? else {
            return Err(refuse("archived pre-event Case row"));
        };
        let NativeRowBody::Funding(f) = required(prefix, NativeRowKey::Funding(pin.case))? else {
            return Err(refuse("archived pre-event Case funding"));
        };
        if prior.service != rooted.case.service || prior.usage != usage {
            return Err(refuse("Case prefix changes the original service or reconstructed usage"));
        }
        if prior.liability != rooted.funding.liability
            || prior.reservation != rooted.case.reservation
            || !matches_source_cursor(&f, &rooted.funding, machine.settled_source_fee, last_payment)
        {
            return Err(refuse("Case coin changed outside the replayed source payments"));
        }
        check_replayed_court_projection_v2(prefix, &prior, &machine)?;
        if carriage.transaction().payload.get(7) == Some(&12) {
            let after = match backing.records().get(index + 1) {
                Some(next) => next.carriage().prefix_state().map_err(|_| missing())?,
                None => state,
            };
            last_payment = Some(machine.replay_case_source_payment_v2(backing, prefix, after, &prior, carriage)?);
            machine.source_reserve.check_journal_v2(material, frames, retained)?;
            continue;
        }
        let body_bytes = carriage.transaction().payload.get(3..).ok_or_else(missing)?;
        let work_before = machine.remaining_work;
        let _body = machine.reserve_operation_v2(body_bytes, material)?;
        let body = decode_native_body_v2(body_bytes, limits).map_err(refuse)?;
        _body.materialized_v1();
        let Some((case, result)) = body.operation.case_target_v2().map_err(refuse)? else {
            return Err(refuse("legacy admission in assigned Case history"));
        };
        if case != pin.case || result.is_some_and(|id| id != pin.result) {
            return Err(refuse("archived Court operation subject differs"));
        }
        let key = machine.source_request_key_v2(backing, prefix, &a, &prior, carriage.origin(), &body)?;
        let response = if let Op::SourceResponse { .. } = &body.operation {
            Some(
                machine
                    .check_source_response_v2(prefix, &a, material, &prior, carriage.origin(), &body, _body.memory_v1())?
                    .ok_or_else(|| refuse("duplicate source delivery changed the rooted journal"))?,
            )
        } else {
            None
        };
        if let Some(update) = machine.prepare_assigned_source_update_v2(
            prefix,
            &a,
            material,
            &prior,
            carriage.origin(),
            &body,
            body_bytes,
            _body.memory_v1(),
            (key, response.as_ref()),
            work_before,
        )? {
            let after = match backing.records().get(index + 1) {
                Some(next) => next.carriage().prefix_state().map_err(|_| missing())?,
                None => state,
            };
            usage = update.usage();
            machine.apply_replayed_source_update_v2(after, update)?;
        }
        machine.remember_source_request_v2(material, carriage.origin(), &body, _body.memory_v1())?;
        if let Some(response) = response {
            machine.remember_source_response_v2(material, response, _body.memory_v1())?;
        }
        if matches!(&body.operation, Op::PositiveCourtAttestation { .. }) {
            return Err(refuse("assigned attestations belong to the P row outside the Case journal"));
        }
        {
            let event = machine.advance(prefix, (&a, material, pin), carriage.origin(), &body, Some(record.witness_signature()))?;
            usage = event.project_usage(usage, &prior.service.budget)?;
            if let Some(lease) = machine.candidate_lease.as_ref() {
                lease.materialized_v1();
            }
            use crate::palw_positive_common_replay_v2::LocalCourtOutcomeV2;
            use misaka_palw_positive_contract::{messages::WitnessStatus, rows::CoverageState};
            if (matches!(event.outcome, LocalCourtOutcomeV2::FrameChecked) || event.rejected_frame())
                && let Op::ExactFrame { frame, .. } = &body.operation
            {
                let after = match backing.records().get(index + 1) {
                    Some(next) => next.carriage().prefix_state().map_err(|_| missing())?,
                    None => state,
                };
                let (coverage, packet) = machine.checked_frame_rows(prefix, &event, frame.len() as u64, carriage.origin())?;
                let key = NativeRowKey::PacketReceipt { witness: coverage.witness, first_relation: event.before.cursor };
                let packet_matches = |view: &PalwChainStateV2| -> Result<bool, PalwStateV2Error> {
                    Ok(match packet {
                        Some(row) => required(view, key)? == NativeRowBody::PacketReceipt(row),
                        None => PositiveRowsV2::new(view).read(key).map_err(refuse)?.is_none(),
                    })
                };
                if !packet_matches(after)? || !packet_matches(state)? {
                    return Err(refuse("archived frame differs from immutable packet"));
                }
                if event.rejected_frame() {
                    check_retired_attempt_v2(after, state, coverage)?;
                    machine.active_coverage = None;
                } else {
                    // The next prefix (or the final projection) is the first
                    // persisted image. It is checked before any other action.
                    machine.active_coverage = Some(coverage);
                }
            }
            if matches!(event.outcome, LocalCourtOutcomeV2::CandidateOpened) {
                let after = match backing.records().get(index + 1) {
                    Some(next) => next.carriage().prefix_state().map_err(|_| missing())?,
                    None => state,
                };
                let (witness, coverage) = machine.opened_witness_rows_v2(prefix, &prior, &body, &event, carriage.origin())?;
                let key = NativeRowKey::Witness(coverage.witness);
                let expected = NativeRowBody::Witness(witness);
                if required(after, key)? != expected || (!std::ptr::eq(after, state) && required(state, key)? != expected) {
                    return Err(refuse("archived witness material differs from accepted Case rows"));
                }
                machine.active_coverage = Some(coverage);
            }
            let terminal_coverage = match event.outcome {
                LocalCourtOutcomeV2::Expired => Some(CoverageState::EndedUnverified),
                LocalCourtOutcomeV2::Finished(TerminalKindV2::PositivePassed) => Some(CoverageState::Matched),
                _ => None,
            };
            if terminal_coverage.is_some() {
                use misaka_palw_positive_contract::journal::CaseJournalEventKind;
                let policy = &material.positive_policy;
                let finish = CaseJournalRecordView::decode(
                    record.raw(),
                    CaseJournalLimits {
                        max_record_bytes: policy.max_case_journal_bytes,
                        max_payload_bytes: policy.max_case_journal_bytes,
                        max_aux_entries: 1,
                        max_aux_preimage_bytes: crate::palw_positive_assignment_case_material_v2::ASSIGNED_CASE_BOUNDARY_BYTES_V2
                            as u64,
                        max_total_preimage_bytes: policy.max_case_journal_bytes,
                        max_logical_heap_bytes: policy.max_case_heap_bytes,
                    },
                )
                .map_err(refuse)?;
                let after = match backing.records().get(index + 1) {
                    Some(next) => next.carriage().prefix_state().map_err(|_| missing())?,
                    None => state,
                };
                let NativeRowBody::JournalHead(head) = required(after, NativeRowKey::JournalHead(pin.case))? else {
                    return Err(refuse("archived Finish lacks the accepted journal head"));
                };
                let history = finish.history();
                if finish.header().kind != CaseJournalEventKind::NativeBody
                    || finish.payload() != body_bytes
                    || history.origin != carriage.origin()
                    || head.sequence != frames
                    || head.head != finish.head()
                    || head.history != history
                {
                    return Err(refuse("archived Finish differs from accepted journal material"));
                }
                machine.accepted_finish = Some(history);
            }
            if let Some(expected_state) = terminal_coverage.or_else(|| event.rejected_finish().then_some(CoverageState::Mismatched))
                && let Some(attempt) = event.before.last_attempt.filter(|attempt| attempt.status == WitnessStatus::Checking)
            {
                let after = match backing.records().get(index + 1) {
                    Some(next) => next.carriage().prefix_state().map_err(|_| missing())?,
                    None => state,
                };
                let mut expected = machine
                    .active_coverage
                    .take()
                    .filter(|row| row.witness == attempt.witness)
                    .ok_or_else(|| refuse("archived terminal lacks pre-event Coverage"))?;
                expected.state = expected_state;
                expected.last_event = carriage.origin();
                check_retired_attempt_v2(after, state, expected)?;
            }
        }
        machine.source_reserve.check_journal_v2(material, frames, retained)?;
        machine.source_reserve.protect(usage, &prior.service.budget, machine.services.record_bytes, machine.remaining_work)?;
    }
    if rooted.case.usage != usage {
        return Err(refuse("selected Case totals differ from replayed source and Court events"));
    }
    if !matches_source_cursor(&rooted.funding, &rooted.funding, machine.settled_source_fee, last_payment) {
        return Err(refuse("current Case coin differs from BindResult and accepted source spends"));
    }
    check_replayed_court_projection_v2(state, &rooted.case, &machine)?;
    let totals =
        machine.check_selected_source_receipts_v2(state, backing.assignment(), rooted, &material.native_preimages.case_fees)?;
    // BindResult alone also requires the original admission reserve.
    machine.check_selected_service_reserve(backing.assignment(), material, rooted, &totals)?;
    check_replayed_worker_receipt_v2(state, backing, rooted, machine.accepted_finish)?;
    Ok((machine, totals))
}

/// Recheck a candidate spend against the selected-parent archive. The
/// block writer separately binds the same authorization to its running state.
pub fn qualify_worker_payment_candidate_v2(
    state: &PalwChainStateV2,
    ctx: &PalwBlockContextV2,
    backing: &NativeCommittedAssignedCaseV2,
    transaction: &crate::tx::Transaction,
    input_amounts: &[u64],
) -> Result<crate::palw_positive_assignment_funds_v2::AssignmentSpendPlanV2, PalwStateV2Error> {
    use crate::palw_positive_court_v2::coordinator::assignment_body::{
        PositiveAssignmentNativeOperationV2, decode_assignment_body_v2, scan_assignment_body_v2,
    };
    if state.state_root() != backing.parent_state_root()
        || transaction.payload.get(..3) != Some(&[1, 0, 176])
        || transaction.payload.get(7) != Some(&12)
        || transaction.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        || !transaction.id_is_current()
    {
        return Err(refuse("worker candidate differs from its selected-parent archive or carrier"));
    }
    let original = backing.assignment();
    let rules = NativeAssignmentRulesV2::from_original_material_data_v2(original, backing.material()).map_err(refuse)?;
    let limits = rules.body_limits().map_err(refuse)?;
    let raw = &transaction.payload[3..];
    let summary = scan_assignment_body_v2(raw, limits).map_err(refuse)?;
    let decode_lease =
        reserve_native_pending_requests_v1(summary.heap).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(missing)?;
    let body = decode_assignment_body_v2(raw, limits).map_err(refuse)?;
    decode_lease.materialized_v1();
    let PositiveAssignmentNativeOperationV2::SettleAssignment { assignment, case: Some(case), receipts } = body.operation else {
        return Err(refuse("worker candidate lacks its exact Assignment and Case"));
    };
    let (row, bundle, pin) = backing.anchor().reopen(state, assignment)?;
    if &row != original || &pin != backing.pin() || pin.case != case {
        return Err(refuse("worker candidate archive does not match the settlement subject"));
    }
    let machine = replay_assigned_court_history_v2(state, backing, &bundle)?;
    qualify_checked_worker_payment_v2(state, ctx, backing, &machine, transaction, assignment, case, &receipts, input_amounts, None)
}

fn checked_worker(
    state: &PalwChainStateV2,
    ctx: &PalwBlockContextV2,
    backing: &NativeCommittedAssignedCaseV2,
    bundle: &PositiveRowBundleV2,
    machine: &NativeAssignedCourtV2,
    receipt: AcceptedMaterial,
    debit: Option<AcceptedOrigin>,
) -> Result<Option<crate::palw_positive_assignment_funds_v2::AssignmentAuthorizedDueV2>, PalwStateV2Error> {
    use misaka_palw_positive_contract::messages::ClaimStatus;
    let session =
        (bundle.case.status == ClaimStatus::PositivePassed).then(|| machine.certification_session(state, ctx, backing)).transpose()?;
    super::positive_assignment_certification::worker_due_v2(state, ctx, backing, bundle, receipt, session.as_ref(), debit)
}

#[allow(clippy::too_many_arguments)]
fn qualify_checked_worker_payment_v2(
    state: &PalwChainStateV2,
    ctx: &PalwBlockContextV2,
    backing: &NativeCommittedAssignedCaseV2,
    machine: &NativeAssignedCourtV2,
    transaction: &crate::tx::Transaction,
    id: AssignmentId,
    case: CaseId,
    receipts: &[AcceptedMaterial],
    input_amounts: &[u64],
    debit: Option<AcceptedOrigin>,
) -> Result<crate::palw_positive_assignment_funds_v2::AssignmentSpendPlanV2, PalwStateV2Error> {
    use crate::palw_positive_assignment_funds_v2::{AssignmentSpendAuthorizationV2, qualify_assignment_spend_v2};
    let (a, bundle, pin) = backing.anchor().reopen(state, id)?;
    let receipt = machine.accepted_finish.ok_or_else(|| refuse("missing accepted terminal"))?;
    // A later C payment can advance the journal without changing the
    // accepted terminal. Replay pins both its actual frame and the new tip.
    if &a != backing.assignment() || &pin != backing.pin() || pin.case != case {
        return Err(refuse("Assignment settlement requires its current authenticated terminal receipt"));
    }
    let policy = &backing.material().assignment_policy;
    let rooted = PositiveRowsV2::new(state).assignment(id).map_err(refuse)?;
    super::positive_assignment::check_poster_open_v2(state, backing.open_carriage(), &a, &rooted.funding)?;
    if !crate::palw_positive_assignment_funds_v2::WorkerFundingStageV2::Pending.matches(&rooted.funding) {
        return Err(refuse("worker decision requires the original reward, surplus and protected capital"));
    }
    super::positive_assignment_funds::check_partial_receipt_v2(receipts, receipt, ctx.daa_score, rooted.journal.retention_until_daa)?;
    TransitionBuilder::check_assignment_next_journal_extent_v2_at(
        state,
        &a,
        &rooted.journal,
        policy,
        backing.material().native_assignment_journal_storage_limit_v2(),
        transaction.payload.len().checked_sub(3).ok_or_else(|| refuse("missing op12 payload"))?,
    )?;
    let plan = if let Some(due) = checked_worker(state, ctx, backing, &bundle, machine, receipt, debit)? {
        let before = rooted.funding;
        let protected_after = crate::palw_positive_assignment_funds_v2::r1_worker_reserves_v2(&before, true);
        let authorization = AssignmentSpendAuthorizationV2 {
            before,
            dues: vec![due],
            protected_after,
            daa: ctx.daa_score,
            max_frame_bytes: policy.max_frame_bytes,
            max_history_frames: policy.max_history_frames,
            payload: transaction.payload.clone(),
        };
        qualify_assignment_spend_v2(&authorization.before, &authorization, transaction, input_amounts, ctx.daa_score)
            .map_err(refuse)?
    } else {
        crate::palw_positive_assignment_funds_v2::check_archived_assignment_funding_v2(
            &a.bundle,
            &rooted.funding,
            backing.open_carriage().transaction(),
            &backing.material().money,
        )
        .map_err(refuse)?;
        crate::palw_positive_assignment_funds_v2::qualify_unconsumed_assignment_refund_v2(
            rooted.funding,
            receipt,
            transaction,
            input_amounts,
            ctx.daa_score,
            policy.max_frame_bytes,
            policy.max_history_frames,
        )
        .map_err(refuse)?
    };
    if backing.material().funding_relay.requires_relay() {
        check_poster_relay_v2(state, ctx.daa_score, &rooted.assignment, &plan)?;
    }
    Ok(plan)
}

/// Read the selected bound package together. A client cannot infer
/// that an absent or unbound pair permits a cooperative-only spend.
pub fn bound_poster_relay_v2(
    state: &PalwChainStateV2,
    assignment: &AssignmentRow,
    account: &misaka_palw_positive_contract::assignment::rows::AssignmentFundingRow,
) -> Result<(
    misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayAuthorizationRowV2,
    misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayCustodyRowV2,
), PalwStateV2Error> {
    let predecessor = account.current_outpoint.ok_or_else(missing)?;
    use misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2;
    let purpose = RelayFundingPurposeV2::PosterA;
    let NativeRowBody::FundingRelayAuthorization(old) =
        required(state, NativeRowKey::FundingRelayAuthorization { funding: predecessor, purpose })?
    else {
        return Err(missing());
    };
    let NativeRowBody::FundingRelayCustody(prior) =
        required(state, NativeRowKey::FundingRelayCustody { funding: predecessor, purpose })?
    else {
        return Err(missing());
    };
    if !super::positive_assignment_funds::settlement::poster_package(assignment, account, None, &old, &prior).map_err(refuse)? {
        return Err(refuse("Assignment payment lost its bound current package"));
    }
    Ok((old, prior))
}

pub(super) fn check_poster_relay_v2(
    state: &PalwChainStateV2,
    daa: u64,
    assignment: &AssignmentRow,
    plan: &crate::palw_positive_assignment_funds_v2::AssignmentSpendPlanV2,
) -> Result<(), PalwStateV2Error> {
    bound_poster_relay_v2(state, assignment, &plan.old)?;
    let purpose = misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::PosterA;
    if let Some(funding) = plan.new.current_outpoint {
        let NativeRowBody::FundingRelayAuthorization(auth) =
            required(state, NativeRowKey::FundingRelayAuthorization { funding, purpose })?
        else {
            return Err(refuse("Assignment continuation needs an accepted PosterA successor relay"));
        };
        let NativeRowBody::FundingRelayCustody(next) = required(state, NativeRowKey::FundingRelayCustody { funding, purpose })? else {
            return Err(missing());
        };
        next.check_pair(&auth).map_err(refuse)?;
        crate::palw_positive_assignment_funds_v2::check_assignment_relay_continuation_account_v2(
            &auth.terms,
            assignment,
            &plan.old,
            auth.origin,
        )
        .map_err(refuse)?;
        if auth.payer_key != plan.old.payer_key
            || auth.origin.accepted_daa > daa
            || next
                .retention_until_daa
                .checked_sub(auth.policy.rollback_margin_daa)
                .is_none_or(|d| d < assignment.bundle.terms.reserve_until_daa)
        {
            return Err(refuse("Assignment continuation custody or payer mismatch"));
        }
        check_worker_account_rotation_v2(
            next.binding.is_some(),
            auth.terms.expected_amount,
            plan.continued_now,
            daa,
            auth.terms.funding_admission_before_daa,
        )?;
    }
    Ok(())
}

fn check_worker_account_rotation_v2(bound: bool, expected: u64, amount: u64, now: u64, before: u64) -> Result<(), PalwStateV2Error> {
    if bound || expected != amount || amount == 0 || now >= before {
        return Err(refuse("Assignment continuation missing an unused matching PosterA registration"));
    }
    Ok(())
}

fn check_due_case_origin(
    expected: (BlockHash, Hash64, &CaseJournalPinV2),
    supplied: (BlockHash, Hash64, &CaseJournalPinV2),
) -> Result<(), PalwStateV2Error> {
    if supplied != expected {
        return Err(refuse("due Case archive differs from the selected parent or journal"));
    }
    Ok(())
}

// Kernel and non-kernel folds use the same preloaded histories. Bind
// these to the original parent before either path can decide a Case.
pub(super) fn check_prepared_cases_v2(
    parent: &PalwChainStateV2,
    daa: u64,
    histories: &[NativePositiveDecisionHistoryV2],
) -> Result<(), PalwStateV2Error> {
    if histories.is_empty() {
        return Ok(());
    }
    let block = parent.last_point().ok_or_else(missing)?.block;
    let root = parent.state_root();
    use crate::palw_positive_certification_v2::{
        check_positive_certification_result_links_v2, live_positive_certification_header_v2, ready_positive_certification_subjects_v2,
        undrawn_positive_certification_subjects_v2,
    };
    let mut supplied = histories.iter();
    let due = undrawn_positive_certification_subjects_v2(parent, daa)
        .map(|subject| (subject, false))
        .chain(ready_positive_certification_subjects_v2(parent, daa).map(|subject| (subject, true)));
    for (subject, decision) in due {
        let Some(h) = live_positive_certification_header_v2(parent, subject, decision)? else { continue };
        if decision {
            let NativeRowBody::Case(c) = required(parent, NativeRowKey::Case(h.case))? else { return Err(missing()) };
            if daa < c.maturity_daa {
                continue;
            }
        }
        let backing = &supplied.next().ok_or_else(missing)?.0;
        let (original, bundle, pin) = backing.anchor().reopen(parent, h.assignment)?;
        check_due_case_origin((block, root, &pin), (backing.parent(), backing.parent_state_root(), backing.pin()))?;
        check_positive_certification_result_links_v2(&h, &bundle.result, &bundle.case).map_err(refuse)?;
        if &original != backing.assignment() {
            return Err(refuse("preloaded Case belongs to another Assignment"));
        }
    }
    if supplied.next().is_some() {
        return Err(refuse("duplicate or unscheduled Case archive"));
    }
    Ok(())
}

fn load_due_case(
    input: &mut PositiveCaseReplayInputV2<'_>,
    parent: &PalwChainStateV2,
    root: &mut Option<Hash64>,
    original: &AssignmentRow,
    pin: &CaseJournalPinV2,
) -> Result<NativeCommittedAssignedCaseV2, PalwStateV2Error> {
    if parent.last_point().map(|p| p.block) != Some(input.selected_parent) {
        return Err(missing());
    }
    let NativeAssignedCaseBackingV2::Committed(backing) = (input.load)(pin.case, pin.result)? else {
        return Err(missing());
    };
    check_due_case_origin(
        (input.selected_parent, *root.get_or_insert_with(|| parent.state_root()), pin),
        (backing.parent(), backing.parent_state_root(), backing.pin()),
    )?;
    if backing.assignment() != original {
        return Err(refuse("due Case archive changed the consumed Assignment"));
    }
    Ok(backing)
}

impl TransitionBuilder<'_> {
    pub(super) fn advance_due_positive_cases_v2(
        &mut self,
        parent: &PalwChainStateV2,
        ctx: &PalwBlockContextV2,
        mut input: PositiveCaseReplayInputV2<'_>,
    ) -> Result<(), PalwStateV2Error> {
        let mut parent_root = None;
        let Some(route) = parent.kernel_route_state_v1() else { return Ok(()) };
        let decisions =
            route.ready_positive_certification_subjects_v2(ctx.daa_score).take(input.live_case_cap.saturating_add(1)).count();
        if decisions > input.live_case_cap {
            return Err(refuse("due Positive Cases exceed native live capacity"));
        }
        let due = route.ready_positive_certification_subjects_v2(ctx.daa_score);
        // Candidate preparation appends mature decisions in this same
        // selected queue order, after the undrawn subjects. Consume the
        // list monotonically, including skipped and already decided cases.
        let extras = self.extras;
        let mut prepared = extras.positive_decision_histories.iter();
        let remaining = closing::replay_due_prefix(due, input.live_case_cap, input.live_case_cap, |subject| {
            let subject = Digest(subject.as_bytes());
            let Some((case, result)) =
                crate::palw_positive_certification_v2::ready_positive_certification_case_v2(&self.state, subject, ctx.daa_score)?
            else {
                return Ok(false);
            };
            let loaded;
            let preloaded = !extras.positive_decision_histories.is_empty();
            let backing = if preloaded {
                prepared.find(|item| item.0.pin().case == case).ok_or_else(missing)?.0.as_ref()
            } else {
                loaded = (input.load)(case, result)?;
                let NativeAssignedCaseBackingV2::Committed(b) = &loaded else { return Err(missing()) };
                let before = b.anchor().predecessor(parent)?;
                check_due_case_origin(
                    (parent.last_point().ok_or_else(missing)?.block, *parent_root.get_or_insert_with(|| parent.state_root()), &before),
                    (b.parent(), b.parent_state_root(), b.pin()),
                )?;
                if before.case != case || &assignment(parent, b.assignment().id())? != b.assignment() {
                    return Err(missing());
                }
                b
            };
            let id = backing.assignment().id();
            if input.selected_parent != backing.parent() || backing.pin().result != result {
                return Err(missing());
            }
            let Some((current, bundle, _)) = backing.anchor().reopen_if_current(&self.state, id)? else {
                return Ok(false);
            };
            if &current != backing.assignment() {
                return Ok(false);
            }
            // A kernel tick with this same head and a live mature C slot
            // must already have decided it. Never run two paid replays.
            if preloaded && extras.kernel_route.is_some() {
                return Err(refuse("same mature P decision remained live after its kernel tick"));
            }
            let machine = replay_assigned_court_history_v2(&self.state, backing, &bundle)?;
            let session = machine.certification_session(&self.state, ctx, backing)?;
            self.advance_positive_certification_session_v2(ctx, &session)?;
            Ok(true)
        })?;
        // Decisions retain priority and individual P releases use the
        // remainder of the same bounded selected-parent replay budget.
        self.release_due_case_attestors_v2(parent, ctx, &mut input, &mut parent_root, remaining)
    }

    pub(in crate::palw_state_v2) fn process_positive_certification_history_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        backing: &NativeCommittedAssignedCaseV2,
    ) -> Result<(), PalwStateV2Error> {
        let Some((_, bundle, _)) = backing.anchor().reopen_if_current(&self.state, backing.assignment().id())? else {
            return Ok(());
        };
        let subject = misaka_palw_positive_contract::native::certification_subject(&bundle.result.result);
        self.draw_from_committed_positive_case_v2(ctx, subject, backing)?;
        self.decide_replayed_positive_certification_v2(ctx, backing)
    }

    pub(in crate::palw_state_v2) fn decide_replayed_positive_certification_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        backing: &NativeCommittedAssignedCaseV2,
    ) -> Result<(), PalwStateV2Error> {
        use crate::palw_positive_certification_v2::{
            check_positive_certification_result_links_v2, live_positive_certification_header_v2,
        };
        use misaka_palw_positive_contract::native::certification_subject;

        let Some((_, bundle, _)) = backing.anchor().reopen_if_current(&self.state, backing.assignment().id())? else {
            // A newer Case event in this block needs its own accepted archive.
            return Ok(());
        };
        let subject = certification_subject(&bundle.result.result);
        let Some(h) = live_positive_certification_header_v2(&self.state, subject, true)? else {
            return Ok(());
        };
        check_positive_certification_result_links_v2(&h, &bundle.result, &bundle.case).map_err(refuse)?;
        if ctx.daa_score < bundle.case.maturity_daa {
            return Ok(());
        }
        let machine = replay_assigned_court_history_v2(&self.state, backing, &bundle)?;
        let session = machine.certification_session(&self.state, ctx, backing)?;
        self.advance_positive_certification_session_v2(ctx, &session)
    }

    pub(in crate::palw_state_v2) fn qualify_replayed_worker_payment_v2(
        &self,
        ctx: &PalwBlockContextV2,
        action: &PositiveAssignmentRawActionV2,
        id: AssignmentId,
        case: CaseId,
        receipts: &[AcceptedMaterial],
        input_amounts: &[u64],
    ) -> Result<crate::palw_positive_assignment_funds_v2::AssignmentSpendPlanV2, PalwStateV2Error> {
        let (backing, machine, _) = self.prepare_case_subject_v2(action, case, None)?;
        qualify_checked_worker_payment_v2(
            &self.state,
            ctx,
            backing,
            &machine,
            action.transaction(),
            id,
            case,
            receipts,
            input_amounts,
            Some(action.origin()),
        )
    }

    fn prepare_case_predecessor_v2<'a>(
        &self,
        action: &'a PositiveAssignmentRawActionV2,
        body: &crate::palw_positive_court_v2::coordinator::native_body::PositiveNativeBodyV2,
    ) -> Result<(&'a NativeCommittedAssignedCaseV2, NativeAssignedCourtV2, CaseRow), PalwStateV2Error> {
        let Some((case, expected_result)) = body.operation.case_target_v2().map_err(refuse)? else {
            return Err(refuse("a Case follow-up requires an explicit subject"));
        };
        self.prepare_case_subject_v2(action, case, expected_result)
    }

    fn prepare_case_subject_v2<'a>(
        &self,
        action: &'a PositiveAssignmentRawActionV2,
        case: CaseId,
        expected_result: Option<ResultId>,
    ) -> Result<(&'a NativeCommittedAssignedCaseV2, NativeAssignedCourtV2, CaseRow), PalwStateV2Error> {
        let backing = action.case_backing().map_err(|_| missing())?;
        let NativeAssignedCaseBackingV2::Committed(backing) = backing else {
            return Err(missing());
        };
        let assignment = backing.assignment().id();
        let pin = *backing.pin();
        let record = backing.records().last().ok_or_else(missing)?;
        if backing.records().len() as u64 != pin.head.sequence || record.carriage().origin() != pin.head.history.origin {
            return Err(refuse("Case archive differs from its rooted journal extent or latest origin"));
        }
        if backing.parent() != action.selected_parent() || case != pin.case || expected_result.is_some_and(|id| id != pin.result) {
            return Err(refuse("Case follow-up differs from its selected-parent archive subject"));
        }
        let (_, bundle, current) = backing.anchor().reopen(&self.state, assignment)?;
        if current != pin {
            // A preceding operation in this block can advance the head. Its
            // unpublished material must be replayed before this operation.
            return Err(missing());
        }
        let machine = replay_assigned_court_history_v2(&self.state, backing, &bundle)?;
        Ok((backing, machine, bundle.case))
    }
}

// The concrete archive/Remaining/service factory is still required. These raw
// routes explicitly preserve unavailability instead of constructing a session
// from rooted summaries or accepting a local cached positive verdict.
impl TransitionBuilder<'_> {
    pub(super) fn apply_positive_assignment_case_raw_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        action: &super::positive_assignment_raw::PositiveAssignmentRawActionV2,
        body: &crate::palw_positive_court_v2::coordinator::native_body::PositiveNativeBodyV2,
    ) -> Result<(), PalwStateV2Error> {
        // A source response for a Case absent from the authenticated current
        // prefix is peer-invalid. Do not ask for an archive that cannot exist.
        // Presence (including an unreadable row) still requires the ordinary
        // native history path; never turn missing/corrupt history into absence.
        if let crate::palw_positive_court_v2::coordinator::native_body::PositiveNativeOperationV2::SourceResponse { case, .. } =
            &body.operation
        {
            let Some(route) = self.state.kernel_route_state_v1() else {
                return Err(refuse("source response has no native Case"));
            };
            let encoded = (
                misaka_palw_positive_contract::CONTRACT_VERSION,
                misaka_palw_positive_contract::CONTRACT_REVISION,
                NativeRowKey::Case(*case),
            );
            let size = borsh::object_length(&encoded).map_err(refuse)?;
            let fault = || NativeCoverageV1::unsupported::<NativeRowKey>("source response Case lookup", "key allocation refused");
            let _lease = crate::palw_native_resource_v1::reserve_native_pending_requests_v1(size as u64)
                .map_err(PalwStateV2Error::NativeResource)?;
            let mut key = Vec::new();
            key.try_reserve_exact(size).map_err(|_| PalwStateV2Error::NativeResource(fault()))?;
            if key.capacity() != size {
                return Err(PalwStateV2Error::NativeResource(fault()));
            }
            borsh::to_writer(&mut key, &encoded).map_err(refuse)?;
            if !route.aux.contains_key(&(misaka_palw_positive_contract::native::KERNEL_AUX_TABLE, key)) {
                return Err(refuse("source response has no native Case"));
            }
        }
        let (backing, mut machine, prior) = self.prepare_case_predecessor_v2(action, body)?;
        let origin = action.origin();
        if origin.accepting_block.0 != ctx.block.as_bytes()
            || origin.accepted_daa != ctx.daa_score
            || origin.accepted_blue_score != ctx.blue_score
        {
            return Err(refuse("current Court operation clock and origin"));
        }
        let material = backing.material();
        let raw = action.transaction().payload.get(3..).ok_or_else(missing)?;
        let work_before = machine.remaining_work;
        let _body = machine.reserve_operation_v2(raw, material)?;
        _body.materialized_v1();
        if !canonical_equal(body, raw) {
            return Err(refuse("current Court operation differs from literal carrier"));
        }
        let current_assignment = assignment(&self.state, backing.assignment().id())?;
        let key = machine.source_request_key_v2(backing, &self.state, &current_assignment, &prior, origin, body)?;
        let response = if matches!(
            &body.operation,
            crate::palw_positive_court_v2::coordinator::native_body::PositiveNativeOperationV2::SourceResponse { .. }
        ) {
            machine.check_source_response_v2(&self.state, &current_assignment, material, &prior, origin, body, _body.memory_v1())?
        } else {
            None
        };
        let source = machine.prepare_assigned_source_update_v2(
            &self.state,
            &current_assignment,
            material,
            &prior,
            origin,
            body,
            raw,
            _body.memory_v1(),
            (key, response.as_ref()),
            work_before,
        )?;
        let replayed = machine.advance(&self.state, (&current_assignment, material, *backing.pin()), origin, body, None)?;
        if let Some(lease) = machine.candidate_lease.as_ref() {
            lease.materialized_v1();
        }
        use crate::palw_positive_common_replay_v2::LocalCourtOutcomeV2;
        let expired = matches!(replayed.outcome, LocalCourtOutcomeV2::Expired);
        let passed = matches!(replayed.outcome, LocalCourtOutcomeV2::Finished(TerminalKindV2::PositivePassed));
        let witness_opened = matches!(replayed.outcome, LocalCourtOutcomeV2::CandidateOpened);
        let frame_submitted = matches!(replayed.outcome, LocalCourtOutcomeV2::FrameChecked) || replayed.rejected_frame();
        let finish_rejected = replayed.rejected_finish();
        let journal = (witness_opened
            || frame_submitted
            || expired
            || passed
            || finish_rejected
            || source.as_ref().is_some_and(|update| update.changes_case()))
        .then(|| {
            self.prepare_assigned_case_journal_v2(
                backing,
                misaka_palw_positive_contract::journal::CaseJournalEventKind::NativeBody,
                &machine.source_reserve,
            )
        })
        .transpose()?;
        let usage = replayed.project_usage(source.as_ref().map_or(prior.usage, |u| u.usage()), &prior.service.budget)?;
        machine.source_reserve.protect(usage, &prior.service.budget, machine.services.record_bytes, machine.remaining_work)?;
        if witness_opened {
            let (witness, coverage) = machine.opened_witness_rows_v2(&self.state, &prior, body, &replayed, origin)?;
            let mut case = prior;
            case.status = replayed.after.status;
            case.witness_status = replayed.after.last_attempt.ok_or_else(missing)?.status;
            case.usage = usage;
            case.last_event = origin;
            let journal = journal.ok_or_else(missing)?;
            let checkpoint = self.try_checkpoint()?;
            let written = (|| {
                self.write_assignment_aux_v2(NativeRowBody::Witness(witness))?;
                self.write_assignment_aux_v2(NativeRowBody::Coverage(coverage))?;
                self.write_assignment_aux_v2(NativeRowBody::Case(case))?;
                self.write_prepared_assigned_case_journal_v2(journal)
            })();
            if written.is_err() {
                self.restore(checkpoint);
            }
            return written;
        }
        if frame_submitted {
            use crate::palw_positive_court_v2::coordinator::native_body::PositiveNativeOperationV2;
            let PositiveNativeOperationV2::ExactFrame { frame, .. } = &body.operation else {
                return Err(refuse("checked frame differs from native operation"));
            };
            let (coverage, packet) = machine.checked_frame_rows(&self.state, &replayed, frame.len() as u64, origin)?;
            let mut case = prior;
            case.status = replayed.after.status;
            case.witness_status = replayed.after.last_attempt.ok_or_else(missing)?.status;
            case.usage = usage;
            case.last_event = origin;
            let journal = journal.ok_or_else(missing)?;
            let checkpoint = self.try_checkpoint()?;
            let result = (|| {
                if let Some(packet) = packet {
                    self.write_assignment_aux_v2(NativeRowBody::PacketReceipt(packet))?;
                }
                self.write_assignment_aux_v2(NativeRowBody::Coverage(coverage))?;
                self.write_assignment_aux_v2(NativeRowBody::Case(case))?;
                self.write_prepared_assigned_case_journal_v2(journal)
            })();
            if result.is_err() {
                self.restore(checkpoint);
            }
            return result;
        }
        if expired || passed || finish_rejected {
            use misaka_palw_positive_contract::{messages::WitnessStatus, rows::CoverageState};
            let (positive_witness, coverage_descriptor, coverage_state) = if passed {
                let fact = machine.facts.last().ok_or_else(missing)?;
                if fact.case() != prior.case || fact.result() != prior.result || fact.scope() != prior.coverage.scope {
                    return Err(refuse("checked Finish differs from the rooted Case"));
                }
                (Some(fact.witness()), fact.terminal().descriptor(), CoverageState::Matched)
            } else if finish_rejected {
                (None, prior.coverage, CoverageState::Mismatched)
            } else {
                (None, prior.coverage, CoverageState::EndedUnverified)
            };
            let case = CaseRow {
                status: replayed.after.status,
                positive_witness,
                coverage: coverage_descriptor,
                witness_status: replayed.after.last_attempt.map_or(WitnessStatus::Building, |attempt| attempt.status),
                last_event: origin,
                ..prior
            };
            let journal = journal.ok_or_else(missing)?;
            let checkpoint = self.try_checkpoint()?;
            let result = (|| {
                if let Some(attempt) = replayed.before.last_attempt.filter(|attempt| attempt.status == WitnessStatus::Checking) {
                    let mut coverage = machine
                        .active_coverage
                        .filter(|row| row.witness == attempt.witness)
                        .ok_or_else(|| refuse("Court terminal requires the active Coverage row"))?;
                    coverage.state = coverage_state;
                    coverage.last_event = origin;
                    self.write_assignment_aux_v2(NativeRowBody::Coverage(coverage))?;
                }
                self.write_assignment_aux_v2(NativeRowBody::Case(case))?;
                self.write_prepared_assigned_case_journal_v2(journal)
            })();
            if result.is_err() {
                self.restore(checkpoint);
            }
            return result;
        }
        if let Some(update) = source {
            if !update.changes_case() {
                return Ok(());
            }
            let receipt = update.receipt().copied();
            if receipt.is_some() != response.is_some()
                || update.fee_intent().is_some() != response.is_some()
                || receipt.is_some_and(|row| row.settlement.is_some())
            {
                return Err(refuse("source event receipt does not match a checked first response"));
            }
            let case = *update.case_row().ok_or_else(missing)?;
            let union = *update.union().ok_or_else(missing)?;
            let journal = journal.ok_or_else(missing)?;
            let checkpoint = self.try_checkpoint()?;
            let result = (|| {
                self.write_assignment_aux_v2(NativeRowBody::Case(case))?;
                self.write_assignment_aux_v2(NativeRowBody::SourceUnion(union))?;
                if let Some(receipt) = receipt {
                    self.write_assignment_aux_v2(NativeRowBody::ServiceReceipt(receipt))?;
                }
                self.write_prepared_assigned_case_journal_v2(journal)
            })();
            if result.is_err() {
                self.restore(checkpoint);
            }
            return result;
        }
        Err(missing())
    }
    pub(super) fn apply_positive_assignment_attestation_raw_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        action: &super::positive_assignment_raw::PositiveAssignmentRawActionV2,
        body: &crate::palw_positive_court_v2::coordinator::native_body::PositiveNativeBodyV2,
    ) -> Result<(), PalwStateV2Error> {
        use crate::palw_positive_court_v2::coordinator::native_body::PositiveNativeOperationV2;
        let PositiveNativeOperationV2::PositiveCourtAttestation { attestation, signature } = &body.operation else {
            return Err(refuse("expected an assigned Court attestation"));
        };
        let (backing, mut machine, _) = self.prepare_case_predecessor_v2(action, body)?;
        let roster = original_verifier_roster_v2(backing, &mut machine.remaining_work)?;
        machine.source_reserve.protect_work(machine.remaining_work)?;
        let mut signers =
            roster.keys().filter(|key| Digest(crate::palw_kernel_route_v1::palw_kernel_bond_id_v1(key)) == attestation.verifier_bond);
        let signer = signers.next().ok_or_else(|| refuse("attestor absent from original verifier roster"))?;
        if signers.next().is_some() {
            return Err(refuse("ambiguous attestor in original verifier roster"));
        }
        let checkpoint = self.try_checkpoint()?;
        let result = (|| {
            let session = machine.certification_session(&self.state, ctx, backing)?;
            let appended = self.attest_positive_certification_v2(ctx, &signer, attestation, signature, action.origin(), &session)?;
            let session = machine.certification_session(&self.state, ctx, backing)?;
            self.advance_appended_certification_v2(ctx, &session, appended)
        })();
        if result.is_err() {
            self.restore(checkpoint);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_staged_court_state_v1::PalwStagedCourtKeyV1 as K;
    use std::collections::BTreeMap;

    #[test]
    fn assigned_checker_shares_only_the_exact_bind_signatures_at_the_original_clock() {
        use crate::palw_positive_court_v2::coordinator::assignment_body::AssignedResultPayloadV2;
        let (index, result, case, funding, ..) = crate::palw_positive_rows_v2::tests::signed_bundle();
        crate::palw_positive_rows_v2::validate_positive_bundle_v2(&index, &result, &case, &funding).unwrap();
        let b = PositiveRowBundleV2 { index, result, case, funding };
        let payload = AssignedResultPayloadV2 {
            result: b.result.result.clone(),
            miner_signature: b.result.miner_signature,
            service: b.case.service,
            basis: b.funding.basis,
            consent: b.funding.consent.clone(),
            payer_signature: b.funding.payer_signature,
        };
        let miner = &b.result.miner_key;
        let payer = &b.funding.payer_key;
        let at = b.result.origin;
        assert!(same_bind_signatures(&b, &payload, miner, payer, at));
        for n in 0..9 {
            let mut p = payload.clone();
            let mut clock = at;
            let mut worker = *miner;
            let mut source = *payer;
            match n {
                0 => p.result.output.0[0] ^= 1,
                1 => p.miner_signature[0] ^= 1,
                2 => p.service.deadline ^= 1,
                3 => p.basis.mandatory_relations ^= 1,
                4 => p.consent.funding_output_index ^= 1,
                5 => p.payer_signature[0] ^= 1,
                6 => worker[0] ^= 1,
                7 => source[0] ^= 1,
                _ => clock.accepted_daa ^= 1,
            }
            assert!(!same_bind_signatures(&b, &p, &worker, &source, clock), "changed input {n}");
        }
    }

    #[test]
    fn same_key_handover_resolves_only_the_opening_role_for_frames_and_incumbent_for_new_work() {
        use AssignedProverUseV2::*;
        let (a, ..) = crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture();
        let old = a.admission_material;
        let mut current = old;
        current.origin.accepted_tx_ordinal += 1;
        current.origin.carrier_transaction.0[0] ^= 1;
        for roles in [[(true, old), (false, current)], [(false, current), (true, old)]] {
            for (purpose, expected) in [(Frame(&old), old), (Frame(&current), current), (Witness, current), (SourceRequest, current)] {
                let mut matching = roles.iter().filter(|(retired, admission)| purpose.selects(*retired, admission));
                assert_eq!(matching.next().map(|r| r.1), Some(expected));
                assert!(matching.next().is_none());
            }
        }
        assert!(!Witness.selects(true, &old));
        assert!(!Frame(&old).selects(false, &current));
    }

    #[test]
    fn payment_replay_compares_the_original_prover_at_each_prefix_even_after_rotation() {
        use misaka_palw_positive_contract::{assignment::AssignmentRoleV2, identity::SIGNATURE_BYTES};
        let (a, ..) = crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture();
        let mut original = super::super::positive_assignment::inventory::role_image(
            &a,
            AssignmentRoleV2::Prover,
            &[8; PUBKEY_BYTES],
            &[9; SIGNATURE_BYTES],
        )
        .unwrap();
        let active = original.clone();
        original.retired = true;
        assert!(same_initial_prover(&a, &original, &active));
        for i in 0..7 {
            let mut changed = active.clone();
            match i {
                0 => changed.key[0] ^= 1,
                1 => changed.signature[0] ^= 1,
                2 => changed.origin.accepted_daa ^= 1,
                3 => changed.bond.index ^= 1,
                4 => changed.admission.digest.0[0] ^= 1,
                5 => changed.lease.digest.0[0] ^= 1,
                _ => changed.funding = Some(a.admission_material),
            }
            assert!(!same_initial_prover(&a, &original, &changed));
        }
    }

    #[test]
    fn payment_anchor_reopens_only_its_signed_rows_and_exact_journal_head() {
        use misaka_palw_positive_contract::{assignment::rows::AssignmentUseRow, native::KERNEL_AUX_TABLE, rows::NativeRowValue};
        use libcrux_ml_dsa::ml_dsa_87::generate_key_pair;
        let (mut a, ..) = crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture_for(
            *generate_key_pair([2; 32]).verification_key.as_ref(),
        );
        a.worker_key = *generate_key_pair([1; 32]).verification_key.as_ref();
        let (index, result, case, funding, ..) = crate::palw_positive_rows_v2::tests::signed_bundle_for_assignment(1, true, Some(&a), 2);
        let id = a.id();
        a.status = AssignmentStatusV2::Consumed { case: case.case, result: case.result };
        let used = AssignmentUseRow {
            assignment: id,
            case: case.case,
            result: case.result,
            origin: result.origin,
            binding: AcceptedMaterial { origin: result.origin, digest: Digest([33; 64]) },
        };
        let mut head = JournalHeadRow {
            case: case.case,
            sequence: 15,
            previous: Digest([95; 64]),
            head: Digest([96; 64]),
            history: AcceptedMaterial { origin: case.last_event, digest: Digest([97; 64]) },
        };
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(crate::palw_positive_rows_v2::tests::empty_route());
        let put = |state: &mut PalwChainStateV2, body: NativeRowBody| {
            let key = (KERNEL_AUX_TABLE, body.key().encode());
            state.kernel_route.as_mut().unwrap().aux.insert(key, NativeRowValue::new(body).unwrap().encode().unwrap());
        };
        for body in [
            NativeRowBody::ClaimIndex(index),
            NativeRowBody::Result(result),
            NativeRowBody::Case(case),
            NativeRowBody::Funding(funding.clone()),
            NativeRowBody::Assignment(a),
            NativeRowBody::AssignmentUse(used),
            NativeRowBody::JournalHead(head),
        ] {
            put(&mut state, body);
        }
        let anchor = state.assigned_case_anchor_v2(case.case, Some(case.result)).unwrap().unwrap();
        assert!(anchor.reopen(&state, id).is_ok());
        head.head.0[0] ^= 1;
        put(&mut state, NativeRowBody::JournalHead(head));
        assert!(anchor.reopen(&state, id).is_err());
        assert!(anchor.reopen_if_current(&state, id).unwrap().is_none());
        put(&mut state, NativeRowBody::JournalHead(anchor.pin().head));
        assert!(anchor.reopen_if_current(&state, id).unwrap().is_some());
        let mut wrong = funding.clone();
        wrong.payer_signature[0] ^= 1;
        put(&mut state, NativeRowBody::Funding(wrong));
        assert!(anchor.reopen_if_current(&state, id).is_err());
        assert!(anchor.reopen(&state, id).is_err());
        put(&mut state, NativeRowBody::Funding(funding));
        assert!(anchor.reopen(&state, id).is_ok());
        state.kernel_route.as_mut().unwrap().aux.remove(&(KERNEL_AUX_TABLE, NativeRowKey::AssignmentUse(id).encode()));
        assert!(anchor.reopen(&state, id).is_err());
    }

    #[test]
    fn worker_payment_cannot_leave_a_relay_required_assignment_without_current_custody() {
        assert!(check_worker_account_rotation_v2(false, 10, 10, 9, 10).is_ok());
        assert!(check_worker_account_rotation_v2(true, 10, 10, 9, 10).is_err());
        assert!(check_worker_account_rotation_v2(false, 11, 10, 9, 10).is_err());
        assert!(check_worker_account_rotation_v2(false, 10, 10, 10, 10).is_err());
    }

    #[test]
    fn native_claim_job_lookup_tracks_repeated_jobs_and_delta_undo() {
        let job = Hash64::from_bytes([3; 64]);
        let other = Hash64::from_bytes([4; 64]);
        let first = ZERO_HASH64;
        let last = Hash64::from_bytes([u8::MAX; 64]);
        let mut state = PalwChainStateV2::genesis();
        let initial_root = state.state_root();
        let unset = <PalwClaimStateV2 as borsh::BorshDeserialize>::deserialize(&mut &[0u8; 8192][..]).unwrap();
        assert_eq!(unset.job_identity, ZERO_HASH64);
        let mut named = unset.clone();
        named.job_identity = job;

        let one = PalwDeltaEntryV2::Claim { key: first, old: None, new: Some(unset.clone()) };
        let two = PalwDeltaEntryV2::Claim { key: last, old: None, new: Some(named.clone()) };
        let rename = PalwDeltaEntryV2::Claim { key: first, old: Some(unset), new: Some(named.clone()) };
        let remove = PalwDeltaEntryV2::Claim { key: last, old: Some(named), new: None };
        apply_delta_entry(&mut state, &one, false).unwrap();
        assert!(state.has_claim_for_job_v2(ZERO_HASH64));
        apply_delta_entry(&mut state, &two, false).unwrap();
        apply_delta_entry(&mut state, &rename, false).unwrap();
        apply_delta_entry(&mut state, &remove, false).unwrap();
        assert!(state.has_claim_for_job_v2(job));
        assert!(!state.has_claim_for_job_v2(ZERO_HASH64));
        assert!(!state.has_claim_for_job_v2(other));

        apply_delta_entry(&mut state, &remove, true).unwrap();
        apply_delta_entry(&mut state, &rename, true).unwrap();
        assert!(state.has_claim_for_job_v2(ZERO_HASH64));
        assert!(state.has_claim_for_job_v2(job));
        apply_delta_entry(&mut state, &two, true).unwrap();
        assert!(!state.has_claim_for_job_v2(job));
        apply_delta_entry(&mut state, &one, true).unwrap();
        assert!(!state.has_claim_for_job_v2(ZERO_HASH64));
        assert_eq!(state.state_root(), initial_root);
    }

    #[test]
    fn rooted_positive_claim_refuses_legacy_primary_and_kernel_holder_writes() {
        use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
        use misaka_palw_kernel::rows::{TABLE_CLAIMS_V1, TABLE_JOB_CLAIMS_V1, TABLE_OPV_CLAIMS_V1, TABLE_PROOF_SEALS_V1};
        use misaka_palw_positive_contract::{identity::ClaimId, native::KERNEL_AUX_TABLE};

        let claim = Hash64::from_bytes([13; 64]);
        let other = Hash64::from_bytes([17; 64]);
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(PalwKernelRouteStateV1::new(
            palw_kernel_route_policy_v1(claim, other),
            None,
            misaka_palw_kernel::rows::LedgerScalarsV1::default(),
        ));
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, other, 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1::default();
        let key = NativeRowKey::ClaimIndex(ClaimId(Digest(claim.as_bytes()))).encode();
        state.kernel_route.as_mut().unwrap().aux.insert((KERNEL_AUX_TABLE, key), vec![1]);
        let root = state.state_root();
        let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        assert!(builder.reject_positive_claim_alias_v2(other).is_ok());
        let row = <PalwClaimStateV2 as borsh::BorshDeserialize>::deserialize(&mut &[0u8; 8192][..]).unwrap();
        assert!(matches!(builder.write_claim(claim, Some(row)), Err(PalwStateV2Error::KernelRouteRefused(_))));
        let panel = PalwPanelStateV2 { anchor: other, seats: Vec::new(), bound_daa: 12 };
        assert!(matches!(builder.write_panel(claim, Some(panel)), Err(PalwStateV2Error::KernelRouteRefused(_))));
        assert!(matches!(builder.write_legacy_dispute(claim, Some(Default::default())), Err(PalwStateV2Error::KernelRouteRefused(_))));

        use crate::palw_bisect::{PalwBisectLadderV1, PalwBisectSpaceV1};
        let bond = PalwBondKeyV2(TransactionOutpoint::new(other, 0));
        let court = PalwCourtSessionStateV2 {
            claim,
            challenger_bond: bond,
            opened_daa: 20,
            deadline_daa: 120,
            ladder: PalwBisectLadderV1::open(
                &Hash64::from_u64_word(31),
                &Hash64::from_u64_word(32),
                &Hash64::from_u64_word(33),
                &Hash64::from_u64_word(34),
                PalwBisectSpaceV1::StepLeaves,
                8,
                20,
                24,
            )
            .unwrap(),
            dissection: None,
        };
        assert!(matches!(builder.write_court(other, Some(court)), Err(PalwStateV2Error::KernelRouteRefused(_))));

        use crate::{palw_court_duty_clock_v1::CourtDutyClockV1, palw_staged_court_state_v1::PalwStagedCourtRowV1};
        let duty = CourtDutyClockV1 {
            version: 1,
            profile_id: other,
            duty_id: other,
            claim,
            allocation_id: other,
            source_id: other,
            acquisition: K::TirAcquisition(claim, bond, other),
            answerer: bond,
            demand_id: other,
            turn: 0,
            predecessor_block: other,
            predecessor_daa: 20,
            first_eligible_daa: 21,
            response_deadline_daa: 24,
            original_hard_daa: 25,
            material_until_daa: 30,
        };
        assert!(matches!(
            builder.write_staged_row_v1(K::CourtDutyClock(other), Some(PalwStagedCourtRowV1::CourtDutyClock(Box::new(duty)))),
            Err(PalwStateV2Error::KernelRouteRefused(_))
        ));

        for (table, key, value) in [
            (TABLE_CLAIMS_V1, claim.as_bytes().to_vec(), vec![1]),
            (TABLE_OPV_CLAIMS_V1, claim.as_bytes().to_vec(), vec![1]),
            (TABLE_JOB_CLAIMS_V1, other.as_bytes().to_vec(), claim.as_bytes().to_vec()),
            (TABLE_PROOF_SEALS_V1, [claim.as_bytes(), other.as_bytes()].concat(), vec![1]),
        ] {
            assert!(matches!(builder.write_kernel_row(table, key, Some(value)), Err(PalwStateV2Error::KernelRouteRefused(_))));
        }
        assert!(builder.entries.is_empty());
        assert_eq!(builder.state.state_root(), root);
    }

    #[test]
    fn staged_alias_probes_cover_subject_namespaces_and_boundaries() {
        let subject = Hash64::from_bytes([2; 64]);
        let other = Hash64::from_bytes([3; 64]);
        let high = Hash64::from_bytes([u8::MAX; 64]);
        let bond = PalwBondKeyV2(TransactionOutpoint::new(high, u32::MAX));
        let side = PalwCourtSideV1::Executor;
        let aliases = [
            K::Claim(subject),
            K::Owner(subject, bond),
            K::InventoryOpen(subject, bond),
            K::Inventory(subject),
            K::TirAcquisition(subject, bond, high),
            K::TirRawChunk(subject),
            K::TirAcceptedBody(subject),
            K::TirPreparation(subject, high),
            K::TirClaim(subject),
            K::PublicTfp1FrameV1(subject),
            K::TirWitness(subject, bond),
            K::CourtDutyClock(subject),
            K::CourtSharedContext(subject),
            K::CourtSharedQuery(subject),
            K::CourtSharedIds(subject),
            K::CourtSharedStream(subject),
            K::CourtSharedChunk(subject, u64::MAX),
            K::CourtSharedResponse(subject, bond),
            K::CourtEndArchive(subject),
            K::CourtCloseReceipt(subject, side),
            K::CourtSharedRoot(subject, u64::MAX),
            K::CourtSharedRound(subject),
            K::CourtSharedBottom(subject),
            K::CourtArchiveProgress(subject, side),
            K::CourtMaterialDraft(subject, high),
            K::CourtMaterial(subject, high),
            K::CourtMaterialLedger(subject, bond),
        ];
        use super::super::palw_staged_court_fold_v1::staged_legacy_alias_subject_v2;
        for key in aliases {
            assert_eq!(staged_legacy_alias_subject_v2(key), Some(subject));
            let rows = BTreeMap::from([(key, ())]);
            assert!(has_legacy_staged_alias_v2(&rows, subject), "{key:?}");
            assert!(!has_legacy_staged_alias_v2(&rows, other), "{key:?}");
        }
        let rows = BTreeMap::from([
            (K::TirLayout(subject), ()),
            (K::TirContainer(subject), ()),
            (K::CourtService, ()),
            (K::CourtMaterialPart(subject, 0), ()),
        ]);
        assert!(!has_legacy_staged_alias_v2(&rows, subject));
        assert!(rows.keys().all(|&key| staged_legacy_alias_subject_v2(key).is_none()));
    }
}

#[cfg(test)]
mod archive_tests {
    use super::*;
    use crate::palw_staged_court_state_v1::PalwStagedCourtKeyV1 as K;
    use std::collections::BTreeMap;
}
