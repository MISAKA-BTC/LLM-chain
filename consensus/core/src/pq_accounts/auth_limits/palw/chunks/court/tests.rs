use super::super::SIG;
use super::super::{Block, PALW_LIFECYCLE_TX_VERSION_V2, SUBNETWORK_ID_PALW_LIFECYCLE, Scheme, Transaction};
use super::*;
use crate::{
    palw_legacy_held_da_v2::PalwLegacyHeldAnswerCarriageV2,
    palw_lifecycle_objects_v2::PalwLifecycleTxPayloadV2,
    palw_offence_attribution_v1::{PalwFalseValidReceiptV1, PalwPanelFalseValidEvidenceV2},
    palw_offence_v1::{PalwPanelContradictionV1, palw_offence_evidence_digest_v1},
    palw_panel_v2::{PalwReceiptVerdictV2, PalwSeatReceiptV2},
    pq_accounts::native,
    tx::{TransactionInput, TransactionOutpoint},
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn bond() -> PalwBondKeyV2 {
    PalwBondKeyV2(TransactionOutpoint::new(h(2), 0))
}
fn sig() -> Vec<u8> {
    vec![1; SIG]
}

#[test]
fn reverse_legacy_parts_charge_the_completing_input_once_per_selected_prefix() {
    let value = PalwLegacyHeldAnswerCarriageV2 {
        version: 2,
        claim: h(1),
        unit: PalwLegacyHeldUnitV2::PromptIds { chunk: 0 },
        binding: crate::palw_step_refute::tests::skeleton_refutation().binding,
        answer: PalwLegacyHeldAnswerV2::PromptIds { ids: vec![1, 2], tree_root: None, siblings: vec![] },
        discloser: bond(),
        signature: sig(),
    };
    // Place a boundary inside the signature length word.
    let width = borsh::object_length(&value).unwrap() - SIG - 2;
    let (declaration, chunks) =
        legacy::palw_legacy_answer_split_v2(&value, width as u32, legacy::PALW_LEGACY_ANSWER_MAX_BYTES_V2, |_| Ok(sig())).unwrap();
    let mut row = legacy::PalwPendingLegacyAnswerV2 { declaration, deadline_daa: 5, parts: BTreeMap::new() };
    let last = &chunks[0];
    assert!(!answer(&row, last).unwrap());
    for part in chunks[1..].iter().rev() {
        row.parts.insert(part.index, part.bytes.clone());
    }
    assert!(answer(&row, last).unwrap());
    let object = Object::LegacyHeldAnswerChunkV2 { chunk: Box::new(last.clone()) };
    let payload = borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object }).unwrap();
    let mut script = native::MAGIC.to_vec();
    script.resize(script.len() + misaka_pq_auth::account::KEY_PAIR_BYTES + SIG, 0);
    for n in [17u32, 18] {
        let inputs = (0..n).map(|i| TransactionInput::new(TransactionOutpoint::new(h(5), i), script.clone(), 0, 1)).collect();
        let tx = Transaction::new(0, inputs, vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload.clone());
        for _ in 0..2 {
            let mut meter = Block::default();
            meter.reserve_native(&tx).unwrap();
            let mut budget = ChunkBudget::new(meter);
            budget.capture(std::slice::from_ref(&tx)).unwrap();
            budget.bind(Some(tx.id()), 161, last).unwrap();
            for _ in 0..2 {
                assert_eq!(budget.charge(Some(tx.id()), answer(&row, last)).unwrap(), n == 17);
            }
            assert_eq!(budget.exceeded(), n == 18);
            assert_eq!(budget.into_meter().used(), Scheme::MlDsa87.cost().times(18).unwrap());
        }
    }
}

#[test]
fn only_panel_false_valid_reopens_a_receipt_at_terminal_completion() {
    let claim = h(1);
    let receipt =
        PalwSeatReceiptV2 { claim, verdict: PalwReceiptVerdictV2::Valid, seat_bond: bond(), signed_daa: 1, signature: sig() };
    let payload = PalwPanelFalseValidEvidenceV2 {
        version: 2,
        claim_id: claim,
        accused_seat: bond().0,
        receipt: PalwFalseValidReceiptV1::Full(receipt),
        contradiction: PalwPanelContradictionV1::ProducerWithholding { voided_daa: 2 },
        prompt_ids_opening: None,
        reporter_reveal: vec![],
    };
    let raw = borsh::to_vec(&payload).unwrap();
    let declaration = terminal::PalwTerminalDeclarationV1 {
        version: 1,
        claim,
        reserver: bond(),
        reserved_daa: 1,
        kind: PalwOffenceKindV1::PanelFalseValidV2,
        accused: bond(),
        evidence_id: palw_offence_evidence_digest_v1(&raw),
        heavy_prompt_ids: 0,
        total_bytes: 0,
        part_bytes: 512,
        part_digests: vec![],
        signature: vec![],
    };
    let (declaration, parts) =
        terminal::palw_terminal_split_v1(declaration, &raw, terminal::PALW_TERMINAL_MAX_BYTES_V1, |_| Ok(sig())).unwrap();
    let mut row = terminal::PalwPendingTerminalV1 { declaration, deadline_daa: 8, parts: BTreeMap::new() };
    assert!(!evidence(&row, &parts[0]).unwrap());
    for part in &parts[1..] {
        row.parts.insert(part.index, part.bytes.clone());
    }
    assert!(evidence(&row, &parts[0]).unwrap());
    row.declaration.kind = PalwOffenceKindV1::ExecutorRefuted;
    assert!(!evidence(&row, &parts[0]).unwrap());
    let mut swapped = parts[0].clone();
    swapped.bytes[0] ^= 1;
    assert!(evidence(&row, &swapped).is_err());
}
