//! Shape fixtures alone confer no seat, licence or new network permission.
use super::super::SIG;
use super::*;
use crate::{
    Hash64,
    palw_attempt_v2::PalwAttemptEnvelopeV2,
    palw_audit_door_v1::PalwAuditEntryV1,
    palw_da_rcore_v1::{PalwDaAnswerV1, PalwDaUnitV1},
    palw_lifecycle_objects_v2::PalwLifecycleTxPayloadV2,
    palw_mesh_v1::{PalwTrapCommittedV1, PalwTrapRevealedV1},
    palw_panel_v2::{PalwSeatReceiptV2, PalwSeatReceiptV3},
    palw_shard_licensing_v1::PalwShardReceiptPartV1,
    palw_state_v2::{PalwBondKeyV2, PalwConsensusObjectV2 as Object},
    palw_step_refute::{PalwTraceEventDisclosureV1, tests::skeleton_refutation},
    palw_tir_shard_v1::{PalwSeatReceiptV4, PalwTirShardPartV1},
    palw_verification_v2::PalwSegmentMaskV2,
    pq_accounts::{
        auth_limits::{Scheme, native_static},
        native,
    },
    tx::{TransactionInput, TransactionOutpoint},
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn bond() -> PalwBondKeyV2 {
    PalwBondKeyV2(TransactionOutpoint::new(h(1), 1))
}
fn sig() -> Vec<u8> {
    vec![1; SIG]
}
fn tx(object: Object, n: u32) -> Transaction {
    let payload = borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object }).unwrap();
    let mut script = native::MAGIC.to_vec();
    script.resize(script.len() + misaka_pq_auth::account::KEY_PAIR_BYTES + SIG, 0);
    let inputs = (0..n).map(|i| TransactionInput::new(TransactionOutpoint::new(h(2), i), script.clone(), 0, 1)).collect();
    Transaction::new(0, inputs, vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
}

fn exact(object: Object, checks: u64) {
    let mut source = tx(object, 1);
    assert_eq!(native_static(&source).unwrap(), Scheme::MlDsa87.cost().times(checks + 1).unwrap());
    source.payload.push(0);
    assert!(native_static(&source).is_err());
    source.payload.truncate(source.payload.len() - 2);
    assert!(native_static(&source).is_err());
}

#[test]
fn each_physical_receipt_and_rider_consumes_one_check_even_under_the_same_key() {
    let claim = h(4);
    let receipt =
        PalwSeatReceiptV2 { claim, verdict: PalwReceiptVerdictV2::Valid, seat_bond: bond(), signed_daa: 3, signature: sig() };
    let mut unavailable = receipt.clone();
    unavailable.verdict = PalwReceiptVerdictV2::Unavailable { chunk_index: 1, requested_daa: 2 };
    let receipts = vec![receipt.clone(), unavailable];
    exact(Object::ReceiptLicensed { claim, receipts: receipts.clone() }, 2);
    exact(Object::ProducerDefaulted { claim, receipts: receipts.clone() }, 2);
    exact(
        Object::ShardReceiptLicensed {
            part: PalwShardReceiptPartV1 {
                claim,
                shard_count: crate::palw_shard_licensing_v1::PALW_SHARD_PLAN_MIN_SHARDS_V1,
                shard_index: 0,
                receipts,
            },
        },
        2,
    );
    let segments = PalwSegmentMaskV2(1);
    let receipts = vec![PalwSeatReceiptV3 { receipt: receipt.clone(), segments }; 2];
    exact(Object::ReceiptLicensedV2 { claim, receipts: receipts.clone() }, 2);
    exact(Object::OptimisticLicensed { claim, receipts: receipts.clone() }, 2);
    // This skeleton rides in a block but both acceptance and fold
    // refuse it before any seat is checked. Inputs remain chargeable.
    exact(Object::PanelUnavailableQuorum { claim, receipts }, 0);
    exact(Object::PanelUnavailableQuorum { claim, receipts: vec![] }, 0);
    let part = PalwTirShardPartV1 { claim, shard: 0, receipts: vec![PalwSeatReceiptV4 { receipt, shard: 0, segments }] };
    exact(Object::TirShardReceiptLicensed { part }, 1);

    let seats = vec![crate::palw_state_v2::PalwPanelSeatV2 { bond: bond(), operator_id: h(7) }];
    assert!(native_static(&tx(Object::PanelBound { claim, anchor: h(5), seats }, 1)).is_err());

    let mut attempt = crate::palw_attempt_v2::tests::attempt();
    attempt.executor_pubkey = vec![0; KEY];
    let mut rider = PalwAttemptEnvelopeV2 { attempt, signature: sig() };
    exact(Object::AttemptRidersV1 { lead: claim, riders: vec![rider.clone(); 2] }, 2);
    rider.attempt.executor_pubkey.pop();
    assert!(native_static(&tx(Object::AttemptRidersV1 { lead: claim, riders: vec![rider] }, 1)).is_err());
}

