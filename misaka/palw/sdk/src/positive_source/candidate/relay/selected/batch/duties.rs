//! op4 commits to the request ID, not its accepted position. Recover
//! the original op3 from the paid rows committed immediately after the
//! last debit. A later overlapping request is not a substitute.
use super::*;
use kaspa_consensus_core::palw_settlement_once_v1::{PALW_SETTLEMENT_ONCE_TABLE_V1, PalwSettlementObligationV1};
use kaspa_consensus_core::palw_state_v2::PalwChainStateV2;
use misaka_palw_positive_contract::{
    identity::principal,
    messages::{SourceKind, SourceRequest},
    native::{KERNEL_AUX_TABLE, NativeRowKey},
    rows::{NativeRowBody, NativeRowValue, ServiceReceiptRow},
};
use registration::case::posted;

pub(super) struct Due {
    row: ServiceReceiptRow,
    marker_key: [u8; 64],
    debit: (TransactionOutpoint, u64),
    request: Option<SourceRequest>,
}

// The final committed payment state still has all once markers.
// Compare each with its own actual first input and worker output, and
// verify that neither the marker nor a paid row predates this spend.
impl Due {
    fn confirm(&self, response: AcceptedMaterial, row: ServiceReceiptRow, debit: (TransactionOutpoint, u64)) -> io::Result<()> {
        if self.row != row || row.response != response || self.debit != debit {
            return Err(held());
        }
        Ok(())
    }

    fn check_prefix(
        &self,
        prior: Option<ServiceReceiptRow>,
        marked: bool,
        response: AcceptedMaterial,
        payment: AcceptedOrigin,
        debit: (TransactionOutpoint, u64),
    ) -> io::Result<()> {
        if self.debit != debit || self.row.response != response || self.row.settlement.ok_or_else(held)?.origin != payment {
            return Err(held());
        }
        let unpaid = posted::unpaid_before(prior, marked, response, payment.accepting_block, payment.accepted_tx_ordinal)?;
        if unpaid.is_some_and(|old| old != (ServiceReceiptRow { settlement: None, ..self.row })) {
            return Err(held());
        }
        Ok(())
    }
}

fn literal(m: AcceptedMaterial) -> bool {
    m.origin.event_ordinal == 0
        && m.origin.accepted_tx_ordinal != 0
        && m.origin.carrier_block != m.origin.accepting_block
        && m.digest.0 == m.origin.carrier_transaction.0
}

fn covers(request: SourceRequest, row: &ServiceReceiptRow, contract: Digest, max_units: u64) -> bool {
    request.case == row.case
        && request.contract == contract
        && request.kind == row.kind
        && request.source == row.source
        && (request.first..request.end).contains(&row.unit)
        && request.end - request.first <= max_units
}

// Each selected row is matched exactly once. A failed read discards
// this local projection. Never persist a consumption bit or derive it
// from a later balance.
pub(super) fn complete(dues: &[Due]) -> bool {
    dues.iter().all(|due| due.request.is_none())
}

pub(super) fn original(
    dues: &mut [Due],
    response: AcceptedMaterial,
    payment: AcceptedOrigin,
) -> io::Result<(SourceRequest, u64, u64)> {
    let index = dues.binary_search_by_key(&response.digest.0, |d| d.row.response.digest.0).map_err(|_| held())?;
    let due = &mut dues[index];
    if due.row.response != response || due.row.settlement.ok_or_else(held)?.origin != payment {
        return Err(held());
    }
    Ok((due.request.take().ok_or_else(held)?, due.row.unit, due.row.bytes))
}

fn prior_response(funded: AcceptedOrigin, response: AcceptedMaterial, paid: AcceptedOrigin, unpaid: [u8; 64]) -> bool {
    literal(response)
        && response.digest.0 != unpaid
        && assignment_tx_precedes_v2(funded, response.origin)
        && assignment_tx_precedes_v2(response.origin, paid)
}

