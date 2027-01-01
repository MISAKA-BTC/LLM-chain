//! Reconcile a historical op12 with all its accepted first responses.
//! Replay every input script. Native validation owns the reservation overlay.
//! Here, price only literal openings and keep ordinary change outside C.
use super::*;
mod duties;
use kaspa_consensus_core::{
    constants::MAX_SOMPI,
    palw_positive_assignment_resources_v2::{AssignmentCaseFeeScheduleV2, AssignmentSourcePolicyV2},
    palw_positive_court_v2::coordinator::native_body::{
        MAX_BODY_BYTES_V2, MAX_EXACT_RELATIONS_V2, MAX_OPAQUE_BYTES_V2, MAX_SIGNATURES_V2, NativeBodyLimitsV2, scan_native_body_v2,
    },
    palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
};
use misaka_palw_positive_contract::rows::AcceptedMaterial;

#[derive(Clone, Copy)]
struct Cursor {
    point: NativeOutpoint,
    value: u64,
    owner: Hash64,
}

// No single-sponsor, P2PKH or present-day mempool minimum on the
// ordinary suffix. Compare its fee independently with the whole body.
fn check_spend(
    tx: &Transaction,
    entries: &[UtxoEntry],
    cursor: Cursor,
    created: AcceptedOrigin,
    recipient: Hash64,
    payees: usize,
) -> io::Result<(Cursor, u64)> {
    let next = case_tail(tx, cursor.point, payees)?;
    let (locked, ordinary) = entries.split_first().ok_or_else(held)?;
    if entries.len() != tx.inputs.len()
        || cursor.point.transaction != created.carrier_transaction
        || locked.block_daa_score != created.accepted_daa
        || locked.is_coinbase
        || locked.amount != cursor.value
        || p2pkh_mldsa87_payload(&locked.script_public_key) != Some(cursor.owner)
        || next.script_public_key != locked.script_public_key
        || entries.iter().any(|coin| coin.amount == 0)
        || tx.outputs.iter().any(|o| o.value == 0)
        || tx.outputs[..payees].iter().any(|o| p2pkh_mldsa87_payload(&o.script_public_key) != Some(recipient))
    {
        return Err(held());
    }
    let external = ordinary.iter().try_fold(0u64, |n, coin| n.checked_add(coin.amount)).ok_or_else(held)?;
    let gross = cursor.value.checked_add(external).filter(|&n| n <= MAX_SOMPI).ok_or_else(held)?;
    let actual_fee = tx.outputs.iter().try_fold(gross, |n, o| n.checked_sub(o.value)).ok_or_else(held)?;
    let external_fee = tx.outputs[payees + 1..].iter().try_fold(external, |n, o| n.checked_sub(o.value)).ok_or_else(held)?;
    if actual_fee != external_fee {
        return Err(held());
    }
    Ok((Cursor { point: point(tx, u32::try_from(payees).map_err(|_| capacity())?), value: next.value, ..cursor }, actual_fee))
}

fn response_amount(case: Hash64, tx: &Transaction, limit: u64, fees: &AssignmentCaseFeeScheduleV2) -> io::Result<(u64, u64)> {
    let body = tx.payload.strip_prefix(&[1, 0, 176]).ok_or_else(held)?;
    let limits = NativeBodyLimitsV2 {
        max_body_bytes: limit.min(MAX_BODY_BYTES_V2),
        max_opaque_bytes: MAX_OPAQUE_BYTES_V2,
        max_exact_relations: MAX_EXACT_RELATIONS_V2,
        max_signatures: MAX_SIGNATURES_V2,
    };
    let summary = scan_native_body_v2(body, limits).map_err(|_| held())?;
    if summary.kind != 4 || PositiveSourcePaymentV2::source_response_duty_v2(case, tx).is_none() {
        return Err(held());
    }
    Ok((summary.opaque_bytes, fees.source_unit_due(summary.opaque_bytes).map_err(|_| held())?))
}

pub(super) struct History {
    cursor: Cursor,
    policy: AssignmentSourcePolicyV2,
    tariff: AssignmentCaseFeeScheduleV2,
    case: Hash64,
    recipient: Hash64,
    opening_bytes_left: u64,
    history_bytes_left: u64,
    catalog: u64,
    duties: Vec<duties::Due>,
    unpaid: [u8; 64],
}

impl History {
    pub(super) fn new(
        s: &Selected,
        f: &FundingRow,
        policy: AssignmentSourcePolicyV2,
        tariff: AssignmentCaseFeeScheduleV2,
    ) -> io::Result<Self> {
        let basis = s.basis.ok_or_else(held)?;
        let Charge::Unpaid { response, .. } = s.charge else { return Err(held()) };
        if basis.paid.units > policy.max_responses || basis.tariff != tariff || tariff.id() != f.basis.schedule {
            return Err(held());
        }
        Ok(Self {
            cursor: Cursor {
                point: f.original_outpoint,
                value: f.initial_locked,
                owner: Hash64::from_bytes(f.consent.refund_payload.0),
            },
            case: s.case,
            recipient: s.recipient,
            opening_bytes_left: basis.paid.opening_bytes,
            history_bytes_left: policy.max_history_bytes,
            catalog: basis.catalog.units,
            duties: Vec::new(),
            unpaid: response.digest.as_bytes(),
            policy,
            tariff,
        })
    }

