//! Construct the existing single-receipt op12 payload for a local reader.
//! This is not a receipt, a signing authorization or an admission path.
use super::*;
use crate::{
    palw_positive_court_v2::coordinator::assignment_body::{PositiveAssignmentNativeBodyV2, PositiveAssignmentNativeOperationV2},
    palw_positive_source_geometry_v2::StoredUnitV2,
    palw_positive_source_read_v2::{SourceScopeKindV2, SourceScopeV2},
    palw_positive_source_v2::history::{request_body_data, response_body_data},
    palw_prompt_ids_v1::PalwPromptIdsFormV1,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use misaka_palw_positive_contract::rows::NativeHash64;

fn literal_source_body(tx: &Transaction) -> Option<&[u8]> {
    if tx.is_coinbase() || !tx.id_is_current() || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return None;
    }
    tx.payload.strip_prefix(&[1, 0, 176])
}

impl PositiveSourcePaymentV2 {
    /// Read the request actually cited by the selected response, which
    /// can differ from an overlapping query. The accepted carrier and
    /// original role signature must still be authenticated by the caller
    /// and native replay respectively. No authority follows from parsing.
    pub fn source_duty_for_unit_v2(case: Hash64, tx: &Transaction, unit: u64, catalog_units: u64) -> Option<Hash64> {
        Self::source_scope_for_unit_v2(case, tx, unit, catalog_units).map(|(request, _)| Hash64::from_bytes(request.id().0.0))
    }

    /// As above, retaining the original kind and source independently of
    /// the request range and any requester. The response must cite this ID.
    pub fn source_scope_for_unit_v2(
        case: Hash64,
        tx: &Transaction,
        unit: u64,
        catalog_units: u64,
    ) -> Option<(SourceRequest, SourceScopeV2)> {
        use misaka_palw_positive_contract::messages::SourceKind;
        let request = request_body_data(literal_source_body(tx)?).ok()?;
        request.validate(catalog_units).ok()?;
        if request.case.0.0 != case.as_bytes() || !(request.first..request.end).contains(&unit) {
            return None;
        }
        let kind = match request.kind {
            SourceKind::ArtifactInventory => SourceScopeKindV2::ArtifactInventory,
            SourceKind::Input => SourceScopeKindV2::Input,
        };
        Some((request, SourceScopeV2 { kind, source: Hash64::from_bytes(request.source.0) }))
    }

    /// Cross-check the actual member of an accepted range independently of
    /// the payment DTO. This checks the opening against the literal duty.
    /// The native reader still binds the Job, class, prefill and inventory.
    pub fn source_delivery_matches_unit_v2(
        request: &SourceRequest,
        response: &Transaction,
        unit: u64,
        catalog_units: u64,
        opening_bytes: u64,
        network: PalwPromptIdsFormV1,
    ) -> bool {
        Self::source_delivery_data_bytes_v2(request, response, unit, catalog_units, opening_bytes, network).is_some()
    }

    /// The service receipt stores the actual data length. The tariff
    /// instead prices the full canonical opening, including its path.
    /// Authenticate and measure both in the same bounded decode.
    pub fn source_delivery_data_bytes_v2(
        request: &SourceRequest,
        response: &Transaction,
        unit: u64,
        catalog_units: u64,
        opening_bytes: u64,
        network: PalwPromptIdsFormV1,
    ) -> Option<u64> {
        use crate::palw_positive_court_v2::coordinator::native_body::MAX_OPAQUE_BYTES_V2;
        let (id, raw) = response_body_data(request.case, literal_source_body(response)?).ok()?;
        if id != request.id()
            || raw.len() as u64 != opening_bytes
            || opening_bytes > MAX_OPAQUE_BYTES_V2
            || request.validate(catalog_units).is_err()
            || !(request.first..request.end).contains(&unit)
        {
            return None;
        }
        authentic_opening(request, unit, catalog_units, network, raw)
    }

    pub fn source_response_duty_v2(case: Hash64, tx: &Transaction) -> Option<Hash64> {
        let (id, _) = response_body_data(CaseId(Digest(case.as_bytes())), literal_source_body(tx)?).ok()?;
        Some(Hash64::from_bytes(id.0.0))
    }

