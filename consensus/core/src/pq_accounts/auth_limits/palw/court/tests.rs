//! Typed wire shapes without any assumption of a live claim or roster.
use super::super::SIG;
use super::*;
use crate::{
    palw_constraint_stream_carriage_v1::{PalwConstraintStreamActionV1 as Action, PalwConstraintStreamMoveV1},
    palw_constraint_stream_court_v1::PalwConstraintStreamPhaseV1,
    palw_court_family_material_v1 as family, palw_court_shared_material_intake_v1 as intake,
    palw_court_shared_op_carriage_v1::PalwSharedCourtOpV1 as Op,
    palw_court_shared_tir_frontier_v1::SignedSharedRequestV1,
    palw_history_custody_v1::PalwHistoryCustodyGrantV1,
    palw_lifecycle_objects_v2::{PALW_LIFECYCLE_TX_VERSION_V2, PalwLifecycleTxPayloadV2},
    palw_panel_v2::{PalwReceiptVerdictV2, PalwSeatReceiptV2},
    palw_state_v2::PalwConsensusObjectV2 as Object,
    palw_step_refute::tests::skeleton_refutation,
    pq_accounts::auth_limits::{Scheme, native_static},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint},
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn bond() -> PalwBondKeyV2 {
    PalwBondKeyV2(TransactionOutpoint::new(h(4), 0))
}
fn sig() -> Vec<u8> {
    vec![1; SIG]
}
fn wire(object: Object) -> Transaction {
    let payload = borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object }).unwrap();
    Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
}
fn exact(object: Object, checks: u64) {
    let mut tx = wire(object);
    assert_eq!(native_static(&tx).unwrap(), Scheme::MlDsa87.cost().times(checks).unwrap());
    tx.payload.push(0);
    assert!(native_static(&tx).is_err());
    tx.payload.truncate(tx.payload.len() - 2);
    assert!(native_static(&tx).is_err());
}
fn proof() -> PalwCourtVerdictProofV2 {
    PalwCourtVerdictProofV2::Arithmetic { refutation: skeleton_refutation(), operand_openings: vec![] }
}

#[test]
fn signed_rungs_and_close_manifest_do_not_charge_unsigned_adjudication_or_chunks() {
    let session_id = h(1);
    let verdict = PalwCourtVerdictV2::ExecutorGuilty;
    let side = PalwCourtSideV1::Executor;
    exact(
        Object::CourtOpened {
            session_id,
            claim: h(2),
            challenger_bond: bond(),
            space: bisect::PalwBisectSpaceV1::StepLeaves,
            space_size: 2,
            signature: sig(),
        },
        1,
    );
    let disclosure = bisect::PalwBisectDisclosureV1 { version: 1, session_id, round: 1, midpoint: 1, mid_state: h(2) };
    exact(Object::CourtDisclosed { session_id, disclosure, signature: sig() }, 1);
    let rung = bisect::PalwBisectVerdictV1 { version: 1, session_id, round: 1, agree: false };
    exact(Object::CourtVerdictPosted { session_id, verdict: rung, signature: sig() }, 1);
    let declaration = |count| Object::CourtCloseDeclared {
        session_id,
        side,
        count,
        chunk_digests: vec![h(3), h(4)],
        close_digest: h(5),
        verdict,
        signature: sig(),
    };
    exact(declaration(2), 1);
    assert!(native_static(&wire(declaration(1))).is_err());
    exact(Object::CourtCloseChunk { session_id, side, index: 1, bytes: sig() }, 0);
    exact(Object::CourtClosed { session_id, verdict, proof: proof() }, 0);
    exact(Object::PanelDaPromptDisclosedV1 { claim: h(5), prompt_token_ids: vec![1, 2, 3] }, 0);
}

#[test]
fn position_terminal_requires_both_signatures_even_when_one_is_not_last() {
    let session_id = h(1);
    let round = tir::PalwTirDissectRoundV1 { version: 1, children: vec![] };
    let dissection = position::PalwTirPositionDissectionV2 {
        version: 2,
        session_id,
        tile_round: 1,
        tile_from: 0,
        tile_to: 2,
        root_claim_digest: h(2),
        tile_claim_digest: h(3),
        round,
    };
    let choice =
        position::PalwTirPositionChoiceV2 { version: 2, session_id, tile_round: 1, dissection_digest: h(4), position_child: 0 };
    exact(Object::TirPositionDissectedV2 { dissection: Box::new(dissection.clone()), signature: sig() }, 1);
    let mut close = position::PalwTirPositionCloseV2 {
        version: 2,
        session_id,
        verdict: PalwCourtVerdictV2::ChallengerDefeated,
        dissection,
        responder_signature: sig(),
        choice,
        challenger_signature: sig(),
        proof: proof(),
        step_multiproof: None,
    };
    let frame = |close| Object::TirPositionClosedV2 { close: Box::new(close) };
    exact(frame(close.clone()), 2);
    close.responder_signature.pop();
    close.challenger_signature.push(1);
    assert!(native_static(&wire(frame(close))).is_err());
}

