use super::readout_court::CourtFixture;
use kaspa_consensus_core::{
    Hash64,
    palw_qf1::{ROLES, Readout, ReadoutBinding, ReadoutMetadata, TreeBuilder, TreeKind, TreeRoot, WIDTH, ticket},
    palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation,
    palw_tir_attempt_v1::{PalwTirJobFactsV1, palw_tir_job_context_v1},
    palw_tir_class_v1::PalwTirClassV1,
    palw_tir_step_v1::{PalwTirLeafKindV1, PalwTirStepSpaceV1},
};
use misaka_palw_remote::tb1_exposure::exec_input::LocalOriginalBody;
use misaka_palw_tir::DType;

pub(super) fn disclosures(class: &PalwTirClassV1, metadata: &ReadoutMetadata, attempt: [u8; 32], limit: u32) -> CourtFixture {
    let answer = [65u32, 128, 151645];
    let space = PalwTirStepSpaceV1::new(class).unwrap();
    let (_, argmax) = ReadoutBinding::from_step_space(&space, metadata.final_norm).unwrap().argmax();
    let logits = space.program.logits;
    let ctx = palw_tir_job_context_v1(&PalwTirJobFactsV1::of(class, &space.program, Hash64::default()), (1, 3));
    let zero = [0; WIDTH];
    let mut readout = Readout::default();
    for _ in answer {
        readout.step(&[&zero; ROLES]).unwrap();
    }
    let (z, chunks) = readout.finish(1, &answer, limit).unwrap();

    let mut cursor = 1;
    let mut decision_indexes = [None; 3];
    let mut argmax_indexes = [None; 2];
    let mut logit_indexes = [None; 3];
    for position in 0..3 {
        for leaf in space.leaves_of_position(&ctx, position as u32) {
            if let PalwTirLeafKindV1::Commit { occurrence, node, first_element, .. } = leaf.kind {
                if occurrence as usize == space.occurrences().len() - 1 {
                    match (position, node, first_element) {
                        (0 | 1, n, 0) if n == argmax => argmax_indexes[position] = Some(cursor),
                        (0, n, 64) if n == logits => logit_indexes[0] = Some(cursor),
                        (1, n, 128) if n == logits => logit_indexes[1] = Some(cursor),
                        (1, n, 64) if n == logits => logit_indexes[2] = Some(cursor),
                        _ => {}
                    }
                }
                cursor += 1;
            }
        }
        decision_indexes[position] = Some(cursor);
        cursor += 1;
    }
    let count = cursor + chunks.len() as u64 + 2;
    let openings: [Option<u64>; 8] =
        [decision_indexes.as_slice(), argmax_indexes.as_slice(), logit_indexes.as_slice()].concat().try_into().unwrap();
    assert!(openings.iter().all(Option::is_some));

    let decision = |step: u32, token: u32, max: i32| {
        [
            &[2][..],
            &20u32.to_le_bytes(),
            &step.to_le_bytes(),
            &step.to_le_bytes(),
            &token.to_le_bytes(),
            &max.to_le_bytes(),
            &u32::from(argmax).to_le_bytes(),
        ]
        .concat()
    };
    let post_tile = |pos: u32, node: u16, first: u32, dtype: DType, data: &[u8]| {
        [
            &[1][..],
            &(18 + data.len() as u32).to_le_bytes(),
            &pos.to_le_bytes(),
            &[2],
            &u16::MAX.to_le_bytes(),
            &u32::from(node).to_le_bytes(),
            &first.to_le_bytes(),
            &((data.len() / dtype.width()) as u16).to_le_bytes(),
            &[dtype.tag()],
            data,
        ]
        .concat()
    };
    let logit_tile = |pos, first, lanes: &[(usize, i32)]| {
        let mut values = [0; 256];
        for &(index, value) in lanes {
            values[index * 4..(index + 1) * 4].copy_from_slice(&value.to_le_bytes());
        }
        post_tile(pos, logits, first, DType::I32, &values)
    };
    let records = [
        decision(0, answer[0], 10),
        decision(1, answer[1], 25),
        decision(2, 151643, 20),
        post_tile(0, argmax, 0, DType::Idx, &answer[0].to_le_bytes()),
        post_tile(1, argmax, 0, DType::Idx, &answer[1].to_le_bytes()),
        logit_tile(0, 64, &[(1, 10), (2, 9)]),
        logit_tile(1, 128, &[(0, 25)]),
        logit_tile(1, 64, &[(0, 25), (1, 26)]),
    ];
    let mut trace = TreeBuilder::with_openings(attempt, TreeKind::Trace, count, count, openings).unwrap();
    for index in 0..count {
        let bytes = openings.iter().position(|&key| key == Some(index)).map(|i| records[i].as_slice()).unwrap_or(&[1]);
        trace.push(bytes).unwrap();
    }
    let (trace, paths) = trace.finish_with_openings().unwrap();
    let mut answers = TreeBuilder::with_openings(attempt, TreeKind::Answer, 3, 3, [Some(0), Some(1), Some(2)]).unwrap();
    for token in answer {
        answers.push(&token.to_le_bytes()).unwrap();
    }
    let (answer_root, answer_paths) = answers.finish_with_openings().unwrap();
    let input = 1u32.to_le_bytes();
    let roots = [
        TreeRoot::build(attempt, TreeKind::Input, std::iter::once(input.as_slice()), 1).unwrap(),
        answer_root,
        TreeRoot::build(attempt, TreeKind::Readout, std::iter::once(z.as_slice()), 1).unwrap(),
        trace,
    ];
    let body = LocalOriginalBody {
        counts: roots.map(|root| root.count()),
        roots: roots.map(|root| Hash64::from_bytes(root.digest)),
        ticket: ticket(roots.each_ref()).unwrap(),
    };
    let layout = borsh::to_vec(&class.layout).unwrap();
    let metadata = borsh::to_vec(metadata).unwrap();
    let open = |wire: &mut Vec<u8>, leaf: usize, path: usize| {
        wire.extend_from_slice(&records[leaf]);
        wire.extend_from_slice(paths[path].as_flattened());
    };
    let wire = |step: usize, competitor: Option<u32>, wrong_path: bool| {
        let mut wire = (layout.len() as u32).to_le_bytes().to_vec();
        wire.extend_from_slice(&layout);
        wire.extend_from_slice(&metadata);
        wire.extend_from_slice(&(step as u32).to_le_bytes());
        open(&mut wire, step, step);
        wire.extend_from_slice(&answer[step].to_le_bytes());
        wire.extend_from_slice(answer_paths[step].as_flattened());
        if let Some(competitor) = competitor {
            open(&mut wire, 3 + step, 3 + step);
            wire.extend_from_slice(&competitor.to_le_bytes());
            open(&mut wire, 5 + step, 5 + step);
            if step == 1 {
                open(&mut wire, 7, if wrong_path { 6 } else { 7 });
            }
        }
        wire
    };
    CourtFixture {
        relation: Qf1TerminalRelation::DecodeDecision,
        body,
        cases: vec![
            (wire(0, Some(66), false), false),
            (wire(1, Some(64), false), true),
            (wire(1, Some(65), false), true),
            (wire(2, None, false), true),
        ],
        rejected: vec![(wire(1, Some(64), true), "unauthenticated QF1 Readout record")],
    }
}

