//! Construct the existing single-receipt op12 payload for a local reader.
//! This is not a receipt, a signing authorization or an admission path.
use super::*;
use crate::{
    palw_positive_court_v2::coordinator::assignment_body::{PositiveAssignmentNativeBodyV2, PositiveAssignmentNativeOperationV2},
    palw_positive_source_v2::history::response_body_data,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use misaka_palw_positive_contract::rows::NativeHash64;

impl PositiveSourcePaymentV2 {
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
        if [assignment, case, carrier, accepting].contains(&Hash64::default())
            || carrier == accepting
            || ordinal == 0
            || response.is_coinbase()
            || !response.id_is_current()
            || response.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || response.payload.get(..3)? != [1, 0, 176]
        {
            return None;
        }
        // Only scan the outer op4. The authenticated node read establishes
        // which original request owns this unit, not the caller's query id.
        let body = response.payload.get(3..)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_court_v2::coordinator::native_body::{PositiveNativeBodyV2, PositiveNativeOperationV2};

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
