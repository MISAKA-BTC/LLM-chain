//! Fixed-row RFC-0045 crosslinks. No cached status grants service or credit.
use super::*;
use misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2;
mod payments;
pub(crate) mod source;
use crate::palw_positive_assignment_funds_v2::{assignment_tx_precedes_v2, relay_origin_precedes_v2};
use crate::palw_settlement_once_v1::PalwSettlementObligationV1;
// Settlement keys are grouped by leg and party, not by acceptance time.
// One carrier can close several legs. Never infer the final cursor from
// physical row order or from a receipt belonging to another funding account.
fn observe_debit(last: &mut Option<AcceptedOrigin>, event: AcceptedOrigin) -> Result<(), PositiveRowErrorV2> {
    match *last {
        Some(prev) if prev == event || relay_origin_precedes_v2(event, prev) => {}
        Some(prev) if !relay_origin_precedes_v2(prev, event) => return inconsistent(),
        _ => *last = Some(event),
    }
    Ok(())
}

// The live writer, both CAS directions and the archive see the actual
// predecessor A. Cold restore replays the entire debit chain separately.
pub(crate) fn check_replayed_poster_service_v2(
    aux: &PositiveAuxRowsV2,
    row: &AssignmentSettlementRow,
) -> Result<(), PositiveRowErrorV2> {
    let mut reader = Reader { aux, report: PositiveRestoreReportV2::default() };
    let a = reader.assignment(row.assignment)?;
    let NativeRowBody::AssignmentFunding(f) = reader.required(NativeRowKey::AssignmentFunding(row.assignment))? else {
        return inconsistent();
    };
    if row.funding != AssignmentSettlementFundingV2::Poster
        || row.leg != AssignmentSettlementLegV2::ServiceFee
        || f.current_outpoint != Some(row.debit)
        || !crate::palw_positive_assignment_funds_v2::matches_poster_open_v2(&a, &f)
        || row.amount > f.earned_service_due
    {
        return inconsistent();
    }
    reader.check_fixed_service(&a, a.admission_material, row)
}

// Forward and reverse CAS both see the predecessor J and its admission.
// The current prover may be a different bond. A later retention payment
// needs its own earlier typed writer frame, not another admission.
pub(crate) fn check_replayed_join_service_v2(
    aux: &PositiveAuxRowsV2,
    row: &AssignmentSettlementRow,
) -> Result<(), PositiveRowErrorV2> {
    let AssignmentSettlementFundingV2::Prover(prover) = row.funding else { return inconsistent() };
    let mut reader = Reader { aux, report: PositiveRestoreReportV2::default() };
    let NativeRowBody::AssignmentProverFunding(f) =
        reader.required(NativeRowKey::AssignmentProverFunding { assignment: row.assignment, prover })?
    else {
        return inconsistent();
    };
    if row.leg != AssignmentSettlementLegV2::ServiceFee || f.current_outpoint != Some(row.debit) {
        return inconsistent();
    }
    let a = reader.assignment(row.assignment)?;
    reader.check_join_service(&a, &f, row)?;
    if let Some(last) = f.last_settlement {
        reader.check_join_debit(row.assignment, f.funding_origin, last)?;
        reader.check_split_service(&a, &f, row, last.origin)?;
    }
    Ok(())
}

// The first frame is BindResult. Each Witness opening is another
// native body. Other records (including earlier overlapping requests
// and exact frames) may extend this prefix beyond the visible minimum.
fn check_case_journal_floor(sequence: u64, source_frames: u64, attempts: u32) -> Result<(), PositiveRowErrorV2> {
    let mut minimum = 1;
    add(&mut minimum, source_frames)?;
    add(&mut minimum, u64::from(attempts))?;
    if sequence < minimum {
        return inconsistent();
    }
    Ok(())
}

