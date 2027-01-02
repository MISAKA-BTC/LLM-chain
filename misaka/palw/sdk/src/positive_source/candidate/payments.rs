//! Compose existing CaseC op12 first receipts. A private opening, a
//! transport signature or a merely reserved unit is never a payment line.
use super::*;
use kaspa_consensus_core::{
    palw_positive_assignment_funds_v2::native_assignment_outpoint_v2,
    palw_positive_assignment_material_v2::AssignmentAdmissionMaterialViewV2,
    palw_positive_court_v2::coordinator::assignment_body::{
        AssignmentBodyLimitsV2, PositiveAssignmentNativeOperationV2, decode_assignment_body_v2, encode_assignment_body_v2,
    },
};
use misaka_palw_positive_contract::assignment::journal::AssignmentJournalRecordViewV2;

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CasePaymentLine {
    pub unit: u64,
    pub response: Receipt,
    pub amount: u64,
    pub carrier: Hash64,
    pub ordered_carrier_index: Option<u32>,
}

impl PaymentCandidate {
    pub fn payments(&self) -> &[CasePaymentLine] {
        &self.lines
    }

    pub fn continuation_index(&self) -> u32 {
        // Only built from the original contract's bounded u32 receipt list.
        self.lines.len().max(1) as u32
    }

    pub(super) fn first_amount(&self) -> u64 {
        self.lines.first().map_or(self.amount, |row| row.amount)
    }

    pub(super) fn expand_payments(&self, tx: &mut Transaction) -> io::Result<()> {
        if self.lines.is_empty() {
            return Ok(());
        }
        let mut seen = std::collections::HashSet::new();
        let mut prior = None;
        let mut total = 0u64;
        for line in &self.lines {
            if line.amount == 0
                || prior.is_some_and(|u| line.unit <= u)
                || !seen.insert(line.response.transaction)
                || line.response.digest != line.response.transaction
            {
                return Err(held());
            }
            total = total.checked_add(line.amount).ok_or_else(held)?;
            prior = Some(line.unit);
        }
        if total != self.amount || self.lines.len() < 2 || tx.outputs.first().is_none_or(|o| o.value != total) {
            return Err(held());
        }
        // Historical op12 pays output i for receipt i. Never combine
        // equal-priced units into one output, even for the same worker.
        let spk = p2pkh_mldsa87_spk(&self.recipient.as_bytes());
        tx.outputs.splice(0..1, self.lines.iter().map(|v| TransactionOutput::new(v.amount, spk.clone())));
        tx.finalize();
        Ok(())
    }

    pub(super) async fn rebuild(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        first: &Observation,
    ) -> io::Result<Option<Self>> {
        if self.lines.is_empty() {
            return selected_source_candidate(client, params, first).await;
        }
        let more: Vec<_> = self.lines.iter().skip(1).map(|row| row.unit).collect();
        Ok(selected_source_batch(client, params, first, &more).await?.map(|(c, _)| c))
    }
}

fn check_snapshot(first: &Selected, other: &Selected) -> io::Result<Receipt> {
    let Charge::Unpaid { response, .. } = other.charge else { return Err(held()) };
    same_account(first, other)?;
    if other.close.pending_fraud {
        return Err(held());
    }
    Ok(response)
}

pub(super) fn same_account(first: &Selected, other: &Selected) -> io::Result<()> {
    let mut normalized = *other;
    normalized.charge = first.charge;
    normalized.unit_amount = first.unit_amount;
    let basis = normalized.basis.as_mut().ok_or_else(held)?;
    basis.unit_opening_bytes = first.basis.ok_or_else(held)?.unit_opening_bytes;
    if normalized != *first {
        return Err(held());
    }
    Ok(())
}

