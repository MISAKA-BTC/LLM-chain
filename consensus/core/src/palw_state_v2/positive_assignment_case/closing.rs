//! RFC-0010 §11.3–5. Fold C from the authenticated BindResult and its
//! selected journal. No transaction, auxiliary row or caller can supply this
//! result. Keep progress, missing history and unresolved per-service rights
//! distinct from an actual release.
use super::super::positive_assignment_certification::reserve_p_workspace;
use super::*;
use crate::{
    palw_positive_assignment_funds_v2::{AssignmentAuthorizedDueV2, relay_origin_precedes_v2 as precedes},
    palw_positive_assignment_horizon_v2::AssignmentLiabilityHorizonV2,
    palw_positive_assignment_resources_v2::CaseServiceCostsV2,
    palw_positive_certification_v2::{
        PositiveCertificationOutcomeV2, check_assigned_certification_links_v2, check_positive_certification_result_links_v2,
        positive_certification_row_bytes_v2, positive_subject_key_v2, retained_positive_projection_v2,
    },
    palw_positive_common_replay_v2::LocalCourtOutcomeV2 as Outcome,
    palw_positive_court_v2::coordinator::native_body::PositiveNativeOperationV2 as Operation,
    palw_positive_source_read_v2::SourceQuantityV2,
};
use misaka_palw_positive_contract::{
    messages::{ClaimStatus, MinerDataStatus, WitnessStatus},
    native::certification_subject,
    rows::FundingRow,
};

pub(in crate::palw_state_v2) enum CaseEndV2 {
    Pending,
    Missing,
    Unresolved(CaseServicesV2),
    Closed { worker: Option<AssignmentAuthorizedDueV2>, inconclusive: bool, journal: JournalHeadRow, services: CaseServicesV2 },
}

/// Source rights remain payable when worker success fails. Quantities
/// without an authenticated payee and purpose are never money or a refund.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::palw_state_v2) struct CaseServicesV2 {
    pub earned: u64,
    pub paid: u64,
    pub unpaid: u64,
    pub source_units: u64,
    pub unfilled_units: u64,
    pub attempts: u32,
    pub checked_relations: u64,
    pub record_bytes: u64,
    pub unresolved_admission: bool,
    pub unresolved_record_bytes: u64,
    pub unresolved_relations: u64,
    pub released_capital: u64,
    pub liability: AcceptedMaterial,
    pub finish: AcceptedMaterial,
}

#[derive(Default)]
pub(super) struct ServiceReplayV2 {
    attempts: u32,
    checked_relations: u64,
    pub(super) record_bytes: u64,
    terminal: Option<AcceptedOrigin>,
}

impl NativeAssignedCourtV2 {
    // Reopen both dimensions of the original all-attempt quote. Unused
    // record capacity cannot finance extra checked relations or vice versa.
    pub(super) fn check_service_reserve(
        &self,
        assignment: &AssignmentRow,
        material: &AssignmentAdmissionMaterialV2,
    ) -> Result<(u64, u64, u64), PalwStateV2Error> {
        self.checked_service_costs(assignment, material).map(|(limits, _)| limits)
    }

    // All consumers of the selected archive see the same actual work and
    // the same first deliveries, including a Case with no source requests.
    pub(super) fn check_selected_service_reserve(
        &self,
        assignment: &AssignmentRow,
        material: &AssignmentAdmissionMaterialV2,
        rooted: &PositiveRowBundleV2,
        totals: &SourceTotals,
    ) -> Result<(), PalwStateV2Error> {
        self.services.check_attempts(&rooted.case, rooted.result.result.decode)?;
        let (frames, limit) = crate::palw_positive_assignment_funds_v2::assignment_submission_window_v2(assignment, &rooted.case)
            .ok_or_else(|| refuse("Case transport differs from original submission limits"))?;
        if frames != self.court.charged_wire_bytes() || add(frames, self.services.record_bytes)? > limit {
            return Err(refuse("replayed frames or records differ from the Case transport allowance"));
        }
        let (_, costs) = self.checked_service_costs(assignment, material)?;
        let catalog = SourceQuantityV2 { units: material.source.units, opening_bytes: material.source.opening_bytes };
        totals.check_cover(catalog, costs, &rooted.funding)
    }

    fn checked_service_costs(
        &self,
        assignment: &AssignmentRow,
        material: &AssignmentAdmissionMaterialV2,
    ) -> Result<((u64, u64, u64), CaseServiceCostsV2), PalwStateV2Error> {
        self.services.check_submissions(
            self.prover_usage,
            self.court.charged_wire_bytes(),
            assignment.prover_consent.max_submitted_bytes,
        )?;
        let (max_record_bytes, retained_bytes) = crate::palw_positive_assignment_horizon_v2::case_record_and_retention_v2(
            &assignment.source_consent,
            &material.positive_policy,
            &material.funding_relay,
            material.job.exact_decode_tokens,
        )
        .map_err(refuse)?;
        let max_relations = self
            .prepared
            .descriptor()
            .mandatory_relations
            .checked_mul(u64::from(material.positive_policy.max_attempts))
            .ok_or_else(|| refuse("Case relation capacity overflow"))?;
        let costs =
            self.services.check_reserve(&material.native_preimages.case_fees, self.fee_reserve, max_relations, max_record_bytes)?;
        Ok(((max_relations, max_record_bytes, retained_bytes), costs))
    }
}

impl ServiceReplayV2 {
    // The personal cursor restarts at a new admission. The op8 envelope
    // covers every record and signed frame, including a retired prover's
    // late rejection. ContractCourt already includes the packet signature.
    fn check_submissions(&self, current: Option<ProverUsage>, signed_frames: u64, limit: u64) -> Result<(), PalwStateV2Error> {
        let total = add(self.record_bytes, signed_frames)?;
        let consistent = match current {
            None => self.attempts == 0 && total == 0,
            Some(p) => p.attempts > 0 && p.submitted > 0 && p.case_totals() == Some((self.attempts, total)),
        };
        if !consistent || total > limit {
            return Err(refuse("assigned submissions differ from the personal cursor or exceed the original cap"));
        }
        Ok(())
    }

    // The r1 record codec fixes the exact size of each admitted attempt.
    // Failed attempts retain their record, but a rejected frame never
    // counts as a completed relation. Unused attempts have no actual cost.
    fn check_attempts(&self, case: &CaseRow, decode: u32) -> Result<(), PalwStateV2Error> {
        let attempts = u64::from(self.attempts);
        let bytes = misaka_palw_positive_contract::record::wire_size(decode).map_err(refuse)?;
        let relations = case.coverage.mandatory_relations;
        if self.attempts != case.usage.witness_attempts
            || self.attempts > case.service.budget.witness_attempts
            || bytes.checked_mul(attempts) != Some(self.record_bytes)
            || relations.checked_mul(attempts).is_none_or(|n| self.checked_relations > n)
            || (case.status == ClaimStatus::PositivePassed && self.checked_relations < relations)
        {
            return Err(refuse("Case service quantities differ from the accepted attempts"));
        }
        Ok(())
    }

    /// check_selected_source_receipts_v2 retains the entire non-catalog
    /// reserve even after a partial debit. Count work across replacements
    /// against that reserve alone, never against unrequested source units.
    pub(super) fn check_reserve(
        &self,
        prices: &crate::palw_positive_assignment_resources_v2::AssignmentCaseFeeScheduleV2,
        reserve: source::CaseFeeReserve,
        max_relations: u64,
        max_record_bytes: u64,
    ) -> Result<CaseServiceCostsV2, PalwStateV2Error> {
        if self.checked_relations > max_relations || self.record_bytes > max_record_bytes {
            return Err(refuse("Case work exceeds its original relation or record limit"));
        }
        let measured = prices.case_service_costs(self.checked_relations, self.record_bytes).map_err(refuse)?;
        if !reserve.covers_services(measured.total) {
            return Err(refuse("Case work exceeds its original non-source fee reserve"));
        }
        Ok(measured)
    }

    /// Single pass on the selected Case. Price each holding against its
    /// own original. No repeated Court replay or inferred receipt.
    pub(super) fn source_close(
        &self,
        state: &PalwChainStateV2,
        backing: &NativeCommittedAssignedCaseV2,
        bundle: &PositiveRowBundleV2,
        finish: Option<AcceptedMaterial>,
        now: u64,
        work: u64,
    ) -> Result<crate::palw_positive_source_read_v2::PositiveSourceCloseV2, PalwStateV2Error> {
        use crate::palw_positive_source_read_v2::PositiveSourceCloseV2;
        let a = backing.assignment();
        let m = backing.material();
        if self.terminal != finish.map(|f| f.origin) || self.terminal.is_some_and(|t| t.accepted_daa > now) {
            return Err(refuse("source accounting differs from the selected terminal"));
        }
        let selected = state.last_point().ok_or_else(missing)?;
        let latest = self.terminal.map(|f| add(f.accepted_daa, m.certification_policy.prosecution_window_daa)).transpose()?;
        if selected.daa_score > now {
            return Err(refuse("source accounting precedes its selected point"));
        }
        let certification = source_certification(state, backing, bundle, finish, latest, selected, work)?;
        Ok(PositiveSourceCloseV2 {
            now_daa: now,
            retention_until_daa: a.source_consent.budget.retention_until,
            maturity_daa: bundle.case.maturity_daa,
            pending_fraud: bundle.case.unresolved_fraud != 0,
            prosecution_through_daa: latest,
            certification,
            unassigned_admission: m.native_preimages.case_fees.admission != 0,
            unassigned_record_bytes: self.record_bytes,
            unassigned_relations: self.checked_relations,
            retained_capital: bundle.funding.capital.remaining,
        })
    }

