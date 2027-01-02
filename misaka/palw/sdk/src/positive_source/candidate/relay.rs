//! R2 planning needs the original selected journal and the retained pair.
//! An op227 observation by itself cannot establish custody or role authority.
mod execution;
mod poster;
pub use poster::{
    AssignmentJoinFull, AssignmentJoinObservation, AssignmentRefundDraft, AssignmentRefundFees, observed_assignment_join,
    plan_assignment_refund,
};
mod registration;
mod sponsor;
pub use execution::{
    CasePaymentFees, check_selected_batch_payment, check_selected_case_payment, check_selected_scoped_case_payment,
    check_selected_scoped_case_payment_with_fee, check_selected_scoped_case_payment_with_fees,
};
pub use misaka_palw_positive_contract::assignment::funding_relay::FUNDING_RELAY_REGISTER_CONTEXT_V2;
pub use registration::{
    AssignmentRefundReceipt, AssignmentRefundSpend, AssignmentRegistrationPlan, CaseRelayRegistration, SavedAssignmentRegistration,
    plan_assignment_registration, resume_assignment_refund, selected_assignment_refund_receipt,
};

use super::*;
use kaspa_consensus_core::{
    config::params::AssignmentFundingRelayProfileV2,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_positive_assignment_funds_v2::{
        check_case_relay_continuation_account_v2, check_predecessor_package_v2, native_assignment_outpoint_v2,
    },
    palw_positive_assignment_material_v2::AssignmentAdmissionMaterialViewV2,
    palw_positive_court_v2::coordinator::assignment_body::{
        AssignmentBodyLimitsV2, PositiveAssignmentNativeOperationV2, decode_assignment_body_v2,
    },
    palw_positive_funding_relay_v2::{check_case_relay_minimum_replay_v2, funding_relay_carrier_matches_v2},
    palw_positive_relay_signature_v2::FundingRelaySignatureTemplateV2,
};
use misaka_palw_positive_contract::{
    CONTRACT_REVISION, CONTRACT_VERSION,
    assignment::{
        funding_relay::{
            FUNDING_RELAY_OPERATION_V2, FundingRelayRegistrationBodyV2, FundingRelayTermsV2, RelayFundingPurposeV2, RelayTargetV2,
        },
        funding_relay_policy::FundingRelayMoneyQuoteV2,
        funding_relay_rows::{
            FundingRelayAuthorizationRowV2 as Authorization, FundingRelayCarrierFeesV2 as Fees, FundingRelayCustodyRowV2 as Custody,
        },
        journal::AssignmentJournalRecordViewV2,
        rows::{AssignmentJournalFrameRow, AssignmentRow},
    },
    identity::{PUBKEY_BYTES, SIGNATURE_BYTES},
    rows::{CaseRow, FundingRow, NativeHash64, NativeOutpoint},
};

// A provisional funding output remains reserved through the end of the
// accepting block. Only check sponsor outpoints actually created earlier
// in that acceptance. The immediate child commits new A/C/J cursors and
// unsettled escrow successors; ordinary change has no such reservation.
// A later tip could already have retired these locks.
pub(super) async fn check_same_block_sponsors(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    slot: &Position,
    created: &overlap::Created,
) -> io::Result<()> {
    let after = Box::pin(registration::after_settlement(client, params, slot.accepting_block, slot.accepted_daa)).await?;
    created.check_service_changes(&after.state, slot)?;
    let points = &created.points;
    sponsor::reservations::services(params, &after.state, slot.accepted_daa, points.iter().copied())?;
    after.state.require_free_assignment_points_v2(points.iter().copied()).map_err(|_| held())
}

/// Borrow the caller's selected archive. Never infer an original relay
/// profile from present-day rules, or a number of spends from paid units.
pub struct CaseRelayArchive<'a> {
    pub assignment: &'a AssignmentRow,
    pub case: &'a CaseRow,
    pub funding: &'a FundingRow,
    pub open_frame: &'a AssignmentJournalFrameRow,
    pub open_record: &'a AssignmentJournalRecordViewV2<'a>,
    pub bound_authorization: &'a Authorization,
    pub bound_custody: &'a Custody,
    pub bound_fees: Fees,
    /// Original C deposit, followed by each already accepted partial op12
    /// in order. The last transaction creates the current outpoint.
    pub deposit: &'a Transaction,
    pub prior_spends: &'a [Transaction],
}