impl Reader<'_> {
    // CAS sees the pre-payment cursor. A restored account can already
    // have moved again. Ledger::reconcile checks the ordered inputs there.
    // Both must reopen the same worker, beneficiary and service origin.
    #[inline(never)]
    fn check_join_service(
        &mut self,
        a: &AssignmentRow,
        f: &AssignmentProverFundingRow,
        row: &AssignmentSettlementRow,
    ) -> Result<(), PositiveRowErrorV2> {
        let NativeRowBody::AssignmentRole(role) = self.required(NativeRowKey::AssignmentRole {
            assignment: row.assignment,
            role: AssignmentRoleV2::Prover,
            bond: f.consent.prover,
        })?
        else {
            return inconsistent();
        };
        crate::palw_positive_assignment_funds_v2::check_join_owner_v2(a, &role, f)?;
        self.check_fixed_service(a, role.admission, row)
    }

    // Admission refers to the admitted material, not the digest of the
    // entire carrier. Retention instead names its own later writer event.
    // Neither a matching amount nor a valid once key identifies a payee.
    #[inline(never)]
    fn check_fixed_service(
        &mut self,
        a: &AssignmentRow,
        admitted: AcceptedMaterial,
        row: &AssignmentSettlementRow,
    ) -> Result<(), PositiveRowErrorV2> {
        let NativeRowBody::AssignmentRole(worker) = self.required(NativeRowKey::AssignmentRole {
            assignment: row.assignment,
            role: AssignmentRoleV2::Worker,
            bond: a.bundle.terms.worker,
        })?
        else {
            return inconsistent();
        };
        if crate::palw_positive_assignment_funds_v2::fixed_service_provider_v2(a, &worker) != Some((row.party, row.recipient))
            || !assignment_tx_precedes_v2(row.receipt.origin, row.origin)
            || row.once.digest.0
                != PalwSettlementObligationV1::assignment_service_v2(row.assignment, row.receipt.digest, row.party).id_v1()
        {
            return inconsistent();
        }
        if row.receipt.origin == admitted.origin {
            if row.receipt != admitted {
                return inconsistent();
            }
            if row.funding == AssignmentSettlementFundingV2::Poster {
                let first = self.assignment_frame(row.assignment, 0)?;
                if admitted.origin != a.origin
                    || first.header.origin != a.origin
                    || first.header.kind != AssignmentJournalEventKindV2::Open
                {
                    return inconsistent();
                }
                return Ok(());
            }
            return self.control_frame(row.assignment, admitted.origin, AssignmentJournalEventKindV2::JoinProver);
        }
        if !assignment_tx_precedes_v2(admitted.origin, row.receipt.origin)
            || row.receipt.digest == admitted.digest
            || self.control_payload(row.assignment, row.receipt.origin, AssignmentJournalEventKindV2::MetadataReceipt)? != row.receipt
        {
            return inconsistent();
        }
        Ok(())
    }

    // A partial R2 spend leaves exactly one continuation after its paid
    // outputs. For a second partial spend there must have been just one
    // prior unit, paid directly from the same original J. A and other J
    // can intervene in this worker's common service ordinal sequence.
    #[inline(never)]
    fn check_split_service(
        &mut self,
        a: &AssignmentRow,
        f: &AssignmentProverFundingRow,
        row: &AssignmentSettlementRow,
        last: AcceptedOrigin,
    ) -> Result<(), PositiveRowErrorV2> {
        use misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::ProverJoin;
        let NativeRowBody::FundingRelayCustody(custody) =
            self.required(NativeRowKey::FundingRelayCustody { funding: row.debit, purpose: ProverJoin })?
        else {
            return inconsistent();
        };
        let Some(binding) = custody.binding else { return inconsistent() };
        if row.debit.index != 1
            || binding.origin != last
            || binding.predecessor != Some(f.original_outpoint)
            || binding.original_funding != f.original_outpoint
            || binding.original_contract != f.consent.id()
            || !assignment_tx_precedes_v2(last, row.origin)
        {
            return inconsistent();
        }

        // Use numeric ordinals, not LE key order. The selected sequence
        // has already been checked by check_payment_predecessor / CAS.
        // Never infer the other unit from an absent once marker.
        let (mut lo, mut hi) = (0, row.ordinal);
        while lo < hi {
            let ordinal = lo + (hi - lo) / 2;
            let key = NativeRowKey::AssignmentSettlement { assignment: row.assignment, leg: row.leg, party: row.party, ordinal };
            let NativeRowBody::AssignmentSettlement(prior) = self.required(key)? else { return inconsistent() };
            if prior.origin == last {
                if prior.funding != row.funding
                    || prior.debit != f.original_outpoint
                    || prior.amount != f.fee.paid
                    || prior.once.digest == row.once.digest
                    || (prior.receipt.origin == f.funding_origin) == (row.receipt.origin == f.funding_origin)
                {
                    return inconsistent();
                }
                self.check_join_service(a, f, &prior)?;
                return crate::palw_state_v2::validate_assignment_once_reference_v2(self.aux, &prior)
                    .map_err(|_| PositiveRowErrorV2::InconsistentLinks);
            } else if relay_origin_precedes_v2(prior.origin, last) {
                lo = ordinal + 1;
            } else if relay_origin_precedes_v2(last, prior.origin) {
                hi = ordinal;
            } else {
                return inconsistent();
            }
        }
        inconsistent()
    }

    fn check_last_relay(
        &mut self,
        assignment: AssignmentId,
        purpose: misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2,
        current: Option<NativeOutpoint>,
        last: Option<AcceptedOrigin>,
        input: NativeOutpoint,
        before: u64,
    ) -> Result<(), PositiveRowErrorV2> {
        let aux = self.aux;
        // Earlier profiles have no R. A retained R must name this precise
        // input and balance, even if another coin has the same value.
        let mut read = |key: NativeRowKey| -> Result<_, PositiveRowErrorV2> {
            let key = key.encode();
            add(&mut self.report.reference_reads, 1)?;
            aux.get(&(KERNEL_AUX_TABLE, key.clone())).map(|v| self.decode(&key, v)).transpose()
        };
        if let Some(row) = read(NativeRowKey::FundingRelayAuthorization { funding: input, purpose })? {
            let NativeRowBody::FundingRelayAuthorization(auth) = row else { return inconsistent() };
            if auth.terms.assignment != assignment || auth.terms.expected_amount != before {
                return inconsistent();
            }
        }
        if let Some(output) = current
            && let Some(row) = read(NativeRowKey::FundingRelayCustody { funding: output, purpose })?
        {
            let NativeRowBody::FundingRelayCustody(custody) = row else { return inconsistent() };
            if custody.binding.is_none_or(|b| b.predecessor != Some(input) || Some(b.origin) != last) {
                return inconsistent();
            }
        }
        Ok(())
    }

    fn assignment(&mut self, id: AssignmentId) -> Result<AssignmentRow, PositiveRowErrorV2> {
        match self.required(NativeRowKey::Assignment(id))? {
            NativeRowBody::Assignment(r) => Ok(r),
            _ => Err(PositiveRowErrorV2::WrongRowKind),
        }
    }
    fn assignment_frame(&mut self, id: AssignmentId, ordinal: u64) -> Result<AssignmentJournalFrameRow, PositiveRowErrorV2> {
        match self.required(NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal })? {
            NativeRowBody::AssignmentJournalFrame(r) => Ok(r),
            _ => Err(PositiveRowErrorV2::WrongRowKind),
        }
    }
    fn assignment_head(&mut self, id: AssignmentId) -> Result<AssignmentJournalHeadRow, PositiveRowErrorV2> {
        match self.required(NativeRowKey::AssignmentJournalHead(id))? {
            NativeRowBody::AssignmentJournalHead(r) => Ok(r),
            _ => Err(PositiveRowErrorV2::WrongRowKind),
        }
    }
    #[inline(never)]
    pub(super) fn validate_assignment_row(&mut self, row: &AssignmentRow) -> Result<(), PositiveRowErrorV2> {
        let t = &row.bundle.terms;
        if row.admission_material.origin != row.origin {
            return inconsistent();
        }
        let NativeRowBody::AssignmentNonce(nonce) = self.required(NativeRowKey::AssignmentNonce(t.poster))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        if (!nonce.nonce.exhausted && nonce.nonce.next <= t.poster_nonce) || (nonce.nonce.exhausted && nonce.nonce.next != u64::MAX) {
            return inconsistent();
        }
        let NativeRowBody::AssignmentFunding(funds) = self.required(NativeRowKey::AssignmentFunding(row.id()))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        self.retained_initial(RelayFundingPurposeV2::PosterA, funds.original_outpoint, funds.funding_origin, row.bundle.id())?;
        // The immutable full-table walk authenticates each role once.
        // The funding copy has no separate signing context. It must be
        // byte-identical to the original poster approval, even after a debit.
        let mut provers = crate::palw_positive_rows_v2::assignment::ProverHead::default();
        for (role, bond) in
            [(AssignmentRoleV2::Poster, t.poster), (AssignmentRoleV2::Worker, t.worker), (AssignmentRoleV2::Prover, t.prover)]
        {
            let NativeRowBody::AssignmentRole(auth) =
                self.required(NativeRowKey::AssignmentRole { assignment: row.id(), role, bond })?
            else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            if auth.authorization != AssignmentRoleAuthorizationV2::Initial
                || (role != AssignmentRoleV2::Prover && auth.retired)
                || auth.lease != row.reservation
                || auth.admission != row.admission_material
                || auth.funding != (role == AssignmentRoleV2::Poster).then_some(row.admission_material)
                || (role == AssignmentRoleV2::Poster && (auth.key != funds.payer_key || auth.signature != funds.payer_signature))
            {
                return inconsistent();
            }
            if role == AssignmentRoleV2::Prover {
                provers.observe(&auth, row.origin)?;
            }
        }
        let key = (KERNEL_AUX_TABLE, NativeRowKey::AssignmentUse(row.id()).encode());
        match row.status {
            AssignmentStatusV2::Consumed { case, result } => {
                let NativeRowBody::AssignmentUse(used) = self.required(NativeRowKey::AssignmentUse(row.id()))? else {
                    return Err(PositiveRowErrorV2::WrongRowKind);
                };
                if used.case != case || used.result != result {
                    return inconsistent();
                }
            }
            _ => {
                if self.aux.contains_key(&key) {
                    return inconsistent();
                }
            }
        }
        let head = self.assignment_head(row.id())?;
        if head.retention_until_daa < t.reserve_until_daa || head.origin != row.last_event {
            return inconsistent();
        }
        self.assignment_lifecycle(row, &funds, &head, provers)?;
        let first = self.assignment_frame(row.id(), 0)?;
        if first.header.origin != row.origin || first.header.kind != AssignmentJournalEventKindV2::Open {
            return inconsistent();
        }
        Ok(())
    }

    fn assignment_lifecycle(
        &mut self,
        a: &AssignmentRow,
        funds: &AssignmentFundingRow,
        head: &AssignmentJournalHeadRow,
        mut provers: crate::palw_positive_rows_v2::assignment::ProverHead,
    ) -> Result<(), PositiveRowErrorV2> {
        let mut prefix = NativeRowKey::AssignmentJournalFrame { assignment: a.id(), ordinal: 0 }.encode();
        prefix.truncate(prefix.len() - 8);
        let (mut frames, mut binds, mut cancels, mut expires) = (0u64, 0u64, 0u64, 0u64);
        let mut terminal = None::<AssignmentJournalFrameRow>;
        let mut binding = None::<AcceptedOrigin>;
        let mut last_join = None::<u64>;
        let mut join_frames = 0u64;
        let mut settlement_frames = 0u64;
        let mut paid_joins = 0u64;
        let mut found_funding_receipt = funds.last_settlement.is_none();
        let aux = self.aux;
        for ((table, key), value) in aux.range((Included((KERNEL_AUX_TABLE, prefix.clone())), Unbounded)) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            let NativeRowBody::AssignmentJournalFrame(frame) = self.decode(key, value)? else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            add(&mut frames, 1)?;
            match frame.header.kind {
                AssignmentJournalEventKindV2::BindResult => {
                    add(&mut binds, 1)?;
                    binding = Some(frame.header.origin);
                }
                kind @ (AssignmentJournalEventKindV2::Cancel | AssignmentJournalEventKindV2::Expire) => {
                    if crate::palw_positive_assignment_funds_v2::unused_close_status_v2(
                        kind,
                        frame.header.origin.accepted_daa,
                        a.bundle.terms.result_before_daa,
                    ) != Some(a.status)
                    {
                        return inconsistent();
                    }
                    if kind == AssignmentJournalEventKindV2::Cancel {
                        add(&mut cancels, 1)?;
                    } else {
                        add(&mut expires, 1)?;
                    }
                    terminal = Some(frame);
                }
                AssignmentJournalEventKindV2::JoinProver => {
                    add(&mut join_frames, 1)?;
                    last_join = Some(last_join.map_or(frame.header.ordinal, |n| n.max(frame.header.ordinal)))
                }
                AssignmentJournalEventKindV2::Settlement => {
                    add(&mut settlement_frames, 1)?;
                    found_funding_receipt |= funds.last_settlement == Some(frame.payload);
                }
                _ => {}
            }
        }
        // Reconstruct the same bounded role set from retained accounts,
        // including retired candidates. A control frame alone is not a role.
        let mut prefix = NativeRowKey::AssignmentProverFunding { assignment: a.id(), prover: a.bundle.terms.prover }.encode();
        prefix.truncate(prefix.len() - (64 + 4));
        let mut joined = 0u64;
        for ((table, key), value) in aux.range((Included((KERNEL_AUX_TABLE, prefix.clone())), Unbounded)) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            add(&mut joined, 1)?;
            if joined > join_frames {
                return inconsistent();
            }
            let NativeRowBody::AssignmentProverFunding(funding) = self.decode(key, value)? else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            if funding.last_settlement.is_some() {
                add(&mut paid_joins, 1)?;
            }
            if funding.assignment != a.id() {
                return inconsistent();
            }
            let NativeRowBody::AssignmentRole(role) = self.required(NativeRowKey::AssignmentRole {
                assignment: a.id(),
                role: AssignmentRoleV2::Prover,
                bond: funding.consent.prover,
            })?
            else {
                return inconsistent();
            };
            if role.origin != funding.funding_origin || role.authorization != AssignmentRoleAuthorizationV2::Joined(funding.consent) {
                return inconsistent();
            }
            provers.observe(&role, a.origin)?;
        }
        let current = provers.finish()?;
        if joined != join_frames || current != self.assignment_frame(a.id(), last_join.unwrap_or(0))?.header.origin {
            return inconsistent();
        }
        let expected = match a.status {
            AssignmentStatusV2::Open => (0, 0, 0),
            AssignmentStatusV2::Consumed { .. } => (1, 0, 0),
            AssignmentStatusV2::Cancelled => (0, 1, 0),
            AssignmentStatusV2::ExpiredUnconsumed => (0, 0, 1),
        };
        if !found_funding_receipt
            || frames != head.next_ordinal
            || (binds, cancels, expires) != expected
            || terminal.zip(last_join).is_some_and(|(t, j)| j > t.header.ordinal)
        {
            return inconsistent();
        }
        let mut prefix = NativeRowKey::AssignmentSettlement {
            assignment: a.id(),
            leg: AssignmentSettlementLegV2::WorkerPayment,
            party: PrincipalId(Digest([0; 64])),
            ordinal: 0,
        }
        .encode();
        prefix.truncate(prefix.len() - 73);
        if let (Some(close), Some(last)) = (terminal, funds.last_settlement) {
            if close.header.ordinal.checked_add(2) != Some(head.next_ordinal)
                || last.origin != head.origin
                || !crate::palw_positive_assignment_funds_v2::unused_return_complete_v2(funds)
            {
                return inconsistent();
            }
        }
        let mut ledger = payments::Ledger::reserve(self, &prefix)?;
        let mut failed_return = crate::palw_positive_assignment_funds_v2::FailedPosterReturnV2::default();
        for ((table, key), value) in aux.range((Included((KERNEL_AUX_TABLE, prefix.clone())), Unbounded)) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            let NativeRowBody::AssignmentSettlement(settlement) = self.decode(key, value)? else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            ledger.push(&settlement);
            if settlement.funding != AssignmentSettlementFundingV2::Poster {
                continue;
            }
            if settlement.leg == AssignmentSettlementLegV2::Refund
                && !matches!(a.status, AssignmentStatusV2::Consumed { .. })
                && (head.retention_until_daa == u64::MAX
                    || settlement.origin.accepted_daa >= head.retention_until_daa
                    || settlement.origin != head.origin
                    || !crate::palw_positive_assignment_funds_v2::unused_tranche_matches_v2(funds, &settlement)
                    || terminal.as_ref().is_none_or(|frame| {
                        !crate::palw_positive_assignment_funds_v2::unused_return_matches_v2(
                            a.status,
                            a.bundle.terms.result_before_daa,
                            frame,
                            &settlement,
                        )
                    }))
            {
                return inconsistent();
            }
            // C's current journal tip may already be a later payment.
            // The full Case history replays the literal Finish independently.
            let failed = settlement.leg == AssignmentSettlementLegV2::Refund;
            if binding.is_some()
                && (settlement.leg == AssignmentSettlementLegV2::WorkerPayment || failed)
                && (head.retention_until_daa == u64::MAX
                    || settlement.origin.accepted_daa >= head.retention_until_daa
                    || !binding.is_some_and(|use_at| relay_origin_precedes_v2(use_at, settlement.receipt.origin))
                    || !relay_origin_precedes_v2(settlement.receipt.origin, settlement.origin))
            {
                return inconsistent();
            }
            if binding.is_some() && failed {
                failed_return.observe(funds, &settlement)?;
            } else if binding.is_some() && settlement.leg == AssignmentSettlementLegV2::WorkerPayment {
                self.check_worker_decision(a, &settlement)?;
            }
        }
        if binding.is_some() {
            if let Some(debit) = failed_return.complete(funds)? {
                self.check_worker_decision(a, &debit)?;
            }
        }
        ledger.reconcile(self, funds, settlement_frames, paid_joins)
    }

    pub(super) fn validate_assignment_nonce_row(&self, row: &AssignmentNonceRow) -> Result<(), PositiveRowErrorV2> {
        // Permanent counters may legitimately outlive every retired payload.
        if row.nonce.exhausted && row.nonce.next != u64::MAX {
            return inconsistent();
        }
        Ok(())
    }
    #[inline(never)]
    pub(super) fn validate_assignment_use_row(
        &mut self,
        row: &AssignmentUseRow,
        carriers: &mut FundingCarriers,
    ) -> Result<(), PositiveRowErrorV2> {
        let assignment = self.assignment(row.assignment)?;
        if assignment.status != (AssignmentStatusV2::Consumed { case: row.case, result: row.result })
            || row.origin.accepted_daa >= assignment.bundle.terms.result_before_daa
        {
            return inconsistent();
        }
        let result = self.result(row.result)?;
        let case = self.case(row.case)?;
        if case.result != row.result
            || result.origin != row.origin
            || result.result.job != assignment.job
            || result.result.input != assignment.input
            || result.result.registered_class != assignment.bundle.terms.registered_class
            || result.miner_key != assignment.worker_key
            || result.result.scope.ruleset != assignment.bundle.terms.ruleset
            || result.result.scope.network != assignment.bundle.terms.network
            || result.result.scope.branch.0 != assignment.bundle.terms.branch_anchor.0
            || case.service.budget.witness_attempts > assignment.prover_consent.max_attempts
            || case.service.budget.witness_attempts > assignment.source_consent.budget.witness_attempts
            || result.policy != assignment.positive_policy
            || result.fired_fork != assignment.fired_rules
            || result.dependencies != assignment.dependencies
            || result.role_assignment != (AcceptedMaterial { origin: assignment.origin, digest: assignment.id().0 })
        {
            return inconsistent();
        }
        same_block_event_order_v2(&assignment.origin, &row.origin, true)?;
        let cutoff = case.service.deadline.min(assignment.source_consent.service_before_daa);
        let (source_frames, original) =
            self.assigned_source_payments(row, principal(&assignment.worker_key), case.usage.fee, case.last_event, cutoff, carriers)?;
        if !crate::palw_positive_assignment_funds_v2::within_original_case_bounds_v2(&assignment.bundle, &case, &original) {
            return inconsistent();
        }
        check_case_journal_floor(self.journal(row.case)?.sequence, source_frames, case.usage.witness_attempts)?;
        let prefix = NativeRowKey::AssignmentJournalFrame { assignment: row.assignment, ordinal: 0 }.encode();
        let prefix = &prefix[..prefix.len() - 8];
        let mut matched = false;
        let aux = self.aux;
        for ((table, key), value) in aux.range((Included((KERNEL_AUX_TABLE, prefix.to_vec())), Unbounded)) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(prefix) {
                break;
            }
            let NativeRowBody::AssignmentJournalFrame(frame) = self.decode(key, value)? else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            if frame.header.kind == AssignmentJournalEventKindV2::BindResult {
                if matched || frame.header.id() != row.binding.digest || frame.header.origin != row.origin {
                    return inconsistent();
                }
                matched = true;
            }
        }
        if !matched {
            return inconsistent();
        }
        Ok(())
    }
    pub(super) fn validate_assignment_funding_row(&mut self, row: &AssignmentFundingRow) -> Result<(), PositiveRowErrorV2> {
        let a = self.assignment(row.assignment)?;
        if !crate::palw_positive_assignment_funds_v2::matches_poster_open_v2(&a, row)
            || !crate::palw_positive_assignment_funds_v2::poster_floors_match_v2(row)
            || row.worker.initial != a.bundle.terms.worker_reward
        {
            return inconsistent();
        }
        Ok(())
    }
    // Bounded full-row check on import. The actual selected Case replay must
    // still re-authenticate all votes and resolve the literal Finish.
    fn check_worker_decision(&mut self, a: &AssignmentRow, payment: &AssignmentSettlementRow) -> Result<(), PositiveRowErrorV2> {
        use crate::palw_positive_certification_v2::{
            POSITIVE_CERTIFICATION_TABLE_V2, check_worker_debit_decision_v2, positive_certification_key_v2,
            worker_projection_at_debit_v2,
        };
        let AssignmentStatusV2::Consumed { case, result } = a.status else { return inconsistent() };
        let result = self.result(result)?;
        let case = self.case(case)?;
        let subject = misaka_palw_positive_contract::native::certification_subject(&result.result);
        add(&mut self.report.reference_reads, 1)?;
        let key = (POSITIVE_CERTIFICATION_TABLE_V2, positive_certification_key_v2(subject));
        let bytes = self.aux.get(&key).ok_or(PositiveRowErrorV2::MissingRequiredRow)?;
        let fixed = worker_projection_at_debit_v2(&key.1, bytes, payment.origin)?.fixed;
        add(&mut self.report.decoded_rows, 1)?;
        add(&mut self.report.decoded_row_bytes, bytes.len() as u64)?;
        if fixed.header.assignment != a.id()
            || fixed.header.worker != a.bundle.terms.worker
            || fixed.header.worker_key != a.worker_key
            || fixed.header.worker_gain != a.bundle.terms.worker_reward
        {
            return inconsistent();
        }
        check_worker_debit_decision_v2(
            &fixed,
            &result,
            &case,
            payment.receipt,
            payment.origin,
            payment.leg == AssignmentSettlementLegV2::WorkerPayment,
        )?;
        Ok(())
    }

    fn check_payment_predecessor(&mut self, row: &AssignmentSettlementRow) -> Result<(), PositiveRowErrorV2> {
        if row.ordinal > 0 {
            let key = NativeRowKey::AssignmentSettlement {
                assignment: row.assignment,
                leg: row.leg,
                party: row.party,
                ordinal: row.ordinal - 1,
            };
            let NativeRowBody::AssignmentSettlement(prev) = self.required(key)? else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            if !crate::palw_positive_assignment_funds_v2::assignment_payment_follows_v2(&prev, row) {
                return inconsistent();
            }
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn validate_assignment_settlement_row(&mut self, row: &AssignmentSettlementRow) -> Result<(), PositiveRowErrorV2> {
        crate::palw_state_v2::validate_assignment_once_reference_v2(self.aux, row)
            .map_err(|_| PositiveRowErrorV2::InconsistentLinks)?;
        let a = self.assignment(row.assignment)?;
        same_block_event_order_v2(&a.origin, &row.origin, true)?;
        self.control_frame(row.assignment, row.origin, AssignmentJournalEventKindV2::Settlement)?;
        self.check_payment_predecessor(row)?;
        let funded = match row.funding {
            AssignmentSettlementFundingV2::Poster => {
                if row.leg == AssignmentSettlementLegV2::ServiceFee {
                    self.check_fixed_service(&a, a.admission_material, row)?;
                }
                a.origin
            }
            AssignmentSettlementFundingV2::Prover(prover) => {
                if row.leg == AssignmentSettlementLegV2::WorkerPayment {
                    return inconsistent();
                }
                let NativeRowBody::AssignmentProverFunding(f) =
                    self.required(NativeRowKey::AssignmentProverFunding { assignment: row.assignment, prover })?
                else {
                    return Err(PositiveRowErrorV2::WrongRowKind);
                };
                if row.leg == AssignmentSettlementLegV2::ServiceFee {
                    self.check_join_service(&a, &f, row)?;
                }
                f.funding_origin
            }
        };
        if row.leg == AssignmentSettlementLegV2::ServiceFee
            && !crate::palw_positive_assignment_funds_v2::service_belongs_to_interval_v2(funded, row.receipt.origin, row.origin)
        {
            return inconsistent();
        }
        if row.leg == AssignmentSettlementLegV2::WorkerPayment
            && (!matches!(a.status, AssignmentStatusV2::Consumed { .. })
                || row.party != principal(&a.worker_key)
                || row.amount != a.bundle.terms.worker_reward
                || row.ordinal != 0)
        {
            return inconsistent();
        }
        Ok(())
    }
    /// Look up the exact accepted event by numeric ordinal. Keep constant scratch
    /// for imported rows and never depend on the physical little-endian key order.
    /// Native history must still authenticate the actual body against this frame.
    fn check_join_frame(
        &mut self,
        assignment: AssignmentId,
        origin: AcceptedOrigin,
        bound: Option<AcceptedOrigin>,
        signed_case: bool,
    ) -> Result<(), PositiveRowErrorV2> {
        match (bound, signed_case) {
            (None, false) => {}
            (Some(binding), false) if assignment_tx_precedes_v2(origin, binding) => {}
            (Some(binding), true) if assignment_tx_precedes_v2(binding, origin) => {}
            _ => return inconsistent(),
        }
        self.control_frame(assignment, origin, AssignmentJournalEventKindV2::JoinProver)
    }

    fn check_join_debit(
        &mut self,
        assignment: AssignmentId,
        funded: AcceptedOrigin,
        last: AcceptedMaterial,
    ) -> Result<(), PositiveRowErrorV2> {
        if !assignment_tx_precedes_v2(funded, last.origin)
            || self.control_payload(assignment, last.origin, AssignmentJournalEventKindV2::Settlement)? != last
        {
            return inconsistent();
        }
        Ok(())
    }

    pub(super) fn control_frame(
        &mut self,
        assignment: AssignmentId,
        origin: AcceptedOrigin,
        kind: AssignmentJournalEventKindV2,
    ) -> Result<(), PositiveRowErrorV2> {
        self.control_payload(assignment, origin, kind).map(|_| ())
    }

    fn control_payload(
        &mut self,
        assignment: AssignmentId,
        origin: AcceptedOrigin,
        kind: AssignmentJournalEventKindV2,
    ) -> Result<AcceptedMaterial, PositiveRowErrorV2> {
        let mut lo = 1;
        let mut hi = self.assignment_head(assignment)?.next_ordinal;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let frame = self.assignment_frame(assignment, mid)?;
            if frame.header.origin == origin && frame.header.kind == kind {
                if kind == AssignmentJournalEventKindV2::MetadataReceipt {
                    // A receipt attached to *any* Open/Join in this journal
                    // cannot serve as an independent retention presentation.
                    let parent = self.assignment_frame(assignment, mid - 1)?;
                    if frame.header.previous != parent.header.id() || !assignment_tx_precedes_v2(parent.header.origin, origin) {
                        return inconsistent();
                    }
                }
                return Ok(frame.payload);
            }
            if relay_origin_precedes_v2(frame.header.origin, origin) {
                lo = mid + 1;
            } else if relay_origin_precedes_v2(origin, frame.header.origin) {
                hi = mid;
            } else {
                return inconsistent();
            }
        }
        inconsistent()
    }

    #[inline(never)]
    pub(super) fn validate_assignment_role_row(&mut self, row: &AssignmentRoleRow) -> Result<(), PositiveRowErrorV2> {
        let a = self.assignment(row.assignment)?;
        row.authenticate(&a)?;
        add(&mut self.report.signature_checks, 1)?;
        same_block_event_order_v2(&a.origin, &row.origin, false)?;
        if let AssignmentRoleAuthorizationV2::Joined(join) = row.authorization {
            let NativeRowBody::AssignmentProverFunding(funds) =
                self.required(NativeRowKey::AssignmentProverFunding { assignment: row.assignment, prover: row.bond })?
            else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            crate::palw_positive_assignment_funds_v2::check_join_owner_v2(&a, row, &funds)?;
            let bound = if let AssignmentStatusV2::Consumed { case, result } = a.status {
                let NativeRowBody::AssignmentUse(used) = self.required(NativeRowKey::AssignmentUse(row.assignment))? else {
                    return Err(PositiveRowErrorV2::WrongRowKind);
                };
                if (used.case, used.result) != (case, result) {
                    return inconsistent();
                }
                Some(used.origin)
            } else {
                None
            };
            let service = if let Some((case, _)) = join.case {
                let NativeRowBody::Case(current) = self.required(NativeRowKey::Case(case))? else {
                    return Err(PositiveRowErrorV2::WrongRowKind);
                };
                Some(current)
            } else {
                None
            };
            crate::palw_state_v2::check_retained_join_work_v2(&a, &join, service.as_ref())?;
            self.check_join_frame(row.assignment, row.origin, bound, join.case.is_some())?;
        }
        Ok(())
    }
    #[inline(never)]
    pub(super) fn validate_assignment_journal_head_row(&mut self, row: &AssignmentJournalHeadRow) -> Result<(), PositiveRowErrorV2> {
        let a = self.assignment(row.assignment)?;
        let tail = self.assignment_frame(row.assignment, row.next_ordinal - 1)?;
        if tail.header.id() != row.last_frame
            || tail.header.origin != row.origin
            || row.origin != a.last_event
            || row.retention_until_daa < a.bundle.terms.reserve_until_daa
        {
            return inconsistent();
        }
        Ok(())
    }
    #[inline(never)]
    pub(super) fn validate_assignment_journal_frame_row(
        &mut self,
        row: &AssignmentJournalFrameRow,
        carriers: &mut FundingCarriers,
    ) -> Result<(), PositiveRowErrorV2> {
        let a = self.assignment(row.header.assignment)?;
        let head = self.assignment_head(a.id())?;
        if row.header.ordinal >= head.next_ordinal || row.header.origin.accepted_daa < a.origin.accepted_daa {
            return inconsistent();
        }
        if row.header.ordinal == 0 {
            if row.header.origin != a.origin || row.header.origin.event_ordinal != 0 {
                return inconsistent();
            }
            carriers.push(row.header.origin)?;
        } else {
            let prev = self.assignment_frame(a.id(), row.header.ordinal - 1)?;
            if prev.header.id() != row.header.previous {
                return inconsistent();
            }
            // Count the BindResult once for the C opening. Only a genuine
            // child of Open/Join shares its parent's carrier.
            if let Some(at) = crate::palw_positive_rows_v2::assignment::assignment_frame_carrier_v2(&prev.header, row)? {
                carriers.push(at)?;
            }
        }
        if row.header.ordinal + 1 < head.next_ordinal {
            let next = self.assignment_frame(a.id(), row.header.ordinal + 1)?;
            if next.header.previous != row.header.id() {
                return inconsistent();
            }
        }
        Ok(())
    }
    #[inline(never)]
    pub(super) fn validate_assignment_prover_funding_row(
        &mut self,
        row: &AssignmentProverFundingRow,
    ) -> Result<(), PositiveRowErrorV2> {
        let a = self.assignment(row.assignment)?;
        // validate_assignment_role_row verifies this exact Join signature,
        // including for a retired prover. Require its owner's row even if
        // this account has no remaining funds or payment history.
        let NativeRowBody::AssignmentRole(role) = self.required(NativeRowKey::AssignmentRole {
            assignment: row.assignment,
            role: AssignmentRoleV2::Prover,
            bond: row.consent.prover,
        })?
        else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        crate::palw_positive_assignment_funds_v2::check_join_owner_v2(&a, &role, row)?;
        self.retained_initial(RelayFundingPurposeV2::ProverJoin, row.original_outpoint, row.funding_origin, row.consent.id())?;
        // The Assignment walk checks every paid J in one grouped pass.
        // The row codec requires an untouched original if there is no last debit.
        if let Some(last) = row.last_settlement {
            self.check_join_debit(row.assignment, row.funding_origin, last)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_rows_v2::tests::{d, origin};

    #[test]
    fn assigned_case_journal_covers_bind_source_carriers_and_all_witness_openings() {
        check_case_journal_floor(1, 0, 0).unwrap();
        assert!(check_case_journal_floor(1, 0, 1).is_err());
        // Bind, ten source transactions and two openings across tenures.
        assert!(check_case_journal_floor(12, 10, 2).is_err());
        check_case_journal_floor(13, 10, 2).unwrap();
        check_case_journal_floor(17, 10, 2).unwrap();
        assert!(check_case_journal_floor(u64::MAX, u64::MAX, 0).is_err());
        assert!(check_case_journal_floor(u64::MAX, u64::MAX - 1, 1).is_err());
    }

    #[test]
    fn restored_join_requires_exact_carrier_and_the_signed_side_of_the_case_boundary() {
        use AssignmentJournalEventKindV2::{BindResult, JoinProver};
        let id = AssignmentId(d(1));
        let event = |n: u32| AcceptedOrigin {
            accepted_tx_ordinal: n,
            carrier_transaction: NativeHash64([n as u8; 64]),
            event_ordinal: 0,
            ..origin()
        };
        let mut aux = PositiveAuxRowsV2::new();
        let mut insert = |body| {
            let value = NativeRowValue::new(body).unwrap();
            aux.insert((KERNEL_AUX_TABLE, value.body.key().encode()), value.encode().unwrap());
        };
        let mut previous = d(3);
        for (i, kind, op) in [(1u32, JoinProver, 13u8), (2, BindResult, 9), (3, JoinProver, 13)] {
            let frame = assignment_frame_v2(id, u64::from(i), previous, kind, event(i), &[2, 0, 1, 0, op], 1024).unwrap();
            previous = frame.header.id();
            insert(NativeRowBody::AssignmentJournalFrame(frame));
        }
        insert(NativeRowBody::AssignmentJournalHead(AssignmentJournalHeadRow {
            assignment: id,
            next_ordinal: 4,
            last_frame: previous,
            origin: event(3),
            retention_until_daa: event(3).accepted_daa + 1,
        }));
        let check = |at, bound, signed| {
            Reader { aux: &aux, report: PositiveRestoreReportV2::default() }.check_join_frame(id, at, bound, signed)
        };
        let binding = Some(event(2));
        check(event(1), binding, false).unwrap();
        check(event(3), binding, true).unwrap();
        let alias = AcceptedOrigin { carrier_transaction: event(3).carrier_transaction, ..event(2) };
        assert!(check(event(3), Some(alias), true).is_err());
        assert!(check(event(3), binding, false).is_err());
        assert!(check(event(1), binding, true).is_err());
        assert!(check(event(3), None, true).is_err());
        assert!(check(event(2), None, false).is_err());
        assert!(check(event(4), binding, true).is_err());
        assert!(check(AcceptedOrigin { carrier_transaction: NativeHash64([99; 64]), ..event(3) }, binding, true).is_err());
    }

    #[test]
    fn settlement_rows_require_their_own_journal_carrier_and_latest_account_event() {
        let id = AssignmentId(d(1));
        let at = |n: u32| AcceptedOrigin {
            accepted_tx_ordinal: n,
            carrier_transaction: NativeHash64([n as u8; 64]),
            event_ordinal: 0,
            ..origin()
        };
        let mut aux = PositiveAuxRowsV2::new();
        let mut insert = |body| {
            let v = NativeRowValue::new(body).unwrap();
            aux.insert((KERNEL_AUX_TABLE, v.body.key().encode()), v.encode().unwrap());
        };
        let mut prev = d(3);
        for n in 1..=3u32 {
            let kind = if n == 2 { AssignmentJournalEventKindV2::JoinProver } else { AssignmentJournalEventKindV2::Settlement };
            let frame =
                assignment_frame_v2(id, u64::from(n), prev, kind, at(n), &[2, 0, 1, 0, if n == 2 { 13 } else { 12 }], 1024).unwrap();
            prev = frame.header.id();
            insert(NativeRowBody::AssignmentJournalFrame(frame));
        }
        insert(NativeRowBody::AssignmentJournalHead(AssignmentJournalHeadRow {
            assignment: id,
            next_ordinal: 4,
            last_frame: prev,
            origin: at(3),
            retention_until_daa: at(3).accepted_daa + 1,
        }));
        let mut reader = Reader { aux: &aux, report: PositiveRestoreReportV2::default() };
        let mut check = |event| reader.control_frame(id, event, AssignmentJournalEventKindV2::Settlement);
        check(at(1)).unwrap();
        check(at(3)).unwrap();
        assert!(check(at(2)).is_err());
        let sibling = AcceptedOrigin { carrier_transaction: NativeHash64([77; 64]), ..at(3) };
        assert!(check(sibling).is_err());
        let after = reader.assignment_frame(id, 3).unwrap().payload;
        let before = reader.assignment_frame(id, 1).unwrap().payload;
        reader.check_join_debit(id, at(2), after).unwrap();
        assert!(reader.check_join_debit(id, at(2), before).is_err());
        assert!(reader.check_join_debit(id, at(2), AcceptedMaterial { digest: d(99), ..after }).is_err());
        assert!(reader.check_join_debit(id, at(2), AcceptedMaterial { origin: sibling, ..after }).is_err());
        let mut last = None;
        for event in [at(3), at(1), at(3)] {
            observe_debit(&mut last, event).unwrap();
        }
        assert_eq!(last, Some(at(3)));
        assert!(observe_debit(&mut last, sibling).is_err());
    }
}