#[test]
fn roots_are_priced_separately_from_paths_and_audit_entries_share_one_signature() {
    let root = |n| batch::PalwSeatWindowRootV1 {
        seat_bond: bond(),
        from_daa: 1,
        to_daa: 2,
        root: h(n),
        count: 2,
        signature: sig(),
        leaves: vec![],
    };
    let entry = |n, root_index| batch::PalwBatchLicenceEntryV1 {
        claim: h(n),
        anchor_hash: h(2),
        seats: vec![batch::PalwBatchSeatReceiptV1 {
            seat_index: 0,
            root_index,
            verdict: PalwReceiptVerdictV2::Valid,
            mask: PalwSegmentMaskV2(1),
            signed_daa: 1,
            leaf_index: 0,
            path: vec![h(8)],
        }],
    };
    let source = |roots, entries| Object::ReceiptLicensedBatchV1 { roots, entries };
    exact(source(vec![root(1), root(2)], vec![entry(3, 0), entry(4, 1), entry(5, 0)]), 2);
    assert!(native_static(&tx(source(vec![root(1)], vec![entry(3, 1)]), 1)).is_err());
    let mut listed = root(1);
    listed.leaves = vec![h(6), h(7)];
    assert!(native_static(&tx(source(vec![listed.clone()], vec![entry(3, 0)]), 1)).is_err());
    let mut pathless = entry(3, 0);
    pathless.seats[0].path.clear();
    exact(source(vec![listed], vec![pathless]), 1);
    let mut malformed = root(2);
    malformed.signature.pop();
    assert!(native_static(&tx(source(vec![root(1), malformed], vec![entry(3, 0)]), 1)).is_err());
    let entries = (1..=3).map(|i| PalwAuditEntryV1 { claim_id: h(i), reproduced_root: h(9) }).collect();
    exact(Object::AuditReceiptBatchV1 { auditor: bond(), entries, signature: sig() }, 1);
}

#[test]
fn vertex_watch_is_reserved_on_every_replay_and_optional_leaf_lists_do_not_sign_twice() {
    let vertex = vertex::PalwVerificationVertexV1 {
        version: vertex::PALW_VERTEX_VERSION_V1,
        seat_bond: bond(),
        round: 1,
        signed_daa: 1,
        leaves: vec![vertex::PalwVertexLeafV1::Verdict {
            claim: vertex::PalwClaimRefV1::Full(h(4)),
            verdict: PalwReceiptVerdictV2::Valid,
        }],
        leaves_root: h(1),
        signature: sig(),
    };
    let source = |n| tx(Object::VerificationVertexV1 { vertex: Box::new(vertex.clone()) }, n);
    for (n, watch, ok) in [(17, false, true), (16, true, true), (17, true, false)] {
        for _ in 0..2 {
            let tx = source(n);
            let mut meter = Block::default();
            meter.reserve_native(&tx).unwrap();
            assert_eq!(meter.reserve_panel_and_adapter_v1(&tx, watch, true).is_ok(), ok);
            assert_eq!(meter.used(), seats(18).unwrap());
        }
    }
    let mut b = vertex.header();
    b.leaves_root = h(2);
    let evidence = vertex::PalwVertexEquivocationV1 { a: vertex.header(), b, a_leaves: vertex.leaves, b_leaves: vec![] };
    exact(Object::VertexEquivocationV1 { evidence: Box::new(evidence) }, 2);
}

#[test]
fn disclosures_and_traps_sign_once_and_beacon_has_only_native_inputs() {
    let claim = h(1);
    let disclosure = PalwTraceEventDisclosureV1::OutOfRange { binding: Box::new(skeleton_refutation().binding) };
    exact(Object::MaterialDisclosed { claim, event_index: 2, disclosure: disclosure.clone(), signature: sig() }, 1);
    exact(
        Object::MaterialDisclosedV2 {
            claim,
            unit: PalwDaUnitV1::Event { row: 0, tile: 0 },
            answer: PalwDaAnswerV1::Event(disclosure),
            discloser: bond(),
            signature: sig(),
        },
        1,
    );
    let trap = PalwTrapCommittedV1 { setter_bond: bond(), commitment: h(2), signature: sig() };
    exact(Object::TrapCommittedV1 { trap: Box::new(trap) }, 1);
    let reveal = PalwTrapRevealedV1 { setter_bond: bond(), claim, fault_leaf: 0, tiles: 1, salt: [0; 32], signature: sig() };
    exact(Object::TrapRevealedV1 { reveal: Box::new(reveal) }, 1);
    let proof = misaka_palw_panel::BeaconProofV1 { epoch: 1, output: h(3), proof: vec![2; 32] };
    exact(Object::PanelBeaconProofV3 { proof: Box::new(proof) }, 0);
}