pub(super) fn geometry(class: &PalwTirClassV1, metadata: &ReadoutMetadata, attempt: [u8; 32], extra_record: bool) -> CourtFixture {
    let space = PalwTirStepSpaceV1::new(class).unwrap();
    let job = palw_tir_job_context_v1(&PalwTirJobFactsV1::of(class, &space.program, Hash64::default()), (1, 1));
    let tiles =
        space.leaves_of_position(&job, 0).into_iter().filter(|leaf| matches!(leaf.kind, PalwTirLeafKindV1::Commit { .. })).count();
    let chunks = kaspa_consensus_core::palw_qf1::readout_chunks::record_count(1).unwrap();
    let count = tiles as u64 + u64::from(chunks) + 4 + u64::from(extra_record);
    // The case disputes the signed length. No trace record is opened.
    let trace = TreeRoot::from_claimed_digest(attempt, TreeKind::Trace, count, [19; 64]).unwrap();
    let roots = [
        TreeRoot::build(attempt, TreeKind::Input, std::iter::once(1u32.to_le_bytes().as_slice()), 1).unwrap(),
        TreeRoot::build(attempt, TreeKind::Answer, std::iter::once(151645u32.to_le_bytes().as_slice()), 1).unwrap(),
        TreeRoot::build(attempt, TreeKind::Readout, std::iter::once([0; 64].as_slice()), 1).unwrap(),
        trace,
    ];
    let body = LocalOriginalBody {
        counts: roots.map(|root| root.count()),
        roots: roots.map(|root| Hash64::from_bytes(root.digest)),
        ticket: ticket(roots.each_ref()).unwrap(),
    };

    let layout = borsh::to_vec(&class.layout).unwrap();
    let mut wire = (layout.len() as u32).to_le_bytes().to_vec();
    wire.extend_from_slice(&layout);
    wire.extend_from_slice(&borsh::to_vec(metadata).unwrap());
    let mut trailing = wire.clone();
    trailing.push(0);
    CourtFixture {
        relation: Qf1TerminalRelation::TraceGeometry,
        body,
        cases: vec![(wire, extra_record)],
        rejected: vec![(trailing, "trailing bytes in QF1 trace geometry disclosure")],
    }
}
