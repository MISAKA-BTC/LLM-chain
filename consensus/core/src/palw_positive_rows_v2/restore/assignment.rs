//! Fixed-row RFC-0045 crosslinks. No cached status grants service or credit.
use super::*;
mod payments;
pub(crate) mod source;
use crate::palw_positive_assignment_funds_v2::relay_origin_precedes_v2;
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

// The last spend may contain several refunds sharing one output. Rebuild
// the input and output position without enumerating the full payment graph.
#[derive(Default)]
struct LastDebit {
    previous: Option<AcceptedOrigin>,
    input: Option<NativeOutpoint>,
    amount: u64,
    outputs: u32,
    returns: bool,
}

impl LastDebit {
    fn observe(&mut self, last: Option<AcceptedMaterial>, s: &AssignmentSettlementRow) -> Result<(), PositiveRowErrorV2> {
        let event = last.ok_or(PositiveRowErrorV2::InconsistentLinks)?.origin;
        if event != s.origin {
            if !relay_origin_precedes_v2(s.origin, event) || s.debit.transaction == event.carrier_transaction {
                return inconsistent();
            }
            return observe_debit(&mut self.previous, s.origin);
        }
        if self.input.replace(s.debit).is_some_and(|old| old != s.debit) {
            return inconsistent();
        }
        add(&mut self.amount, s.amount)?;
        match s.leg {
            AssignmentSettlementLegV2::WorkerPayment | AssignmentSettlementLegV2::ServiceFee => {
                self.outputs = self.outputs.checked_add(1).ok_or(ContractError::Budget)?;
            }
            AssignmentSettlementLegV2::Refund | AssignmentSettlementLegV2::CapitalReturn => self.returns = true,
            AssignmentSettlementLegV2::Burn => {}
        }
        Ok(())
    }

    fn check(
        &self,
        original: NativeOutpoint,
        initial: u64,
        current: Option<NativeOutpoint>,
        remaining: u64,
        last: Option<AcceptedMaterial>,
    ) -> Result<(), PositiveRowErrorV2> {
        let Some(event) = last else {
            return if self.input.is_none() && current == Some(original) && initial == remaining { Ok(()) } else { inconsistent() };
        };
        let Some(input) = self.input else { return inconsistent() };
        let position = self.outputs.checked_add(u32::from(self.returns)).ok_or(ContractError::Budget)?;
        let before = remaining.checked_add(self.amount).ok_or(ContractError::Budget)?;
        if self.amount == 0
            || input.transaction == event.origin.carrier_transaction
            || current.is_some_and(|c| c.index != position || c.transaction != event.origin.carrier_transaction)
            || match self.previous {
                None => input != original || before != initial,
                Some(previous) => input.transaction != previous.carrier_transaction || before >= initial,
            }
        {
            return inconsistent();
        }
        Ok(())
    }
}

