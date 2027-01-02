//! Verification for the payer's partial op12. The relay template is only
//! for Full. Every ordinary input here commits to the complete transaction.
use super::*;
use kaspa_consensus_core::{
    hashing::{
        sighash::{Mldsa87SigHashReusedValuesUnsync, calc_mldsa87_signature_hash},
        sighash_type::SIG_HASH_ALL,
    },
    tx::PopulatedTransaction,
};

pub(super) fn exact(expected: &Transaction, accepted: &Transaction) -> io::Result<()> {
    if !expected.id_is_current() || expected != accepted || expected.mass() != accepted.mass() {
        return Err(held());
    }
    Ok(())
}

pub(super) fn check_saved_carrier(expected: &Transaction, accepted: &Transaction, fees: Fees, cap: u64) -> io::Result<()> {
    if fees.gross_fee() > cap {
        return Err(held());
    }
    exact(expected, accepted)
}

impl PaymentCandidate {
    /// True only for a positive vacancy response to this exact lookup.
    pub async fn vacant_registration(&self, client: &(impl RpcApi + ?Sized), report: &Observation, spend: Hash64) -> io::Result<bool> {
        let s = report.status.as_ref().map_err(|_| held())?;
        let next = TransactionOutpoint::new(spend, self.continuation_index());
        let vacant = {
            // Drop the large row projection before the publication recheck.
            let input = selected_relay_inputs(client, report, Some(next)).await?;
            if input.assignment.id().0.0 != s.assignment.as_bytes()
                || input.case.case.0.0 != s.case.as_bytes()
                || input.case.result.0.0 != report.query.result.as_bytes()
                || input.funding.current_outpoint.map(native_assignment_outpoint_v2) != Some(self.debit)
                || native_assignment_outpoint_v2(input.funding.original_outpoint) != s.original
                || s.current != Some(self.debit)
            {
                return Err(held());
            }
            match (input.vacant, input.pending.as_ref()) {
                (Some(p), None) if p == next => true,
                (None, Some(pair)) if native_assignment_outpoint_v2(pair.0.terms.funding_outpoint) == next => false,
                _ => return Err(held()),
            }
        };
        if selected_source_accounting(client, report.genesis, report.query).await? != *report {
            return Err(held());
        }
        Ok(vacant)
    }
}

impl CaseRelayPlan {
    pub fn payer_key(&self) -> &[u8; PUBKEY_BYTES] {
        &self.key
    }

    /// Check both rows in the exact same publication as the unpaid receipt.
    /// An old reader, unavailable proof or one missing row is never vacancy.
    pub async fn check_unregistered(&self, client: &(impl RpcApi + ?Sized), report: &Observation) -> io::Result<()> {
        let s = report.status.as_ref().map_err(|_| held())?;
        if !matches!(s.charge, Charge::Unpaid { .. })
            || s.current != Some(self.candidate.debit)
            || s.assignment.as_bytes() != self.terms.assignment.0.0
            || self.terms.funding_outpoint != point(&self.spend, self.candidate.continuation_index())
            || s.close.now_daa >= self.terms.register_before_daa
        {
            return Err(held());
        }
        if !self.candidate.vacant_registration(client, report, self.spend.id()).await? {
            return Err(held());
        }
        Ok(())
    }

    /// Match the journaled op14, including its ordinary fee input and
    /// signature, to the selected registration before signing either input.
    pub async fn check_exact_registration(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        saved: &Transaction,
    ) -> io::Result<()> {
        self.refresh_selected_registration(client, params, report, Some(saved)).await
    }

    /// Compare the fee signer after the exact selected carrier has been
    /// verified. The ordinary input does not confer either R2 consent.
    pub fn registration_fee_by_payer(&self, saved: &Transaction) -> io::Result<bool> {
        let [input] = saved.inputs.as_slice() else { return Err(held()) };
        Ok(registration::all_unlock(&input.signature_script)?.0 == &self.key)
    }

