//! Local proof fixtures exercise real HEX64 commitments and opening checks.
//! They are not native admission, full LLM replay or actual Slash evidence.
use super::*;
use crate::palw_artifact::artifact_node_v1;
use crate::palw_qf1::decoder_spec::DecoderSpec;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn point(n: u64) -> PalwBlockContextV2 {
    PalwBlockContextV2 { block: h(n), daa_score: n, blue_score: n, subsidy: 0 }
}
fn leaf(kind: u8, index: usize, bytes: &[u8]) -> Hash64 {
    terminal::hash(b"MISAKA/PALW/TIR/hex64-work/leaf/v1", &[&[kind], &(index as u64).to_le_bytes(), bytes])
}
fn tree(spec: &[u8; 64], attempt: &[u8; 32], kind: u8, records: &[Vec<u8>], at: usize) -> (Hash64, Vec<u8>) {
    let mut nodes: Vec<_> = records.iter().enumerate().map(|(i, bytes)| leaf(kind, i, bytes)).collect();
    let mut index = at;
    let mut path = Vec::new();
    while nodes.len() > 1 {
        if index ^ 1 < nodes.len() {
            path.extend_from_slice(nodes[index ^ 1].as_byte_slice());
        }
        nodes = nodes.chunks(2).map(|p| if p.len() == 2 { artifact_node_v1(&p[0], &p[1]) } else { p[0] }).collect();
        index /= 2;
    }
    let root = terminal::hash(
        b"MISAKA/PALW/TIR/hex64-work/root/v1",
        &[spec, attempt, &[kind], &(records.len() as u64).to_le_bytes(), nodes[0].as_byte_slice()],
    );
    (root, path)
}
struct LocalFixture {
    pinned: PinnedWork,
    facts: CanonicalExecutionFactsV1,
    base: Vec<u8>,
    frame: Vec<u8>,
    answers: Vec<Vec<u8>>,
    terminal: Vec<u8>,
    terminal_path: Vec<u8>,
}
impl LocalFixture {
    fn header(&self, tag: &[u8; 8]) -> Vec<u8> {
        let mut wire = tag.to_vec();
        for (count, root) in self.pinned.counts.iter().zip(&self.pinned.roots) {
            wire.extend_from_slice(&count.to_le_bytes());
            wire.extend_from_slice(root.as_byte_slice());
        }
        wire.extend_from_slice(&(self.base.len() as u32).to_le_bytes());
        wire.extend_from_slice(&(self.frame.len() as u32).to_le_bytes());
        wire.extend_from_slice(&self.base);
        wire.extend_from_slice(&self.frame);
        wire
    }
    fn end(&self) -> WorkFactsEvidenceV1 {
        let last = self.answers.len() - 1;
        let (_, answer_path) = tree(&self.pinned.spec, &self.pinned.attempt, 2, &self.answers, last);
        let mut opening = self.header(b"PALWEND1");
        opening.extend_from_slice(&self.answers[last]);
        opening.extend_from_slice(&self.terminal);
        opening.extend_from_slice(&answer_path);
        opening.extend_from_slice(&self.terminal_path);
        WorkFactsEvidenceV1::Terminal { opening }
    }
    fn interior(&self, position: usize) -> WorkFactsEvidenceV1 {
        let (_, path) = tree(&self.pinned.spec, &self.pinned.attempt, 2, &self.answers, position);
        let mut opening = self.header(b"PALWEOS1");
        opening.extend_from_slice(&(position as u32).to_le_bytes());
        opening.extend_from_slice(&self.answers[position]);
        opening.extend_from_slice(&path);
        WorkFactsEvidenceV1::InteriorEos { opening }
    }
}
fn local_fixture(tokens: &[u32], terminal_tag: u8) -> LocalFixture {
    assert!(!tokens.is_empty());
    let desc = DecoderSpec {
        program_digest: h(100).as_bytes(),
        inventory_root: h(101).as_bytes(),
        inventory_leaves: 1,
        tokenizer_id: h(102).as_bytes(),
        max_new_tokens: tokens.len() as u32,
        eos: Some(7),
        block: 1,
        layer: 0,
        node: 0,
        slot: 0,
        width: 1,
    };
    let base = desc.encode();
    let mut frame = desc.digest().as_bytes().to_vec();
    for values in [Vec::new(), (0..16u32).collect(), Vec::new(), Vec::new()] {
        frame.extend_from_slice(&(values.len() as u32).to_le_bytes());
        for value in values {
            frame.extend_from_slice(&value.to_le_bytes());
        }
    }
    let spec = *blake2b_simd::Params::new().key(b"MISAKA/PALW/TIR/hex64-decoder-frame/v1").hash(&frame).as_array();
    let attempt = [9; 32];
    let answers: Vec<_> = tokens.iter().map(|n| n.to_le_bytes().to_vec()).collect();
    let answer_root = tree(&spec, &attempt, 2, &answers, tokens.len() - 1).0;
    let counts = [65, tokens.len() as u64, tokens.len() as u64, 65 + tokens.len() as u64];
    let mut roots = [h(103), answer_root, h(104), Hash64::default()];
    let last = *tokens.last().unwrap();
    let mut end = vec![terminal_tag, u8::from(last == 7)];
    for value in [counts[3] as u32 - 1, tokens.len() as u32, desc.max_new_tokens, last] {
        end.extend_from_slice(&value.to_le_bytes());
    }
    for root in &roots[..3] {
        end.extend_from_slice(root.as_byte_slice());
    }
    let mut trace: Vec<_> = (0..counts[3] - 1).map(|n| n.to_le_bytes().to_vec()).collect();
    trace.push(end.clone());
    let (trace_root, terminal_path) = tree(&spec, &attempt, 4, &trace, trace.len() - 1);
    roots[3] = trace_root;
    let ticket = terminal::hex64_work_ticket(&spec, &attempt, &counts, &roots).unwrap();
    LocalFixture {
        pinned: PinnedWork { spec, attempt, ticket, counts, roots },
        facts: CanonicalExecutionFactsV1 {
            version: crate::palw_canonical_ccu_v1::VERSION,
            input_tokens: 65,
            generated_tokens: tokens.len() as u32,
            stop: if last == 7 { CanonicalStopV1::Eos } else { CanonicalStopV1::Limit },
            last_token: last,
            reused_prefix: None,
            routes: Vec::new(),
        },
        base,
        frame,
        answers,
        terminal: end,
        terminal_path,
    }
}