#[test]
fn shared_request_and_material_repeat_admission_at_the_fold() {
    let claim = h(1);
    let intent = SignedSharedRequestV1 { version: 1, scope: h(2), ordinal: 1, request_id: h(3), signer: bond(), signature: sig() };
    let op = |op| Object::SharedCourtOpV1 { op: Box::new(op) };
    exact(op(Op::Request { claim, intent }), 2);
    exact(op(Op::Body { claim, ordinal: 1, bytes: sig() }), 0);
    exact(op(Op::Ids { claim, rows_root: h(4), ids: vec![1, 2] }), 0);
    let control = family::SignedFamilyMaterialV1 {
        version: 1,
        contract: h(5),
        target: family::FamilyMaterialTargetV1::SemanticTable,
        submitter: bond(),
        action: family::FamilyMaterialActionV1::Finish { draft: h(6) },
        signature: sig(),
    };
    exact(Object::CourtFamilyMaterialV1 { control: Box::new(control) }, 2);
    let intake = intake::SignedMaterialIntakeV1 {
        version: 1,
        claim,
        scope_id: h(2),
        target: intake::MaterialTargetV1::FullIds,
        submitter: bond(),
        action: intake::MaterialActionV1::Part { draft_id: h(6), offset: 0, bytes: sig() },
        signature: sig(),
    };
    exact(Object::MaterialIntakeV1 { intake: Box::new(intake) }, 2);
}

#[test]
fn custody_grant_checks_the_grant_and_movement_but_matches_the_old_receipt_by_digest() {
    let claim = h(1);
    let movement = |action| Object::PublicCourtStreamMoveV1 {
        movement: Box::new(PalwConstraintStreamMoveV1 {
            version: 1,
            claim,
            reserver: bond(),
            reserved_daa: 3,
            seed_id: h(2),
            phase: PalwConstraintStreamPhaseV1::Committed,
            action,
            signature: sig(),
        }),
    };
    exact(movement(Action::EogFinish), 1);
    let grant = PalwHistoryCustodyGrantV1 {
        version: 1,
        claim,
        seat: bond(),
        signed_daa: 2,
        pledge_id: h(4),
        valid_receipt_digest: h(5),
        signature: sig(),
    };
    let receipt =
        PalwSeatReceiptV2 { claim, verdict: PalwReceiptVerdictV2::Valid, seat_bond: bond(), signed_daa: 2, signature: sig() };
    exact(movement(Action::HistoryCustodyGrant { grant, receipt }), 2);
}

#[test]
fn numerical_control_charges_signer_root_and_every_path_ancestor() {
    use crate::{
        palw_court_numerical_transport_v1::{NumericalKindV1, NumericalManifestV1, NumericalPartV1},
        palw_court_shared_tir_round_v1::SignedSharedTirRoundV1,
        palw_court_shared_tir_stream_v1::stream_digest,
    };
    let round = |depth, offset, signature| {
        let value = SignedSharedTirRoundV1 {
            version: 1,
            claim: h(1),
            leaf: 2,
            root_id: h(3),
            path: vec![0; depth],
            parent_id: h(4),
            signer: bond(),
            round: Box::new(tir::PalwTirDissectRoundV1 { version: 1, children: vec![] }),
            signature,
        };
        let bytes = borsh::to_vec(&value).unwrap();
        let manifest = NumericalManifestV1 {
            version: 1,
            network: h(5),
            scope: h(6),
            claim: value.claim,
            leaf: value.leaf,
            kind: NumericalKindV1::Round,
            total_bytes: bytes.len() as u64,
            body_hash: stream_digest(b"misaka-palw/numerical-body/v1", &value).unwrap(),
        };
        let parts = vec![NumericalPartV1 { version: 1, stream_id: manifest.id().unwrap(), offset, bytes }];
        Object::SharedCourtOpV1 { op: Box::new(Op::Numerical { manifest, parts }) }
    };
    exact(round(0, 0, sig()), 2);
    exact(round(16, 0, sig()), 18);
    assert!(native_static(&wire(round(17, 0, sig()))).is_err());
    assert!(native_static(&wire(round(0, 1, sig()))).is_err());
    assert!(native_static(&wire(round(0, 0, vec![1; SIG - 1]))).is_err());
}
