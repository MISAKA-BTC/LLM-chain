//! Check both retained R signatures once per pair. Native restore still
//! resolves accepted ancestry, original Params/scope/bond, the outer Full
//! carrier, fee burn, current/rollback custody and account binding history.
use super::*;
use crate::palw_positive_assignment_funds_v2::{
    assignment_tx_precedes_v2, case_relay_rotation_reservation_v2, check_bound_initial_case_relay_v2,
    check_initial_assignment_relay_target_v2, relay_origin_precedes_v2, relay_registered_before_funding_v2,
};
use misaka_palw_positive_contract::assignment::{funding_relay::*, funding_relay_rows::*};
// The registration writer installs authorization, then pending custody.
// On both replay edges the first row is present at the second row's CAS.
// Subsequent funding may only add the binding to that exact pending pair.
#[inline(never)]
pub(crate) fn check_replayed_custody_v2(
    aux: &PositiveAuxRowsV2,
    key: &[u8],
    old: Option<&[u8]>,
    new: &[u8],
    open: Option<crate::palw_positive_assignment_material_v2::AssignmentRelayOpenV2>,
) -> Result<(), PositiveRowErrorV2> {
    let mut reader = Reader { aux, report: PositiveRestoreReportV2::default() };
    let NativeRowBody::FundingRelayCustody(mut custody) = reader.decode(key, new)? else {
        return Err(PositiveRowErrorV2::WrongRowKind);
    };
    let NativeRowBody::FundingRelayAuthorization(auth) =
        reader.required(NativeRowKey::FundingRelayAuthorization { funding: custody.funding_outpoint, purpose: custody.purpose })?
    else {
        return Err(PositiveRowErrorV2::WrongRowKind);
    };
    if let Some(previous) = old {
        custody.check_pair(&auth)?;
        if custody.purpose == RelayFundingPurposeV2::ProverJoin {
            if matches!(auth.terms.target, RelayTargetV2::Continuation { .. }) {
                // R2 binds before the debit moves J. Undo restores J before
                // unbinding, so both directions see the exact predecessor.
                reader.check_personal_registration(&auth, PersonalEdge::Bind(&custody, open))?;
            } else {
                // Initial R binds after the new J has been installed.
                let account = reader.bound_join(&auth, &custody)?;
                if account.last_settlement.is_some() || account.current_outpoint != Some(account.original_outpoint) {
                    return inconsistent();
                }
            }
        }
        let Some(binding) = custody.binding.take() else { return inconsistent() };
        if !relay_registered_before_funding_v2(auth.origin, binding.origin)
            || !crate::palw_positive_funding_relay_v2::canonical_equal(
                &NativeRowValue::new(NativeRowBody::FundingRelayCustody(custody))?,
                previous,
            )
        {
            return inconsistent();
        }
        // Open's funding precedes custody. BindResult writes funding
        // afterwards, so validate that edge at its own CAS below.
        if matches!(auth.terms.target, RelayTargetV2::InitialAssignment { .. }) {
            reader.validate_initial_assignment_relay_binding(&auth, binding)?;
        }
        return Ok(());
    }
    if custody.binding.is_some() {
        return inconsistent();
    }
    reader.registered_pair(&auth, &custody)?;
    if matches!(auth.terms.target, RelayTargetV2::Continuation { .. }) {
        if custody.purpose == RelayFundingPurposeV2::ProverJoin {
            reader.check_personal_registration(&auth, PersonalEdge::Register)?;
        } else {
            crate::palw_positive_assignment_material_v2::AssignmentRelayOpenV2::check_replayed_predecessor_v2(aux, &auth)
                .map_err(|_| PositiveRowErrorV2::InconsistentLinks)?;
        }
    }
    Ok(())
}

// At the initial C write (and before its removal) Use, Result, the Case
// and the bound relay are present. Reuse the snapshot check with the exact
// account being installed, not a later balance. Earlier contracts without
// retained R rows still use their original funding path.
#[inline(never)]
pub(crate) fn check_replayed_case_funding_v2(aux: &PositiveAuxRowsV2, funds: &FundingRow) -> Result<(), PositiveRowErrorV2> {
    let purpose = RelayFundingPurposeV2::CaseC;
    let funding = funds.original_outpoint;
    let key = NativeRowKey::FundingRelayCustody { funding, purpose }.encode();
    let Some(value) = aux.get(&(KERNEL_AUX_TABLE, key.clone())) else {
        if aux.contains_key(&(KERNEL_AUX_TABLE, NativeRowKey::FundingRelayAuthorization { funding, purpose }.encode())) {
            return inconsistent();
        }
        return Ok(());
    };
    let mut reader = Reader { aux, report: PositiveRestoreReportV2::default() };
    let NativeRowBody::FundingRelayCustody(custody) = reader.decode(&key, value)? else {
        return Err(PositiveRowErrorV2::WrongRowKind);
    };
    let NativeRowBody::FundingRelayAuthorization(auth) =
        reader.required(NativeRowKey::FundingRelayAuthorization { funding, purpose })?
    else {
        return Err(PositiveRowErrorV2::WrongRowKind);
    };
    let Some(binding) = custody.binding else { return inconsistent() };
    if binding.predecessor.is_some() || funds.current_outpoint != Some(funding) || funds.last_settlement.is_some() {
        return inconsistent();
    }
    reader.validate_initial_case_relay_binding(&auth, &custody, binding, Some(funds))
}