#[test]
fn authenticated_terminal_distinguishes_false_facts_from_a_matching_execution() {
    let f = local_fixture(&[5], 2);
    let evidence = f.end();
    assert_eq!(disclosure(&f.pinned, &f.facts, &evidence).unwrap(), None);
    for changed in [
        CanonicalExecutionFactsV1 { last_token: 6, ..f.facts.clone() },
        CanonicalExecutionFactsV1 { generated_tokens: 2, ..f.facts.clone() },
        CanonicalExecutionFactsV1 { stop: CanonicalStopV1::Eos, ..f.facts.clone() },
    ] {
        assert_eq!(disclosure(&f.pinned, &changed, &evidence).unwrap(), Some(WorkFactsFaultKindV1::TerminalFacts));
    }
    let bad = local_fixture(&[5], 3);
    assert_eq!(disclosure(&bad.pinned, &bad.facts, &bad.end()).unwrap(), Some(WorkFactsFaultKindV1::InvalidTerminal));
}

#[test]
fn malformed_or_other_original_opening_never_establishes_a_fault() {
    let f = local_fixture(&[5], 2);
    let WorkFactsEvidenceV1::Terminal { mut opening } = f.end() else { unreachable!() };
    let original = opening.clone();
    opening.push(0);
    assert!(disclosure(&f.pinned, &f.facts, &WorkFactsEvidenceV1::Terminal { opening }).is_err());
    let mut corrupt = original;
    *corrupt.last_mut().unwrap() ^= 1;
    assert!(disclosure(&f.pinned, &f.facts, &WorkFactsEvidenceV1::Terminal { opening: corrupt }).is_err());
    let other = local_fixture(&[6], 2);
    assert!(disclosure(&f.pinned, &f.facts, &other.end()).is_err());
    assert!(disclosure(&f.pinned, &f.facts, &WorkFactsEvidenceV1::Terminal { opening: Vec::new() }).is_err());
}

#[test]
fn authenticated_interior_eos_detects_only_continued_generation() {
    let f = local_fixture(&[7, 5], 2);
    assert_eq!(disclosure(&f.pinned, &f.facts, &f.interior(0)).unwrap(), Some(WorkFactsFaultKindV1::PrematureEos));
    assert!(disclosure(&f.pinned, &f.facts, &f.interior(1)).is_err());
    let valid = local_fixture(&[4, 5], 2);
    assert_eq!(disclosure(&valid.pinned, &valid.facts, &valid.interior(0)).unwrap(), None);
}