/// Use a concrete registration clock, then reprice at actual acceptance.
/// All three limits and the fee cap belong to the proposed consent.
#[derive(Clone, Copy, Debug)]
pub struct CaseRelayWindow {
    pub registration_daa: u64,
    pub register_before_daa: u64,
    pub funding_admission_before_daa: u64,
    pub custody_until_daa: u64,
    pub max_metadata_fee: u64,
}

impl CaseRelayWindow {
    fn check_fresh(&self, now: u64) -> io::Result<()> {
        if self.registration_daa < now || self.registration_daa >= self.register_before_daa {
            return Err(held());
        }
        Ok(())
    }
}

fn check_registered_at(at: u64, now: u64, before: u64, funding_before: u64) -> io::Result<()> {
    if at > now || at >= before || now >= funding_before {
        return Err(held());
    }
    Ok(())
}

/// No grant to spend. Changing the fee coin or change output requires
/// recreating both signing requests from the resulting op12 ID.
pub struct CaseRelayPlan {
    spend: Transaction,
    storage: u64,
    terms: FundingRelayTermsV2,
    quote: FundingRelayMoneyQuoteV2,
    key: [u8; PUBKEY_BYTES],
    candidate: PaymentCandidate,
    debit_entry: UtxoEntry,
    fee_entry: UtxoEntry,
    external_fee: u64,
}

fn point(tx: &Transaction, index: u32) -> NativeOutpoint {
    NativeOutpoint { transaction: NativeHash64(tx.id().as_bytes()), index }
}

fn continuation(
    spend: &Transaction,
    original_funding: NativeOutpoint,
    predecessor: NativeOutpoint,
    original_contract: misaka_palw_positive_contract::identity::Digest,
    amount: u64,
) -> io::Result<(NativeOutpoint, RelayTargetV2)> {
    continuation_at(spend, original_funding, predecessor, original_contract, amount, 1)
}

fn continuation_at(
    spend: &Transaction,
    original_funding: NativeOutpoint,
    predecessor: NativeOutpoint,
    original_contract: misaka_palw_positive_contract::identity::Digest,
    amount: u64,
    index: u32,
) -> io::Result<(NativeOutpoint, RelayTargetV2)> {
    let next = point(spend, index);
    if amount == 0
        || !spend.id_is_current()
        || spend.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
        || spend.inputs.first().map(|i| i.previous_outpoint) != Some(native_assignment_outpoint_v2(predecessor))
        || spend.outputs.get(index as usize).map(|o| o.value) != Some(amount)
        || [original_funding.transaction, predecessor.transaction].contains(&next.transaction)
        || (original_funding.transaction == predecessor.transaction && original_funding != predecessor)
    {
        return Err(held());
    }
    Ok((next, RelayTargetV2::Continuation { original_funding, predecessor, parent_spend: next.transaction, original_contract }))
}

// One registration recipe for both owner-funded partial spends.
// Never transfer the previous package between funding purposes.
fn successor_terms(
    params: &Params,
    previous: &Authorization,
    window: CaseRelayWindow,
    purpose: RelayFundingPurposeV2,
    next: NativeOutpoint,
    target: RelayTargetV2,
    amount: u64,
) -> io::Result<FundingRelayTermsV2> {
    if previous.terms.funding_purpose != purpose {
        return Err(held());
    }
    let at = window.registration_daa;
    let fence = params.palw_positive_funding_relay_v2_at(at).ok_or_else(held)?;
    let scope = params.palw_positive_funding_relay_rule_scope_v2_at(at).ok_or_else(held)?;
    let terms = FundingRelayTermsV2 {
        funding_purpose: purpose,
        target,
        funding_outpoint: next,
        expected_amount: amount,
        relay_ruleset: scope.ruleset(),
        relay_policy: scope.policy(),
        register_before_daa: window.register_before_daa,
        funding_admission_before_daa: window.funding_admission_before_daa,
        custody_until_daa: window.custody_until_daa,
        max_metadata_fee: window.max_metadata_fee,
        metadata_fee_schedule: fence.fees.id(),
        physical_custody_profile: fence.physical.id(),
        ..previous.terms
    };
    Ok(terms)
}