fn reserve_index(room: &mut Room, schedule: &AssignmentWorkScheduleV2) -> io::Result<()> {
    let n = room.units;
    let heap = n.checked_mul(size_of::<Due>() as u64).ok_or_else(capacity)?;
    // Two in-place sorts, two lookups per response and bounded
    // scans for grouping, deduplication and final reconciliation.
    let bits = u64::from(u64::BITS - n.leading_zeros());
    let elements = n.checked_mul(6 * bits + 5).ok_or_else(capacity)?;
    let work = schedule
        .charge(AssignmentWorkQuantitiesV2 {
            codec_steps: 0,
            hash_bytes: 0,
            signatures: 0,
            elements,
            terms: 0,
            io_bytes: 0,
            controls: 0,
        })
        .map_err(|_| capacity())?;
    room.reserve(heap, 0, 0, work, 0)
}

impl History {
    pub(super) fn check_prefix(
        &self,
        state: &PalwChainStateV2,
        room: &mut Room,
        tx: &Transaction,
        payment: AcceptedOrigin,
        receipts: &[AcceptedMaterial],
    ) -> io::Result<()> {
        let aux = &state.kernel_route_state_v1().ok_or_else(held)?.aux;
        let debit = tx.inputs.first().ok_or_else(held)?.previous_outpoint;
        for (i, &response) in receipts.iter().enumerate() {
            let index = self.duties.binary_search_by_key(&response.digest.0, |d| d.row.response.digest.0).map_err(|_| held())?;
            let due = &self.duties[index];
            let key = NativeRowBody::ServiceReceipt(due.row).key().encode();
            let raw = aux.get(&(KERNEL_AUX_TABLE, key.clone()));
            let bytes = key
                .len()
                .checked_add(due.marker_key.len())
                .and_then(|n| n.checked_add(raw.map_or(0, Vec::len)))
                .ok_or_else(capacity)?;
            reserve_read(room, &self.policy.work, bytes)?;
            let prior = match raw {
                Some(bytes) => {
                    let NativeRowBody::ServiceReceipt(row) = NativeRowValue::decode(&key, bytes).map_err(|_| held())?.body else {
                        return Err(held());
                    };
                    Some(row)
                }
                None => None,
            };
            let posted = aux.contains_key(&(PALW_SETTLEMENT_ONCE_TABLE_V1, due.marker_key.to_vec()));
            let output = tx.outputs.get(i).ok_or_else(held)?;
            due.check_prefix(prior, posted, response, payment, (debit, output.value))?;
        }
        Ok(())
    }

    // Intermediate op12 batches must post every first response and
    // once marker in that exact child, not merely by the last payment.
    pub(in super::super) fn check_postings(
        &self,
        state: &PalwChainStateV2,
        room: &mut Room,
        input: &CaseRelayInputsV2,
        receipts: &[AcceptedMaterial],
    ) -> io::Result<()> {
        let aux = &state.kernel_route_state_v1().ok_or_else(held)?.aux;
        let schedule = &self.policy.work;
        let bits = u64::from(usize::BITS - self.duties.len().leading_zeros());
        let work = schedule
            .charge(AssignmentWorkQuantitiesV2 {
                elements: bits.checked_mul(receipts.len() as u64).ok_or_else(capacity)?,
                codec_steps: 0,
                hash_bytes: 0,
                signatures: 0,
                terms: 0,
                io_bytes: 0,
                controls: 0,
            })
            .map_err(|_| capacity())?;
        room.reserve(0, std::mem::size_of_val(receipts) as u64, 0, work, 0)?;
        let assignment = input.assignment.id();
        for response in receipts {
            let index = self.duties.binary_search_by_key(&response.digest.0, |d| d.row.response.digest.0).map_err(|_| held())?;
            let due = &self.duties[index];
            let key = NativeRowBody::ServiceReceipt(due.row).key();
            let body = committed_body(state, room, schedule, key)?;
            let NativeRowBody::ServiceReceipt(row) = body else { return Err(held()) };
            let raw = aux.get(&(PALW_SETTLEMENT_ONCE_TABLE_V1, due.marker_key.to_vec())).ok_or_else(missing_history)?;
            reserve_read(room, schedule, due.marker_key.len().checked_add(raw.len()).ok_or_else(capacity)?)?;
            let obligation = PalwSettlementObligationV1::assignment_service_v2(assignment, response.digest, row.provider);
            let paid = row.settlement.ok_or_else(held)?;
            let debit = posted::posted_debit(Some(raw.as_slice()), obligation, paid.origin.accepted_daa)?;
            due.confirm(*response, row, debit)?;
        }
        Ok(())
    }