    pub(super) fn spend(
        &mut self,
        params: &Params,
        room: &mut Room,
        tx: &Transaction,
        entries: Vec<UtxoEntry>,
        before: &PalwStateCarriageVerifiedV1,
        (created, paid): (AcceptedOrigin, AcceptedOrigin),
        receipts: &[AcceptedMaterial],
    ) -> io::Result<()> {
        let bytes = borsh::object_length(&entries).map_err(|_| capacity())? as u64;
        let points = tx.inputs.len().checked_mul(size_of::<TransactionOutpoint>()).ok_or_else(capacity)?;
        let heap = entries
            .native_heap_v1("historical op12 inputs")
            .bytes()
            .and_then(|n| n.checked_add(points as u64))
            .and_then(|n| n.checked_add(std::mem::size_of_val(receipts) as u64))
            .ok_or_else(capacity)?;
        let work = self.policy.work.source_preparation_read_work_v2(bytes).map_err(|_| capacity())?;
        let signatures =
            tx.inputs.iter().try_fold(0u64, |n, input| n.checked_add(u64::from(input.sig_op_count.max(1)))).ok_or_else(capacity)?;
        let checks = self
            .policy
            .work
            .charge(AssignmentWorkQuantitiesV2 {
                codec_steps: 0,
                hash_bytes: 0,
                signatures,
                elements: 0,
                terms: 0,
                io_bytes: 0,
                controls: 0,
            })
            .map_err(|_| capacity())?;
        room.reserve(0, heap, bytes, work.checked_add(checks).ok_or_else(capacity)?, 0)?;
        let (next, _) = check_spend(tx, &entries, self.cursor, created, self.recipient, receipts.len())?;
        before.state.check_assignment_debit_points_v2(tx, Some(next.point)).map_err(|_| held())?;
        self.check_prefix(&before.state, room, tx, paid, receipts)?;
        sponsor::verify(params, Some(before), paid.accepted_daa, tx, entries, sponsor::Inputs::All)?;
        self.cursor = next;
        Ok(())
    }

    pub(super) async fn responses(
        &mut self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        pin: (Hash64, u64, u64),
        room: &mut Room,
        (paid, payment): (&Transaction, AcceptedOrigin),
        receipts: &[AcceptedMaterial],
    ) -> io::Result<()> {
        let scratch = std::mem::size_of_val(receipts) as u64;
        for (index, receipt) in receipts.iter().enumerate() {
            let (request, unit, data_bytes) = duties::original(&mut self.duties, *receipt, payment)?;
            let at = receipt.origin;
            let position = Position {
                transaction: Hash64::from_bytes(at.carrier_transaction.0),
                accepting_block: Hash64::from_bytes(at.accepting_block.0),
                accepted_daa: at.accepted_daa,
                accepted_blue_score: at.accepted_blue_score,
                tx_ordinal: at.accepted_tx_ordinal,
            };
            let expected = paid.outputs.get(index).ok_or_else(held)?.value;
            accepted_at(client, params, pin, &position, |carrier, response| {
                if carrier.as_bytes() != at.carrier_block.0 {
                    return Err(held());
                }
                let bytes = transaction_estimated_serialized_size(response);
                let heap = response.native_heap_v1("historical op4").bytes().ok_or_else(capacity)?;
                let work = self
                    .policy
                    .work
                    .charge(AssignmentWorkQuantitiesV2 {
                        codec_steps: response.payload.len() as u64,
                        hash_bytes: bytes,
                        signatures: 0,
                        elements: 1,
                        terms: 0,
                        io_bytes: bytes,
                        controls: 1,
                    })
                    .map_err(|_| capacity())?;
                let scratch =
                    scratch.checked_add(heap).and_then(|n| n.checked_add(response.payload.len() as u64)).ok_or_else(capacity)?;
                room.reserve(0, scratch, bytes, work, 0)?;
                let (length, amount) = response_amount(self.case, response, self.policy.max_native_body_bytes, &self.tariff)?;
                if expected != amount
                    || PositiveSourcePaymentV2::source_delivery_data_bytes_v2(
                        &request,
                        response,
                        unit,
                        self.catalog,
                        length,
                        params.palw_prompt_ids_form_v1(),
                    ) != Some(data_bytes)
                {
                    return Err(held());
                }
                self.opening_bytes_left = self.opening_bytes_left.checked_sub(length).ok_or_else(held)?;
                self.history_bytes_left =
                    self.history_bytes_left.checked_sub((response.payload.len() - 3) as u64).ok_or_else(capacity)?;
                Ok(())
            })
            .await?;
        }
        Ok(())
    }