#[test]
fn proof_bounds_cover_the_program_and_opening_together() {
    let max = terminal::MAX_READOUT_OPENING_BYTES;
    assert!(WorkFactsEvidenceV1::Terminal { opening: vec![0; max + 1] }.bounded().is_err());
    assert!(WorkFactsEvidenceV1::Route { route: 0, first: 0, program: vec![0; max], opening: vec![0] }.bounded().is_err());
    assert!(WorkFactsEvidenceV1::Route { route: 0, first: 0, program: Vec::new(), opening: Vec::new() }.bounded().is_err());
}

#[test]
fn replay_attribution_binds_each_role_signature_and_its_own_original_lot() {
    use crate::palw_minimal_review_v1::tests::{approval, fixture};
    use libcrux_ml_dsa::ml_dsa_87;
    let actors: [_; 2] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([231 + i as u8; 32]));
    let keys = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
    let (set, allocations, checked) = fixture(keys);
    let signed: [Vec<u8>; 2] = std::array::from_fn(|i| {
        let row = approval(&set, &allocations[i]);
        let mut wire = approval_message(&row);
        wire.extend_from_slice(ml_dsa_87::sign(&actors[i].signing_key, &wire, row.role.domain(), [0; 32]).unwrap().as_slice());
        wire
    });
    let accepted = calculate_provisional_approval(&set, &allocations, [&signed[0], &signed[1]], point(14), 20_000, &checked).unwrap();
    // Attribution-only fixture. No VerifiedMinimalApprovalV1 or native court
    // receipt is synthesized, and no settlement or Slash is claimed here.
    let fault = VerifiedWorkFactsFaultV1 {
        receipt: WorkFactsFaultReceiptV1 {
            version: VERSION,
            source: *checked.source(),
            work: checked.binding(),
            evidence: h(400),
            kind: WorkFactsFaultKindV1::TerminalFacts,
        },
    };
    for i in 0..2 {
        let attributed = attribute_replay_receipt(&accepted, &set, &allocations[i], &signed[i], &fault).unwrap();
        assert_eq!(attributed.receipt().operator, set.candidates[i].operator_id);
        assert_eq!(attributed.receipt().responsibility_source, allocations[i].responsibility_source);
        assert_eq!(attributed.receipt().liability_lot, allocations[i].liability_lot);
        assert_eq!(attributed.receipt().actor, if i == 0 { WorkFaultActorV1::G14 } else { WorkFaultActorV1::GateC });
        assert!(attribute_replay_receipt(&accepted, &set, &allocations[i], &signed[1 - i], &fault).is_err());
        let mut wrong_lot = allocations[i].clone();
        wrong_lot.liability_lot += 1;
        assert!(attribute_replay_receipt(&accepted, &set, &wrong_lot, &signed[i], &fault).is_err());
    }
    let mut changed = fault;
    changed.receipt.source.claim = h(401);
    assert!(attribute_replay_receipt(&accepted, &set, &allocations[0], &signed[0], &changed).is_err());
}

#[test]
fn hostile_court_vector_lengths_are_rejected_before_disclosure_allocation() {
    let mut bytes = WORK_FAULT_TAG.to_vec();
    bytes.extend_from_slice(&VERSION.to_le_bytes());
    bytes.extend_from_slice(Hash64::from_u64_word(1).as_byte_slice());
    bytes.push(0); // Terminal variant, but no body can satisfy this length.
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(WorkFactsCaseV1::decode(&bytes).is_err());
    let mut unknown = bytes.clone();
    unknown[8 + 2 + 64] = 255;
    assert!(WorkFactsCaseV1::decode(&unknown).is_err());
    let tiny = WorkFactsCaseV1 {
        version: VERSION,
        claim: Hash64::from_u64_word(1),
        evidence: WorkFactsEvidenceV1::Terminal { opening: vec![1] },
    };
    let mut trailing = tiny.encode().unwrap();
    trailing.push(0);
    assert!(WorkFactsCaseV1::decode(&trailing).is_err());
    assert!(WorkFactsCaseV1 { evidence: WorkFactsEvidenceV1::Terminal { opening: Vec::new() }, ..tiny }.encode().is_err());
}