fn signature_template(t: &FundingRelayTermsV2, key: &[u8; PUBKEY_BYTES]) -> io::Result<FundingRelaySignatureTemplateV2> {
    if t.refund_payload.0 != kaspa_hashes::blake2b_512_address_payload(key).as_bytes() {
        return Err(held());
    }
    FundingRelaySignatureTemplateV2::new(t.assignment, native_assignment_outpoint_v2(t.funding_outpoint), t.expected_amount, *key)
        .map_err(|_| held())
}

fn signed_registration_payload(
    terms: FundingRelayTermsV2,
    key: &[u8; PUBKEY_BYTES],
    purpose_signature: [u8; SIGNATURE_BYTES],
    relay_signature: [u8; SIGNATURE_BYTES],
) -> io::Result<Vec<u8>> {
    let body = FundingRelayRegistrationBodyV2 {
        version: CONTRACT_VERSION,
        revision: CONTRACT_REVISION,
        operation: FUNDING_RELAY_OPERATION_V2,
        terms,
        purpose_signature,
        relay_signature,
    };
    check_signatures(&body, key)?;
    let mut payload = vec![1, 0, 176];
    borsh::to_writer(&mut payload, &body)?;
    Ok(payload)
}

fn check_signatures(body: &FundingRelayRegistrationBodyV2, key: &[u8; PUBKEY_BYTES]) -> io::Result<()> {
    body.terms.authenticate_purpose(key, &body.purpose_signature).map_err(|_| held())?;
    signature_template(&body.terms, key)?.verify(&body.relay_signature).map_err(|_| held())
}

fn check_cutoff(custody: u64, margin: u64, refund_at: u64, refund_before: u64) -> io::Result<()> {
    if refund_before <= refund_at || custody.checked_sub(margin).is_none_or(|cutoff| cutoff < refund_before) {
        return Err(held());
    }
    Ok(())
}

// A price breakdown with the right grand total can still swap surplus
// for capital. Check the literal C legs independently, including while
// reopening an earlier receipt after further partial payments.
fn check_legs(s: &Selected, f: &FundingRow) -> io::Result<()> {
    let basis = s.basis.as_ref().ok_or_else(held)?;
    if s.schedule.as_bytes() != f.basis.schedule.0
        || f.initial_locked != basis.original_locked
        || f.surplus.remaining != basis.surplus
        || f.surplus.remaining != f.surplus.initial
        || f.capital.remaining != s.close.retained_capital
        || f.capital.remaining != f.capital.initial
        || s.paid.checked_add(s.fee_remaining) != Some(f.fee.initial)
        || f.fee.burned != 0
        || f.fee.refunded != 0
    {
        return Err(held());
    }
    Ok(())
}

// Historical op12 can batch several receipts and return
// ordinary change to multiple owners. Only the first input funds C.
fn case_tail(tx: &Transaction, cursor: NativeOutpoint, payees: usize) -> io::Result<&TransactionOutput> {
    let (debit, others) = tx.inputs.split_first().ok_or_else(held)?;
    let (next, change) = tx.outputs.get(payees..).and_then(|outputs| outputs.split_first()).ok_or_else(held)?;
    if payees == 0
        || debit.previous_outpoint != native_assignment_outpoint_v2(cursor)
        || others.iter().any(|i| i.previous_outpoint == debit.previous_outpoint)
        || (!change.is_empty() && others.is_empty())
        || change.iter().any(|o| o.value == 0)
        || next.value == 0
    {
        return Err(held());
    }
    Ok(next)
}