/// Additional units must be strictly increasing within the same accepted
/// request. Use separate plans for unrelated Cases, payees or duties.
/// The caller can immediately use the individual path for a smaller set.
pub async fn selected_source_batch(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    first: &Observation,
    additional: &[u64],
) -> io::Result<Option<(PaymentCandidate, SourceScopeV2)>> {
    if additional.is_empty() {
        return selected_scoped_source_candidate(client, params, first).await;
    }
    let s = first.status.as_ref().map_err(|_| held())?;
    let Charge::Unpaid { duty, .. } = s.charge else { return Ok(None) };
    let count = additional.len().checked_add(1).ok_or_else(held)?;
    if params.genesis.hash != first.genesis
        || s.close.pending_fraud
        || additional[0] <= first.query.unit
        || !additional.windows(2).all(|w| w[0] < w[1])
        || count as u64 > s.basis.ok_or_else(held)?.unpaid.units
    {
        return Err(held());
    }
    let limits = {
        let input = Box::new(selected_relay_inputs(client, first, None).await?);
        let record = AssignmentJournalRecordViewV2::decode(&input.open_raw, input.open_raw.len() as u64).map_err(|_| held())?;
        let frame = record.frame();
        let (open, _) =
            AssignmentAdmissionMaterialViewV2::from_selected_open_v2(&input.assignment, &frame, &record).map_err(|_| held())?;
        let limits = AssignmentBodyLimitsV2::from_policy(&open.material.assignment_policy).map_err(|_| held())?;
        if input.assignment.id().0.0 != s.assignment.as_bytes()
            || input.case.case.0.0 != s.case.as_bytes()
            || input.case.result.0.0 != first.query.result.as_bytes()
            || native_assignment_outpoint_v2(input.funding.original_outpoint) != s.original
            || input.funding.current_outpoint.map(native_assignment_outpoint_v2) != s.current
            || input.funding.fee.remaining != s.fee_remaining
            || count > limits.max_settlement_receipts as usize
            || count as u64 > open.material.native_preimages.source_policy.max_responses
            || open.material.native_preimages.case_fees != s.basis.ok_or_else(held)?.tariff
        {
            return Err(held());
        }
        limits
    };
    let Some((mut candidate, scope)) = selected_scoped_source_candidate(client, params, first).await? else { return Ok(None) };
    let decode =
        |payload: &[u8]| decode_assignment_body_v2(payload.strip_prefix(&[1, 0, 176]).ok_or_else(held)?, limits).map_err(|_| held());
    let mut body = decode(&candidate.payload)?;
    let PositiveAssignmentNativeOperationV2::SettleAssignment { assignment, case: Some(case), receipts } = &mut body.operation else {
        return Err(held());
    };
    let response = check_snapshot(s, s)?;
    let line = |unit, response, c: &PaymentCandidate| CasePaymentLine {
        unit,
        response,
        carrier: c.carrier,
        ordered_carrier_index: c.ordered_carrier_index,
        amount: c.amount,
    };
    let mut seen = std::collections::HashSet::from([response.transaction]);
    let initial = line(first.query.unit, response, &candidate);
    candidate.lines.push(initial);
    for &unit in additional {
        let q = Query { unit, ..first.query };
        let report = selected_source_accounting(client, first.genesis, q).await?;
        let row = report.status.as_ref().map_err(|_| held())?;
        let response = check_snapshot(s, row)?;
        if !matches!(row.charge, Charge::Unpaid { duty: at, .. } if at == duty) || !seen.insert(response.transaction) {
            return Err(held());
        }
        let (next, origin) = selected_scoped_source_candidate(client, params, &report).await?.ok_or_else(held)?;
        let PositiveAssignmentNativeOperationV2::SettleAssignment { assignment: a, case: Some(c), receipts: mut items } =
            decode(&next.payload)?.operation
        else {
            return Err(held());
        };
        if a != *assignment || c != *case || items.len() != 1 || origin != scope {
            return Err(held());
        }
        receipts.push(items.pop().ok_or_else(held)?);
        candidate.lines.push(line(unit, response, &next));
        candidate.amount = candidate.amount.checked_add(next.amount).ok_or_else(held)?;
        if candidate.amount > s.unpaid.min(s.fee_remaining) {
            return Err(held());
        }
    }
    candidate.continuation = candidate.input_amount.checked_sub(candidate.amount).filter(|n| *n > 0).ok_or_else(held)?;
    candidate.payload.truncate(3);
    candidate.payload.extend(encode_assignment_body_v2(&body, limits).map_err(|_| held())?);
    if selected_source_accounting(client, first.genesis, first.query).await? != *first {
        return Err(held());
    }
    Ok(Some((candidate, scope)))
}

#[test]
fn first_receipts_have_distinct_output_indexes_and_one_continuation() {
    let h = Hash64::from_u64_word;
    let line = |unit: u64, amount: u64| CasePaymentLine {
        unit,
        amount,
        carrier: h(8),
        ordered_carrier_index: None,
        response: Receipt {
            digest: h(unit + 1),
            transaction: h(unit + 1),
            accepting_block: h(9),
            accepted_daa: 4,
            accepted_blue_score: 7,
            tx_ordinal: (unit + 1) as u32,
            event_ordinal: 0,
        },
    };
    let spk = p2pkh_mldsa87_spk(&h(1).as_bytes());
    let current = Transaction::new(
        TX_VERSION,
        vec![],
        vec![TransactionOutput::new(100, spk.clone())],
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        vec![2],
    );
    let mut c = PaymentCandidate {
        lines: vec![line(0, 7), line(2, 9)],
        carrier: h(8),
        ordered_carrier_index: None,
        debit: TransactionOutpoint::new(current.id(), 0),
        input_amount: 100,
        recipient: h(7),
        amount: 16,
        continuation: 84,
        payload: vec![1, 0, 176],
    };
    let build = |candidate: &PaymentCandidate, fee| {
        candidate.unsigned(&current, TransactionOutpoint::new(h(10), 0), &UtxoEntry::new(9, spk.clone(), 3, false), fee)
    };
    let tx = build(&c, 5).unwrap();
    assert_eq!(tx.outputs.iter().map(|o| o.value).collect::<Vec<_>>(), [7, 9, 84, 4]);
    assert_eq!(tx.outputs[c.continuation_index() as usize].script_public_key, spk);
    assert!(tx.id_is_current());
    assert_eq!(build(&c, 9).unwrap().outputs.len(), 3);
    let mut repeated = line(2, 9);
    repeated.response = c.lines[0].response;
    for bad in [repeated, line(0, 9), line(2, 0), line(2, 8), line(3, u64::MAX)] {
        c.lines[1] = bad;
        assert!(build(&c, 5).is_err());
    }
}