    pub fn payer_spend_hashes(&self) -> io::Result<[Hash64; 2]> {
        self.payer_fee_coin()?;
        let [debit, fee] = self.spend.inputs.as_slice() else { return Err(held()) };
        if self.spend.mass() != self.storage
            || debit.previous_outpoint != self.candidate.debit
            || debit.previous_outpoint == fee.previous_outpoint
            || self.debit_entry.amount != self.candidate.input_amount
            || p2pkh_mldsa87_payload(&self.debit_entry.script_public_key) != Some(kaspa_hashes::blake2b_512_address_payload(&self.key))
        {
            return Err(held());
        }
        Ok(partial_hashes(&self.spend, &self.debit_entry, &self.fee_entry))
    }

    pub fn verify_payer_spend(&self, signed: &Transaction) -> io::Result<()> {
        check_partial(&self.spend, signed, &self.key, self.payer_spend_hashes()?, self.storage)
    }
}

pub(super) fn partial_hashes(spend: &Transaction, debit: &UtxoEntry, fee: &UtxoEntry) -> [Hash64; 2] {
    let populated = PopulatedTransaction::new(spend, vec![debit.clone(), fee.clone()]);
    let cache = Mldsa87SigHashReusedValuesUnsync::new();
    [0, 1].map(|i| calc_mldsa87_signature_hash(&populated, i, SIG_HASH_ALL, &cache))
}

pub(super) fn check_partial(
    spend: &Transaction,
    signed: &Transaction,
    key: &[u8; PUBKEY_BYTES],
    hashes: [Hash64; 2],
    storage: u64,
) -> io::Result<()> {
    check_partial_signers(spend, signed, [key, key], hashes, storage)
}

fn check_partial_signers(
    spend: &Transaction,
    signed: &Transaction,
    keys: [&[u8; PUBKEY_BYTES]; 2],
    hashes: [Hash64; 2],
    storage: u64,
) -> io::Result<()> {
    // The transaction ID and ALL digests do not pin this mutable field.
    if spend.mass() != storage || signed.mass() != storage || signed.inputs.len() != 2 || !signed.id_is_current() {
        return Err(held());
    }
    let mut unsigned = signed.clone();
    for ((input, digest), key) in unsigned.inputs.iter_mut().zip(hashes).zip(keys) {
        registration::check_all_unlock(&input.signature_script, key, digest)?;
        input.signature_script.clear();
    }
    exact(spend, &unsigned)
}

/// Reconcile even after the continuation has moved. Require the original
/// selected receipt and signed carrier, never a matching current balance.
pub async fn check_selected_case_payment(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    report: &Observation,
    saved: &Transaction,
) -> io::Result<()> {
    let s = report.status.as_ref().map_err(|_| held())?;
    let position = payment_position(params, report, s, saved)?;
    accepted_carrier(client, params, report, s, &position, |_, tx| exact(saved, tx)).await?;
    if selected_source_accounting(client, report.genesis, report.query).await? != *report {
        return Err(held());
    }
    Ok(())
}

fn payment_position(params: &Params, report: &Observation, s: &Selected, saved: &Transaction) -> io::Result<Position> {
    let Charge::Paid { settlement, debit, output, .. } = s.charge else { return Err(held()) };
    let first = saved.outputs.first().ok_or_else(held)?;
    if report.genesis != params.genesis.hash
        || saved.inputs.len() != 2
        || saved.inputs[0].previous_outpoint != debit
        || output != TransactionOutpoint::new(saved.id(), 0)
        || first.value != s.accounting()?.unit
        || p2pkh_mldsa87_payload(&first.script_public_key) != Some(s.recipient)
    {
        return Err(held());
    }
    Position::source(settlement)
}

// Rebuild the scoped op12 from its spent entries, even if the continuation
// and the change have both moved. Never apply today's relay pricing here.
fn scoped_fee(params: &Params, accepted_daa: u64, signed: &Transaction, entries: &[UtxoEntry]) -> io::Result<u64> {
    scoped_fee_for(params, accepted_daa, signed, entries, None)
}

