use super::*;
use crate::{
    palw_carriage::PalwEquivocationCarriageV1,
    palw_offence_attribution_v1::{PalwFalseValidReceiptV1, PalwPanelFalseValidEvidenceV2},
    palw_offence_v1::{
        PalwOffenceKindV1 as K, PalwPanelContradictionV1 as Cause, PalwPanelFalseValidEvidenceV1, palw_offence_evidence_digest_v1,
    },
    palw_panel_v2::{PalwReceiptVerdictV2, PalwSeatReceiptV2, PalwSeatReceiptV3},
    palw_slash::{PalwClassContradictionCertificateV1, PalwExecutionAttestationV1},
    palw_v2::PalwJobContextV2,
    palw_verification_v2::PalwSegmentMaskV2,
};

fn quote(kind: K, evidence: &[u8], inputs: u32) -> io::Result<Usage> {
    let evidence_id = palw_offence_evidence_digest_v1(evidence);
    native_static(&carried(Object::ObjectiveOffence { accused: bond(), evidence_id, kind, evidence: evidence.to_vec() }, inputs))
}

fn pair() -> PalwEquivocationCarriageV1 {
    let h = Hash64::from_u64_word;
    let job_context = PalwJobContextV2 {
        version: 2,
        network_id: b"fixture".to_vec(),
        job_id: h(1),
        job_nullifier: h(2),
        assignment_id: h(3),
        execution_seed: [1; 32],
        model_profile_id: h(4),
        runtime_manifest_hash: h(5),
        runtime_class_id: h(6),
        shape_profile_id: h(7),
        trace_scheme_id: h(8),
        cu_ruleset_id: h(9),
        tokenizer_id: h(10),
        prompt_token_ids_hash: h(11),
        declared_prefill_tokens: 2,
        exact_decode_tokens: 1,
        max_context_tokens: 8,
    };
    let side = |root| PalwExecutionAttestationV1 {
        version: 3,
        executor_id: h(12),
        job_context_hash: job_context.context_hash(),
        full_logits_trace_root: root,
        committed_root: root,
        bond_outpoint: bond().0,
        signature: vec![1; SIG],
    };
    PalwEquivocationCarriageV1 {
        version: 1,
        accused_bond_outpoint: bond().0,
        certificate: PalwClassContradictionCertificateV1 {
            version: 3,
            attestation_a: side(h(13)),
            attestation_b: side(h(14)),
            job_context,
        },
    }
}

fn receipt() -> PalwSeatReceiptV2 {
    PalwSeatReceiptV2 {
        claim: Hash64::from_u64_word(1),
        verdict: PalwReceiptVerdictV2::Valid,
        seat_bond: bond(),
        signed_daa: 3,
        signature: vec![1; SIG],
    }
}

#[test]
fn a_direct_report_charges_both_attestations_inside_the_original_signed_receipt() {
    let mut both = pair();
    let raw = borsh::to_vec(&both).unwrap();
    let mut old = PalwPanelFalseValidEvidenceV1 {
        version: 1,
        claim_id: receipt().claim,
        network_domain: Hash64::from_u64_word(40),
        accused_seat: bond().0,
        valid_receipt: receipt(),
        executor_pubkey: vec![1; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN],
        contradiction: Cause::ExecutorEquivocation(both.clone()),
    };
    let nested = borsh::to_vec(&old).unwrap();
    for _ in 0..2 {
        assert_eq!(quote(K::ExecutorEquivocation, &raw, 16).unwrap(), seats(18).unwrap());
        assert!(quote(K::ExecutorEquivocation, &raw, 17).is_err());
        assert_eq!(quote(K::PanelFalseValid, &nested, 15).unwrap(), seats(18).unwrap());
        assert!(quote(K::PanelFalseValid, &nested, 16).is_err());
    }
    both.certificate.attestation_b.signature.pop();
    assert!(quote(K::ExecutorEquivocation, &borsh::to_vec(&both).unwrap(), 0).is_err());
    old.contradiction = Cause::ExecutorEquivocation(both);
    assert!(quote(K::PanelFalseValid, &borsh::to_vec(&old).unwrap(), 0).is_err());
    old.contradiction = Cause::ProducerWithholding { voided_daa: 9 };
    assert_eq!(quote(K::PanelFalseValid, &borsh::to_vec(&old).unwrap(), 17).unwrap(), seats(18).unwrap());
}

#[test]
fn direct_attribution_charges_the_window_signature_once_and_keeps_record_only_kinds_closed() {
    let segmented = PalwSeatReceiptV3 { receipt: receipt(), segments: PalwSegmentMaskV2(1) };
    let window = crate::palw_batch_licence_v1::PalwWindowedReceiptV1 {
        receipt: segmented.clone(),
        anchor_hash: Hash64::from_u64_word(22),
        from_daa: 2,
        to_daa: 4,
        count: 2,
        leaf_index: 0,
        path: vec![Hash64::from_u64_word(24)],
    };
    for r in [
        PalwFalseValidReceiptV1::Full(receipt()),
        PalwFalseValidReceiptV1::Segmented(segmented),
        PalwFalseValidReceiptV1::Windowed(window),
    ] {
        let payload = PalwPanelFalseValidEvidenceV2 {
            version: 2,
            claim_id: receipt().claim,
            accused_seat: bond().0,
            receipt: r,
            contradiction: Cause::ProducerWithholding { voided_daa: 8 },
            prompt_ids_opening: None,
            reporter_reveal: vec![],
        };
        let raw = borsh::to_vec(&payload).unwrap();
        assert_eq!(quote(K::PanelFalseValidV2, &raw, 17).unwrap(), seats(18).unwrap());
        assert!(quote(K::PanelFalseValidV2, &raw, 18).is_err());
        assert!(quote(K::PanelFalseValidV2, &raw[..SIG], 0).is_err());
    }
    // Only the outer tariff is under test. The original adjudicator must
    // still decode and verify every byte of these unsigned evidence kinds.
    for k in [K::ExecutorRefuted, K::TirIdentityMismatch, K::PrefixExportRefuted] {
        assert_eq!(quote(k, &[1], 18).unwrap(), seats(18).unwrap());
        assert!(quote(k, &[], 0).is_err());
    }
    for k in [K::DaDefault, K::CourtConviction, K::Tb1ReleaseConflict, K::CourtExecutorGuilty] {
        assert!(quote(k, &[1], 0).is_err());
    }
}