impl CaseRelayArchive<'_> {
    fn current(&self, s: &Selected, limits: AssignmentBodyLimitsV2, max: u32) -> io::Result<&Transaction> {
        let f = self.funding;
        if self.prior_spends.len() >= max as usize
            || self.deposit.is_coinbase()
            || !self.deposit.id_is_current()
            || point(self.deposit, f.original_outpoint.index) != f.original_outpoint
        {
            return Err(held());
        }
        let initial = self.deposit.outputs.get(f.original_outpoint.index as usize).ok_or_else(held)?;
        if initial.value != f.initial_locked
            || p2pkh_mldsa87_payload(&initial.script_public_key).map(|p| p.as_bytes()) != Some(f.consent.refund_payload.0)
        {
            return Err(held());
        }
        let mut cursor = f.original_outpoint;
        let mut predecessor = None;
        let mut balance = initial.value;
        let mut units = 0u64;
        for tx in self.prior_spends {
            if !tx.id_is_current()
                || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
                || tx.payload.get(..8) != Some(&[1, 0, 176, 2, 0, 1, 0, 12])
            {
                return Err(held());
            }
            let body = decode_assignment_body_v2(&tx.payload[3..], limits).map_err(|_| held())?;
            let PositiveAssignmentNativeOperationV2::SettleAssignment { assignment, case: Some(case), receipts } = body.operation
            else {
                return Err(held());
            };
            if assignment != self.assignment.id() || case != self.case.case || receipts.is_empty() {
                return Err(held());
            }
            let next = case_tail(tx, cursor, receipts.len())?;
            let paid = tx.outputs[..receipts.len()]
                .iter()
                .try_fold(0u64, |sum, o| {
                    (o.value > 0 && p2pkh_mldsa87_payload(&o.script_public_key) == Some(s.recipient))
                        .then(|| sum.checked_add(o.value))
                        .flatten()
                })
                .ok_or_else(held)?;
            if next.value.checked_add(paid) != Some(balance) || next.script_public_key != initial.script_public_key {
                return Err(held());
            }
            balance = next.value;
            units = units.checked_add(receipts.len() as u64).ok_or_else(held)?;
            predecessor = Some(cursor);
            cursor = point(tx, u32::try_from(receipts.len()).map_err(|_| held())?);
        }
        if self.bound_custody.binding.is_none_or(|b| b.predecessor != predecessor)
            || Some(cursor) != f.current_outpoint
            || balance != s.basis.ok_or_else(held)?.current_locked
            || units != s.basis.ok_or_else(held)?.paid.units
            || initial.value.checked_sub(balance) != Some(s.paid)
            || f.fee.paid != s.paid
            || f.fee.remaining != s.fee_remaining
        {
            return Err(held());
        }
        Ok(self.prior_spends.last().unwrap_or(self.deposit))
    }
}

impl PaymentCandidate {
    /// Refresh the unpaid receipt against the selected tip and freeze the
    /// exact external fee input before deriving the two existing op14 hashes.
    /// Only for the original RequiresRelay profile. No fallback to ordinary
    /// spending on a failed read or on a missing registration fence.
    pub async fn prepare_case_relay(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        archive: &CaseRelayArchive<'_>,
        window: CaseRelayWindow,
        external_fee: (TransactionOutpoint, &UtxoEntry, u64),
    ) -> io::Result<CaseRelayPlan> {
        let s = report.status.as_ref().map_err(|_| held())?;
        window.check_fresh(s.close.now_daa)?;
        self.plan_case_relay(client, params, report, archive, window, external_fee).await
    }