    /// Borrow the same verified event as the row projection. Failed attempts,
    /// retries and the reserved upper bound are never a completed relation.
    pub(super) fn observe(
        &mut self,
        event: &NativeAssignedCourtAdvanceV2,
        operation: &Operation,
        origin: AcceptedOrigin,
    ) -> Result<(), PalwStateV2Error> {
        match (&event.outcome, operation) {
            (Outcome::CandidateOpened, Operation::WitnessCommit { witness, record, .. }) => {
                let step = event.panel.as_ref().ok_or_else(missing)?;
                if self.terminal.is_some()
                    || step.author != witness.author
                    || step.origin != origin
                    || step.result != witness.result
                    || witness.attempt != self.attempts
                    || event.after.last_attempt.is_none_or(|a| a.witness != witness.id() || a.author != step.author)
                    || record.is_empty()
                {
                    return Err(refuse("wrong assigned record author or operation"));
                }
                self.attempts = self.attempts.checked_add(1).ok_or_else(|| refuse("attempt overflow"))?;
                self.record_bytes = add(self.record_bytes, record.len() as u64)?;
            }
            (outcome, Operation::ExactFrame { .. }) => {
                let step = event.panel.as_ref().ok_or_else(missing)?;
                let active = event.before.last_attempt.ok_or_else(missing)?;
                if self.terminal.is_some()
                    || active.status != WitnessStatus::Checking
                    || active.author != step.author
                    || step.origin != origin
                    || !(event.rejected_frame()
                        || (matches!(outcome, Outcome::FrameChecked)
                            && event.before.cursor.checked_add(1) == Some(event.after.cursor)))
                {
                    return Err(refuse("different Panel, frame or checked relation"));
                }
                if matches!(outcome, Outcome::FrameChecked) {
                    self.checked_relations = add(self.checked_relations, 1)?;
                }
            }
            (_, Operation::Finish { .. }) if self.terminal.is_none() && event.rejected_finish() => {}
            (Outcome::Finished(TerminalKindV2::PositivePassed), Operation::Finish { .. })
            | (Outcome::Expired, Operation::Expire { .. }) => {
                if self.terminal.replace(origin).is_some() {
                    return Err(refuse("repeated Case terminal"));
                }
            }
            (Outcome::External, Operation::SourceRequest { .. } | Operation::SourceResponse { .. }) => {}
            _ => return Err(refuse("no accepted service result for archived Case operation")),
        }
        if self.attempts != event.after.attempts {
            return Err(refuse("missing assigned witness attempt"));
        }
        Ok(())
    }
}

fn add(a: u64, b: u64) -> Result<u64, PalwStateV2Error> {
    a.checked_add(b).ok_or_else(|| refuse("Case service arithmetic overflow"))
}

#[derive(Default)]
pub(super) struct SourceTotals {
    pub(super) requested: u64,
    pub(super) completed: u64,
    pub(super) paid_units: SourceQuantityV2,
    pub(super) unpaid_units: SourceQuantityV2,
    pub(super) earned: u64,
    pub(super) reserved: SourceQuantityV2,
    pub(super) outstanding: u64,
}
impl SourceTotals {
    // Price and quantity are independent. A shorter delivered opening
    // leaves bytes, not additional canonical units. Neither protected
    // capital nor surplus can make up a shortfall in the fee leg.
    fn check_cover(&self, catalog: SourceQuantityV2, costs: CaseServiceCostsV2, funding: &FundingRow) -> Result<(), PalwStateV2Error> {
        let mut left = catalog;
        for q in [self.paid_units, self.unpaid_units, self.reserved] {
            if (q.units == 0) != (q.opening_bytes == 0) || q.units > q.opening_bytes {
                return Err(refuse("invalid first-response quantities"));
            }
            left.units = left.units.checked_sub(q.units).ok_or_else(|| refuse("too many selected source units"))?;
            left.opening_bytes =
                left.opening_bytes.checked_sub(q.opening_bytes).ok_or_else(|| refuse("source openings exceed catalog"))?;
        }
        // The selected receipt walk authenticated each provider and paid
        // output. Deduct its paid part once. A pending request protects
        // funding here but does not create a payment at closure.
        let protected_sources = source::source_floor(self.earned, funding.fee.paid, 0, self.outstanding)
            .ok_or_else(|| refuse("Case service debits exceed actual provision"))?;
        let fee = funding.fee;
        if left.units > left.opening_bytes
            || add(protected_sources, costs.total)? > fee.remaining
            || add(fee.remaining, fee.paid)? != funding.basis.required_fee
            || funding.capital.remaining != funding.basis.required_capital
            || funding.capital.remaining != funding.capital.initial
            || funding.surplus.remaining != funding.surplus.initial
        {
            return Err(refuse("Case fees, outstanding work and protected balances differ from the funded lock"));
        }
        Ok(())
    }

    pub(super) fn check_prices(
        &self,
        prices: &crate::palw_positive_assignment_resources_v2::AssignmentCaseFeeScheduleV2,
        paid: u64,
    ) -> Result<(), PalwStateV2Error> {
        let due = |q: SourceQuantityV2| prices.source_due(q.units, q.opening_bytes).map_err(refuse);
        if due(self.paid_units)? != paid
            || add(paid, due(self.unpaid_units)?)? != self.earned
            || due(self.reserved)? != self.outstanding
        {
            return Err(refuse("source quantities differ from original first response and pending fees"));
        }
        Ok(())
    }