    fn index(
        &mut self,
        state: &PalwChainStateV2,
        room: &mut Room,
        input: &CaseRelayInputsV2,
        (artifact, prompt): (Digest, Digest),
    ) -> io::Result<()> {
        let case = input.case.case;
        let f = &input.funding;
        let mut left = self.catalog.min(self.policy.max_responses);
        if room.units > left {
            return Err(held());
        }
        reserve_index(room, &self.policy.work)?;
        let n = usize::try_from(room.units).map_err(|_| capacity())?;
        self.duties.try_reserve_exact(n).map_err(|_| capacity())?;
        if self.duties.capacity() > n {
            return Err(capacity());
        }
        let assignment = input.assignment.id();
        let provider = principal(&input.assignment.worker_key);
        let aux = &state.kernel_route_state_v1().ok_or_else(held)?.aux;
        // Match the native Case prefix, excluding kind, source and unit.
        let mut prefix =
            NativeRowKey::ServiceReceipt { case, kind: SourceKind::ArtifactInventory, source: Digest([0; 64]), unit: 0 }.encode();
        prefix.truncate(prefix.len() - 73);
        for ((table, key), raw) in aux.range((KERNEL_AUX_TABLE, prefix.clone())..) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            left = left.checked_sub(1).ok_or_else(capacity)?;
            let bytes = key.len().checked_add(raw.len()).ok_or_else(capacity)? as u64;
            room.reserve(0, 0, bytes, self.policy.work.source_preparation_read_work_v2(bytes).map_err(|_| capacity())?, 0)?;
            let NativeRowBody::ServiceReceipt(row) = NativeRowValue::decode(key, raw).map_err(|_| held())?.body else {
                return Err(held());
            };
            let Some(paid) = row.settlement else { continue };
            let root = match row.kind {
                SourceKind::ArtifactInventory => artifact,
                SourceKind::Input => prompt,
            };
            if self.duties.len() as u64 >= room.units
                || row.case != case
                || row.result != input.case.result
                || row.provider != provider
                || row.source != root
                || !literal(row.duty)
                || !literal(paid)
                || !assignment_tx_precedes_v2(f.funding_origin, row.duty.origin)
                || !assignment_tx_precedes_v2(row.duty.origin, row.response.origin)
                || !prior_response(f.funding_origin, row.response, paid.origin, self.unpaid)
            {
                return Err(held());
            }
            let obligation = PalwSettlementObligationV1::assignment_service_v2(assignment, row.response.digest, provider);
            let marker_key = obligation.id_v1();
            let raw = aux.get(&(PALW_SETTLEMENT_ONCE_TABLE_V1, marker_key.to_vec())).ok_or_else(missing_history)?;
            reserve_read(room, &self.policy.work, marker_key.len().checked_add(raw.len()).ok_or_else(capacity)?)?;
            let debit = posted::posted_debit(Some(raw.as_slice()), obligation, paid.origin.accepted_daa)?;
            self.duties.push(Due { row, marker_key, debit, request: None });
        }
        if self.duties.len() as u64 != room.units {
            return Err(held());
        }
        Ok(())
    }

    pub(in super::super) async fn load_duties(
        &mut self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        pin: (Hash64, u64, u64),
        room: &mut Room,
        input: &CaseRelayInputsV2,
        rotations: &rotation::Trace,
        roots: (Digest, Digest),
    ) -> io::Result<()> {
        let f = &input.funding;
        let at = f.last_settlement.ok_or_else(held)?.origin;
        let after =
            Box::pin(registration::after_settlement(client, params, Hash64::from_bytes(at.accepting_block.0), at.accepted_daa))
                .await?;
        rotations.last(&after, input, room, &self.policy.work)?;
        self.index(&after.state, room, input, roots)?;
        drop(after);

        // Fetch each literal request once. The original role signature and
        // eligibility still come from selected native replay, never today's key.
        self.duties.sort_unstable_by_key(|d| d.row.duty.digest.0);
        let mut left = self.policy.max_requests.min(self.policy.max_history_events.checked_sub(room.units).ok_or_else(capacity)?);
        let contract = input.case.service.id();
        for group in self.duties.chunk_by_mut(|a, b| a.row.duty.digest == b.row.duty.digest) {
            left = left.checked_sub(1).ok_or_else(capacity)?;
            let duty = group[0].row.duty;
            let unit = group[0].row.unit;
            let pos = checked_position(f.funding_origin, duty.origin, at.accepted_daa)?;
            let (_, _, request) = accepted_at(client, params, pin, &pos, |carrier, tx| {
                let body = tx.payload.strip_prefix(&[1, 0, 176]).ok_or_else(held)?.len() as u64;
                if carrier.as_bytes() != duty.origin.carrier_block.0 || body > self.policy.max_native_body_bytes {
                    return Err(held());
                }
                self.history_bytes_left = self.history_bytes_left.checked_sub(body).ok_or_else(capacity)?;
                let bytes = transaction_estimated_serialized_size(tx);
                let heap = tx.native_heap_v1("historical op3").bytes().ok_or_else(capacity)?;
                let work = self.policy.work.source_preparation_read_work_v2(bytes).map_err(|_| capacity())?;
                room.reserve(0, heap, bytes, work, 0)?;
                PositiveSourcePaymentV2::source_scope_for_unit_v2(self.case, tx, unit, self.catalog)
                    .map(|(req, _)| req)
                    .ok_or_else(held)
            })
            .await?;
            for due in group {
                if due.row.duty != duty || !covers(request, &due.row, contract, self.policy.max_units_per_request) {
                    return Err(held());
                }
                due.request = Some(request);
            }
        }
        self.duties.sort_unstable_by_key(|d| d.row.response.digest.0);
        if self.duties.windows(2).any(|pair| pair[0].row.response.digest == pair[1].row.response.digest) {
            return Err(held());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        palw_artifact::{PalwArtifactOperandV1, artifact_leaf_v1, artifact_root_v1, open_artifact_leaf_v1},
        palw_positive_court_v2::coordinator::native_body::{PositiveNativeBodyV2, PositiveNativeOperationV2},
        palw_prompt_ids_v1::PalwPromptIdsFormV1::MerkleV1,
    };
    use misaka_palw_positive_contract::identity::{CaseId, PrincipalId, ResultId};

    fn event(i: u8) -> AcceptedMaterial {
        AcceptedMaterial {
            digest: Digest([i; 64]),
            origin: AcceptedOrigin {
                accepting_block: NativeHash64([40; 64]),
                carrier_block: NativeHash64([39; 64]),
                carrier_transaction: NativeHash64([i; 64]),
                accepted_tx_ordinal: i.into(),
                event_ordinal: 0,
                accepted_daa: 12,
                accepted_blue_score: 17,
            },
        }
    }
    fn due() -> Due {
        let request = SourceRequest {
            version: 2,
            revision: 1,
            case: CaseId(Digest([7; 64])),
            contract: Digest([8; 64]),
            kind: SourceKind::ArtifactInventory,
            source: Digest([9; 64]),
            first: 0,
            end: 2,
        };
        Due {
            row: ServiceReceiptRow {
                case: request.case,
                kind: request.kind,
                source: request.source,
                unit: 1,
                result: ResultId(Digest([10; 64])),
                duty: event(1),
                response: event(2),
                provider: PrincipalId(Digest([11; 64])),
                bytes: 2,
                additional_work: 1,
                settlement: Some(event(3)),
            },
            marker_key: [12; 64],
            debit: (TransactionOutpoint::new(Hash64::from_u64_word(15), 1), 7),
            request: Some(request),
        }
    }

    #[test]
    fn intermediate_batch_requires_the_same_paid_row_and_once_debit_at_both_checkpoints() {
        let item = due();
        let row = item.row;
        let check = |r, debit| item.confirm(row.response, r, debit);
        check(row, item.debit).unwrap();
        assert!(check(ServiceReceiptRow { settlement: None, ..row }, item.debit).is_err());
        assert!(check(ServiceReceiptRow { settlement: Some(event(4)), ..row }, item.debit).is_err());
        assert!(check(ServiceReceiptRow { duty: event(6), ..row }, item.debit).is_err());
        assert!(check(row, (item.debit.0, item.debit.1 + 1)).is_err());
        assert!(check(row, (TransactionOutpoint::new(item.debit.0.transaction_id, 0), item.debit.1)).is_err());
    }

    #[test]
    fn historical_batch_allows_only_earlier_same_block_delivery_without_a_parent_receipt() {
        let mut d = due();
        let prior = ServiceReceiptRow { settlement: None, ..d.row };
        let paid = event(3).origin;
        let check =
            |d: &Due, row: Option<ServiceReceiptRow>, marked: bool, at| d.check_prefix(row, marked, d.row.response, at, d.debit);
        check(&d, None, false, paid).unwrap();
        assert!(check(&d, Some(prior), false, paid).is_err());
        assert!(check(&d, None, true, paid).is_err());
        for ordinal in [paid.accepted_tx_ordinal, paid.accepted_tx_ordinal + 1] {
            d.row.response.origin.accepted_tx_ordinal = ordinal;
            assert!(check(&d, None, false, paid).is_err());
        }
        d.row.response = event(2);
        d.row.duty.origin.accepting_block = NativeHash64([33; 64]);
        d.row.duty.origin.accepted_blue_score -= 1;
        d.row.response.origin.accepting_block = d.row.duty.origin.accepting_block;
        d.row.response.origin.accepted_blue_score -= 1;
        let original = ServiceReceiptRow { settlement: None, ..d.row };
        check(&d, Some(original), false, paid).unwrap();
        assert!(check(&d, None, false, paid).is_err());
        assert!(check(&d, Some(d.row), false, paid).is_err());
        assert!(check(&d, Some(original), true, paid).is_err());
        assert!(check(&d, Some(ServiceReceiptRow { additional_work: 5, ..original }), false, paid).is_err());
    }

    #[test]
    fn historical_batch_once_debit_belongs_to_the_exact_spend_and_output() {
        let d = due();
        let (coin, amount) = d.debit;
        let check = |response, payment, debit| d.check_prefix(None, false, response, payment, debit);
        check(event(2), event(3).origin, (coin, amount)).unwrap();
        assert!(check(event(2), event(3).origin, (TransactionOutpoint::new(coin.transaction_id, 2), amount)).is_err());
        assert!(check(event(2), event(3).origin, (coin, amount + 1)).is_err());
        assert!(check(event(1), event(3).origin, (coin, amount)).is_err());
        assert!(check(event(2), event(4).origin, (coin, amount)).is_err());
    }

    #[test]
    fn selected_prior_debits_require_distinct_literal_responses_before_their_own_payment() {
        let unpaid = event(7).digest.0;
        let eligible = |response, payment| prior_response(event(1).origin, response, event(payment).origin, unpaid);
        assert!(!eligible(event(5), 4));
        assert!(!eligible(event(7), 9));
        assert!(!eligible(event(1), 4));
        assert!(!eligible(AcceptedMaterial { digest: Digest([99; 64]), ..event(2) }, 4));
        assert!(eligible(event(2), 3));
        let mut next = due();
        next.row.response = event(4);
        next.row.settlement = Some(event(5));
        let mut rows = [due(), next];
        original(&mut rows, event(4), event(5).origin).unwrap();
        assert!(original(&mut rows, event(4), event(5).origin).is_err());
        assert!(original(&mut rows, event(4), event(6).origin).is_err());
        assert!(!complete(&rows));
        original(&mut rows, event(2), event(3).origin).unwrap();
        assert!(complete(&rows));
        // A new selected projection can replay the same bytes once.
        original(&mut [due()], event(2), event(3).origin).unwrap();
    }

    #[test]
    fn prior_delivery_index_reserves_one_row_per_paid_unit_before_sorting() {
        let rates = AssignmentWorkScheduleV2 {
            version: 2,
            revision: 1,
            per_codec_step: 1,
            per_hash_byte: 1,
            per_signature: 1,
            per_element: 2,
            per_term: 1,
            per_io_byte: 1,
            per_control: 1,
        };
        let heap = 2 * size_of::<Due>() as u64;
        let mut room = Room { heap, scratch: 0, bytes: 80, work: 68, units: 2 };
        reserve_index(&mut room, &rates).unwrap();
        assert_eq!((room.heap, room.work, room.units), (0, 0, 2));
        assert!(reserve_index(&mut room, &rates).is_err());
        for (bytes, work) in [(heap - 1, 68), (heap, 67)] {
            let mut limited = Room { heap: bytes, scratch: 0, bytes: 80, work, units: 2 };
            assert!(reserve_index(&mut limited, &rates).is_err());
            assert_eq!((limited.heap, limited.work), (bytes, work));
        }
    }

    #[test]
    fn prior_batch_requires_the_paid_row_and_both_original_positions() {
        let get = |dues: &mut [Due], response: AcceptedMaterial, paid: AcceptedOrigin| original(dues, response, paid);
        let paid = event(3).origin;
        let response = event(2);
        assert_eq!(get(&mut [due()], response, paid).unwrap().1, 1);
        assert_eq!(get(&mut [], response, paid).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(get(&mut [Due { request: None, ..due() }], response, paid).is_err());
        let mut fork = response;
        fork.origin.carrier_block = NativeHash64([38; 64]);
        assert!(get(&mut [due()], fork, paid).is_err());
        assert!(get(&mut [due()], response, event(4).origin).is_err());
        let mut malformed = event(1);
        assert!(literal(malformed));
        malformed.origin.event_ordinal = 1;
        assert!(!literal(malformed));
    }

    #[test]
    fn prior_batch_reopens_the_original_leaf_and_rejects_an_overlapping_duty() {
        let operands =
            [0, 2].map(|row_start| PalwArtifactOperandV1 { tensor_name: "weight".into(), layer: None, row_start, bytes: vec![3, 5] });
        let root = artifact_root_v1(&operands.iter().map(artifact_leaf_v1).collect::<Vec<_>>()).unwrap();
        let mut d = due();
        d.row.source = Digest(root.as_bytes());
        let req = SourceRequest { source: d.row.source, ..d.request.unwrap() };
        d.request = Some(req);
        let overlap = SourceRequest { first: 1, ..req };
        assert!(covers(req, &d.row, req.contract, 2));
        assert!(covers(overlap, &d.row, req.contract, 2));
        assert!(!covers(req, &d.row, Digest([33; 64]), 2));
        assert!(!covers(req, &d.row, req.contract, 1));
        assert!(!covers(SourceRequest { kind: SourceKind::Input, ..req }, &d.row, req.contract, 2));
        let raw = borsh::to_vec(&open_artifact_leaf_v1(&operands, 1).unwrap()).unwrap();
        let len = raw.len() as u64;
        let op = PositiveNativeOperationV2::SourceResponse { case: req.case, request: req.id(), response: raw };
        let mut payload = vec![1, 0, 176];
        borsh::to_writer(&mut payload, &PositiveNativeBodyV2 { version: 2, revision: 1, operation: op }).unwrap();
        let tx = Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
        let (original_request, unit, bytes) = original(&mut [d], event(2), event(3).origin).unwrap();
        let measured =
            |request, unit, length| PositiveSourcePaymentV2::source_delivery_data_bytes_v2(request, &tx, unit, 2, length, MerkleV1);
        assert_eq!(bytes, 2);
        assert_eq!(measured(&original_request, unit, len), Some(bytes));
        assert_ne!(measured(&original_request, unit, len), Some(len));
        assert_eq!(measured(&overlap, unit, len), None);
        assert_eq!(measured(&original_request, 0, len), None);
        assert_eq!(measured(&original_request, unit, len - 1), None);
    }
}