    async fn plan_case_relay(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        archive: &CaseRelayArchive<'_>,
        window: CaseRelayWindow,
        external_fee: (TransactionOutpoint, &UtxoEntry, u64),
    ) -> io::Result<CaseRelayPlan> {
        let s = report.status.as_ref().map_err(|_| held())?;
        let a = archive.assignment;
        let f = archive.funding;
        let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        if a.bundle.terms.network.0 != network.as_bytes()
            || s.assignment.as_bytes() != a.id().0.0
            || s.case.as_bytes() != archive.case.case.0.0
            || report.query.result.as_bytes() != archive.case.result.0.0
            || s.recipient != kaspa_hashes::blake2b_512_address_payload(&a.worker_key)
            || s.original != native_assignment_outpoint_v2(f.original_outpoint)
            || s.current != f.current_outpoint.map(native_assignment_outpoint_v2)
            || !matches!(s.charge, Charge::Unpaid { .. })
        {
            return Err(held());
        }
        check_legs(s, f)?;
        let basis = s.basis.as_ref().ok_or_else(held)?;
        if self.input_amount != basis.current_locked {
            return Err(held());
        }
        let (open, _) = AssignmentAdmissionMaterialViewV2::from_selected_open_v2(a, archive.open_frame, archive.open_record)
            .map_err(|_| held())?;
        let relay = open.relay_open().ok_or_else(held)?;
        let AssignmentFundingRelayProfileV2::RequiresRelayV2 { policy, .. } = &open.material.funding_relay else {
            return Err(held());
        };
        // Reconstruct the original op8/op9 service bounds, not a schedule
        // selected at today's tip. The maximum includes retired provers.
        let m = &open.material;
        let attempts = u64::from(m.positive_policy.max_attempts);
        let record = misaka_palw_positive_contract::record::wire_size(m.job.exact_decode_tokens).map_err(|_| held())?;
        let retained = a.source_consent.budget.retained_bytes.max(m.positive_policy.max_case_journal_bytes);
        let relay_bytes = misaka_palw_positive_contract::assignment::funding_relay_policy::case_relay_bound_retained_bytes_v2(
            policy.max_account_continuations,
        )
        .map_err(|_| held())?;
        if basis.tariff != m.native_preimages.case_fees
            || m.source.digest != f.basis.source_catalog
            || basis.catalog.units != m.source.units
            || basis.catalog.opening_bytes != m.source.opening_bytes
            || f.basis.mandatory_relations.checked_mul(attempts) != Some(basis.max_relations)
            || record.checked_mul(attempts) != Some(basis.max_record_bytes)
            || retained.checked_add(relay_bytes) != Some(basis.retained_bytes)
        {
            return Err(held());
        }
        let previous = archive.bound_authorization;
        let custody = archive.bound_custody;
        relay.check_case_predecessor_v2(a, archive.case, f, previous, custody).map_err(|_| held())?;
        if previous.carrier_charge_material(archive.bound_fees).map_err(|_| held())? != previous.metadata_charge {
            return Err(held());
        }
        poster::selected_pair(params, previous, custody, &f.payer_key, s.close.now_daa)?;
        let pin = (report.query.selected_parent, s.import_epoch, s.generation);
        Box::pin(sponsor::registered_carrier(client, params, pin, previous, custody, Some(archive.bound_fees))).await?;
        let limits = AssignmentBodyLimitsV2::from_policy(&open.material.assignment_policy).map_err(|_| held())?;
        let current = archive.current(s, limits, policy.max_account_continuations)?;
        let spend = self.unsigned(current, external_fee.0, external_fee.1, external_fee.2)?;
        let at = window.registration_daa;
        let created = f.last_settlement.map_or(f.funding_origin, |m| m.origin);
        if at < created.accepted_daa
            || window.funding_admission_before_daa <= s.close.now_daa
            || self.continuation > kaspa_consensus_core::constants::MAX_SOMPI
        {
            return Err(held());
        }
        let fence = params.palw_positive_funding_relay_v2_at(at).ok_or_else(held)?;
        check_cutoff(
            window.custody_until_daa,
            fence.policy.rollback_margin_daa,
            a.source_consent.budget.retention_until,
            relay.refund_before_daa(),
        )?;
        let (next, target) = continuation_at(
            &spend,
            f.original_outpoint,
            f.current_outpoint.ok_or_else(held)?,
            f.consent.id().0,
            self.continuation,
            self.continuation_index(),
        )?;
        let terms = successor_terms(params, previous, window, RelayFundingPurposeV2::CaseC, next, target, self.continuation)?;
        check_predecessor_package_v2(&terms, previous, custody, &f.payer_key, created, self.input_amount).map_err(|_| held())?;
        check_case_relay_minimum_replay_v2(&terms, &fence.physical, archive.open_frame.header.payload_bytes).map_err(|_| held())?;
        let quote = fence.fees.registration_quote(&fence.policy, &fence.physical, &terms, at).map_err(|_| held())?;
        if self.rebuild(client, params, report).await?.as_ref() != Some(self) {
            return Err(held());
        }
        let locked = current.outputs.get(self.debit.index as usize).ok_or_else(held)?;
        let debit_entry = UtxoEntry::new(locked.value, locked.script_public_key.clone(), created.accepted_daa, false);
        Ok(CaseRelayPlan {
            storage: spend.mass(),
            spend,
            terms,
            quote,
            key: f.payer_key,
            candidate: self.clone(),
            debit_entry,
            fee_entry: external_fee.1.clone(),
            external_fee: external_fee.2,
        })
    }
}