enum PersonalEdge<'a> {
    Register,
    Bind(&'a FundingRelayCustodyRowV2, Option<crate::palw_positive_assignment_material_v2::AssignmentRelayOpenV2>),
    Snapshot,
}

// Only a binding consumes an earned balance. A pending proposal can
// precede the service, and a later snapshot can reflect more payments.
// The complete delta separately proves each paid unit and its recipient.
fn check_personal_debit(
    custody: &FundingRelayCustodyRowV2,
    lease: AcceptedMaterial,
    before: u64,
    continued: u64,
    earned: u64,
) -> Result<(), PositiveRowErrorV2> {
    use crate::palw_positive_assignment_funds_v2::assignment_relay_rotation_reservation_v2;
    let Some(binding) = custody.binding else { return inconsistent() };
    if binding.predecessor.is_none()
        || binding.reservation != assignment_relay_rotation_reservation_v2(binding.origin, lease, custody.reservation)
        || continued == 0
        || before.checked_sub(continued).is_none_or(|paid| paid == 0 || paid > earned)
    {
        return inconsistent();
    }
    Ok(())
}

impl Reader<'_> {
    // At this CAS the current J is still the predecessor on both edges.
    // At a later tip the predecessor can instead have been spent by
    // another proposal. Never grant the losing candidate a new cursor.
    #[inline(never)]
    fn check_personal_registration(
        &mut self,
        next: &FundingRelayAuthorizationRowV2,
        edge: PersonalEdge<'_>,
    ) -> Result<(), PositiveRowErrorV2> {
        use crate::palw_positive_assignment_material_v2::AssignmentRelayOpenV2;
        use misaka_palw_positive_contract::assignment::AssignmentRoleV2;
        let assignment = next.terms.assignment;
        let prover = next.terms.payer_bond;
        let NativeRowBody::Assignment(a) = self.required(NativeRowKey::Assignment(assignment))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let NativeRowBody::AssignmentProverFunding(account) =
            self.required(NativeRowKey::AssignmentProverFunding { assignment, prover })?
        else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let NativeRowBody::AssignmentRole(role) =
            self.required(NativeRowKey::AssignmentRole { assignment, role: AssignmentRoleV2::Prover, bond: prover })?
        else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let RelayTargetV2::Continuation { predecessor: funding, .. } = next.terms.target else { return inconsistent() };
        if account.payer_key != next.payer_key || account.current_outpoint == Some(next.terms.funding_outpoint) {
            return inconsistent();
        }
        if account.current_outpoint != Some(funding) {
            if !matches!(edge, PersonalEdge::Snapshot)
                || account.last_settlement.is_none_or(|last| !assignment_tx_precedes_v2(next.origin, last.origin))
            {
                return inconsistent();
            }
            AssignmentRelayOpenV2::check_competing_join_rotation_v2(&a, &role, &account, next)?;
            // Check the old pair when still within its rollback window.
            // Absence after collection confers no authority. Native archive
            // replay must still reopen the original registration prefix.
            return self.check_retained_package(next, funding, None);
        }
        let purpose = RelayFundingPurposeV2::ProverJoin;
        let NativeRowBody::FundingRelayAuthorization(auth) =
            self.required(NativeRowKey::FundingRelayAuthorization { funding, purpose })?
        else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let NativeRowBody::FundingRelayCustody(custody) = self.required(NativeRowKey::FundingRelayCustody { funding, purpose })?
        else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let end = match edge {
            PersonalEdge::Bind(_, Some(open)) if open.material() == a.admission_material => Some(open.refund_before),
            PersonalEdge::Bind(_, Some(_)) => return inconsistent(),
            _ => None,
        };
        AssignmentRelayOpenV2::check_join_rotation_at_cursor_v2(
            &a,
            &role,
            &account,
            &next.terms,
            next.origin,
            next.policy.rollback_margin_daa,
            (&auth, &custody),
            end,
        )?;
        if let PersonalEdge::Bind(bound, _) = edge {
            check_personal_debit(
                bound,
                account.reservation,
                account.remaining()?,
                next.terms.expected_amount,
                account.earned_service_due,
            )?;
        }
        Ok(())
    }

    #[inline(never)]
    fn bound_join(
        &mut self,
        auth: &FundingRelayAuthorizationRowV2,
        row: &FundingRelayCustodyRowV2,
    ) -> Result<AssignmentProverFundingRow, PositiveRowErrorV2> {
        let assignment = auth.terms.assignment;
        let prover = auth.terms.payer_bond;
        let NativeRowBody::Assignment(a) = self.required(NativeRowKey::Assignment(assignment))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let NativeRowBody::AssignmentProverFunding(account) =
            self.required(NativeRowKey::AssignmentProverFunding { assignment, prover })?
        else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        crate::palw_state_v2::check_bound_join_relay_v2(&a, &account, auth, row, None)?;
        Ok(account)
    }

    fn no_other_relay_purpose(&mut self, funding: NativeOutpoint, purpose: RelayFundingPurposeV2) -> Result<(), PositiveRowErrorV2> {
        for other in [RelayFundingPurposeV2::PosterA, RelayFundingPurposeV2::CaseC, RelayFundingPurposeV2::ProverJoin] {
            if other == purpose {
                continue;
            }
            for key in [
                NativeRowKey::FundingRelayAuthorization { funding, purpose: other },
                NativeRowKey::FundingRelayCustody { funding, purpose: other },
            ] {
                add(&mut self.report.reference_reads, 1)?;
                if self.aux.contains_key(&(KERNEL_AUX_TABLE, key.encode())) {
                    return inconsistent();
                }
            }
        }
        Ok(())
    }
    #[inline(never)]
    pub(super) fn validate_funding_relay_authorization_row(
        &mut self,
        row: &FundingRelayAuthorizationRowV2,
    ) -> Result<(), PositiveRowErrorV2> {
        let NativeRowBody::FundingRelayCustody(custody) = self
            .required(NativeRowKey::FundingRelayCustody { funding: row.terms.funding_outpoint, purpose: row.terms.funding_purpose })?
        else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        self.registered_pair(row, &custody)
    }
    fn registered_pair(
        &mut self,
        row: &FundingRelayAuthorizationRowV2,
        custody: &FundingRelayCustodyRowV2,
    ) -> Result<(), PositiveRowErrorV2> {
        crate::palw_positive_funding_relay_v2::verify_restored_funding_relay_v2(row, custody)?;
        if matches!(row.terms.target, RelayTargetV2::Continuation { .. }) {
            crate::palw_positive_assignment_funds_v2::check_rotation_carriers_v2(&row.terms, row.origin)?;
        }
        add(&mut self.report.signature_checks, 2)?;
        self.no_other_relay_purpose(row.terms.funding_outpoint, row.terms.funding_purpose)
    }
    #[inline(never)]
    pub(super) fn validate_funding_relay_custody_row(&mut self, row: &FundingRelayCustodyRowV2) -> Result<(), PositiveRowErrorV2> {
        let NativeRowBody::FundingRelayAuthorization(auth) =
            self.required(NativeRowKey::FundingRelayAuthorization { funding: row.funding_outpoint, purpose: row.purpose })?
        else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        row.check_pair(&auth)?;
        if let Some(binding) = row.binding {
            if !relay_registered_before_funding_v2(auth.origin, binding.origin) {
                return inconsistent();
            }
            match auth.terms.target {
                RelayTargetV2::InitialAssignment { .. } => self.validate_initial_assignment_relay_binding(&auth, binding)?,
                RelayTargetV2::InitialCase { .. } => self.validate_initial_case_relay_binding(&auth, row, binding, None)?,
                RelayTargetV2::Continuation { .. } if row.purpose == RelayFundingPurposeV2::CaseC => {
                    self.validate_case_relay_rotation(&auth, row, binding)?;
                    add(&mut self.report.retained_case_rotations, 1)?;
                }
                RelayTargetV2::Continuation { .. } if row.purpose == RelayFundingPurposeV2::PosterA => {
                    self.validate_assignment_relay_rotation(&auth, row, binding)?;
                    add(&mut self.report.retained_poster_rotations, 1)?;
                }
                RelayTargetV2::InitialProver { .. } | RelayTargetV2::Continuation { .. }
                    if row.purpose == RelayFundingPurposeV2::ProverJoin =>
                {
                    let assignment = auth.terms.assignment;
                    let account = self.bound_join(&auth, row)?;
                    if binding.predecessor.is_some() {
                        self.control_frame(assignment, binding.origin, AssignmentJournalEventKindV2::Settlement)?;
                        self.validate_predecessor(&auth, binding)?;
                        add(&mut self.report.retained_join_rotations, 1)?;
                    } else if let Some(funding) = account.current_outpoint.filter(|p| *p != account.original_outpoint) {
                        // Original custody can survive a rotation for rollback.
                        // It cannot substitute for the current continuation.
                        let NativeRowBody::FundingRelayCustody(current) =
                            self.required(NativeRowKey::FundingRelayCustody { funding, purpose: row.purpose })?
                        else {
                            return Err(PositiveRowErrorV2::WrongRowKind);
                        };
                        if current.binding.is_none_or(|b| {
                            b.original_funding != account.original_outpoint
                                || b.original_contract != account.consent.id()
                                || account.last_settlement.is_none_or(|last| last.origin != b.origin)
                        }) {
                            return inconsistent();
                        }
                    }
                }
                _ => return inconsistent(),
            }
        } else if row.purpose == RelayFundingPurposeV2::ProverJoin && matches!(auth.terms.target, RelayTargetV2::Continuation { .. }) {
            self.check_personal_registration(&auth, PersonalEdge::Snapshot)?;
        }
        self.no_other_relay_purpose(row.funding_outpoint, row.purpose)
    }

    // Walk from the accepted account back to its original coin. Looking
    // up only the proposed Assignment/prover would overlook a pending R
    // for the same coin under a different subject. The forward custody walk
    // authenticates both signatures and the complete binding independently.
    pub(super) fn retained_initial(
        &mut self,
        purpose: RelayFundingPurposeV2,
        funding: NativeOutpoint,
        origin: AcceptedOrigin,
        contract: Digest,
    ) -> Result<(), PositiveRowErrorV2> {
        let key = NativeRowKey::FundingRelayCustody { funding, purpose }.encode();
        add(&mut self.report.reference_reads, 1)?;
        let aux = self.aux;
        let Some(bytes) = aux.get(&(KERNEL_AUX_TABLE, key.clone())) else {
            // Older contracts and collected originals can lack a pair.
            // This check never grants spending authority from its absence.
            return Ok(());
        };
        let NativeRowBody::FundingRelayCustody(row) = self.decode(&key, bytes)? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let Some(bound) = row.binding else { return inconsistent() };
        if bound.predecessor.is_some()
            || bound.original_funding != funding
            || bound.original_contract != contract
            || bound.origin != origin
        {
            return inconsistent();
        }
        Ok(())
    }

    fn validate_initial_assignment_relay_binding(
        &mut self,
        auth: &FundingRelayAuthorizationRowV2,
        binding: FundingRelayBindingV2,
    ) -> Result<(), PositiveRowErrorV2> {
        let id = auth.terms.assignment;
        let NativeRowBody::Assignment(assignment) = self.required(NativeRowKey::Assignment(id))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let NativeRowBody::AssignmentFunding(account) = self.required(NativeRowKey::AssignmentFunding(id))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        check_initial_assignment_relay_target_v2(
            &auth.terms,
            &assignment.bundle,
            account.original_outpoint,
            account.initial_locked,
            binding.origin.accepted_daa,
        )?;
        // Original F and its initial amount remain stable across partial and
        // terminal settlement. Its live cursor is validated by its own owner.
        if assignment.origin != binding.origin
            || account.funding_origin != binding.origin
            || account.payer_key != auth.payer_key
            || binding.reservation != assignment.reservation
            || binding.reservation != account.reservation
            || auth
                .terms
                .custody_until_daa
                .checked_sub(auth.policy.rollback_margin_daa)
                .is_none_or(|service_cutoff| service_cutoff < assignment.bundle.terms.reserve_until_daa)
        {
            return inconsistent();
        }
        if let Some(funding) = account.current_outpoint.filter(|p| *p != account.original_outpoint) {
            let NativeRowBody::FundingRelayCustody(current) =
                self.required(NativeRowKey::FundingRelayCustody { funding, purpose: RelayFundingPurposeV2::PosterA })?
            else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            if current.binding.is_none_or(|b| {
                b.original_funding != account.original_outpoint
                    || b.original_contract != assignment.bundle.id()
                    || account.last_settlement.is_none_or(|m| m.origin != b.origin)
            }) {
                return inconsistent();
            }
        }
        Ok(())
    }
    fn validate_initial_case_relay_binding(
        &mut self,
        auth: &FundingRelayAuthorizationRowV2,
        custody: &FundingRelayCustodyRowV2,
        binding: FundingRelayBindingV2,
        installing: Option<&FundingRow>,
    ) -> Result<(), PositiveRowErrorV2> {
        let id = auth.terms.assignment;
        let NativeRowBody::AssignmentUse(used) = self.required(NativeRowKey::AssignmentUse(id))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let NativeRowBody::Assignment(assignment) = self.required(NativeRowKey::Assignment(id))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let result = self.result(used.result)?;
        let case = self.case(used.case)?;
        let retained;
        let account = match installing {
            Some(funds) => funds,
            None => {
                retained = self.funding(used.case)?;
                &retained
            }
        };
        if account.consent.case != used.case || result.result.case_id() != used.case {
            return inconsistent();
        }
        check_bound_initial_case_relay_v2(auth, &assignment, result.result.id(), account)?;
        // Preserve the original source of funds after any cursor changes.
        // AssignmentUse is validated separately against its Case and journal.
        if used.origin != binding.origin
            || result.origin != binding.origin
            || account.funding_origin != binding.origin
            || account.payer_key != auth.payer_key
            || account.consent.scope != result.funding_scope
            || binding.original_contract != account.consent.id().0
            || binding.reservation != case.reservation
            || !crate::palw_positive_assignment_funds_v2::relay_covers_refund_v2(
                custody.covered_until_daa(auth),
                auth.policy.rollback_margin_daa,
                assignment.source_consent.budget.retention_until,
                None,
            )
        {
            return inconsistent();
        }
        // The initial package can remain during rollback after rotation. It
        // cannot stand in for custody of the Case's current live output.
        if let Some(current) = account.current_outpoint.filter(|point| *point != account.original_outpoint) {
            let NativeRowBody::FundingRelayCustody(current_custody) =
                self.required(NativeRowKey::FundingRelayCustody { funding: current, purpose: RelayFundingPurposeV2::CaseC })?
            else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            if current_custody.binding.is_none_or(|current_binding| {
                current_binding.original_funding != account.original_outpoint
                    || current_binding.original_contract != account.consent.id().0
                    || account.last_settlement.is_none_or(|last| current_binding.origin != last.origin)
            }) {
                return inconsistent();
            }
        }
        Ok(())
    }

    fn validate_assignment_relay_rotation(
        &mut self,
        auth: &FundingRelayAuthorizationRowV2,
        custody: &FundingRelayCustodyRowV2,
        binding: FundingRelayBindingV2,
    ) -> Result<(), PositiveRowErrorV2> {
        let terms = &auth.terms;
        let NativeRowBody::Assignment(a) = self.required(NativeRowKey::Assignment(terms.assignment))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let NativeRowBody::AssignmentFunding(account) = self.required(NativeRowKey::AssignmentFunding(terms.assignment))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let contract = &a.bundle.terms;
        let Some(last) = account.last_settlement else {
            return inconsistent();
        };
        if terms.contract_network != contract.network
            || terms.contract_ruleset != contract.ruleset
            || terms.contract_anchor != contract.branch_anchor
            || terms.payer_bond != contract.poster
            || terms.payer != contract.payer
            || terms.refund_payload != contract.refund_payload
            || auth.payer_key != account.payer_key
            || binding.original_funding != account.original_outpoint
            || binding.original_contract != a.bundle.id()
            || !relay_origin_precedes_v2(account.funding_origin, auth.origin)
            || (binding.origin != last.origin && !relay_origin_precedes_v2(binding.origin, last.origin))
            || binding.reservation
                != crate::palw_positive_assignment_funds_v2::assignment_relay_rotation_reservation_v2(
                    binding.origin,
                    a.reservation,
                    custody.reservation,
                )
            || terms.expected_amount >= account.initial_locked
            || custody
                .covered_until_daa(auth)
                .checked_sub(auth.policy.rollback_margin_daa)
                .is_none_or(|end| end < contract.reserve_until_daa)
            || (account.current_outpoint == Some(custody.funding_outpoint)) != (binding.origin == last.origin)
            || (binding.origin == last.origin && terms.expected_amount != account.remaining()?)
        {
            return inconsistent();
        }
        self.control_frame(terms.assignment, binding.origin, AssignmentJournalEventKindV2::Settlement)?;
        self.validate_predecessor(auth, binding)
    }

    fn validate_predecessor(
        &mut self,
        auth: &FundingRelayAuthorizationRowV2,
        binding: FundingRelayBindingV2,
    ) -> Result<(), PositiveRowErrorV2> {
        let Some(previous) = binding.predecessor else {
            return inconsistent();
        };
        self.check_retained_package(auth, previous, Some(binding))
    }

    fn check_retained_package(
        &mut self,
        auth: &FundingRelayAuthorizationRowV2,
        previous: NativeOutpoint,
        binding: Option<FundingRelayBindingV2>,
    ) -> Result<(), PositiveRowErrorV2> {
        let terms = &auth.terms;
        let purpose = terms.funding_purpose;
        // A rollback package may have aged out. While present it must be
        // bound to the very same contract and precede the registration.
        let key = NativeRowKey::FundingRelayCustody { funding: previous, purpose }.encode();
        let aux = self.aux;
        add(&mut self.report.reference_reads, 1)?;
        if let Some(bytes) = aux.get(&(KERNEL_AUX_TABLE, key.clone())) {
            let NativeRowBody::FundingRelayCustody(old) = self.decode(&key, bytes)? else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            let NativeRowBody::FundingRelayAuthorization(authorization) =
                self.required(NativeRowKey::FundingRelayAuthorization { funding: previous, purpose })?
            else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            let Some(bound) = old.binding else {
                return inconsistent();
            };
            crate::palw_positive_assignment_funds_v2::check_predecessor_package_v2(
                terms,
                &authorization,
                &old,
                &auth.payer_key,
                bound.origin,
                authorization.terms.expected_amount,
            )?;
            if let Some(binding) = binding {
                check_retained_predecessor(&bound, authorization.terms.expected_amount, &binding, terms.expected_amount, auth.origin)?;
            } else {
                crate::palw_positive_assignment_funds_v2::check_rotation_registration(terms, bound.origin, auth.origin)?;
            }
        }
        Ok(())
    }

    fn validate_case_relay_rotation(
        &mut self,
        auth: &FundingRelayAuthorizationRowV2,
        custody: &FundingRelayCustodyRowV2,
        binding: FundingRelayBindingV2,
    ) -> Result<(), PositiveRowErrorV2> {
        let terms = &auth.terms;
        let NativeRowBody::Assignment(assignment) = self.required(NativeRowKey::Assignment(terms.assignment))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let AssignmentStatusV2::Consumed { case, result } = assignment.status else {
            return inconsistent();
        };
        let contract = &assignment.bundle.terms;
        if terms.contract_network != contract.network
            || terms.contract_ruleset != contract.ruleset
            || terms.contract_anchor != contract.branch_anchor
            || terms.payer_bond != contract.poster
            || terms.payer != assignment.bundle.future_case.payer
            || terms.refund_payload != assignment.bundle.future_case.refund_payload
        {
            return inconsistent();
        }
        let NativeRowBody::AssignmentUse(used) = self.required(NativeRowKey::AssignmentUse(terms.assignment))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let NativeRowBody::Funding(account) = self.required(NativeRowKey::Funding(case))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let case_row = self.case(case)?;
        let Some(last) = account.last_settlement else {
            return inconsistent();
        };
        if used.case != case
            || used.result != result
            || case_row.result != result
            || used.origin != account.funding_origin
            || terms.payer != account.consent.payer
            || terms.refund_payload != account.consent.refund_payload
            || auth.payer_key != account.payer_key
            || binding.original_funding != account.original_outpoint
            || binding.original_contract != account.consent.id().0
            || !relay_origin_precedes_v2(account.funding_origin, auth.origin)
            || (binding.origin != last.origin && !relay_origin_precedes_v2(binding.origin, last.origin))
            || binding.reservation != case_relay_rotation_reservation_v2(binding.origin, case_row.reservation, custody.reservation)
            || !crate::palw_positive_assignment_funds_v2::relay_covers_refund_v2(
                custody.covered_until_daa(auth),
                auth.policy.rollback_margin_daa,
                assignment.source_consent.budget.retention_until,
                None,
            )
            || terms.expected_amount >= account.initial_locked
        {
            return inconsistent();
        }
        self.validate_predecessor(auth, binding)?;
        check_case_relay_rotation_cursor(&account, custody.funding_outpoint, terms.expected_amount, binding.origin, last.origin)
    }
}