fn scoped_fee_for(
    params: &Params,
    accepted_daa: u64,
    signed: &Transaction,
    entries: &[UtxoEntry],
    batch: Option<&PaymentCandidate>,
) -> io::Result<u64> {
    use kaspa_consensus_core::{
        constants::MAX_SOMPI,
        mass::{UtxoCell, calc_storage_mass},
    };
    let [locked, coin] = entries else { return Err(held()) };
    let [debit, external] = signed.inputs.as_slice() else { return Err(held()) };
    let index = batch.map_or(1, PaymentCandidate::continuation_index) as usize;
    let worker = signed.outputs.first().ok_or_else(held)?;
    let [next, rest @ ..] = signed.outputs.get(index..).ok_or_else(held)? else { return Err(held()) };
    let (payer, _) = registration::all_unlock(&debit.signature_script)?;
    let (sponsor, _) = registration::all_unlock(&external.signature_script)?;
    if locked.is_coinbase
        || locked.block_daa_score > accepted_daa
        || locked.amount.checked_add(coin.amount).is_none_or(|sum| sum > MAX_SOMPI)
        || p2pkh_mldsa87_payload(&locked.script_public_key) != Some(kaspa_hashes::blake2b_512_address_payload(payer))
        || !selected::fee::ordinary(
            params,
            accepted_daa,
            external.previous_outpoint,
            coin,
            kaspa_hashes::blake2b_512_address_payload(sponsor),
        )
    {
        return Err(held());
    }
    let fee = match rest {
        [] => coin.amount,
        [change] => coin.amount.checked_sub(change.value).ok_or_else(held)?,
        _ => return Err(held()),
    };
    // The first output is independently bound to the selected unit and
    // worker by payment_position, the payload to the actual first response.
    let mut unsigned = unsigned_partial(
        (debit.previous_outpoint, locked.amount, &locked.script_public_key),
        (p2pkh_mldsa87_payload(&worker.script_public_key).ok_or_else(held)?, batch.map_or(worker.value, |c| c.amount), next.value),
        &signed.payload,
        (external.previous_outpoint, coin, fee),
    )?;
    if let Some(c) = batch {
        c.expand_payments(&mut unsigned)?;
    }
    let mass = calc_storage_mass(
        false,
        entries.iter().map(UtxoCell::from),
        unsigned.outputs.iter().map(Into::into),
        params.storage_mass_parameter,
    )
    .ok_or_else(held)?;
    unsigned.set_mass(mass);
    check_partial_signers(&unsigned, signed, [payer, sponsor], partial_hashes(&unsigned, locked, coin), mass)?;
    Ok(fee)
}

// Compare the historical continuation with its own contract. A later
// accepted spend can already have replaced this outpoint in the live row.
fn check_paid_continuation(
    spend: &Transaction,
    payload: &[u8],
    original: TransactionOutpoint,
    current: TransactionOutpoint,
    current_locked: u64,
    terms: &FundingRelayTermsV2,
) -> io::Result<()> {
    check_continuation_at(spend, payload, original, current, current_locked, terms, 1)
}

fn check_continuation_at(
    spend: &Transaction,
    payload: &[u8],
    original: TransactionOutpoint,
    current: TransactionOutpoint,
    current_locked: u64,
    terms: &FundingRelayTermsV2,
    index: u32,
) -> io::Result<()> {
    let RelayTargetV2::Continuation { original_funding, predecessor, original_contract, .. } = terms.target else {
        return Err(held());
    };
    let (next, target) = continuation_at(spend, original_funding, predecessor, original_contract, terms.expected_amount, index)?;
    let output = spend.outputs.get(index as usize).ok_or_else(held)?;
    if spend.payload.as_slice() != payload
        || terms.funding_purpose != RelayFundingPurposeV2::CaseC
        || terms.funding_outpoint != next
        || terms.target != target
        || native_assignment_outpoint_v2(original_funding) != original
        || p2pkh_mldsa87_payload(&output.script_public_key).map(|v| v.as_bytes()) != Some(terms.refund_payload.0)
        || (current.transaction_id == spend.id() && (current != native_assignment_outpoint_v2(next) || current_locked != output.value))
    {
        return Err(held());
    }
    Ok(())
}