    /// The operator has matched the unpaid receipt to an accepted op4.
    /// Keep the actual carrying block distinct from the accepting header.
    /// The native spend verifier will replay this response and its duty
    /// again against the selected prefix, including overlapping requests.
    pub fn source_payment_payload_v2(
        assignment: Hash64,
        case: Hash64,
        response: &Transaction,
        (carrier, accepting): (Hash64, Hash64),
        (daa, blue, ordinal): (u64, u64, u32),
        opening_bytes: u64,
    ) -> Option<Vec<u8>> {
        if [assignment, case, carrier, accepting].contains(&Hash64::default()) || carrier == accepting || ordinal == 0 {
            return None;
        }
        // Only scan the outer op4. The authenticated node read establishes
        // which original request owns this unit, not the caller's query id.
        let body = literal_source_body(response)?;
        let case = CaseId(Digest(case.as_bytes()));
        let (_, opening) = response_body_data(case, body).ok()?;
        if opening_bytes == 0 || opening.len() as u64 != opening_bytes {
            return None;
        }
        let receipt = source::source_material(AcceptedOrigin {
            accepting_block: NativeHash64(accepting.as_bytes()),
            carrier_block: NativeHash64(carrier.as_bytes()),
            carrier_transaction: NativeHash64(response.id().as_bytes()),
            accepted_daa: daa,
            accepted_blue_score: blue,
            accepted_tx_ordinal: ordinal,
            event_ordinal: 0,
        })
        .ok()?;
        let operation = PositiveAssignmentNativeOperationV2::SettleAssignment {
            assignment: AssignmentId(Digest(assignment.as_bytes())),
            case: Some(case),
            receipts: vec![receipt],
        };
        let mut payload = vec![1, 0, 176];
        borsh::to_writer(&mut payload, &PositiveAssignmentNativeBodyV2 { version: 2, revision: 1, operation }).ok()?;
        Some(payload)
    }
}

fn authentic_opening(request: &SourceRequest, unit: u64, catalog: u64, network: PalwPromptIdsFormV1, raw: &[u8]) -> Option<u64> {
    use crate::{
        palw_artifact::verify_artifact_opening_v1,
        palw_prompt_ids_v1::{prompt_ids_tile_count_v1, prompt_token_ids_match_v1, verify_prompt_ids_opening_v1},
    };
    use misaka_palw_positive_contract::messages::SourceKind;
    let root = Hash64::from_bytes(request.source.0);
    let valid_count = |n| request.end <= n && n <= catalog;
    // Held classes use tiles even on a flat network. Only the authenticated
    // root of the original op3 can match. A flat list covers just unit zero.
    if let Ok((index, data)) = StoredUnitV2::decode_opening(PalwPromptIdsFormV1::MerkleV1, 0, request, raw)
        && index == unit
    {
        match &data {
            StoredUnitV2::Artifact(a) => {
                if !valid_count(u64::from(a.leaf_count)) || verify_artifact_opening_v1(a, root).is_err() {
                    return None;
                }
                return measured(&data, raw);
            }
            StoredUnitV2::Input(t) => {
                if prompt_ids_tile_count_v1(u64::from(t.prompt_token_count)).is_some_and(valid_count)
                    && verify_prompt_ids_opening_v1(&root, t.prompt_token_count, t).is_ok()
                {
                    return measured(&data, raw);
                }
            }
            StoredUnitV2::FlatInput(_) => return None,
        }
    }
    if request.kind != SourceKind::Input || network != PalwPromptIdsFormV1::Flat || unit != 0 || request.end != 1 {
        return None;
    }
    let (0, data) = StoredUnitV2::decode_opening(network, (raw.len() / 4) as u32, request, raw).ok()? else {
        return None;
    };
    let StoredUnitV2::FlatInput(ids) = &data else { return None };
    if !prompt_token_ids_match_v1(network, ids, &root) {
        return None;
    }
    measured(&data, raw)
}