impl Reader<'_> {
    fn check_current_poster_debit(&mut self, account: &AssignmentFundingRow, debit: &LastDebit) -> Result<(), PositiveRowErrorV2> {
        use misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::PosterA;
        let remaining = account.remaining()?;
        debit.check(
            account.original_outpoint,
            account.initial_locked,
            account.current_outpoint,
            remaining,
            account.last_settlement,
        )?;
        let Some(input) = debit.input else { return Ok(()) };
        let aux = self.aux;
        // Earlier profiles have no R. A retained R must name this precise
        // input and balance, even if another coin has the same value.
        let mut read = |key: NativeRowKey| -> Result<_, PositiveRowErrorV2> {
            let key = key.encode();
            add(&mut self.report.reference_reads, 1)?;
            aux.get(&(KERNEL_AUX_TABLE, key.clone())).map(|v| self.decode(&key, v)).transpose()
        };
        if let Some(row) = read(NativeRowKey::FundingRelayAuthorization { funding: input, purpose: PosterA })? {
            let NativeRowBody::FundingRelayAuthorization(auth) = row else { return inconsistent() };
            if auth.terms.assignment != account.assignment
                || auth.terms.expected_amount != remaining.checked_add(debit.amount).ok_or(ContractError::Budget)?
            {
                return inconsistent();
            }
        }
        if let Some(output) = account.current_outpoint
            && let Some(row) = read(NativeRowKey::FundingRelayCustody { funding: output, purpose: PosterA })?
        {
            let NativeRowBody::FundingRelayCustody(custody) = row else { return inconsistent() };
            if custody
                .binding
                .is_none_or(|b| b.predecessor != Some(input) || Some(b.origin) != account.last_settlement.map(|m| m.origin))
            {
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
        self.assignment_funding_links(&funds, row)?;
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
                || auth.lease != row.reservation
                || auth.admission != row.admission_material
                || auth.funding != (role == AssignmentRoleV2::Poster).then_some(row.admission_material)
                || (role == AssignmentRoleV2::Poster && (auth.key != funds.payer_key || auth.signature != funds.payer_signature))
            {
                return inconsistent();
            }
            auth.authenticate(row)?;
            if role == AssignmentRoleV2::Prover {
                provers.observe(&auth, row.origin)?;
            }
            add(&mut self.report.signature_checks, 1)?;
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
                AssignmentJournalEventKindV2::Cancel => {
                    add(&mut cancels, 1)?;
                    terminal = Some(frame);
                }
                AssignmentJournalEventKindV2::Expire => {
                    add(&mut expires, 1)?;
                    terminal = Some(frame);
                    if frame.header.origin.accepted_daa < a.bundle.terms.result_before_daa {
                        return inconsistent();
                    }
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
        let mut last_poster = LastDebit::default();
        let mut failed_return = crate::palw_positive_assignment_funds_v2::FailedPosterReturnV2::default();
        let (mut worker, mut service, mut returned, mut burned) = (0u64, 0u64, 0u64, 0u64);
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
            last_poster.observe(funds.last_settlement, &settlement)?;
            match settlement.leg {
                AssignmentSettlementLegV2::WorkerPayment => add(&mut worker, settlement.amount)?,
                AssignmentSettlementLegV2::ServiceFee => add(&mut service, settlement.amount)?,
                AssignmentSettlementLegV2::CapitalReturn | AssignmentSettlementLegV2::Refund => add(&mut returned, settlement.amount)?,
                AssignmentSettlementLegV2::Burn => add(&mut burned, settlement.amount)?,
            }
        }
        if binding.is_some() {
            if let Some(debit) = failed_return.complete(funds)? {
                self.check_worker_decision(a, &debit)?;
            }
        }
        let legs = [funds.worker, funds.fee, funds.capital, funds.surplus];
        let sum =
            |get: fn(&BalanceLeg) -> u64| legs.iter().try_fold(0u64, |n, leg| n.checked_add(get(leg)).ok_or(ContractError::Budget));
        ledger.reconcile(self, funds, settlement_frames, paid_joins)?;
        self.check_current_poster_debit(funds, &last_poster)?;
        if worker != funds.worker.paid
            || service != funds.fee.paid
            || sum(|l| l.paid)? != worker.checked_add(service).ok_or(ContractError::Budget)?
            || returned != sum(|l| l.refunded)?
            || burned != sum(|l| l.burned)?
        {
            return inconsistent();
        }
        self.check_assignment_returns(
            a.id(),
            AssignmentSettlementFundingV2::Poster,
            funds.original_outpoint,
            funds.authorization.payer,
            legs.map(|leg| leg.refunded),
        )
    }

    // A sum across all funding legs and a bound on each individual marker
    // cannot exclude overlapping returns. Replay each source cursor from zero
    // and require the *same* obligation id that the writer consumed. This
    // supplements, and never grants authority in place of, the aux140 check.
    #[inline(never)]
    fn check_assignment_returns(
        &mut self,
        assignment: AssignmentId,
        funding: AssignmentSettlementFundingV2,
        original: NativeOutpoint,
        party: PrincipalId,
        expected: [u64; 4],
    ) -> Result<(), PositiveRowErrorV2> {
        if expected == [0; 4] {
            return Ok(());
        }
        let mut returned = [0u64; 4];
        for leg in [AssignmentSettlementLegV2::Refund, AssignmentSettlementLegV2::CapitalReturn] {
            let mut prefix = NativeRowKey::AssignmentSettlement { assignment, leg, party, ordinal: 0 }.encode();
            prefix.truncate(prefix.len() - 8);
            // Borsh keys sort the little-endian ordinal as bytes. Use the
            // physical count only as a bound; read exact numeric ordinals.
            // Account is a value field, so even a different account with the
            // same party advances this key sequence, but not our amount.
            let aux = self.aux;
            let entries = aux
                .range((Included((KERNEL_AUX_TABLE, prefix.clone())), Unbounded))
                .take_while(|((table, key), _)| *table == KERNEL_AUX_TABLE && key.starts_with(&prefix));
            for (ordinal, _) in entries.enumerate() {
                let ordinal = u64::try_from(ordinal).map_err(|_| ContractError::Budget)?;
                let key = NativeRowKey::AssignmentSettlement { assignment, leg, party, ordinal };
                let NativeRowBody::AssignmentSettlement(row) = self.required(key)? else {
                    return Err(PositiveRowErrorV2::WrongRowKind);
                };
                if row.funding != funding {
                    continue;
                }
                let Some(source) = (0u8..4).find(|&source| {
                    let prior = returned[source as usize];
                    let obligation = PalwSettlementObligationV1::assignment_return_v2(assignment, original, source, party, prior);
                    (source == 2) == (leg == AssignmentSettlementLegV2::CapitalReturn) && row.once.digest.0 == obligation.id_v1()
                }) else {
                    return inconsistent();
                };
                add(&mut returned[source as usize], row.amount)?;
            }
        }
        if returned != expected {
            return inconsistent();
        }
        Ok(())
    }
    pub(super) fn validate_assignment_nonce_row(&self, row: &AssignmentNonceRow) -> Result<(), PositiveRowErrorV2> {
        // Permanent counters may legitimately outlive every retired payload.
        if row.nonce.exhausted && row.nonce.next != u64::MAX {
            return inconsistent();
        }
        Ok(())
    }
    #[inline(never)]
    pub(super) fn validate_assignment_use_row(&mut self, row: &AssignmentUseRow) -> Result<(), PositiveRowErrorV2> {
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
        self.assigned_source_payments(
            row,
            principal(&assignment.worker_key),
            case.usage.fee,
            case.service.deadline.min(assignment.source_consent.service_before_daa),
        )?;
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
    fn assignment_funding_links(&mut self, row: &AssignmentFundingRow, a: &AssignmentRow) -> Result<(), PositiveRowErrorV2> {
        if row.authorization != a.bundle.funding
            || row.funding_origin != a.origin
            || row.worker.initial != a.bundle.terms.worker_reward
            || row.reservation != a.reservation
            || row.liability != a.liability
        {
            return inconsistent();
        }
        a.bundle.authenticate_role(AssignmentRoleV2::Poster, &row.payer_key, &row.payer_signature)?;
        add(&mut self.report.signature_checks, 1)?;
        Ok(())
    }
    #[inline(never)]
    pub(super) fn validate_assignment_funding_row(&mut self, row: &AssignmentFundingRow) -> Result<(), PositiveRowErrorV2> {
        let a = self.assignment(row.assignment)?;
        self.assignment_funding_links(row, &a)
    }
    // Fixed-prefix check on import. The actual selected Case replay must
    // still re-authenticate all votes and resolve the literal Finish.
    fn check_worker_decision(&mut self, a: &AssignmentRow, payment: &AssignmentSettlementRow) -> Result<(), PositiveRowErrorV2> {
        use crate::palw_positive_certification_v2::{
            POSITIVE_CERTIFICATION_TABLE_V2, PositiveCertificationFixedV2, check_worker_debit_decision_v2,
            positive_certification_key_v2,
        };
        use borsh::BorshDeserialize;
        let AssignmentStatusV2::Consumed { case, result } = a.status else { return inconsistent() };
        let result = self.result(result)?;
        let case = self.case(case)?;
        let subject = misaka_palw_positive_contract::native::certification_subject(&result.result);
        add(&mut self.report.reference_reads, 1)?;
        let key = (POSITIVE_CERTIFICATION_TABLE_V2, positive_certification_key_v2(subject));
        let bytes = self.aux.get(&key).ok_or(PositiveRowErrorV2::MissingRequiredRow)?;
        let mut prefix = bytes.as_slice();
        let fixed = PositiveCertificationFixedV2::deserialize(&mut prefix).map_err(|_| ContractError::NonCanonical)?;
        add(&mut self.report.decoded_rows, 1)?;
        add(&mut self.report.decoded_row_bytes, (bytes.len() - prefix.len()) as u64)?;
        if fixed.header.assignment != a.id()
            || fixed.header.worker != a.bundle.terms.worker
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

    #[inline(never)]
    pub(super) fn validate_assignment_settlement_row(&mut self, row: &AssignmentSettlementRow) -> Result<(), PositiveRowErrorV2> {
        crate::palw_state_v2::validate_assignment_once_reference_v2(self.aux, row)
            .map_err(|_| PositiveRowErrorV2::InconsistentLinks)?;
        let a = self.assignment(row.assignment)?;
        same_block_event_order_v2(&a.origin, &row.origin, true)?;
        self.control_frame(row.assignment, row.origin, AssignmentJournalEventKindV2::Settlement)?;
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
        let funded = match row.funding {
            AssignmentSettlementFundingV2::Poster => a.origin,
            AssignmentSettlementFundingV2::Prover(prover) => {
                if row.leg == AssignmentSettlementLegV2::WorkerPayment {
                    return inconsistent();
                }
                let NativeRowBody::AssignmentProverFunding(f) =
                    self.required(NativeRowKey::AssignmentProverFunding { assignment: row.assignment, prover })?
                else {
                    return Err(PositiveRowErrorV2::WrongRowKind);
                };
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
            (Some(binding), false) if relay_origin_precedes_v2(origin, binding) => {}
            (Some(binding), true) if relay_origin_precedes_v2(binding, origin) => {}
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
        if !relay_origin_precedes_v2(funded, last.origin)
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
                if join.case.is_some() {
                    let NativeRowBody::Case(current) = self.required(NativeRowKey::Case(case))? else {
                        return Err(PositiveRowErrorV2::WrongRowKind);
                    };
                    // Subsequent attempts may already have consumed this budget.
                    // Rechecking the original signed cap must not refill it.
                    if current.result != result
                        || join.max_attempts > current.service.budget.witness_attempts
                        || row.origin.accepted_daa >= current.service.deadline
                        || join.service_before_daa > current.service.deadline
                    {
                        return inconsistent();
                    }
                }
                Some(used.origin)
            } else {
                None
            };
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
    pub(super) fn validate_assignment_journal_frame_row(&mut self, row: &AssignmentJournalFrameRow) -> Result<(), PositiveRowErrorV2> {
        let a = self.assignment(row.header.assignment)?;
        let head = self.assignment_head(a.id())?;
        if row.header.ordinal >= head.next_ordinal || row.header.origin.accepted_daa < a.origin.accepted_daa {
            return inconsistent();
        }
        if row.header.ordinal == 0 {
            if row.header.origin != a.origin {
                return inconsistent();
            }
        } else {
            let prev = self.assignment_frame(a.id(), row.header.ordinal - 1)?;
            if prev.header.id() != row.header.previous || !relay_origin_precedes_v2(prev.header.origin, row.header.origin) {
                return inconsistent();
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
        row.consent.authenticate(&a.bundle, &row.payer_key, &row.payer_signature, row.funding_origin.accepted_daa)?;
        add(&mut self.report.signature_checks, 1)?;
        let NativeRowBody::AssignmentRole(role) = self.required(NativeRowKey::AssignmentRole {
            assignment: row.assignment,
            role: AssignmentRoleV2::Prover,
            bond: row.consent.prover,
        })?
        else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        crate::palw_positive_assignment_funds_v2::check_join_owner_v2(&a, &role, row)?;
        // The Assignment walk checks every paid J in one grouped pass.
        // The row codec requires an untouched original if there is no last debit.
        if let Some(last) = row.last_settlement {
            self.check_join_debit(row.assignment, row.funding_origin, last)?;
        }
        self.check_assignment_returns(
            row.assignment,
            AssignmentSettlementFundingV2::Prover(row.consent.prover),
            row.original_outpoint,
            row.consent.payer,
            [0, row.fee.refunded, row.capital.refunded, row.surplus.refunded],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_rows_v2::tests::{d, material, origin};

    #[test]
    fn restored_join_requires_exact_carrier_and_the_signed_side_of_the_case_boundary() {
        use AssignmentJournalEventKindV2::{BindResult, JoinProver};
        let id = AssignmentId(d(1));
        let event = |n| AcceptedOrigin { accepted_tx_ordinal: n, ..origin() };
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
        let at = |n| AcceptedOrigin { accepted_tx_ordinal: n, ..origin() };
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

    #[test]
    fn restore_last_debit_requires_the_previous_coin_and_one_combined_refund_output() {
        use crate::palw_positive_assignment_funds_v2::tentative_tests::fixture;
        let (funds, _, _, _) = fixture(&[17; PUBKEY_BYTES]);
        let original = funds.original_outpoint;
        let mut accepted = material();
        accepted.origin.carrier_transaction = NativeHash64([73; 64]);
        let current = NativeOutpoint { transaction: accepted.origin.carrier_transaction, index: 1 };
        let row = AssignmentSettlementRow {
            assignment: funds.assignment,
            funding: AssignmentSettlementFundingV2::Poster,
            leg: AssignmentSettlementLegV2::Refund,
            party: funds.authorization.payer,
            ordinal: 0,
            debit: original,
            recipient: funds.authorization.refund_payload,
            amount: 100,
            receipt: material(),
            once: accepted,
            origin: accepted.origin,
        };
        let mut debit = LastDebit::default();
        debit.observe(Some(accepted), &row).unwrap();
        debit.observe(Some(accepted), &AssignmentSettlementRow { ordinal: 1, amount: 25, ..row }).unwrap();
        let check = |debit: &LastDebit, output, left| debit.check(original, 175, Some(output), left, Some(accepted));
        check(&debit, current, 50).unwrap();
        assert!(check(&debit, NativeOutpoint { index: 2, ..current }, 50).is_err());
        assert!(check(&debit, current, 49).is_err());
        let other = NativeOutpoint { index: 1, ..original };
        assert!(debit.observe(Some(accepted), &AssignmentSettlementRow { debit: other, ..row }).is_err());
        let mut again = LastDebit::default();
        let next = AcceptedMaterial {
            origin: AcceptedOrigin {
                carrier_transaction: NativeHash64([74; 64]),
                accepted_tx_ordinal: accepted.origin.accepted_tx_ordinal + 1,
                ..accepted.origin
            },
            ..accepted
        };
        again.observe(Some(next), &row).unwrap();
        again.observe(Some(next), &AssignmentSettlementRow { origin: next.origin, debit: current, amount: 50, ..row }).unwrap();
        again.check(original, 175, None, 0, Some(next)).unwrap();
        again.input = Some(original);
        assert!(again.check(original, 175, None, 0, Some(next)).is_err());
    }

    #[test]
    fn assignment_return_walk_separates_original_legs_and_rejects_overlap_or_missing_ordinals() {
        let id = AssignmentId(d(1));
        let payer = PrincipalId(d(2));
        let original = NativeOutpoint { transaction: NativeHash64([3; 64]), index: 2 };
        let other = NativeOutpoint { index: 3, ..original };
        let poster = AssignmentSettlementFundingV2::Poster;
        let prover = AssignmentSettlementFundingV2::Prover(other);
        let check = |aux: &PositiveAuxRowsV2, account, input, expected| {
            Reader { aux, report: PositiveRestoreReportV2::default() }.check_assignment_returns(id, account, input, payer, expected)
        };
        let add_return = |aux: &mut PositiveAuxRowsV2, funding, ordinal, source, prior, amount| {
            let debit = if funding == poster { original } else { other };
            let leg = if source == 2 { AssignmentSettlementLegV2::CapitalReturn } else { AssignmentSettlementLegV2::Refund };
            let marker = PalwSettlementObligationV1::assignment_return_v2(id, debit, source, payer, prior);
            let row = NativeRowValue::new(NativeRowBody::AssignmentSettlement(AssignmentSettlementRow {
                assignment: id,
                funding,
                leg,
                party: payer,
                ordinal,
                debit,
                recipient: d(4),
                amount,
                receipt: material(),
                once: AcceptedMaterial { origin: origin(), digest: Digest(marker.id_v1()) },
                origin: origin(),
            }))
            .unwrap();
            aux.insert((KERNEL_AUX_TABLE, row.body.key().encode()), row.encode().unwrap());
        };
        let mut aux = PositiveAuxRowsV2::new();
        add_return(&mut aux, poster, 0, 0, 0, 4);
        add_return(&mut aux, prover, 1, 1, 0, 7);
        add_return(&mut aux, poster, 2, 3, 0, 3);
        add_return(&mut aux, poster, 0, 2, 0, 2);
        // Both rows fit the final amount and the aggregate matches. The
        // second tranche nevertheless overlaps the first by one sompi.
        add_return(&mut aux, poster, 3, 0, 3, 5);
        assert!(check(&aux, poster, original, [9, 0, 2, 3]).is_err());
        add_return(&mut aux, poster, 3, 0, 4, 5);
        check(&aux, poster, original, [9, 0, 2, 3]).unwrap();
        check(&aux, prover, other, [0, 7, 0, 0]).unwrap();
        assert!(check(&aux, poster, original, [9, 3, 2, 0]).is_err());
        assert!(check(&aux, prover, original, [0, 7, 0, 0]).is_err());
        // Numeric order differs from physical order at ordinal 256.
        for n in 4..=256 {
            add_return(&mut aux, poster, n, 0, n + 5, 1);
        }
        check(&aux, poster, original, [262, 0, 2, 3]).unwrap();
        let gap =
            NativeRowKey::AssignmentSettlement { assignment: id, leg: AssignmentSettlementLegV2::Refund, party: payer, ordinal: 1 };
        aux.remove(&(KERNEL_AUX_TABLE, gap.encode()));
        assert!(check(&aux, poster, original, [262, 0, 2, 3]).is_err());
    }
}