/// Reconcile one exact historical op12 without relying on the current
/// funding cursor still pointing at this spend. Reopen each original op4,
/// paid marker and R2 pair. Count both carrier fees once.
pub async fn check_selected_batch_payment(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    first: &Observation,
    signed: &Transaction,
    registration: &Transaction,
    terms_id: Hash64,
    lines: &[CasePaymentLine],
) -> io::Result<(SourceScopeV2, CasePaymentFees)> {
    use kaspa_consensus_core::palw_positive_court_v2::coordinator::assignment_body::PositiveAssignmentNativeBodyV2;
    let s = first.status.as_ref().map_err(|_| held())?;
    let Charge::Paid { duty, settlement, debit, .. } = s.charge else { return Err(held()) };
    let pos = Position::source(settlement)?;
    let index = u32::try_from(lines.len()).map_err(|_| held())?;
    if index < 2
        || first.genesis != params.genesis.hash
        || lines[0].unit != first.query.unit
        || settlement.transaction != signed.id()
        || signed.inputs.first().is_none_or(|i| i.previous_outpoint != debit)
        || signed.outputs.len() > params.max_tx_outputs
        || lines.len() >= signed.outputs.len()
    {
        return Err(held());
    }
    let amount = lines.iter().try_fold(0u64, |sum, line| sum.checked_add(line.amount)).ok_or_else(held)?;
    let continuation = signed.outputs[lines.len()].value;
    let c = PaymentCandidate {
        lines: lines.to_vec(),
        carrier: lines[0].carrier,
        ordered_carrier_index: lines[0].ordered_carrier_index,
        debit,
        input_amount: amount.checked_add(continuation).ok_or_else(held)?,
        recipient: s.recipient,
        amount,
        continuation,
        payload: signed.payload.clone(),
    };
    let pin = (first.query.selected_parent, s.import_epoch, s.generation);
    let (carrier, _, (fee, entries)) = accepted_with_inputs(client, params, pin, &pos, Some(2), |_, tx, entries| {
        exact(signed, tx)?;
        let fee = scoped_fee_for(params, pos.accepted_daa, tx, &entries, Some(&c))?;
        Ok((fee, entries))
    })
    .await?;
    let [payer, external] = signed.inputs.as_slice() else { return Err(held()) };
    let external_by_payer =
        registration::all_unlock(&payer.signature_script)?.0 == registration::all_unlock(&external.signature_script)?.0;
    let mut result = None;
    let mut receipts = Vec::new();
    let mut header = None;
    for (i, line) in lines.iter().enumerate() {
        let report = selected_source_accounting(client, first.genesis, Query { unit: line.unit, ..first.query }).await?;
        let row = report.status.as_ref().map_err(|_| held())?;
        payments::same_account(s, row)?;
        let expected =
            Charge::Paid { duty, response: line.response, settlement, debit, output: TransactionOutpoint::new(signed.id(), i as u32) };
        if row.charge != expected || row.accounting()?.unit != line.amount {
            return Err(held());
        }
        let delivery = selected_delivery(client, params, &report).await?;
        if delivery.carrier != line.carrier || delivery.ordered_carrier_index != line.ordered_carrier_index {
            return Err(held());
        }
        // Only decode the SDK's internally reconstructed single-receipt body.
        let body: PositiveAssignmentNativeBodyV2 =
            borsh::from_slice(delivery.payload.get(3..).ok_or_else(held)?).map_err(|_| held())?;
        let PositiveAssignmentNativeOperationV2::SettleAssignment { assignment, case: Some(case), receipts: mut items } =
            body.operation
        else {
            return Err(held());
        };
        let identity = (body.version, body.revision, assignment, case);
        if header.replace(identity).is_some_and(|prior| prior != identity) || items.len() != 1 {
            return Err(held());
        }
        receipts.push(items.pop().ok_or_else(held)?);
        let (terms, reg, by_payer) = Box::pin(registration::case::reopen(
            client,
            params,
            &report,
            (&delivery, carrier),
            &pos,
            (signed, &entries, index, amount),
            registration,
            terms_id,
        ))
        .await?;
        check_continuation_at(
            signed,
            &c.payload,
            s.original,
            s.current.ok_or_else(held)?,
            s.basis.ok_or_else(held)?.current_locked,
            &terms,
            index,
        )?;
        let fees = CasePaymentFees {
            external: fee,
            registration: reg.gross_fee(),
            metadata: reg.relay_charge(),
            registration_by_payer: by_payer,
            external_by_payer,
        };
        let current = (delivery.scope, fees);
        if result.replace(current).is_some_and(|prior| prior != current) {
            return Err(held());
        }
    }
    let (version, revision, assignment, case) = header.ok_or_else(held)?;
    let operation = PositiveAssignmentNativeOperationV2::SettleAssignment { assignment, case: Some(case), receipts };
    let mut payload = vec![1, 0, 176];
    borsh::to_writer(&mut payload, &PositiveAssignmentNativeBodyV2 { version, revision, operation })?;
    if payload != signed.payload || selected_source_accounting(client, first.genesis, first.query).await? != *first {
        return Err(held());
    }
    result.ok_or_else(held)
}