// The actual predecessor remains in the payment history even after its own
// rollback package has expired. Recheck the registration against that origin.
pub(super) fn bound_at(
    binding: FundingRelayBindingV2,
    previous: NativeOutpoint,
    event: AcceptedOrigin,
    expected: u64,
    remaining: u64,
) -> bool {
    binding.predecessor == Some(previous) && binding.origin == event && expected == remaining && remaining != 0
}

#[inline(never)]
pub(super) fn retained_rotation(
    reader: &mut Reader<'_>,
    assignment: AssignmentId,
    output: NativeOutpoint,
    predecessor: (NativeOutpoint, AcceptedOrigin),
    event: AcceptedOrigin,
    remaining: u64,
    source: (RelayFundingPurposeV2, NativeOutpoint),
) -> Result<bool, PositiveRowErrorV2> {
    let (purpose, original) = source;
    let (previous, funded) = predecessor;
    let key = NativeRowKey::FundingRelayCustody { funding: output, purpose }.encode();
    add(&mut reader.report.reference_reads, 1)?;
    let aux = reader.aux;
    let Some(bytes) = aux.get(&(KERNEL_AUX_TABLE, key.clone())) else {
        // A historical package may have aged out. Missing rows do not
        // authorize a new payment or prove that custody was provided.
        return Ok(false);
    };
    let NativeRowBody::FundingRelayCustody(custody) = reader.decode(&key, bytes)? else {
        return Err(PositiveRowErrorV2::WrongRowKind);
    };
    // A competing R2 names another output. A retained package for
    // this exact accepted continuation must have left the pending set,
    // even when a later debit has already closed the account.
    let Some(binding) = custody.binding else { return inconsistent() };
    let NativeRowBody::FundingRelayAuthorization(auth) =
        reader.required(NativeRowKey::FundingRelayAuthorization { funding: output, purpose })?
    else {
        return Err(PositiveRowErrorV2::WrongRowKind);
    };
    if binding.original_funding != original
        || auth.terms.assignment != assignment
        || !assignment_tx_precedes_v2(funded, auth.origin)
        || !relay_registered_before_funding_v2(auth.origin, event)
        || auth.origin.accepted_daa >= auth.terms.register_before_daa
        || event.accepted_daa >= auth.terms.funding_admission_before_daa
        || !bound_at(binding, previous, event, auth.terms.expected_amount, remaining)
    {
        return inconsistent();
    }
    match purpose {
        RelayFundingPurposeV2::PosterA => add(&mut reader.report.matched_poster_rotations, 1),
        RelayFundingPurposeV2::CaseC => add(&mut reader.report.matched_case_rotations, 1),
        RelayFundingPurposeV2::ProverJoin => add(&mut reader.report.matched_join_rotations, 1),
    }?;
    Ok(true)
}

