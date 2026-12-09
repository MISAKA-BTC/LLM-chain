use super::*;
use crate::palw_artifact::artifact_node_v1;
fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn terminal_fixture() -> (PinnedWork, CanonicalExecutionFactsV1, WorkFactsEvidenceV1) {
    use crate::palw_qf1::decoder_spec::DecoderSpec;
    // A real descriptor preimage and real Answer/Trace Merkle openings.
    // This fixture tests the cryptographic local verifier, not native admission.
    let descriptor = DecoderSpec {
        program_digest: [1; 64],
        inventory_root: [2; 64],
        inventory_leaves: 1,
        tokenizer_id: [3; 64],
        max_new_tokens: 1,
        eos: Some(7),
        block: 1,
        layer: 0,
        node: 0,
        slot: 0,
        width: 1,
    };
    let base = descriptor.encode();
    let frame = descriptor.digest().as_bytes().to_vec();
    let spec = *blake2b_simd::Params::new().key(b"MISAKA/PALW/TIR/hex64-decoder-frame/v1").hash(&frame).as_array();
    let attempt = [5; 32];
    let counts = [1, 1, 1, 2];
    let root = |kind: u8, count: u64, top: Hash64| {
        terminal::hash(b"MISAKA/PALW/TIR/hex64-work/root/v1", &[&spec, &attempt, &[kind], &count.to_le_bytes(), top.as_byte_slice()])
    };
    let leaf = |kind: u8, index: u64, data: &[u8]| {
        terminal::hash(b"MISAKA/PALW/TIR/hex64-work/leaf/v1", &[&[kind], &index.to_le_bytes(), data])
    };
    let token = 7u32.to_le_bytes();
    let mut roots = [h(10), root(2, 1, leaf(2, 0, &token)), h(11), Hash64::default()];
    let mut end = vec![2, 1];
    for v in [1u32, 1, 1, 7] {
        end.extend(v.to_le_bytes());
    }
    for r in &roots[..3] {
        end.extend(r.as_byte_slice());
    }
    assert_eq!(end.len(), 210);
    let other = leaf(4, 0, b"opaque earlier committed position");
    roots[3] = root(4, 2, artifact_node_v1(&other, &leaf(4, 1, &end)));
    let ticket = terminal::hex64_work_ticket(&spec, &attempt, &counts, &roots).unwrap();
    let mut opening = b"PALWEND1".to_vec();
    for (n, r) in counts.iter().zip(&roots) {
        opening.extend(n.to_le_bytes());
        opening.extend(r.as_byte_slice());
    }
    opening.extend((base.len() as u32).to_le_bytes());
    opening.extend((frame.len() as u32).to_le_bytes());
    opening.extend(base);
    opening.extend(frame);
    opening.extend(token);
    opening.extend(end);
    opening.extend(other.as_byte_slice());
    let facts = CanonicalExecutionFactsV1 {
        version: crate::palw_canonical_ccu_v1::VERSION,
        input_tokens: 1,
        generated_tokens: 1,
        stop: CanonicalStopV1::Eos,
        last_token: 7,
        reused_prefix: None,
        routes: vec![],
    };
    (PinnedWork { spec, attempt, ticket, counts, roots }, facts, WorkFactsEvidenceV1::Terminal { opening })
}
#[test]
fn true_terminal_facts_match_and_same_cost_false_stop_is_objectively_refutable() {
    let (p, truth, evidence) = terminal_fixture();
    assert_eq!(disclosure(&p, &truth, &evidence).unwrap(), None);
    // Both full replayers could sign this same valid-looking count and cost.
    // Only the accepted Answer/Trace opening reveals the false Stop/token.
    let lie = CanonicalExecutionFactsV1 { stop: CanonicalStopV1::Limit, last_token: 8, ..truth };
    assert_eq!(disclosure(&p, &lie, &evidence).unwrap(), Some(WorkFactsFaultKindV1::TerminalFacts));
}
#[test]
fn corrupt_missing_or_other_original_proof_never_establishes_guilt() {
    let (mut p, truth, evidence) = terminal_fixture();
    let WorkFactsEvidenceV1::Terminal { mut opening } = evidence else { unreachable!() };
    let saved = opening.clone();
    let last = opening.len() - 1;
    opening[last] ^= 1;
    assert!(disclosure(&p, &truth, &WorkFactsEvidenceV1::Terminal { opening }).is_err());
    assert!(disclosure(&p, &truth, &WorkFactsEvidenceV1::Terminal { opening: vec![] }).is_err());
    p.attempt[0] ^= 1;
    assert!(disclosure(&p, &truth, &WorkFactsEvidenceV1::Terminal { opening: saved.clone() }).is_err());
    p.attempt[0] ^= 1;
    p.roots[0] = h(999);
    assert!(disclosure(&p, &truth, &WorkFactsEvidenceV1::Terminal { opening: saved }).is_err());
}
#[test]
fn objective_fact_fault_is_attributed_to_each_exact_signed_duty_separately() {
    use crate::palw_minimal_review_v1::tests::{approval, fixture};
    use libcrux_ml_dsa::ml_dsa_87;
    let actors: [_; 2] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([221 + i as u8; 32]));
    let keys = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
    let (set, allocations, checked) = fixture(keys);
    let rows = std::array::from_fn::<_, 2, _>(|i| approval(&set, &allocations[i]));
    let signed: [Vec<u8>; 2] = std::array::from_fn(|i| {
        let mut wire = approval_message(&rows[i]);
        let signature = ml_dsa_87::sign(&actors[i].signing_key, &wire, rows[i].role.domain(), [0; 32]).unwrap();
        wire.extend_from_slice(signature.as_slice());
        wire
    });
    let native_fixture = calculate_provisional_approval(
        &set,
        &allocations,
        [&signed[0], &signed[1]],
        PalwBlockContextV2 { block: h(14), blue_score: 14, daa_score: 14, subsidy: 0 },
        20_000,
        &checked,
    )
    .unwrap();
    // The genuine local proof engine is exercised above. This separate fixture
    // pins a prior proven fault and exercises responsibility preimages/signatures.
    let fault = VerifiedWorkFactsFaultV1 {
        receipt: WorkFactsFaultReceiptV1 {
            version: VERSION,
            source: set.source.accounting_source(),
            work: checked.binding(),
            evidence: h(800),
            kind: WorkFactsFaultKindV1::TerminalFacts,
        },
    };
    for i in 0..2 {
        let row = attribute_replay_receipt(&native_fixture, &set, &allocations[i], &signed[i], &fault).unwrap();
        assert_eq!(row.receipt.actor, if i == 0 { WorkFaultActorV1::G14 } else { WorkFaultActorV1::GateC });
        assert_eq!(row.receipt.responsibility_source, allocations[i].responsibility_source);
        assert_eq!(row.receipt.liability_lot, allocations[i].liability_lot);
        assert_ne!(row.receipt.operator, set.source.miner_operator);
        assert!(attribute_replay_receipt(&native_fixture, &set, &allocations[i], &signed[1 - i], &fault).is_err());
    }
    let mut different = fault.clone();
    different.receipt.work.facts = h(801);
    assert!(attribute_replay_receipt(&native_fixture, &set, &allocations[0], &signed[0], &different).is_err());
    let mut changed = allocations[0].clone();
    changed.liability_lot += 1;
    assert!(attribute_replay_receipt(&native_fixture, &set, &changed, &signed[0], &fault).is_err());
}