/// Confirmed charges. Metadata is part of registration, not an extra debit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CasePaymentFees {
    pub external: u64,
    pub registration: u64,
    pub metadata: u64,
    pub registration_by_payer: bool,
    pub external_by_payer: bool,
}

/// Reopen the first delivery, selected op12, and the registration that
/// was pending at its committed parent. Missing history holds the grant.
pub async fn check_selected_scoped_case_payment(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    report: &Observation,
    saved: &Transaction,
    registration: &Transaction,
    terms_id: Hash64,
) -> io::Result<SourceScopeV2> {
    check_selected_scoped_case_payment_with_fee(client, params, report, saved, registration, terms_id).await.map(|(scope, _)| scope)
}

/// Also return the exact op12 fee from the selected spent inputs. This is
/// separate from the op14 registration fee and any cap on that registration.
pub async fn check_selected_scoped_case_payment_with_fee(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    report: &Observation,
    saved: &Transaction,
    registration: &Transaction,
    terms_id: Hash64,
) -> io::Result<(SourceScopeV2, u64)> {
    check_selected_scoped_case_payment_with_fees(client, params, report, saved, registration, terms_id)
        .await
        .map(|(scope, fees)| (scope, fees.external))
}

/// Reconcile both fee inputs, keeping any sponsor distinct from the C payer.
pub async fn check_selected_scoped_case_payment_with_fees(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    report: &Observation,
    saved: &Transaction,
    registration: &Transaction,
    terms_id: Hash64,
) -> io::Result<(SourceScopeV2, CasePaymentFees)> {
    let s = report.status.as_ref().map_err(|_| held())?;
    let settlement = payment_position(params, report, s, saved)?;
    let fence = params.palw_positive_funding_relay_v2_at(settlement.accepted_daa).ok_or_else(held)?;
    let raw = registration.payload.strip_prefix(&[1, 0, 176]).ok_or_else(held)?;
    let cited = FundingRelayRegistrationBodyV2::decode(raw, fence.physical.max_frame_bytes).map_err(|_| held())?;
    if !registration.id_is_current()
        || registration.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
        || !funding_relay_carrier_matches_v2(&cited, &registration.payload)
        || cited.terms.id().0 != terms_id.as_bytes()
        || cited.terms.assignment.0.0 != s.assignment.as_bytes()
    {
        return Err(held());
    }
    drop(cited);
    let delivery = selected_delivery(client, params, report).await?;
    let pin = (report.query.selected_parent, s.import_epoch, s.generation);
    let (payment_carrier, _, (fee, spent_entries)) =
        accepted_with_inputs(client, params, pin, &settlement, Some(2), |_, tx, entries| {
            exact(saved, tx)?;
            let fee = scoped_fee(params, settlement.accepted_daa, tx, &entries)?;
            Ok((fee, entries))
        })
        .await?;
    let (terms, registration_fees, registration_by_payer) = Box::pin(registration::case::reopen(
        client,
        params,
        report,
        (&delivery, payment_carrier),
        &settlement,
        (saved, &spent_entries, 1, s.accounting()?.unit),
        registration,
        terms_id,
    ))
    .await?;
    check_paid_continuation(
        saved,
        &delivery.payload,
        s.original,
        s.current.ok_or_else(held)?,
        s.basis.as_ref().ok_or_else(held)?.current_locked,
        &terms,
    )?;
    let [debit, external] = saved.inputs.as_slice() else { return Err(held()) };
    let fees = CasePaymentFees {
        external: fee,
        registration: registration_fees.gross_fee(),
        metadata: registration_fees.relay_charge(),
        registration_by_payer,
        external_by_payer: registration::all_unlock(&debit.signature_script)?.0
            == registration::all_unlock(&external.signature_script)?.0,
    };
    if selected_source_accounting(client, report.genesis, report.query).await? != *report {
        return Err(held());
    }
    Ok((delivery.scope, fees))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped_case_receipt_keeps_the_original_debit_and_payer_after_another_continuation() {
        use misaka_palw_positive_contract::{
            assignment::{AssignmentId, funding_relay::RelayTemplateV2},
            identity::{Digest, PrincipalId},
        };
        let h = Hash64::from_u64_word;
        let point_at = |n, index| NativeOutpoint { transaction: NativeHash64(h(n).as_bytes()), index };
        let original = point_at(1, 3);
        let previous = point_at(2, 1);
        let input = |p| TransactionInput::new(native_assignment_outpoint_v2(p), vec![], 0, 1);
        let output = |n, v| TransactionOutput::new(v, p2pkh_mldsa87_spk(&h(n).as_bytes()));
        let payment = Transaction::new(
            TX_VERSION,
            vec![input(previous), input(point_at(3, 0))],
            vec![output(4, 10), output(5, 60), output(5, 7)],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![1, 0, 176, 2, 0, 1, 0, 12],
        );
        let d = |n| Digest(h(n).as_bytes());
        let (next, target) = continuation(&payment, original, previous, d(6), 60).unwrap();
        let terms = FundingRelayTermsV2 {
            version: CONTRACT_VERSION,
            revision: CONTRACT_REVISION,
            contract_network: d(7),
            contract_ruleset: d(8),
            assignment: AssignmentId(d(9)),
            contract_anchor: NativeHash64(h(10).as_bytes()),
            relay_ruleset: d(11),
            relay_policy: d(12),
            payer_bond: point_at(13, 0),
            payer: PrincipalId(d(14)),
            refund_payload: d(5),
            funding_purpose: RelayFundingPurposeV2::CaseC,
            target,
            funding_outpoint: next,
            expected_amount: 60,
            template: RelayTemplateV2::NativeOp12NoCaseNoReceiptsV1,
            register_before_daa: 15,
            funding_admission_before_daa: 16,
            custody_until_daa: 17,
            metadata_fee_schedule: d(18),
            physical_custody_profile: d(19),
            max_metadata_fee: 20,
        };
        terms.validate_shape().unwrap();
        let verify = |origin, current, locked, t: &FundingRelayTermsV2| {
            check_paid_continuation(
                &payment,
                &payment.payload,
                native_assignment_outpoint_v2(origin),
                native_assignment_outpoint_v2(current),
                locked,
                t,
            )
        };
        verify(original, next, 60, &terms).unwrap();
        assert!(verify(original, next, 61, &terms).is_err());
        assert!(verify(original, point(&payment, 2), 7, &terms).is_err());
        let later = point_at(21, 1);
        verify(original, later, 50, &terms).unwrap();
        assert!(verify(previous, later, 50, &terms).is_err());
        assert!(verify(original, later, 50, &FundingRelayTermsV2 { refund_payload: d(4), ..terms }).is_err());
        assert!(verify(original, later, 50, &FundingRelayTermsV2 { expected_amount: 50, ..terms }).is_err());
        assert!(verify(original, later, 50, &FundingRelayTermsV2 { funding_outpoint: later, ..terms }).is_err());
        let mut other_receipt = payment.payload.clone();
        other_receipt.push(1);
        assert!(
            check_paid_continuation(
                &payment,
                &other_receipt,
                native_assignment_outpoint_v2(original),
                native_assignment_outpoint_v2(later),
                50,
                &terms
            )
            .is_err()
        );
    }

    #[test]
    fn partial_case_debit_and_ordinary_fee_both_require_all_for_the_exact_two_entries() {
        use kaspa_txscript::{MLDSA87_TX_CONTEXT, script_builder::ScriptBuilder};
        use libcrux_ml_dsa::ml_dsa_87;
        let pair = ml_dsa_87::generate_key_pair([43; 32]);
        let key = pair.verification_key.as_ref();
        let owner = p2pkh_mldsa87_spk(&kaspa_hashes::blake2b_512_address_payload(key).as_bytes());
        let debit = UtxoEntry::new(100, owner.clone(), 1, false);
        let fee = UtxoEntry::new(7, owner.clone(), 2, false);
        let inputs =
            [3, 4].map(|i| TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(i), 0), vec![], 0, 1)).to_vec();
        let outputs = vec![TransactionOutput::new(12, p2pkh_mldsa87_spk(&[5; 64])), TransactionOutput::new(88, owner)];
        let tx = Transaction::new(TX_VERSION, inputs, outputs, 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![12]);
        let hashes = partial_hashes(&tx, &debit, &fee);
        let mut signed = tx.clone();
        for (input, digest) in signed.inputs.iter_mut().zip(hashes) {
            let sig = ml_dsa_87::sign(&pair.signing_key, digest.as_byte_slice(), MLDSA87_TX_CONTEXT, [1; 32]).unwrap();
            let mut data = sig.as_ref().to_vec();
            data.push(SIG_HASH_ALL.to_u8());
            input.signature_script = ScriptBuilder::new().add_data(&data).unwrap().add_data(key).unwrap().drain();
        }
        signed.finalize();
        let storage = tx.mass();
        check_partial(&tx, &signed, key, hashes, storage).unwrap();
        let (changed, submitted) = (tx.clone(), signed.clone());
        changed.set_mass(storage + 1);
        submitted.set_mass(storage + 1);
        assert!(check_partial(&changed, &submitted, key, hashes, storage).is_err());
        assert_eq!(registration::all_unlock(&signed.inputs[0].signature_script).unwrap().0, key);
        assert!(registration::all_unlock(&signed.inputs[0].signature_script[1..]).is_err());
        assert!(check_partial(&tx, &signed, key, partial_hashes(&tx, &fee, &debit), storage).is_err());
        for i in 0..2 {
            let mut wrong = signed.clone();
            wrong.inputs[i].signature_script[3 + SIGNATURE_BYTES] = 0x82;
            assert!(registration::all_unlock(&wrong.inputs[i].signature_script).is_err());
            assert!(check_partial(&tx, &wrong, key, hashes, storage).is_err());
        }
    }

    #[test]
    fn scoped_case_reopens_spent_debit_and_sponsor_with_exact_fee_or_change() {
        use kaspa_consensus_core::{config::params::SIMNET_PARAMS, mass::UtxoCell};
        use kaspa_txscript::{MLDSA87_TX_CONTEXT, script_builder::ScriptBuilder};
        use libcrux_ml_dsa::ml_dsa_87;
        let payer = ml_dsa_87::generate_key_pair([43; 32]);
        let sponsor = ml_dsa_87::generate_key_pair([48; 32]);
        let owner = |key: &[u8; PUBKEY_BYTES]| p2pkh_mldsa87_spk(&kaspa_hashes::blake2b_512_address_payload(key).as_bytes());
        let locked = UtxoEntry::new(90_000_000, owner(payer.verification_key.as_ref()), 6, false);
        let entry = UtxoEntry::new(10_000_000, owner(sponsor.verification_key.as_ref()), 8, false);
        let point = |n| TransactionOutpoint::new(Hash64::from_u64_word(n), 0);
        for fee in [entry.amount, 1_000_000] {
            let mut tx = unsigned_partial(
                (point(1), locked.amount, &locked.script_public_key),
                (Hash64::from_u64_word(3), 20_000_000, 70_000_000),
                &[1, 0, 176, 2, 0, 1, 0, 12],
                (point(2), &entry, fee),
            )
            .unwrap();
            let cells = [UtxoCell::from(&locked), UtxoCell::from(&entry)];
            let storage = selected::fee::partial_storage(&SIMNET_PARAMS, &mut tx, cells, fee).unwrap();
            tx.set_mass(storage);
            let hashes = partial_hashes(&tx, &locked, &entry);
            for ((input, hash), pair) in tx.inputs.iter_mut().zip(hashes).zip([&payer, &sponsor]) {
                let signature = ml_dsa_87::sign(&pair.signing_key, hash.as_byte_slice(), MLDSA87_TX_CONTEXT, [1; 32]).unwrap();
                let mut data = signature.as_ref().to_vec();
                data.push(SIG_HASH_ALL.to_u8());
                input.signature_script =
                    ScriptBuilder::new().add_data(&data).unwrap().add_data(pair.verification_key.as_slice()).unwrap().drain();
            }
            tx.finalize();
            let entries = [locked.clone(), entry.clone()];
            let verify = |tx: &Transaction, coins: &[UtxoEntry]| scoped_fee(&SIMNET_PARAMS, 8, tx, coins);
            assert_eq!(verify(&tx, &entries).unwrap(), fee);
            assert!(verify(&tx, &entries[..1]).is_err());
            for i in 0..2 {
                let mut other = entries.clone();
                other[i].amount += 1;
                assert!(verify(&tx, &other).is_err());
                let mut future = entries.clone();
                future[i].block_daa_score = 9;
                assert!(verify(&tx, &future).is_err());
                let mut wrong = tx.clone();
                wrong.inputs[i].signature_script[3] ^= 1;
                wrong.finalize();
                assert!(verify(&wrong, &entries).is_err());
            }
            let mut coinbase = entries.clone();
            coinbase[0].is_coinbase = true;
            assert!(verify(&tx, &coinbase).is_err());
            let wrong = tx.clone();
            wrong.set_mass(storage + 1);
            assert!(verify(&wrong, &entries).is_err());
            if fee != entry.amount {
                tx.outputs[2].script_public_key = locked.script_public_key.clone();
                tx.finalize();
                assert!(verify(&tx, &entries).is_err());
            }
        }
    }

    #[test]
    fn exact_case_resume_checks_the_recorded_gross_including_the_metadata_debit() {
        let input = TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(8), 0), vec![1], 0, 1);
        let tx = Transaction::new(TX_VERSION, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![14]);
        let fees = Fees::new(40, 0, 40, 40).unwrap().plan_registration_charge(35).unwrap();
        assert_eq!(fees.credited_tip(), 5);
        check_saved_carrier(&tx, &tx, fees, 40).unwrap();
        assert!(check_saved_carrier(&tx, &tx, fees, 39).is_err());
        let changed = tx.clone();
        changed.set_mass(1);
        assert!(check_saved_carrier(&tx, &changed, fees, 40).is_err());
    }

    #[test]
    fn selected_case_carrier_requires_saved_unlock_and_mass_even_with_the_same_id() {
        let input = TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(8), 0), vec![1], 0, 1);
        let saved = Transaction::new(TX_VERSION, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![12]);
        exact(&saved, &saved).unwrap();
        let mut changed = saved.clone();
        changed.inputs[0].signature_script[0] = 2;
        changed.finalize();
        assert_eq!(saved.id(), changed.id());
        assert!(exact(&saved, &changed).is_err());
        let changed = saved.clone();
        changed.set_mass(1);
        assert!(exact(&saved, &changed).is_err());
    }
}