    pub(super) fn finish(self, f: &FundingRow) -> io::Result<()> {
        if !duties::complete(&self.duties)
            || self.opening_bytes_left != 0
            || f.current_outpoint != Some(self.cursor.point)
            || f.initial_locked.checked_sub(self.cursor.value) != Some(f.fee.paid)
        {
            return Err(held());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_rpc_core::{RpcOptionalTransaction, RpcOptionalTransactionInputVerboseData};

    #[test]
    fn historical_batch_keeps_fee_sponsors_separate_from_both_service_outputs() {
        let h = Hash64::from_u64_word;
        let spk = |i| p2pkh_mldsa87_spk(&h(i).as_bytes());
        let input = |i| TransactionInput::new(TransactionOutpoint::new(h(i), 0), vec![1], 0, 1);
        let output = |n, i| TransactionOutput::new(n, spk(i));
        let mut tx = Transaction::new(
            TX_VERSION,
            vec![input(1), input(2), input(3)],
            vec![output(7, 4), output(9, 4), output(84, 1), output(11, 3), output(6, 2)],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![],
        );
        let entries =
            [UtxoEntry::new(100, spk(1), 8, false), UtxoEntry::new(8, spk(2), 1, false), UtxoEntry::new(15, spk(3), 3, false)];
        let created = AcceptedOrigin {
            accepting_block: NativeHash64(h(6).as_bytes()),
            carrier_block: NativeHash64(h(5).as_bytes()),
            carrier_transaction: NativeHash64(h(1).as_bytes()),
            accepted_tx_ordinal: 1,
            event_ordinal: 0,
            accepted_daa: 8,
            accepted_blue_score: 10,
        };
        let previous =
            Cursor { point: NativeOutpoint { transaction: created.carrier_transaction, index: 0 }, value: 100, owner: h(1) };
        let mut row = RpcOptionalTransaction::from(&tx);
        for (input, coin) in row.inputs.iter_mut().zip(&entries) {
            input.verbose_data = Some(RpcOptionalTransactionInputVerboseData { utxo_entry: Some(coin.clone().into()) });
        }
        assert!(InputScope::HistoricalCase(100).allows(3, 3));
        assert!(!InputScope::HistoricalCase(100).allows(3, 2));
        assert!(!InputScope::Exact(3).allows(3, 3));
        let spent = populated_entries(row.clone(), &tx).unwrap();
        let (next, fee) = check_spend(&tx, &spent, previous, created, h(4), 2).unwrap();
        assert_eq!((next.point.index, next.value, fee), (2, 84, 6));
        row.inputs[2].verbose_data = None;
        assert!(source_history_unavailable(&populated_entries(row, &tx).unwrap_err()));
        assert!(check_spend(&tx, &spent, previous, created, h(3), 2).is_err());
        assert!(check_spend(&tx, &spent, previous, AcceptedOrigin { accepted_daa: 9, ..created }, h(4), 2).is_err());
        // The same gross fee cannot move a sompi out of C into external change.
        tx.outputs[2].value -= 1;
        tx.outputs[3].value += 1;
        assert!(check_spend(&tx, &spent, previous, created, h(4), 2).is_err());
        tx.outputs[2].value += 1;
        tx.outputs[3].value = 18;
        assert!(check_spend(&tx, &spent, previous, created, h(4), 2).is_err());
        tx.outputs[3].value = 11;
        sponsor::windows(&tx, &spent, 9, 0).unwrap();
        tx.inputs[2] = input(2);
        assert!(sponsor::windows(&tx, &spent, 9, 0).is_err());
    }

    #[test]
    fn historical_response_uses_literal_opening_length_and_case_not_outer_bytes() {
        use kaspa_consensus_core::palw_positive_court_v2::coordinator::native_body::{
            PositiveNativeBodyV2, PositiveNativeOperationV2,
        };
        use misaka_palw_positive_contract::identity::{CaseId, Digest, RequestId};
        let h = Hash64::from_u64_word;
        let tariff = AssignmentCaseFeeScheduleV2 {
            version: 2,
            revision: 1,
            admission: 1,
            per_source_unit: 7,
            per_source_opening_byte: 2,
            per_checked_relation: 1,
            per_record_byte: 1,
            capital_per_retained_byte: 1,
        };
        let body = PositiveNativeBodyV2 {
            version: 2,
            revision: 1,
            operation: PositiveNativeOperationV2::SourceResponse {
                case: CaseId(Digest(h(5).as_bytes())),
                request: RequestId(Digest(h(8).as_bytes())),
                response: vec![1; 19],
            },
        };
        let mut payload = vec![1, 0, 176];
        borsh::to_writer(&mut payload, &body).unwrap();
        let limit = (payload.len() - 3) as u64;
        let tx = Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
        assert_eq!(response_amount(h(5), &tx, limit, &tariff).unwrap(), (19, 45));
        assert!(response_amount(h(4), &tx, limit, &tariff).is_err());
        assert!(response_amount(h(5), &tx, limit - 1, &tariff).is_err());
    }
}