fn measured(data: &StoredUnitV2, raw: &[u8]) -> Option<u64> {
    let (bytes, opening) = data.sizes().ok()?;
    (opening == raw.len() as u64).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_court_v2::coordinator::native_body::{PositiveNativeBodyV2, PositiveNativeOperationV2};

    #[test]
    fn accepted_request_and_response_use_the_same_original_even_when_ranges_overlap() {
        use misaka_palw_positive_contract::{identity::SIGNATURE_BYTES, messages::SourceKind};
        let h = Hash64::from_u64_word;
        let case = CaseId(Digest(h(2).as_bytes()));
        let original = SourceRequest {
            version: 2,
            revision: 1,
            case,
            contract: Digest(h(3).as_bytes()),
            source: Digest(h(4).as_bytes()),
            kind: SourceKind::Input,
            first: 2,
            end: 6,
        };
        let raw = |operation| {
            let mut bytes = vec![1, 0, 176];
            borsh::to_writer(&mut bytes, &PositiveNativeBodyV2 { version: 2, revision: 1, operation }).unwrap();
            Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, bytes)
        };
        // Framing only. Neither fixture is submitted for admission.
        let duty = |request| {
            raw(PositiveNativeOperationV2::SourceRequest {
                request,
                requester: PrincipalId(Digest(h(5).as_bytes())),
                signature: [11; SIGNATURE_BYTES],
            })
        };
        let response = raw(PositiveNativeOperationV2::SourceResponse { case, request: original.id(), response: vec![4; 16] });
        let id = PositiveSourcePaymentV2::source_response_duty_v2(h(2), &response).unwrap();
        let read = |tx: &Transaction, unit| PositiveSourcePaymentV2::source_duty_for_unit_v2(h(2), tx, unit, 8);
        let first = duty(original);
        assert_eq!(read(&first, 2), Some(id));
        assert_eq!(read(&first, 6), None);
        assert_eq!(read(&first, 1), None);
        let scope = |req| PositiveSourcePaymentV2::source_scope_for_unit_v2(h(2), &duty(req), 2, 8).unwrap();
        let (other, same) = scope(SourceRequest { first: 1, ..original });
        assert_ne!(other.id(), original.id());
        assert_eq!(scope(original), (original, same));
        assert_eq!(same, SourceScopeV2 { kind: SourceScopeKindV2::Input, source: h(4) });
        assert_ne!(scope(SourceRequest { kind: SourceKind::ArtifactInventory, ..original }).1, same);
        assert_ne!(scope(SourceRequest { source: Digest(h(10).as_bytes()), ..original }).1, same);
        assert_eq!(read(&response, 2), None);
        assert_eq!(PositiveSourcePaymentV2::source_response_duty_v2(h(3), &response), None);
        assert_eq!(PositiveSourcePaymentV2::source_duty_for_unit_v2(h(2), &first, 2, 5), None);
    }

    #[test]
    fn case_delivery_reopens_the_same_inventory_leaf_and_preserves_flat_unit_zero() {
        use crate::{
            palw_artifact::{PalwArtifactOperandV1, artifact_leaf_v1, artifact_root_v1, open_artifact_leaf_v1},
            palw_prompt_ids_v1::{
                PalwPromptIdsFormV1::{Flat, MerkleV1},
                prompt_token_ids_commitment_v1,
            },
        };
        use misaka_palw_positive_contract::messages::SourceKind;
        let leaves = [0, 2].map(|offset| PalwArtifactOperandV1 {
            tensor_name: "weights".into(),
            layer: None,
            row_start: offset,
            bytes: vec![1, 2],
        });
        let root = artifact_root_v1(&leaves.iter().map(artifact_leaf_v1).collect::<Vec<_>>()).unwrap();
        let request = SourceRequest {
            version: 2,
            revision: 1,
            case: CaseId(Digest([3; 64])),
            contract: Digest([4; 64]),
            kind: SourceKind::ArtifactInventory,
            source: Digest(root.as_bytes()),
            first: 0,
            end: 2,
        };
        let raw = borsh::to_vec(&open_artifact_leaf_v1(&leaves, 1).unwrap()).unwrap();
        assert_eq!(authentic_opening(&request, 1, 3, MerkleV1, &raw), Some(2));
        assert!(authentic_opening(&request, 0, 3, MerkleV1, &raw).is_none());
        assert!(authentic_opening(&request, 1, 1, MerkleV1, &raw).is_none());
        let ids = vec![1u32, 3, 7];
        let commitment = prompt_token_ids_commitment_v1(Flat, &ids).unwrap();
        let input = SourceRequest { kind: SourceKind::Input, source: Digest(commitment.as_bytes()), end: 1, ..request };
        let list = borsh::to_vec(&ids).unwrap();
        assert_eq!(authentic_opening(&input, 0, 3, Flat, &list), Some(12));
        assert!(authentic_opening(&input, 1, 3, Flat, &list).is_none());
        assert!(authentic_opening(&input, 0, 3, MerkleV1, &list).is_none());
        assert!(authentic_opening(&input, 0, 3, Flat, &list[1..]).is_none());
    }

    #[test]
    fn candidate_preserves_the_distinct_carrier_and_acceptance_ordinal_of_the_first_response() {
        let h = Hash64::from_u64_word;
        let case = CaseId(Digest(h(2).as_bytes()));
        let response = PositiveNativeBodyV2 {
            version: 2,
            revision: 1,
            operation: PositiveNativeOperationV2::SourceResponse {
                case,
                request: RequestId(Digest(h(3).as_bytes())),
                response: vec![7; 20],
            },
        };
        let mut raw = vec![1, 0, 176];
        borsh::to_writer(&mut raw, &response).unwrap();
        let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, raw);
        let build = |case, carrier, i, bytes| {
            PositiveSourcePaymentV2::source_payment_payload_v2(h(1), case, &tx, (carrier, h(5)), (20, 30, i), bytes)
        };
        let payload = build(h(2), h(4), 2, 20).unwrap();
        assert_eq!(&payload[..3], &[1, 0, 176]);
        let body: PositiveAssignmentNativeBodyV2 = borsh::from_slice(&payload[3..]).unwrap();
        let PositiveAssignmentNativeOperationV2::SettleAssignment { assignment, case: Some(c), receipts } = body.operation else {
            panic!("not Case op12");
        };
        assert_eq!(assignment.0.0, h(1).as_bytes());
        assert_eq!(c, case);
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].origin.carrier_block.0, h(4).as_bytes());
        assert_eq!(receipts[0].origin.accepting_block.0, h(5).as_bytes());
        assert_eq!(receipts[0].origin.accepted_tx_ordinal, 2);
        assert_eq!(receipts[0].digest.0, tx.id().as_bytes());
        assert!(build(h(1), h(4), 2, 20).is_none());
        assert!(build(h(2), h(5), 2, 20).is_none());
        assert!(build(h(2), h(4), 0, 20).is_none());
        assert!(build(h(2), h(4), 2, 19).is_none());
    }
}