impl CaseRelayPlan {
    pub fn spend(&self) -> &Transaction {
        &self.spend
    }
    pub fn terms(&self) -> &FundingRelayTermsV2 {
        &self.terms
    }
    pub fn quote(&self) -> &FundingRelayMoneyQuoteV2 {
        &self.quote
    }

    /// A purpose consent over the terms and a separate signature for the
    /// native relay template. Neither authorizes this partial op12.
    pub fn signing_hashes(&self) -> io::Result<(Hash64, Hash64)> {
        Ok((Hash64::from_bytes(self.terms.id().0), signature_template(&self.terms, &self.key)?.signature_hash()))
    }

    /// Package existing, separately supplied signatures. Never signs the
    /// transaction, pays the metadata charge or binds a pending registration.
    pub fn registration_payload(
        &self,
        purpose_signature: [u8; SIGNATURE_BYTES],
        relay_signature: [u8; SIGNATURE_BYTES],
    ) -> io::Result<Vec<u8>> {
        signed_registration_payload(self.terms, &self.key, purpose_signature, relay_signature)
    }

    /// Reopen the actual op14 on the refreshed selected branch. Call with
    /// the pending pair and fee partition from that same publication. The
    /// native owner still checks live occupancy, payer, fee coin and CAS.
    pub async fn check_registration(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        archive: &CaseRelayArchive<'_>,
        pending: (&Authorization, &Custody, Fees),
    ) -> io::Result<()> {
        let fee_input = self.spend.inputs.get(1).ok_or_else(held)?.previous_outpoint;
        let refreshed = self
            .candidate
            .reopen_case_relay(client, params, report, archive, pending, (fee_input, &self.fee_entry, self.external_fee))
            .await?;
        if self.terms != refreshed.terms
            || self.key != refreshed.key
            || self.quote != refreshed.quote
            || self.debit_entry != refreshed.debit_entry
            || self.spend.id() != refreshed.spend.id()
        {
            return Err(held());
        }
        Ok(())
    }
}

impl PaymentCandidate {
    /// Resume from the selected pending rows after a restart. Reconstruct the
    /// exact unsigned spend from the original external input and fee. Do not
    /// demand a new registration if only its registration window has passed.
    pub async fn reopen_case_relay(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        archive: &CaseRelayArchive<'_>,
        pending: (&Authorization, &Custody, Fees),
        external_fee: (TransactionOutpoint, &UtxoEntry, u64),
    ) -> io::Result<CaseRelayPlan> {
        self.reopen_checked_relay(client, params, report, archive, pending, external_fee, None).await
    }