fn check_retained_predecessor(
    previous: &FundingRelayBindingV2,
    previous_amount: u64,
    next: &FundingRelayBindingV2,
    amount: u64,
    registration: AcceptedOrigin,
) -> Result<(), PositiveRowErrorV2> {
    if previous.original_contract != next.original_contract
        || previous.original_funding != next.original_funding
        || amount >= previous_amount
        || !assignment_tx_precedes_v2(previous.origin, registration)
        || !relay_registered_before_funding_v2(registration, next.origin)
    {
        return inconsistent();
    }
    Ok(())
}

/// The current relay must describe the present balance. The separate
/// receipt walk checks each retained successor at its own spend position.
fn check_case_relay_rotation_cursor(
    account: &FundingRow,
    output: NativeOutpoint,
    amount: u64,
    binding: AcceptedOrigin,
    last: AcceptedOrigin,
) -> Result<(), PositiveRowErrorV2> {
    if account.current_outpoint == Some(output) {
        let remaining = crate::palw_positive_assignment_funds_v2::case_cursor_value_v2(account)?;
        if binding != last || amount != remaining {
            return inconsistent();
        }
    } else if binding == last {
        return inconsistent();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_rows_v2::tests::signed_bundle;

    #[test]
    fn personal_binding_debits_only_earned_fees_and_keeps_both_reservations() {
        use crate::palw_positive_assignment_funds_v2::assignment_relay_rotation_reservation_v2;
        use crate::palw_positive_rows_v2::tests::{d, origin};
        let lease = AcceptedMaterial { origin: origin(), digest: d(1) };
        let pending = AcceptedMaterial { origin: origin(), digest: d(2) };
        let at = AcceptedOrigin {
            accepting_block: NativeHash64([15; 64]),
            carrier_transaction: NativeHash64([16; 64]),
            accepted_blue_score: origin().accepted_blue_score + 1,
            event_ordinal: 0,
            ..origin()
        };
        let previous = NativeOutpoint { transaction: NativeHash64([12; 64]), index: 0 };
        let binding = FundingRelayBindingV2 {
            origin: at,
            original_funding: previous,
            predecessor: Some(previous),
            original_contract: d(3),
            reservation: assignment_relay_rotation_reservation_v2(at, lease, pending),
        };
        let mut custody = FundingRelayCustodyRowV2 {
            funding_outpoint: NativeOutpoint { transaction: at.carrier_transaction, index: 1 },
            purpose: RelayFundingPurposeV2::ProverJoin,
            terms: d(4),
            relay_signature: [1; SIGNATURE_BYTES],
            material: pending,
            reservation: pending,
            retention_until_daa: 100,
            binding: Some(binding),
        };
        for left in [19, 18] {
            check_personal_debit(&custody, lease, 20, left, 2).unwrap();
        }
        for (left, earned) in [(0, 20), (17, 2), (18, 1), (19, 0), (20, 2), (21, 2), (u64::MAX, 2)] {
            assert!(check_personal_debit(&custody, lease, 20, left, earned).is_err());
        }
        assert!(check_personal_debit(&custody, pending, 20, 18, 2).is_err());
        custody.reservation = lease;
        assert!(check_personal_debit(&custody, lease, 20, 18, 2).is_err());
        custody.reservation = pending;
        custody.binding = Some(FundingRelayBindingV2 { predecessor: None, ..binding });
        assert!(check_personal_debit(&custody, lease, 20, 18, 2).is_err());
        custody.binding = None;
        assert!(check_personal_debit(&custody, lease, 20, 18, 2).is_err());
    }

    // Isolate the grouped debit reader. Pair signatures are checked in
    // the separate registration walk, even for unconsumed candidates.
    #[test]
    fn every_retained_initial_registration_must_bind_the_exact_installed_coin_and_contract() {
        use crate::palw_positive_rows_v2::tests::{d, origin};
        use RelayFundingPurposeV2::*;
        let material = AcceptedMaterial { origin: origin(), digest: d(24) };
        let at = AcceptedOrigin {
            accepting_block: NativeHash64([15; 64]),
            carrier_transaction: NativeHash64([16; 64]),
            accepted_blue_score: origin().accepted_blue_score + 1,
            event_ordinal: 0,
            ..origin()
        };
        let funding = NativeOutpoint { transaction: at.carrier_transaction, index: 0 };
        let other = NativeOutpoint { index: 1, ..funding };
        let bound = FundingRelayBindingV2 {
            origin: at,
            original_funding: funding,
            predecessor: None,
            original_contract: d(52),
            reservation: AcceptedMaterial { origin: at, digest: d(25) },
        };
        for purpose in [PosterA, CaseC, ProverJoin] {
            let check = |binding, coin, position, contract| {
                let custody = FundingRelayCustodyRowV2 {
                    funding_outpoint: funding,
                    purpose,
                    terms: d(54),
                    relay_signature: [1; SIGNATURE_BYTES],
                    material,
                    reservation: material,
                    retention_until_daa: 100,
                    binding,
                };
                let row = NativeRowValue::new(NativeRowBody::FundingRelayCustody(custody)).unwrap();
                let key = (KERNEL_AUX_TABLE, row.body.key().encode());
                let aux = PositiveAuxRowsV2::from([(key, row.encode().unwrap())]);
                let mut reader = Reader { aux: &aux, report: PositiveRestoreReportV2::default() };
                let result = reader.retained_initial(purpose, coin, position, contract);
                assert_eq!(reader.report.reference_reads, 1);
                result
            };
            check(None, other, at, d(52)).unwrap();
            check(Some(bound), funding, at, d(52)).unwrap();
            assert!(check(None, funding, at, d(52)).is_err());
            assert!(check(Some(bound), funding, origin(), d(52)).is_err());
            assert!(check(Some(bound), funding, at, d(53)).is_err());
            let rotated = FundingRelayBindingV2 { predecessor: Some(other), ..bound };
            assert!(check(Some(rotated), funding, at, d(52)).is_err());
        }
    }

    #[test]
    fn an_exact_paid_output_cannot_be_pending_even_after_another_rotation() {
        use crate::palw_positive_rows_v2::tests::{d, origin};
        use RelayFundingPurposeV2::*;
        let previous = NativeOutpoint { transaction: NativeHash64([12; 64]), index: 0 };
        let material = AcceptedMaterial { origin: origin(), digest: d(24) };
        let at = AcceptedOrigin {
            accepting_block: NativeHash64([15; 64]),
            carrier_transaction: NativeHash64([16; 64]),
            accepted_blue_score: origin().accepted_blue_score + 1,
            event_ordinal: 0,
            ..origin()
        };
        let output = NativeOutpoint { transaction: at.carrier_transaction, index: 1 };
        for purpose in [PosterA, CaseC, ProverJoin] {
            let custody = FundingRelayCustodyRowV2 {
                funding_outpoint: output,
                purpose,
                terms: d(54),
                relay_signature: [1; SIGNATURE_BYTES],
                material,
                reservation: material,
                retention_until_daa: 100,
                binding: None,
            };
            let row = NativeRowValue::new(NativeRowBody::FundingRelayCustody(custody)).unwrap();
            let key = (KERNEL_AUX_TABLE, row.body.key().encode());
            let aux = PositiveAuxRowsV2::from([(key, row.encode().unwrap())]);
            let mut reader = Reader { aux: &aux, report: PositiveRestoreReportV2::default() };
            let mut check =
                |point| retained_rotation(&mut reader, AssignmentId(d(33)), point, (previous, origin()), at, 18, (purpose, previous));
            assert!(!check(NativeOutpoint { index: 2, ..output }).unwrap());
            assert!(matches!(check(output), Err(PositiveRowErrorV2::InconsistentLinks)));
        }
    }

    #[test]
    fn retained_case_predecessor_rejects_another_contract_later_origin_or_refilled_coin() {
        let (_, _, _, account, _, _) = signed_bundle();
        let origin = account.funding_origin;
        let old = FundingRelayBindingV2 {
            origin,
            original_funding: account.original_outpoint,
            predecessor: None,
            original_contract: account.consent.id().0,
            reservation: AcceptedMaterial { origin, digest: Digest([1; 64]) },
        };
        let registration = AcceptedOrigin {
            accepted_tx_ordinal: origin.accepted_tx_ordinal + 1,
            carrier_transaction: NativeHash64([80; 64]),
            ..origin
        };
        let next = FundingRelayBindingV2 {
            origin: AcceptedOrigin {
                accepting_block: NativeHash64([81; 64]),
                carrier_transaction: NativeHash64([82; 64]),
                accepted_blue_score: origin.accepted_blue_score + 1,
                ..origin
            },
            predecessor: Some(account.original_outpoint),
            ..old
        };
        assert!(check_retained_predecessor(&old, 10, &next, 9, registration).is_ok());
        let reused = AcceptedOrigin { carrier_transaction: origin.carrier_transaction, ..registration };
        assert!(check_retained_predecessor(&old, 10, &next, 9, reused).is_err());
        let same_block = FundingRelayBindingV2 {
            origin: AcceptedOrigin {
                carrier_transaction: next.origin.carrier_transaction,
                accepted_tx_ordinal: registration.accepted_tx_ordinal + 1,
                ..registration
            },
            ..next
        };
        assert!(check_retained_predecessor(&old, 10, &same_block, 9, registration).is_err());
        assert!(check_retained_predecessor(&old, 10, &next, 10, registration).is_err());
        assert!(check_retained_predecessor(&old, 10, &next, 11, registration).is_err());
        assert!(check_retained_predecessor(&old, 10, &next, 9, origin).is_err());
        assert!(check_retained_predecessor(&old, 10, &next, 9, next.origin).is_err());
        let mut changed = old;
        changed.original_contract.0[0] ^= 1;
        assert!(check_retained_predecessor(&changed, 10, &next, 9, registration).is_err());
    }

    #[test]
    fn case_relay_restore_matches_the_current_coin_amount_and_last_event() {
        let (_, _, _, mut account, _, _) = signed_bundle();
        let output = NativeOutpoint { transaction: NativeHash64([80; 64]), index: 2 };
        let origin = AcceptedOrigin { carrier_transaction: output.transaction, ..account.funding_origin };
        account.current_outpoint = Some(output);
        account.fee.paid += 1;
        account.fee.remaining -= 1;
        let amount = account.initial_locked - 1;
        assert_eq!(check_case_relay_rotation_cursor(&account, output, amount, origin, origin), Ok(()));
        assert_eq!(
            check_case_relay_rotation_cursor(&account, output, amount + 1, origin, origin),
            Err(PositiveRowErrorV2::InconsistentLinks)
        );
        assert_eq!(
            check_case_relay_rotation_cursor(&account, account.original_outpoint, amount, origin, origin),
            Err(PositiveRowErrorV2::InconsistentLinks)
        );
        let later = AcceptedOrigin { accepted_tx_ordinal: origin.accepted_tx_ordinal + 1, ..origin };
        assert_eq!(
            check_case_relay_rotation_cursor(&account, output, amount, origin, later),
            Err(PositiveRowErrorV2::InconsistentLinks)
        );
        assert_eq!(check_case_relay_rotation_cursor(&account, account.original_outpoint, amount + 1, origin, later), Ok(()));
    }
}