    pub(super) fn reconcile(&self, status: MinerDataStatus, charged: u64, paid: u64, remaining: u64) -> Result<u64, PalwStateV2Error> {
        let expected = if self.reserved.units != 0 {
            MinerDataStatus::Pending
        } else if self.completed != 0 {
            MinerDataStatus::Complete
        } else {
            MinerDataStatus::NotRequested
        };
        let unpaid = source::source_floor(self.earned, paid, 0, 0).ok_or_else(|| refuse("Case overpayment"))?;
        if self.completed != add(self.paid_units.units, self.unpaid_units.units)?
            || add(self.completed, self.reserved.units)? != self.requested
            || expected != status
            || charged != self.earned
            || (self.reserved.units == 0) != (self.outstanding == 0)
            || add(unpaid, self.outstanding)? > remaining
        {
            return Err(refuse("selected source union, obligations and first deliveries disagree"));
        }
        Ok(unpaid)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AttestorState {
    Waiting,
    NeedsRelease,
    Released,
}

/// A source unit remains observable when the independent P evidence is
/// unavailable. A contradictory signature or selected position is an error.
/// The fee statement never grants a worker payment or releases collateral.
fn source_certification(
    state: &PalwChainStateV2,
    backing: &NativeCommittedAssignedCaseV2,
    bundle: &PositiveRowBundleV2,
    finish: Option<AcceptedMaterial>,
    latest: Option<u64>,
    selected: &PalwBlockContextV2,
    work: u64,
) -> Result<crate::palw_positive_source_read_v2::SourceCertificationV2, PalwStateV2Error> {
    use crate::palw_positive_source_read_v2::SourceCertificationV2 as P;
    let subject = certification_subject(&bundle.result.result);
    let Some(bytes) = positive_certification_row_bytes_v2(state, subject).map_err(PalwStateV2Error::NativeResource)? else {
        return Ok(P::Unavailable);
    };
    let m = backing.material();
    let schedule = &m.native_preimages.source_policy.work;
    let scan = schedule.court_body_work(bytes.len() as u64).map_err(refuse)?;
    let Some(mut work) = work.checked_sub(scan) else { return Ok(P::Unavailable) };
    let (row, votes, drawn) = retained_positive_projection_v2(&positive_subject_key_v2(subject), bytes, selected).map_err(refuse)?;
    let fixed = &row.fixed;
    check_assigned_certification_links_v2(fixed, &bundle.result, &bundle.case, backing.assignment(), &m.certification_policy)
        .map_err(refuse)?;
    if fixed.finality.is_some_and(|f| Some(f.material) != finish || f.material.origin != f.origin)
        || (bundle.case.status == ClaimStatus::EndedUnverified
            && finish.is_none_or(|f| fixed.outcome.map(|(_, at)| at) != Some(f.origin.accepted_daa)))
    {
        return Err(refuse("source accounting differs from the original P terminal"));
    }
    let roster = if drawn.is_empty() {
        &[][..]
    } else {
        let Some(roster) = metered_verifier_roster_bytes_v2(backing, &mut work)? else { return Ok(P::Unavailable) };
        roster
    };
    if let Err(e) =
        row.authenticate_case_seats_v2(votes, drawn, &bundle.result.result, roster, &|key| state.bond(key), schedule, &mut work)
    {
        return if e.kind() == std::io::ErrorKind::WouldBlock { Ok(P::Unavailable) } else { Err(refuse(e)) };
    }
    let liable = row.tally.liable;
    Ok(if fixed.liability_release.is_some() {
        release_status(
            liable,
            fixed.liability_release,
            finish.ok_or_else(missing)?,
            latest.ok_or_else(missing)?,
            bundle.case.maturity_daa,
            selected,
        )?;
        P::ReleaseRecorded
    } else if fixed.outcome.is_none() {
        P::Pending
    } else if liable {
        P::AwaitingRelease
    } else {
        P::DecisionRecorded
    })
}

/// Authenticate actual P outcome and any positive-vote collateral release at
/// its own material and selected position. A clock alone never supplies either.
fn attestors(
    state: &PalwChainStateV2,
    ctx: &PalwBlockContextV2,
    backing: &NativeCommittedAssignedCaseV2,
    bundle: &PositiveRowBundleV2,
    finish: AcceptedMaterial,
    latest: u64,
) -> Result<AttestorState, PalwStateV2Error> {
    let subject = certification_subject(&bundle.result.result);
    let policy = &backing.material().certification_policy;
    let bytes = positive_certification_row_bytes_v2(state, subject).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(missing)?;
    let (row, ..) = retained_positive_projection_v2(&positive_subject_key_v2(subject), bytes, ctx).map_err(refuse)?;
    check_assigned_certification_links_v2(&row.fixed, &bundle.result, &bundle.case, backing.assignment(), policy).map_err(refuse)?;
    let Some((outcome, decided)) = row.fixed.outcome else { return Ok(AttestorState::Waiting) };
    if row.fixed.finality.is_some_and(|f| f.material != finish || f.origin != finish.origin) {
        return Err(refuse("P decision does not precede the selected Case close"));
    }
    if outcome == PositiveCertificationOutcomeV2::Certified
        && (decided < bundle.case.maturity_daa
            || decided < latest
            || (policy.veto > 0 && row.tally.negative >= u32::from(policy.veto)))
    {
        return Err(refuse("invalid actual P certification at the prosecution boundary"));
    }
    // checked_worker authenticates the votes and rechecks failed P at its
    // decision clock. Check every release even if no collateral was held.
    let liable = row.tally.liable;
    release_status(liable, row.fixed.liability_release, finish, latest, bundle.case.maturity_daa, ctx)
}

fn release_status(
    liable: bool,
    release: Option<crate::palw_positive_certification_v2::PositiveCertificationLiabilityReleaseV2>,
    finish: AcceptedMaterial,
    latest: u64,
    maturity: u64,
    ctx: &PalwBlockContextV2,
) -> Result<AttestorState, PalwStateV2Error> {
    if let Some(r) = release {
        if r.closed_material != finish
            || r.latest_decision_daa != latest
            || r.point.daa <= latest
            || r.point.daa < maturity
            || r.point.daa > ctx.daa_score
            || r.point.blue_score > ctx.blue_score
            || r.point.blue_score <= finish.origin.accepted_blue_score
            || (r.point.blue_score == ctx.blue_score && r.point.daa != ctx.daa_score)
            || (r.point.blue_score == ctx.blue_score && r.point.block.0 != ctx.block.as_bytes())
        {
            return Err(refuse("P release does not bind this selected terminal or responsibility"));
        }
        return Ok(AttestorState::Released);
    }
    Ok(if liable { AttestorState::NeedsRelease } else { AttestorState::Released })
}

struct CloseReplay {
    worker: Option<AssignmentAuthorizedDueV2>,
    attestors: AttestorState,
    services: CaseServicesV2,
    capital: u64,
}

fn replay_for_close(
    state: &PalwChainStateV2,
    ctx: &PalwBlockContextV2,
    backing: &NativeCommittedAssignedCaseV2,
    close: AcceptedOrigin,
) -> Result<Option<CloseReplay>, PalwStateV2Error> {
    use crate::palw_positive_assignment_resources_v2::{AssignmentSourceReleaseV2, AssignmentSourceResponsibilityV2};
    let id = backing.assignment().id();
    let (a, bundle, pin) = rooted_bundle(state, id)?;
    let parent = state.last_point().ok_or_else(missing)?;
    check_due_case_origin((parent.block, state.state_root(), &pin), (backing.parent(), backing.parent_state_root(), backing.pin()))?;
    if &a != backing.assignment() {
        return Err(refuse("different selected Assignment Case at close"));
    }
    let m = backing.material();
    let policy = &m.assignment_policy;
    let horizon = AssignmentLiabilityHorizonV2::derive(
        &a.bundle,
        &a.source_consent,
        &a.prover_consent,
        policy,
        &m.certification_policy,
        m.positive_policy.max_retention_daa,
        a.origin.accepted_daa,
    )
    .map_err(refuse)?;
    let h = a.source_consent.budget.retention_until;
    if add(h, policy.refund_window_daa)? != horizon.refund_before_daa
        || !m.funding_relay.requires_relay()
        || m.native_preimages.source_policy.responsibility != AssignmentSourceResponsibilityV2::FeeOnlyV1
        || m.native_preimages.source_policy.release != AssignmentSourceReleaseV2::AfterSignedDutiesRetentionAndLiabilityV1
    {
        return Err(refuse("unsupported Case release or refund boundary"));
    }
    if ctx.daa_score < h || ctx.daa_score < bundle.case.maturity_daa || bundle.case.unresolved_fraud != 0 {
        return Ok(None);
    }
    let rooted = PositiveRowsV2::new(state).assignment(id).map_err(required_row_error)?;
    super::super::positive_assignment::check_poster_open_v2(state, backing.open_carriage(), &a, &rooted.funding)?;
    TransitionBuilder::assignment_role_accounts_v2_at(state, &a, policy.max_role_candidates, policy.max_prover_joins)?;
    reject_legacy_aliases(state, &a, &bundle.result.result)?;
    let (machine, totals) = replay_assigned_court_and_sources_v2(state, backing, &bundle)?;
    let replay = &machine.services;
    match bundle.case.status {
        ClaimStatus::ResultCommitted | ClaimStatus::Pending => return Ok(None),
        ClaimStatus::PositivePassed | ClaimStatus::EndedUnverified => {}
        // The initial closed fraud topology cannot authorize a charge or
        // disposition for a different ingress profile.
        ClaimStatus::ClaimRefuted | ClaimStatus::Revoked => return Err(missing()),
    }
    let finish = machine.accepted_finish.ok_or_else(missing)?;
    if replay.terminal != Some(finish.origin)
        || machine
            .court
            .last_attempt()
            .is_some_and(|a| matches!(a.status, WitnessStatus::Checking | WitnessStatus::Building | WitnessStatus::Committed))
    {
        return Err(refuse("missing completion of an assigned Panel attempt"));
    }
    let latest = add(finish.origin.accepted_daa, m.certification_policy.prosecution_window_daa)?;
    if ctx.daa_score <= latest {
        return Ok(None);
    }
    let attestors = attestors(state, ctx, backing, &bundle, finish, latest)?;
    if attestors == AttestorState::Waiting {
        return Ok(None);
    }
    let worker = checked_worker(state, ctx, backing, &bundle, &machine, finish, Some(close))?;
    let fund = &bundle.funding;
    let unpaid = totals.reconcile(bundle.case.miner_data, bundle.case.usage.fee, fund.fee.paid, fund.fee.remaining)?;
    let prices = &m.native_preimages.case_fees;
    // The closing fold also needs every unused part of the original
    // catalog and the retention tail, just like a restored open Case.
    if !source::retained_fee_reserve(m, &a, &bundle.case, fund)
        || fund.liability != bundle.case.liability
        || fund.capital.remaining == 0
    {
        return Err(refuse("Case fee or capital changed outside selected payments"));
    }
    // The original schedule prices these activities for reservation. Under
    // r1 the first source delivery has a provider-bound fee intent. Native
    // Bind, record and arithmetic admission do not contain that assignment
    // of a monetary right. Do not redirect them to a signer or Case payer.
    let services = CaseServicesV2 {
        earned: totals.earned,
        paid: fund.fee.paid,
        unpaid,
        source_units: totals.completed,
        unfilled_units: totals.reserved.units,
        attempts: replay.attempts,
        checked_relations: replay.checked_relations,
        record_bytes: replay.record_bytes,
        unresolved_admission: prices.admission != 0,
        unresolved_record_bytes: replay.record_bytes,
        unresolved_relations: replay.checked_relations,
        released_capital: 0,
        liability: fund.liability,
        finish,
    };
    Ok(Some(CloseReplay { worker, attestors, services, capital: fund.capital.remaining }))
}

impl CaseServicesV2 {
    fn complete(self, journal: JournalHeadRow, worker: Option<AssignmentAuthorizedDueV2>, capital: u64) -> CaseEndV2 {
        if self.unresolved_admission || self.unresolved_record_bytes > 0 || self.unresolved_relations > 0 {
            return CaseEndV2::Unresolved(self);
        }
        // Neither op6 nor a failed P is an RFC-0009 INCONCLUSIVE receipt.
        // This profile has no independent ingress for such a disposition.
        CaseEndV2::Closed { worker, inconclusive: false, journal, services: Self { released_capital: capital, ..self } }
    }
}

pub(in crate::palw_state_v2) fn case_at_assignment_close_v2(
    state: &PalwChainStateV2,
    ctx: &PalwBlockContextV2,
    backing: &NativeCommittedAssignedCaseV2,
    close: AcceptedOrigin,
) -> Result<CaseEndV2, PalwStateV2Error> {
    use crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable;
    let head = backing.pin().head;
    if close.accepting_block.0 != ctx.block.as_bytes()
        || close.accepted_blue_score != ctx.blue_score
        || close.accepted_daa != ctx.daa_score
        || !precedes(head.history.origin, close)
    {
        return Err(refuse("invalid Case close position"));
    }
    let replay = match replay_for_close(state, ctx, backing, close) {
        Err(PalwStateV2Error::NativeContextUnavailable(HistoryUnavailable)) => return Ok(CaseEndV2::Missing),
        Err(error) => return Err(error),
        Ok(None) => return Ok(CaseEndV2::Pending),
        Ok(Some(replay)) => replay,
    };
    if replay.attestors != AttestorState::Released {
        return Ok(CaseEndV2::Pending);
    }
    Ok(replay.services.complete(head, replay.worker, replay.capital))
}

pub(super) fn check_case_archive(
    state: &PalwChainStateV2,
    backing: &NativeCommittedAssignedCaseV2,
    rooted: &PositiveRowBundleV2,
) -> Result<(), PalwStateV2Error> {
    // Even a missing intermediate prefix forbids using absence as evidence of
    // nonperformance. The initial record also authenticates Assignment Bind.
    if (backing.records().len() as u64) < backing.pin().head.sequence {
        return Err(missing());
    }
    let p = &backing.material().positive_policy;
    drop(NativeAssignedArchiveV2::new(
        state,
        backing,
        rooted,
        CaseJournalLimits {
            max_record_bytes: p.max_case_journal_bytes,
            max_payload_bytes: p.max_case_journal_bytes,
            max_aux_entries: 2,
            max_aux_preimage_bytes: crate::palw_positive_assignment_case_material_v2::ASSIGNED_CASE_BOUNDARY_BYTES_V2 as u64,
            max_total_preimage_bytes: p.max_case_journal_bytes,
            max_logical_heap_bytes: p.max_case_heap_bytes,
        },
    )?);
    Ok(())
}

/// The selected Assignment census bounds each ordered index walk. Only
/// cases which actually open their retained archive spend replay slots.
/// Missing originals are errors, never a reason to bypass one case.
pub(super) fn replay_due_prefix(
    subjects: impl Iterator<Item = Hash64>,
    live_cap: usize,
    mut available: usize,
    mut attempt: impl FnMut(Hash64) -> Result<bool, PalwStateV2Error>,
) -> Result<usize, PalwStateV2Error> {
    let mut subjects = subjects.take(live_cap);
    while available != 0 {
        let Some(subject) = subjects.next() else { break };
        if attempt(subject)? {
            available -= 1;
        }
    }
    Ok(available)
}

impl TransitionBuilder<'_> {
    /// RFC-0010 §8.6. Only the original P attestors' collateral is
    /// eligible here. No new Open profile, service or refund entitlement
    /// follows from this individual release. Never reopen a legacy S/K/V.
    pub(super) fn release_due_case_attestors_v2(
        &mut self,
        parent: &PalwChainStateV2,
        ctx: &PalwBlockContextV2,
        input: &mut PositiveCaseReplayInputV2<'_>,
        parent_root: &mut Option<Hash64>,
        remaining: usize,
    ) -> Result<(), PalwStateV2Error> {
        use crate::palw_positive_certification_v2::PositiveCertificationFixedV2;
        use borsh::BorshDeserialize;

        let Some(route) = parent.kernel_route_state_v1() else { return Ok(()) };
        let due = route.releasable_positive_certification_subjects_v2(ctx.daa_score);
        replay_due_prefix(due, input.live_case_cap, remaining, |subject| {
            let subject = Digest(subject.as_bytes());
            let bytes =
                positive_certification_row_bytes_v2(parent, subject).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(missing)?;
            if bytes
                != positive_certification_row_bytes_v2(&self.state, subject)
                    .map_err(PalwStateV2Error::NativeResource)?
                    .ok_or_else(missing)?
            {
                // Reconsider any change in this fold on its own parent archive.
                return Ok(false);
            }
            let fixed = PositiveCertificationFixedV2::deserialize(&mut &bytes[..]).map_err(refuse)?;
            if fixed.header.subject != subject
                || fixed.liability_release.is_some()
                || fixed.liability_due_at_v2().is_none_or(|at| at > ctx.daa_score)
            {
                return Err(refuse("P liability index differs from selected original"));
            }
            let mut workspace = TirNativeRequestsV1::new();
            workspace.exact_v1::<misaka_palw_positive_contract::rows::NativeRowValue>(16).map_err(PalwStateV2Error::NativeResource)?;
            workspace
                .exact_v1::<u8>((8 * misaka_palw_positive_contract::rows::MAX_NATIVE_KEY_BYTES) as u64)
                .map_err(PalwStateV2Error::NativeResource)?;
            let _heads = reserve_p_workspace(workspace.bytes_v1())?;
            let (before, original, pin) = rooted_bundle(parent, fixed.header.assignment)?;
            check_positive_certification_result_links_v2(&fixed.header, &original.result, &original.case).map_err(refuse)?;
            // Same signed parent image. Still compare every live row and
            // keep a different journal head pending until its own archive.
            let Some((assignment, bundle, _)) = original.reopen_if_current(&self.state, fixed.header.assignment)? else {
                return Ok(false);
            };
            if before != assignment
                || original.index != bundle.index
                || original.funding != bundle.funding
                || original.case != bundle.case
                || original.result != bundle.result
                || bundle.case.status != ClaimStatus::PositivePassed
                || bundle.case.unresolved_fraud != 0
                || ctx.daa_score < bundle.case.maturity_daa
            {
                return Ok(false);
            }
            let backing = load_due_case(input, parent, parent_root, &before, &pin)?;
            let machine = replay_assigned_court_history_v2(&self.state, &backing, &bundle)?;
            let session = machine.certification_session(&self.state, ctx, &backing)?;
            self.release_positive_certification_liability_v2(ctx, &session)?;
            Ok(true)
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_prices() -> crate::palw_positive_assignment_resources_v2::AssignmentCaseFeeScheduleV2 {
        crate::palw_positive_assignment_resources_v2::AssignmentCaseFeeScheduleV2 {
            version: 2,
            revision: 1,
            admission: 7,
            per_source_unit: 9,
            per_source_opening_byte: 1,
            per_checked_relation: 5,
            per_record_byte: 2,
            capital_per_retained_byte: 1,
        }
    }

    #[test]
    fn selected_source_repricing_distinguishes_equal_totals_across_debit_and_reservation() {
        let prices = test_prices();
        let one = |opening_bytes| SourceQuantityV2 { units: 1, opening_bytes };
        let mut totals = SourceTotals {
            requested: 3,
            completed: 2,
            paid_units: one(11),
            unpaid_units: one(13),
            earned: 42,
            reserved: one(15),
            outstanding: 24,
        };
        totals.check_prices(&prices, 20).unwrap();
        assert_eq!(totals.reconcile(MinerDataStatus::Pending, 42, 20, 46).unwrap(), 22);
        std::mem::swap(&mut totals.paid_units, &mut totals.unpaid_units);
        assert!(totals.check_prices(&prices, 20).is_err());
        totals.paid_units = SourceQuantityV2 { units: 2, opening_bytes: 24 };
        totals.unpaid_units = SourceQuantityV2::default();
        totals.check_prices(&prices, 42).unwrap();
        assert_eq!(totals.reconcile(MinerDataStatus::Pending, 42, 42, 24).unwrap(), 0);
        totals.reserved.opening_bytes -= 1;
        assert!(totals.check_prices(&prices, 42).is_err());
        totals.reserved.opening_bytes = u64::MAX;
        assert!(totals.check_prices(&prices, 42).is_err());
    }

    #[test]
    fn case_costs_require_the_exact_records_and_checked_relations_of_accepted_attempts() {
        let (_, result, mut case, ..) = crate::palw_positive_rows_v2::tests::signed_bundle();
        let decode = result.result.decode;
        let bytes = misaka_palw_positive_contract::record::wire_size(decode).unwrap();
        let mandatory = case.coverage.mandatory_relations;
        case.usage.witness_attempts = 1;
        let mut work = ServiceReplayV2 { attempts: 1, record_bytes: bytes, checked_relations: mandatory, terminal: None };
        work.check_attempts(&case, decode).unwrap();
        work.checked_relations -= 1;
        assert!(work.check_attempts(&case, decode).is_err());
        case.status = ClaimStatus::Pending;
        work.check_attempts(&case, decode).unwrap();
        work.checked_relations = mandatory + 1;
        assert!(work.check_attempts(&case, decode).is_err());
        // One prior failed attempt with a real record and one successful
        // retry. Neither the complete first record nor its checks vanish.
        case.status = ClaimStatus::PositivePassed;
        case.usage.witness_attempts = 2;
        work.attempts = 2;
        assert!(work.check_attempts(&case, decode).is_err());
        work.record_bytes += bytes;
        work.check_attempts(&case, decode).unwrap();
        work.record_bytes += 1;
        assert!(work.check_attempts(&case, decode).is_err());
    }

    #[test]
    fn case_close_distinguishes_paid_source_pending_and_measured_work_at_the_fee_boundary() {
        let (_, _, _, mut f, ..) = crate::palw_positive_rows_v2::tests::signed_bundle();
        let prices = crate::palw_positive_assignment_resources_v2::AssignmentCaseFeeScheduleV2 {
            admission: 1,
            per_source_unit: 1,
            ..test_prices()
        };
        let costs = prices.case_service_costs(0, 0).unwrap();
        let one = SourceQuantityV2 { units: 1, opening_bytes: 2 };
        let catalog = SourceQuantityV2 { units: 3, opening_bytes: 7 };
        let totals =
            SourceTotals { requested: 3, completed: 2, paid_units: one, unpaid_units: one, earned: 6, reserved: one, outstanding: 3 };
        f.fee.paid = 3;
        f.fee.remaining -= 3;
        totals.check_prices(&prices, f.fee.paid).unwrap();
        // 3 paid, 3 owed, 3 pending, 1 unresolved admission. Extra
        // catalog bytes cannot be exchanged for a fourth unit.
        totals.check_cover(catalog, costs, &f).unwrap();
        assert!(totals.check_cover(SourceQuantityV2 { units: 2, ..catalog }, costs, &f).is_err());
        assert!(totals.check_cover(SourceQuantityV2 { units: 5, ..catalog }, costs, &f).is_err());
        assert!(totals.check_cover(catalog, prices.case_service_costs(1, 0).unwrap(), &f).is_err());
        let mut moved = f.clone();
        moved.capital.remaining -= 1;
        moved.surplus.remaining += 1;
        assert!(totals.check_cover(catalog, costs, &moved).is_err());
        let missing = SourceTotals { reserved: SourceQuantityV2 { units: 0, opening_bytes: 3 }, ..totals };
        assert!(missing.check_cover(catalog, costs, &f).is_err());
        let overflow = SourceTotals { outstanding: u64::MAX, reserved: one, ..missing };
        assert!(overflow.check_cover(catalog, costs, &f).is_err());
    }

    #[test]
    fn equal_service_cost_cannot_exchange_record_and_relation_limits() {
        let prices = test_prices();
        let reserve = source::CaseFeeReserve::new(84, 38).unwrap();
        for (checked_relations, record_bytes) in [(1, 17), (5, 7)] {
            let replay = ServiceReplayV2 { checked_relations, record_bytes, ..Default::default() };
            assert_eq!(prices.case_service_due(checked_relations, record_bytes).unwrap(), 46);
            replay.check_reserve(&prices, reserve, checked_relations, record_bytes).unwrap();
            assert!(replay.check_reserve(&prices, reserve, 3, 12).is_err());
        }
    }

    #[test]
    fn replayed_case_work_cannot_spend_unused_catalog_or_borrow_on_rotation() {
        use crate::palw_positive_source_geometry_v2::SourceCatalogQuoteV2;
        let prices = test_prices();
        let catalog = SourceCatalogQuoteV2 { digest: Digest([1; 64]), units: 2, data_bytes: 10, opening_bytes: 20, max_unit_bytes: 5 };
        let quote = prices.quote(&catalog, 3, 12, 9).unwrap();
        assert_eq!((quote.fee, quote.capital), (84, 9));
        let reserve = source::CaseFeeReserve::new(quote.fee, prices.source_catalog_due(&catalog).unwrap()).unwrap();
        let mut replay = ServiceReplayV2 { attempts: 2, checked_relations: 3, record_bytes: 12, terminal: None };
        replay.check_reserve(&prices, reserve, 3, 12).unwrap();
        replay.record_bytes += 1;
        assert!(replay.check_reserve(&prices, reserve, 3, 12).is_err());
        replay.record_bytes -= 1;
        replay.checked_relations += 1;
        assert!(replay.check_reserve(&prices, reserve, 3, 12).is_err());
        replay.checked_relations = u64::MAX;
        assert!(replay.check_reserve(&prices, reserve, 3, 12).is_err());
        let admission_only = source::CaseFeeReserve::new(44, 38).unwrap();
        assert!(ServiceReplayV2::default().check_reserve(&prices, admission_only, 3, 12).is_err());
    }
    use crate::palw_positive_common_replay_v2::LocalCourtSnapshotV2;
    use crate::palw_positive_court_v2::coordinator::contract::ContractAttemptV2;
    use misaka_palw_positive_contract::{
        identity::{ChainScope, PlanId, SIGNATURE_BYTES, principal},
        messages::CheckProfile,
        rows::NativeHash64,
    };

    fn material(n: u8) -> AcceptedMaterial {
        AcceptedMaterial {
            origin: AcceptedOrigin {
                accepting_block: NativeHash64([n; 64]),
                carrier_block: NativeHash64([n; 64]),
                carrier_transaction: NativeHash64([n; 64]),
                accepted_tx_ordinal: 1,
                event_ordinal: 0,
                accepted_daa: n.into(),
                accepted_blue_score: n.into(),
            },
            digest: Digest([n; 64]),
        }
    }

    #[test]
    fn deferred_decisions_and_releases_do_not_spend_other_cases_archive_slots() {
        let h = Hash64::from_u64_word;
        let mut loaded = Vec::new();
        let remaining = replay_due_prefix([h(1), h(2)].into_iter(), 3, 3, |subject| {
            if subject == h(1) {
                return Ok(false);
            }
            loaded.push(subject);
            Ok(true)
        })
        .unwrap();
        assert_eq!(remaining, 2);
        let left = replay_due_prefix([h(3), h(4), h(5), h(6)].into_iter(), 3, remaining, |subject| {
            if subject == h(3) {
                return Ok(false);
            }
            loaded.push(subject);
            Ok(true)
        })
        .unwrap();
        assert_eq!(left, 0);
        assert_eq!(loaded, [h(2), h(4), h(5)]);
        assert_eq!(replay_due_prefix([h(6)].into_iter(), 3, left, |_| unreachable!()).unwrap(), 0);
        assert_eq!(
            replay_due_prefix((1..).map(h), 3, 1, |subject| {
                assert_ne!(subject, h(4));
                Ok(false)
            })
            .unwrap(),
            1
        );
        assert!(replay_due_prefix([h(1), h(2)].into_iter(), 3, 1, |_| Err(missing())).is_err());
    }

    #[test]
    fn equal_state_roots_do_not_authorize_another_due_case_archive() {
        let parent = BlockHash::from_bytes([7; 64]);
        let root = Hash64::from_bytes([8; 64]);
        let case = CaseId(material(4).digest);
        let pin = CaseJournalPinV2 {
            scope: ChainScope { network: material(1).digest, ruleset: material(2).digest, branch: material(3).digest },
            case,
            result: ResultId(material(5).digest),
            head: JournalHeadRow { case, sequence: 2, previous: material(6).digest, head: material(7).digest, history: material(7) },
        };
        let expected = (parent, root, &pin);
        assert!(check_due_case_origin(expected, expected).is_ok());
        assert!(check_due_case_origin(expected, (root, root, &pin)).is_err());
        assert!(check_due_case_origin(expected, (parent, parent, &pin)).is_err());
        for other in [
            CaseJournalPinV2 { result: ResultId(material(9).digest), ..pin },
            CaseJournalPinV2 { head: JournalHeadRow { history: material(9), ..pin.head }, ..pin },
            CaseJournalPinV2 { scope: ChainScope { branch: material(9).digest, ..pin.scope }, ..pin },
        ] {
            assert!(check_due_case_origin(expected, (parent, root, &other)).is_err());
        }
    }

    #[test]
    fn late_retired_frames_stay_in_the_original_submission_limit_after_handover() {
        let mut replay = ServiceReplayV2::default();
        replay.check_submissions(None, 0, 30_000).unwrap();
        let mut first = checked_attempt().1.panel.unwrap();
        first.admission = material(1);
        first.origin = material(2).origin;
        let opened = first.opening(None, 6_000).unwrap();
        let mut next = checked_attempt().1.panel.unwrap();
        next.admission = material(3);
        next.origin = material(5).origin;
        first.origin = material(4).origin;
        let late = first.frame(opened, first.admission, opened.opened, 9_000).unwrap();
        replay.attempts = 1;
        replay.record_bytes = 6_000;
        replay.check_submissions(Some(late), 9_000, 30_000).unwrap();
        assert!(replay.check_submissions(Some(opened), 9_000, 30_000).is_err());
        let replacement = next.opening(Some(late), 6_000).unwrap();
        next.origin = material(6).origin;
        let last = next.frame(replacement, next.admission, replacement.opened, 9_000).unwrap();
        replay.attempts = 2;
        replay.record_bytes = 12_000;
        assert_eq!((last.attempts, last.submitted), (1, 15_000));
        replay.check_submissions(Some(last), 18_000, 30_000).unwrap();
        assert!(replay.check_submissions(Some(last), 18_000, 29_999).is_err());
        assert!(replay.check_submissions(None, 18_000, 30_000).is_err());
        assert!(replay.check_submissions(Some(last), u64::MAX, u64::MAX).is_err());
        // A different selected prefix contains only the original opening.
        replay.attempts = 1;
        replay.record_bytes = 6_000;
        replay.check_submissions(Some(opened), 0, 6_000).unwrap();
    }

    #[test]
    fn case_submissions_reconcile_every_retired_prefix_after_two_handovers_and_a_retry() {
        let step = |admission, origin| NativeAssignedPanelStepV2 {
            admission: material(admission),
            origin: material(origin).origin,
            ..checked_attempt().1.panel.unwrap()
        };
        let first = step(1, 2).opening(None, 6000).unwrap();
        let late = step(1, 4).frame(first, first.admission, first.opened, 9000).unwrap();
        let second = step(3, 5).opening(Some(late), 6000).unwrap();
        let retry = step(3, 6).opening(Some(second), 6000).unwrap();
        let last = step(7, 8).opening(Some(retry), 6000).unwrap();
        assert_eq!(retry.case_totals(), Some((3, 27000)));
        assert_eq!((last.prior_attempts, last.prior_submitted), (3, 27000));
        let replay = ServiceReplayV2 { attempts: 4, record_bytes: 24000, ..Default::default() };
        replay.check_submissions(Some(last), 9000, 33000).unwrap();
        for changed in [
            ProverUsage { prior_submitted: 18000, ..last },
            ProverUsage { prior_attempts: 2, ..last },
            ProverUsage { attempts: 2, ..last },
            ProverUsage { submitted: 5999, ..last },
            ProverUsage { prior_attempts: u32::MAX, ..last },
            ProverUsage { prior_submitted: u64::MAX, ..last },
        ] {
            assert!(replay.check_submissions(Some(changed), 9000, 33000).is_err());
        }
        // Replaying the fork before the last Join must drop its opening.
        let earlier = ServiceReplayV2 { attempts: 3, record_bytes: 18000, ..Default::default() };
        earlier.check_submissions(Some(retry), 9000, 33000).unwrap();
        assert!(earlier.check_submissions(Some(last), 9000, 33000).is_err());
    }

    #[test]
    fn continued_frames_keep_original_admission_and_personal_caps_across_replacement() {
        let position = |ordinal: u32| AcceptedOrigin {
            accepted_tx_ordinal: ordinal,
            carrier_transaction: NativeHash64([ordinal as u8; 64]),
            ..material(1).origin
        };
        let old = material(1);
        let replacement = AcceptedMaterial { origin: position(3), ..material(4) };
        let step = |admission, ordinal| NativeAssignedPanelStepV2 {
            result: ResultId(old.digest),
            key: [3; PUBKEY_BYTES],
            author: principal(&[3; PUBKEY_BYTES]),
            admission,
            origin: position(ordinal),
            max_attempts: 2,
            max_submitted_bytes: 30_000,
            max_signed_bytes: 10_000,
            before_daa: 9,
        };
        let mut duplicate = step(old, 2);
        duplicate.origin.carrier_transaction = old.origin.carrier_transaction;
        assert!(duplicate.opening(None, 6_000).is_none());
        let first = step(old, 2).opening(None, 6_000).unwrap();
        let old_frame = step(old, 4);
        let second = old_frame.frame(first, old, position(2), 9_000).unwrap();
        assert_eq!((second.attempts, second.submitted), (1, 15_000));
        // Same payer and work key are insufficient. Even a matching
        // digest at a distinct position cannot inherit the open attempt.
        let alias = AcceptedMaterial { origin: position(3), ..old };
        assert!(old_frame.frame(first, alias, position(2), 9_000).is_none());
        assert!(old_frame.frame(first, old, position(3), 9_000).is_none());
        assert!(step(replacement, 4).frame(first, replacement, position(2), 9_000).is_none());
        assert!(step(old, 2).frame(first, old, position(2), 9_000).is_none());
        assert!(old_frame.frame(first, old, position(2), 10_001).is_none());
        let next = step(replacement, 5).opening(Some(second), 6_000).unwrap();
        assert_eq!((next.attempts, next.submitted), (1, 6_000));
        assert!(step(old, 6).opening(Some(next), 1).is_none());
        let retry = step(old, 5).opening(Some(second), 6_000).unwrap();
        assert_eq!((retry.attempts, retry.submitted), (2, 21_000));
        assert!(step(old, 6).opening(Some(retry), 1).is_none());
        assert!(step(old, 6).frame(retry, old, position(5), 9_001).is_none());
        let full = step(old, 6).frame(retry, old, position(5), 9_000).unwrap();
        assert_eq!(full.submitted, 30_000);
        assert!(step(old, 7).frame(full, old, position(5), 1).is_none());
        assert!(step(old, 7).opening(Some(second), u64::MAX).is_none());
    }

    #[test]
    fn successor_frames_preserve_pending_source_transport_work_and_retention_until_delivery() {
        use misaka_palw_positive_contract::{messages::AggregateBudget, reservations::RemainingCapacity};
        let budget = AggregateBudget {
            rounds: 1,
            unique_source_bytes: 5,
            transmitted_bytes: 12000,
            additional_work: 40,
            retained_bytes: 900,
            retention_until: 30,
            fee: 10,
            witness_attempts: 2,
        };
        let held = AssignedSourceJournalReserveV2 {
            frames: 1,
            bytes: 800 + crate::palw_state_v2::positive_assignment_materials::ASSIGNED_CASE_FOLLOWUP_RECORD_OVERHEAD_V2 as u64,
            capacity: RemainingCapacity { transmitted_bytes: 800, additional_work: 30, retained_bytes: 800 },
        };
        let (_, frame) = checked_attempt();
        let before = AggregateUsage {
            rounds: 1,
            transmitted_bytes: 200,
            additional_work: 10,
            retained_bytes: 100,
            witness_attempts: 2,
            ..Default::default()
        };
        let charged = frame.project_usage(before, &budget).unwrap();
        assert_eq!(charged.transmitted_bytes, 10200);
        held.protect(charged, &budget, 1000, 30).unwrap();
        assert!(held.protect(charged, &budget, 1001, 30).is_err());
        assert!(held.protect(charged, &budget, 1000, 29).is_err());
        assert!(held.protect(charged, &budget, u64::MAX, 30).is_err());
        for over in [
            AggregateUsage { transmitted_bytes: 10201, ..charged },
            AggregateUsage { retained_bytes: 101, ..charged },
            AggregateUsage { additional_work: 11, ..charged },
        ] {
            assert!(held.protect(over, &budget, 1000, 30).is_err());
        }
        let delivered = AggregateUsage { transmitted_bytes: 11000, additional_work: 40, retained_bytes: 900, fee: 10, ..charged };
        assert!(held.protect(delivered, &budget, 1000, 30).is_err());
        AssignedSourceJournalReserveV2::EMPTY.protect(delivered, &budget, 1000, 0).unwrap();
        // Detaching the response reinstates its original reservation.
        held.protect(charged, &budget, 1000, 30).unwrap();
    }

    #[test]
    fn case_prefix_preserves_source_usage_across_attempts_frames_and_partial_payment() {
        use misaka_palw_positive_contract::messages::AggregateBudget;
        let budget = AggregateBudget {
            rounds: 2,
            unique_source_bytes: 50,
            transmitted_bytes: 10100,
            additional_work: 7,
            retained_bytes: 40,
            retention_until: 20,
            fee: 9,
            witness_attempts: 1,
        };
        let source = AggregateUsage {
            rounds: 2,
            unique_source_bytes: 50,
            transmitted_bytes: 100,
            additional_work: 7,
            retained_bytes: 40,
            fee: 9,
            witness_attempts: 0,
        };
        let before = LocalCourtSnapshotV2 {
            status: ClaimStatus::Pending,
            attempts: 0,
            cursor: 0,
            last_attempt: None,
            charged_wire_bytes: 0,
            charged_elements: 0,
            charged_terms: 0,
            reserved_receipt_bytes: 0,
        };
        let opened = LocalCourtSnapshotV2 { attempts: 1, ..before };
        let event = NativeAssignedCourtAdvanceV2 { before, after: opened, panel: None, outcome: Outcome::CandidateOpened };
        let start = event.project_usage(source, &budget).unwrap();
        assert_eq!(start, AggregateUsage { witness_attempts: 1, ..source });
        assert!(event.project_usage(start, &budget).is_err());
        let frame = NativeAssignedCourtAdvanceV2 {
            before: opened,
            after: LocalCourtSnapshotV2 { charged_wire_bytes: 10000, ..opened },
            panel: None,
            outcome: Outcome::FrameChecked,
        };
        let full = frame.project_usage(start, &budget).unwrap();
        assert_eq!(full, AggregateUsage { transmitted_bytes: 10100, ..start });
        assert!(frame.project_usage(full, &budget).is_err());
        let over = AggregateUsage { transmitted_bytes: u64::MAX, ..start };
        assert!(frame.project_usage(over, &budget).is_err());
        // Source settlement changes the funding row, never earned fees.
        let paid = super::source::source_floor(full.fee, 4, 0, 0).unwrap();
        assert_eq!((full.fee, paid), (9, 5));
    }

    #[test]
    fn panel_role_is_taken_once_and_attached_to_the_exact_accepted_attempt() {
        let key = [3; PUBKEY_BYTES];
        let author = principal(&key);
        let d = Digest([4; 64]);
        let witness = PanelWitnessCommit {
            version: 2,
            revision: 1,
            scope: ChainScope { network: d, ruleset: d, branch: d },
            case: CaseId(d),
            result: ResultId(d),
            author,
            attempt: 0,
            profile: CheckProfile::ExactStreamV1,
            plan: PlanId(d),
            execution_record: d,
            provenance: d,
            candidate_output: d,
        };
        let auth = NativeAssignedPanelAuthorityV2 {
            step: Rc::new(RefCell::new(Some(NativeAssignedPanelStepV2 {
                result: witness.result,
                author,
                key,
                max_signed_bytes: 10000,
                max_attempts: 2,
                max_submitted_bytes: 12000,
                before_daa: 9,
                admission: material(1),
                origin: material(2).origin,
            }))),
        };
        let before = LocalCourtSnapshotV2 {
            status: ClaimStatus::Pending,
            attempts: 0,
            cursor: 0,
            last_attempt: None,
            charged_wire_bytes: 0,
            charged_elements: 0,
            charged_terms: 0,
            reserved_receipt_bytes: 0,
        };
        let active = ContractAttemptV2 { ordinal: 0, witness: witness.id(), author, status: WitnessStatus::Checking };
        let event = NativeAssignedCourtAdvanceV2 {
            before,
            after: LocalCourtSnapshotV2 { attempts: 1, last_attempt: Some(active), ..before },
            panel: auth.clone().finish_step(),
            outcome: Outcome::CandidateOpened,
        };
        assert!(auth.finish_step().is_none());
        let op = Operation::WitnessCommit { witness, record: vec![7; 19], panel_signature: [0; SIGNATURE_BYTES] };
        let mut audit = ServiceReplayV2::default();
        assert!(audit.observe(&event, &op, material(3).origin).is_err());
        audit.observe(&event, &op, material(2).origin).unwrap();
        assert_eq!((audit.attempts, audit.record_bytes), (1, 19));
        assert!(audit.observe(&event, &op, material(2).origin).is_err());
    }

    fn checked_attempt() -> (CoverageRow, NativeAssignedCourtAdvanceV2) {
        use misaka_palw_positive_contract::{identity::WitnessId, rows::CoverageState};
        let d = Digest([7; 64]);
        let key = [1; PUBKEY_BYTES];
        let author = principal(&key);
        let active = ContractAttemptV2 { ordinal: 0, witness: WitnessId(d), author, status: WitnessStatus::Checking };
        let before = LocalCourtSnapshotV2 {
            status: ClaimStatus::Pending,
            attempts: 1,
            cursor: 1,
            last_attempt: Some(active),
            charged_wire_bytes: 10_000,
            charged_elements: 3,
            charged_terms: 2,
            reserved_receipt_bytes: 128,
        };
        let coverage = CoverageRow {
            witness: active.witness,
            case: CaseId(d),
            result: ResultId(d),
            plan: PlanId(d),
            mandatory_relations: 3,
            next_relation: 1,
            frame_bytes: 10_000 - SIGNATURE_BYTES as u64,
            signatures: 1,
            elements: 3,
            terms: 2,
            state: CoverageState::Checking,
            last_event: material(2).origin,
        };
        let step = NativeAssignedPanelStepV2 {
            result: coverage.result,
            author,
            key,
            max_signed_bytes: 10_000,
            max_attempts: 3,
            max_submitted_bytes: 40_000,
            before_daa: 10,
            admission: material(1),
            origin: material(3).origin,
        };
        let after = LocalCourtSnapshotV2 { cursor: 2, charged_wire_bytes: 20_000, ..before };
        (coverage, NativeAssignedCourtAdvanceV2 { panel: Some(step), before, after, outcome: Outcome::FrameChecked })
    }

    #[test]
    fn source_payments_cannot_rebase_active_or_retired_attempt_costs_at_the_same_cursor() {
        use misaka_palw_positive_contract::rows::CoverageState;
        let (previous, event) = checked_attempt();
        let frame = misaka_palw_positive_contract::identity::EvidencePartId(Digest([4; 64]));
        let (charged, _) = exact_frame_rows_v2(previous, Some(frame), &event, previous.frame_bytes, material(3).origin).unwrap();
        for state in [CoverageState::Checking, CoverageState::Matched, CoverageState::Mismatched, CoverageState::EndedUnverified] {
            let expected = CoverageRow { state, ..charged };
            let saved = NativeRowBody::Coverage(expected);
            check_attempt_images_v2(expected, &saved, None).unwrap();
            check_attempt_images_v2(expected, &saved, Some(&saved)).unwrap();
            for changed in [
                CoverageRow { frame_bytes: previous.frame_bytes, ..expected },
                CoverageRow { signatures: previous.signatures, ..expected },
                CoverageRow { elements: expected.elements + 1, ..expected },
                CoverageRow { terms: expected.terms + 1, ..expected },
                CoverageRow { last_event: material(4).origin, ..expected },
                CoverageRow { witness: misaka_palw_positive_contract::identity::WitnessId(Digest([8; 64])), ..expected },
            ] {
                assert_eq!(changed.next_relation, expected.next_relation);
                let other = NativeRowBody::Coverage(changed);
                assert!(check_attempt_images_v2(expected, &other, None).is_err());
                assert!(check_attempt_images_v2(expected, &saved, Some(&other)).is_err());
                assert!(check_attempt_images_v2(expected, &other, Some(&other)).is_err());
            }
        }
    }

    #[test]
    fn rejected_signed_relation_keeps_the_attempt_and_charge_without_a_receipt_or_claim_decision() {
        use crate::{
            palw_positive_check_v2::CheckError, palw_positive_common_replay_v2::LocalCourtErrorV2,
            palw_positive_contract_v2::AdapterError,
        };
        use misaka_palw_positive_contract::{
            identity::EvidencePartId,
            rows::{CoverageState, NativeRowValue},
        };
        let (previous, mut event) = checked_attempt();
        let at = material(3).origin;
        let bytes = 10_000 - SIGNATURE_BYTES as u64;
        // Projection after the checker, with no signature verifier replaced.
        let operation = Operation::ExactFrame { frame: vec![1; bytes as usize], panel_signature: [1; SIGNATURE_BYTES] };
        let failure = |why| Outcome::SemanticError(LocalCourtErrorV2::Check(AdapterError::Check(why)));
        event.outcome = failure(CheckError::PanelEvidence);
        event.after.cursor = event.before.cursor;
        event.after.last_attempt.as_mut().unwrap().status = WitnessStatus::Rejected;
        event.after.reserved_receipt_bytes = 0;
        let mut replay = ServiceReplayV2 { attempts: 1, checked_relations: 1, record_bytes: 88, terminal: None };
        replay.observe(&event, &operation, at).unwrap();
        assert_eq!((replay.checked_relations, replay.record_bytes, replay.terminal), (1, 88, None));
        let (row, packet) = exact_frame_rows_v2(previous, None, &event, bytes, at).unwrap();
        assert!(packet.is_none());
        assert_eq!((row.next_relation, row.frame_bytes, row.signatures), (1, 2 * bytes, 2));
        assert_eq!(row.state, CoverageState::EndedUnverified);
        NativeRowValue::new(NativeRowBody::Coverage(row)).unwrap();
        let supplied = Some(EvidencePartId(Digest([4; 64])));
        assert!(exact_frame_rows_v2(previous, supplied, &event, bytes, at).is_err());
        assert!(exact_frame_rows_v2(previous, None, &event, bytes + 1, at).is_err());
        for error in [CheckError::Unverified, CheckError::Budget, CheckError::Incomplete] {
            event.outcome = failure(error);
            assert!(replay.observe(&event, &operation, at).is_err());
        }
        event.outcome = failure(CheckError::PanelEvidence);
        event.after.last_attempt.as_mut().unwrap().status = WitnessStatus::Incomplete;
        assert!(!event.rejected_frame());
        event.after.last_attempt.as_mut().unwrap().status = WitnessStatus::Rejected;
        event.after.charged_wire_bytes = event.before.charged_wire_bytes;
        assert!(!event.rejected_frame());
        event.after.charged_wire_bytes += 10_000;
        event.after.status = ClaimStatus::ClaimRefuted;
        assert!(!event.rejected_frame());
    }

    #[test]
    fn rejecting_a_complete_witness_does_not_create_a_terminal_service_or_renew_attempts() {
        let (row, mut event) = checked_attempt();
        event.before.cursor = row.mandatory_relations;
        event.after = event.before;
        event.after.last_attempt.as_mut().unwrap().status = WitnessStatus::Rejected;
        event.outcome = Outcome::Finished(TerminalKindV2::WitnessRejected);
        event.panel = None;
        let finish = Operation::Finish { case: row.case, result: row.result, witness: row.witness };
        let mut replay = ServiceReplayV2 { attempts: 1, checked_relations: row.mandatory_relations, record_bytes: 88, terminal: None };
        replay.observe(&event, &finish, material(4).origin).unwrap();
        assert_eq!((replay.attempts, replay.checked_relations, replay.terminal), (1, row.mandatory_relations, None));
        event.after.attempts = 0;
        assert!(replay.observe(&event, &finish, material(4).origin).is_err());
        event.after.attempts = 1;
        event.after.last_attempt.as_mut().unwrap().ordinal += 1;
        assert!(replay.observe(&event, &finish, material(4).origin).is_err());
    }

    #[test]
    fn checked_relation_records_its_exact_packet_with_the_original_author_and_signed_size() {
        use misaka_palw_positive_contract::{identity::EvidencePartId, rows::NativeRowValue};
        let (previous, mut event) = checked_attempt();
        let frame = EvidencePartId(Digest([9; 64]));
        let at = material(3).origin;
        let bytes = 10_000 - SIGNATURE_BYTES as u64;
        let project = |e: &NativeAssignedCourtAdvanceV2, n, origin| exact_frame_rows_v2(previous, Some(frame), e, n, origin);
        let (coverage, packet) = project(&event, bytes, at).unwrap();
        let packet = packet.unwrap();
        assert_eq!((coverage.next_relation, coverage.signatures, coverage.frame_bytes), (2, 2, 2 * bytes));
        assert_eq!((packet.first_relation, packet.signed_bytes, packet.frame, packet.origin), (1, 10_000, frame, at));
        assert_eq!(packet.author, event.before.last_attempt.unwrap().author);
        let key = NativeRowKey::PacketReceipt { witness: coverage.witness, first_relation: 1 };
        let value = NativeRowValue::new(NativeRowBody::PacketReceipt(packet)).unwrap();
        let raw = borsh::to_vec(&value).unwrap();
        assert_eq!(NativeRowValue::decode(&key.encode(), &raw).unwrap(), value);
        let wrong = NativeRowKey::PacketReceipt { witness: coverage.witness, first_relation: 0 };
        assert!(NativeRowValue::decode(&wrong.encode(), &raw).is_err());
        assert!(project(&event, bytes + 1, at).is_err());
        assert!(project(&event, bytes, material(4).origin).is_err());
        event.after.cursor = 3;
        assert!(project(&event, bytes, at).is_err());
        event.after.cursor = 2;
        event.panel.as_mut().unwrap().author = principal(&[2; PUBKEY_BYTES]);
        assert!(project(&event, bytes, at).is_err());
    }

    #[test]
    fn a_decision_or_clock_cannot_replace_the_exact_attestor_release() {
        use crate::palw_positive_certification_v2::{PositiveCertificationDrawOriginV2, PositiveCertificationLiabilityReleaseV2};
        let finish = material(3);
        let ctx = PalwBlockContextV2 { block: Hash64::from_bytes([7; 64]), daa_score: 7, blue_score: 7, subsidy: 0 };
        let release = PositiveCertificationLiabilityReleaseV2 {
            point: PositiveCertificationDrawOriginV2 { block: NativeHash64([7; 64]), daa: 7, blue_score: 7 },
            closed_material: finish,
            latest_decision_daa: 6,
        };
        let check = |r| release_status(true, r, finish, 6, 7, &ctx);
        assert_eq!(check(None).unwrap(), AttestorState::NeedsRelease);
        assert_eq!(check(Some(release)).unwrap(), AttestorState::Released);
        let mut stale = release;
        stale.point.daa = 6;
        assert!(check(Some(stale)).is_err());
        stale = release;
        stale.point.block = NativeHash64([8; 64]);
        assert!(check(Some(stale)).is_err());
        stale = release;
        stale.closed_material.digest = material(2).digest;
        assert!(check(Some(stale)).is_err());
        assert_eq!(release_status(false, None, finish, 6, 7, &ctx).unwrap(), AttestorState::Released);
    }

    #[test]
    fn first_source_payment_and_unfilled_reservations_conserve_the_selected_union() {
        let one = SourceQuantityV2 { units: 1, opening_bytes: 1 };
        let totals =
            SourceTotals { requested: 3, completed: 2, paid_units: one, unpaid_units: one, earned: 15, reserved: one, outstanding: 7 };
        assert_eq!(totals.reconcile(MinerDataStatus::Pending, 15, 8, 14).unwrap(), 7);
        assert!(totals.reconcile(MinerDataStatus::Complete, 15, 8, 14).is_err());
        assert!(totals.reconcile(MinerDataStatus::Pending, 15, 8, 13).is_err());
        assert!(totals.reconcile(MinerDataStatus::Pending, 15, 16, 14).is_err());
        let missing = SourceTotals { unpaid_units: SourceQuantityV2::default(), ..totals };
        assert!(missing.reconcile(MinerDataStatus::Pending, 15, 8, 14).is_err());
        let final_response = SourceTotals {
            requested: 3,
            completed: 3,
            paid_units: one,
            unpaid_units: SourceQuantityV2 { units: 2, opening_bytes: 2 },
            earned: 22,
            ..Default::default()
        };
        assert_eq!(final_response.reconcile(MinerDataStatus::Complete, 22, 8, 14).unwrap(), 14);
        assert!(final_response.reconcile(MinerDataStatus::Complete, 15, 8, 14).is_err());
        assert_eq!(SourceTotals::default().reconcile(MinerDataStatus::NotRequested, 0, 0, 12).unwrap(), 0);
    }

    #[test]
    fn missing_service_rights_never_release_case_capital_or_imply_inconclusive() {
        let journal = JournalHeadRow {
            case: CaseId(Digest([1; 64])),
            sequence: 4,
            previous: material(3).digest,
            head: material(4).digest,
            history: material(4),
        };
        let services = CaseServicesV2 {
            earned: 15,
            paid: 8,
            unpaid: 7,
            source_units: 2,
            unfilled_units: 1,
            attempts: 1,
            checked_relations: 3,
            record_bytes: 30,
            unresolved_admission: false,
            unresolved_record_bytes: 0,
            unresolved_relations: 0,
            released_capital: 0,
            liability: material(1),
            finish: material(3),
        };
        for pending in [
            CaseServicesV2 { unresolved_admission: true, ..services },
            CaseServicesV2 { unresolved_record_bytes: 30, ..services },
            CaseServicesV2 { unresolved_relations: 3, ..services },
        ] {
            let CaseEndV2::Unresolved(held) = pending.complete(journal, None, 91) else { panic!("unearned release") };
            assert_eq!(held.released_capital, 0);
            assert_eq!(held.unpaid, 7);
        }
        let CaseEndV2::Closed { services: final_services, worker: None, inconclusive: false, journal: last } =
            services.complete(journal, None, 91)
        else {
            panic!("complete service projection")
        };
        assert_eq!(final_services.released_capital, 91);
        assert_eq!(last, journal);
    }
}