    async fn reopen_checked_relay(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        archive: &CaseRelayArchive<'_>,
        pending: (&Authorization, &Custody, Fees),
        external_fee: (TransactionOutpoint, &UtxoEntry, u64),
        saved: Option<(&Transaction, u64)>,
    ) -> io::Result<CaseRelayPlan> {
        let (auth, custody, fees) = pending;
        let origin = auth.origin;
        let s = report.status.as_ref().map_err(|_| held())?;
        let at = origin.accepted_daa;
        check_registered_at(at, s.close.now_daa, auth.terms.register_before_daa, auth.terms.funding_admission_before_daa)?;
        let scope = params.palw_positive_funding_relay_rule_scope_v2_at(at).ok_or_else(held)?;
        let fence = params.palw_positive_funding_relay_v2_at(at).ok_or_else(held)?;
        let current = archive.funding;
        if current.payer_key != auth.payer_key
            || auth.terms.relay_ruleset != scope.ruleset()
            || origin.event_ordinal != 0
            || !custody.pending_slot_occupied(auth, s.close.now_daa).map_err(|_| held())?
        {
            return Err(held());
        }
        check_case_relay_continuation_account_v2(&auth.terms, archive.assignment, current, origin).map_err(|_| held())?;
        let body = custody.registration_body(auth);
        let (expected, bound) =
            Authorization::registration_rows(&body, auth.payer_key, origin, fence.policy, fence.fees, fence.physical, fees)
                .map_err(|_| held())?;
        if &expected != auth || &bound != custody {
            return Err(held());
        }
        check_signatures(&body, &auth.payer_key)?;
        let location = Position {
            accepting_block: Hash64::from_bytes(origin.accepting_block.0),
            transaction: Hash64::from_bytes(origin.carrier_transaction.0),
            accepted_daa: at,
            accepted_blue_score: origin.accepted_blue_score,
            tx_ordinal: origin.accepted_tx_ordinal,
        };
        let pin = (report.query.selected_parent, s.import_epoch, s.generation);
        if let Some((expected, cap)) = saved {
            let before = Box::pin(sponsor::required_parent(client, params, &location)).await?;
            accepted_with_inputs(client, params, pin, &location, Some(1), |carrier, tx, entries| {
                if carrier.as_bytes() != origin.carrier_block.0 || !funding_relay_carrier_matches_v2(&body, &tx.payload) {
                    return Err(held());
                }
                sponsor::wallet_registration(params, &before, at, tx, &entries)?;
                execution::check_saved_carrier(expected, tx, fees, cap)?;
                if registration::case::observed(params, s, auth, self.debit, external_fee.0, tx, &entries)? != fees {
                    return Err(held());
                }
                Ok(())
            })
            .await?;
        } else {
            Box::pin(sponsor::registered_carrier(client, params, pin, auth, custody, Some(fees))).await?;
        }
        // Rebuild against the current Open and prior debit chain. The
        // registration clock can differ from the quote's initial estimate.
        let window = CaseRelayWindow {
            registration_daa: at,
            register_before_daa: auth.terms.register_before_daa,
            funding_admission_before_daa: auth.terms.funding_admission_before_daa,
            custody_until_daa: auth.terms.custody_until_daa,
            max_metadata_fee: auth.terms.max_metadata_fee,
        };
        let rebuilt = self.plan_case_relay(client, params, report, archive, window, external_fee).await?;
        if rebuilt.terms != auth.terms || rebuilt.quote != auth.quote || rebuilt.key != auth.payer_key {
            return Err(held());
        }
        Ok(rebuilt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_palw_positive_contract::identity::Digest;
    #[test]
    fn accepted_r2_can_resume_after_registration_closes_but_never_after_the_spend_cutoff() {
        let window = CaseRelayWindow {
            registration_daa: 10,
            register_before_daa: 11,
            funding_admission_before_daa: 20,
            custody_until_daa: 40,
            max_metadata_fee: 1,
        };
        assert!(window.check_fresh(10).is_ok());
        assert!(window.check_fresh(11).is_err());
        assert!(check_registered_at(10, 19, 11, 20).is_ok());
        assert!(check_registered_at(10, 20, 11, 20).is_err());
        assert!(check_registered_at(11, 19, 11, 20).is_err());
        assert!(check_registered_at(10, 9, 11, 20).is_err());
    }
    #[test]
    fn case_relay_cutoff_preserves_the_original_refund_window_after_margin() {
        assert!(check_cutoff(110, 10, 90, 100).is_ok());
        assert!(check_cutoff(109, 10, 90, 100).is_err());
        assert!(check_cutoff(110, 10, 100, 100).is_err());
        assert!(check_cutoff(1, 10, 90, 100).is_err());
    }
    #[test]
    fn case_history_keeps_batched_continuation_separate_from_ordinary_change() {
        let h = Hash64::from_u64_word;
        let mut tx = Transaction::default();
        let input = |n| TransactionInput::new(TransactionOutpoint::new(h(n), 0), vec![], 0, 1);
        let output = |value, n| TransactionOutput::new(value, p2pkh_mldsa87_spk(&h(n).as_bytes()));
        let cursor = NativeOutpoint { transaction: NativeHash64(h(1).as_bytes()), index: 0 };
        tx.inputs = vec![input(1), input(2), input(3)];
        tx.outputs = vec![output(8, 4), output(12, 4), output(80, 1), output(15, 2), output(11, 3)];
        assert_eq!(case_tail(&tx, cursor, 2).unwrap().value, 80);
        assert!(case_tail(&tx, NativeOutpoint { index: 1, ..cursor }, 2).is_err());
        tx.inputs[2] = input(1);
        assert!(case_tail(&tx, cursor, 2).is_err());
        tx.inputs.truncate(1);
        assert!(case_tail(&tx, cursor, 2).is_err());
        tx.outputs.truncate(3);
        assert_eq!(case_tail(&tx, cursor, 2).unwrap().value, 80);
        tx.outputs[2].value = 0;
        assert!(case_tail(&tx, cursor, 2).is_err());
    }

    #[test]
    fn case_r2_uses_the_exact_spend_id_and_second_output_after_each_debit() {
        let h = Hash64::from_u64_word;
        let owner = p2pkh_mldsa87_spk(&h(1).as_bytes());
        let fee = UtxoEntry::new(9, p2pkh_mldsa87_spk(&h(2).as_bytes()), 10, false);
        let deposit = Transaction::new(
            TX_VERSION,
            vec![],
            vec![TransactionOutput::new(100, owner)],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![1],
        );
        let original = point(&deposit, 0);
        let consent = Digest(h(7).as_bytes());
        let candidate = |debit, amount| PaymentCandidate {
            lines: Vec::new(),
            carrier: h(3),
            ordered_carrier_index: Some(1),
            debit: native_assignment_outpoint_v2(debit),
            input_amount: amount,
            recipient: h(4),
            amount: 10,
            continuation: amount - 10,
            payload: vec![1, 0, 176, 2, 0, 1, 0, 12],
        };
        let external = TransactionOutpoint::new(h(5), 0);
        let first = candidate(original, 100).unsigned(&deposit, external, &fee, 3).unwrap();
        let (first_point, _) = continuation(&first, original, original, consent, 90).unwrap();
        assert_eq!(first_point.index, 1);
        let second = candidate(first_point, 90).unsigned(&first, TransactionOutpoint::new(h(6), 0), &fee, 3).unwrap();
        let (next, target) = continuation(&second, original, first_point, consent, 80).unwrap();
        assert_eq!(
            target,
            RelayTargetV2::Continuation {
                original_funding: original,
                predecessor: first_point,
                parent_spend: NativeHash64(second.id().as_bytes()),
                original_contract: consent,
            }
        );
        assert_eq!(native_assignment_outpoint_v2(next), TransactionOutpoint::new(second.id(), 1));
        assert!(continuation(&second, original, original, consent, 80).is_err());
        assert!(continuation(&second, original, first_point, consent, 79).is_err());
        let mut changed = second.clone();
        changed.outputs[2].value -= 1;
        assert!(continuation(&changed, original, first_point, consent, 80).is_err());
        changed.finalize();
        assert_ne!(continuation(&changed, original, first_point, consent, 80).unwrap().0, next);
        let mut with_script = second.clone();
        with_script.inputs[0].signature_script = vec![0];
        with_script.finalize();
        assert_eq!(continuation(&with_script, original, first_point, consent, 80).unwrap().0, next);
    }
}

mod selected;
