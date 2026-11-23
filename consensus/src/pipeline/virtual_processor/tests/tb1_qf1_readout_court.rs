use kaspa_consensus_core::{
    Hash64,
    palw_qf1::{ROLES, Readout, ReadoutBinding, ReadoutMetadata, TreeBuilder, TreeKind, TreeRoot, WIDTH, ticket},
    palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation,
    palw_tir_attempt_v1::{PalwTirJobFactsV1, palw_tir_job_context_v1},
    palw_tir_class_v1::PalwTirClassV1,
    palw_tir_court_v1::{PalwTirInventoryIndexV1, PalwTirParamOpeningV1},
    palw_tir_step_v1::{PalwTirJobShapeV1, PalwTirLeafKindV1, PalwTirStepSpaceV1},
};
use misaka_palw_remote::tb1_exposure::exec_input::LocalOriginalBody;
use misaka_palw_tir_exec::node::{TirArtifactV1, TirParamOpenerV1};

pub(super) struct CourtFixture {
    pub relation: Qf1TerminalRelation,
    pub body: LocalOriginalBody,
    pub cases: Vec<(Vec<u8>, bool)>,
    pub rejected: Vec<(Vec<u8>, &'static str)>,
}

pub(super) fn committed_disclosures(
    class: &PalwTirClassV1,
    metadata: &ReadoutMetadata,
    attempt: [u8; 32],
    limit: u32,
    tir_artifact: Option<&TirArtifactV1>,
) -> CourtFixture {
    // Give the first residual distinct values so the compression check depends
    // on reading the right byte in the right tile, including inside an i16.
    let residual: Vec<_> = (0..WIDTH).map(|i| (i as i16) * 3 - 4000).collect();
    let zero = [0; WIDTH];
    let mut second = zero;
    second[0] = residual[0] + 1;
    let mut vectors = [&zero[..]; ROLES];
    vectors[0] = &residual;
    vectors[1] = &second;
    let answer = [151645u32];
    let mut readout = Readout::default();
    readout.step(&vectors).unwrap();
    let (z, chunks) = readout.finish(1, &answer, limit).unwrap();
    let space = PalwTirStepSpaceV1::new(class).unwrap();
    let binding = ReadoutBinding::from_step_space(&space, metadata.final_norm).unwrap();
    let ctx = palw_tir_job_context_v1(&PalwTirJobFactsV1::of(class, &space.program, Hash64::default()), (1, 1));
    let leaves = space.leaves_of_position(&ctx, 0);
    let total = space.running_commit_tiles(&PalwTirJobShapeV1 { prefill: 1, positions: 1 }, 1) as u64 + 4 + chunks.len() as u64;
    let first_chunk = total - 1 - chunks.len() as u64;
    let mut openings = [None; 132];
    let pre_node = space.program.blocks[usize::from(space.program.schedule.pre)].carry_out[0];
    for leaf in leaves {
        if let PalwTirLeafKindV1::Commit { layer: Some(layer @ (0 | 1)), node, first_element, .. } = leaf.kind
            && node == binding.producers()[usize::from(layer)].1
        {
            openings[usize::from(layer) * 64 + (first_element / 64) as usize] = Some(leaf.index + 1);
        }
        if let PalwTirLeafKindV1::Commit { occurrence: 0, node, first_element: 0, .. } = leaf.kind
            && node == pre_node
        {
            openings[131] = Some(leaf.index + 1);
        }
    }
    assert!(openings[..128].iter().all(Option::is_some));
    for (index, opening) in openings[128..131].iter_mut().enumerate() {
        *opening = Some(first_chunk + index as u64);
    }

    let records: [Vec<u8>; 132] = std::array::from_fn(|i| {
        let mut bytes;
        if i < 128 || i == 131 {
            let pre = i == 131;
            let (layer, tile, producer) =
                if pre { (u16::MAX, 0, pre_node) } else { ((i / 64) as u16, i % 64, binding.producers()[i / 64].1) };
            bytes = vec![1];
            bytes.extend_from_slice(&146u32.to_le_bytes());
            bytes.extend_from_slice(&0u32.to_le_bytes());
            bytes.push(u8::from(!pre));
            bytes.extend_from_slice(&layer.to_le_bytes());
            bytes.extend_from_slice(&u32::from(producer).to_le_bytes());
            bytes.extend_from_slice(&((tile * 64) as u32).to_le_bytes());
            bytes.extend_from_slice(&64u16.to_le_bytes());
            bytes.push(1);
            let mut pre_values = [0i16; 64];
            pre_values[1] = 10;
            let values = if pre { &pre_values[..] } else { &vectors[usize::from(layer)][tile * 64..(tile + 1) * 64] };
            for value in values {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        } else {
            let chunk = &chunks[i - 128];
            let mut chain = chunk.chain_after;
            if i == 130 {
                chain[0] ^= 1;
            }
            bytes = vec![4];
            bytes.extend_from_slice(&79u32.to_le_bytes());
            bytes.extend_from_slice(&chunk.index.to_le_bytes());
            bytes.extend_from_slice(&chunk.consumed.to_le_bytes());
            bytes.extend_from_slice(&chunk.length.to_le_bytes());
            bytes.push(u8::from(chunk.final_flag));
            bytes.extend_from_slice(&chain);
        }
        bytes
    });
    let mut trace = TreeBuilder::with_openings(attempt, TreeKind::Trace, total, total, openings).unwrap();
    for index in 0..total {
        let record = openings.iter().position(|&ordinal| ordinal == Some(index)).map(|i| records[i].as_slice()).unwrap_or(&[1]);
        trace.push(record).unwrap();
    }
    let (trace, paths) = trace.finish_with_openings().unwrap();
    let input = 1u32.to_le_bytes();
    let output = answer[0].to_le_bytes();
    let roots = [
        TreeRoot::build(attempt, TreeKind::Input, std::iter::once(input.as_slice()), 1).unwrap(),
        TreeRoot::build(attempt, TreeKind::Answer, std::iter::once(output.as_slice()), 1).unwrap(),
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
    let mut prefix = (layout.len() as u32).to_le_bytes().to_vec();
    prefix.extend_from_slice(&layout);
    prefix.extend_from_slice(&metadata);
    if let Some(artifact) = tir_artifact {
        let coordinate = |wire: &mut Vec<u8>, occurrence: u16, node: u16| {
            wire.extend_from_slice(&0u32.to_le_bytes());
            wire.extend_from_slice(&occurrence.to_le_bytes());
            wire.extend_from_slice(&node.to_le_bytes());
            wire.extend_from_slice(&0u32.to_le_bytes());
        };
        let mut valid = prefix.clone();
        coordinate(&mut valid, 2, binding.producers()[1].1);
        valid.extend_from_slice(&0u16.to_le_bytes()); // lane
        valid.extend_from_slice(&records[64]);
        valid.extend_from_slice(paths[64].as_flattened());
        valid.extend_from_slice(&1u16.to_le_bytes()); // one committed operand
        coordinate(&mut valid, 1, binding.producers()[0].1);
        valid.extend_from_slice(&records[0]);
        let mut wrong_path = valid.clone();
        wrong_path.extend_from_slice(paths[1].as_flattened());
        valid.extend_from_slice(paths[0].as_flattened());
        for wire in [&mut valid, &mut wrong_path] {
            wire.extend_from_slice(&0u16.to_le_bytes()); // no tokens read
            wire.extend_from_slice(&borsh::to_vec(&PalwTirParamOpeningV1::None).unwrap());
        }
        let mut refuted = prefix;
        coordinate(&mut refuted, 0, pre_node);
        refuted.extend_from_slice(&1u16.to_le_bytes());
        refuted.extend_from_slice(&records[131]);
        refuted.extend_from_slice(paths[131].as_flattened());
        refuted.extend_from_slice(&0u16.to_le_bytes()); // no committed operands
        refuted.extend_from_slice(&1u16.to_le_bytes()); // one token opening
        refuted.extend_from_slice(&0u32.to_le_bytes());
        refuted.extend_from_slice(&input); // one-leaf tree has no siblings
        let inventory = PalwTirInventoryIndexV1::new(&space.program).unwrap();
        let leaf = inventory.leaf_of(0, None, 2).unwrap();
        let mut wrong_parameter = refuted.clone();
        let proof = artifact.param_carriage(&[leaf]).unwrap();
        refuted.extend_from_slice(&borsh::to_vec(&proof).unwrap());
        let PalwTirParamOpeningV1::Single(mut wrong) = proof else { unreachable!() };
        wrong.opened[0].1.bytes[2] ^= 1;
        wrong_parameter.extend_from_slice(&borsh::to_vec(&PalwTirParamOpeningV1::Single(wrong)).unwrap());
        return CourtFixture {
            body,
            relation: Qf1TerminalRelation::TirLane,
            cases: vec![(valid, false), (refuted, true)],
            rejected: vec![
                (wrong_path, "unauthenticated QF1 Readout record"),
                (wrong_parameter, "unauthenticated QF1 TIR parameter evidence"),
            ],
        };
    }
    let wire = |chunk: u32, substitute: bool| {
        let mut wire = prefix.clone();
        wire.extend_from_slice(&chunk.to_le_bytes());
        let domain_and_header = b"misaka/palw/qf1/readout/v1\0".len() + 5;
        let first = (chunk as usize * 4096).saturating_sub(domain_and_header) / 128;
        let end = ((chunk as usize + 1) * 4096 - domain_and_header).div_ceil(128);
        let current = 128 + chunk as usize;
        for index in (current - usize::from(chunk != 0)..=current).chain(first..end) {
            let path_index = if substitute && index == first { index + 1 } else { index };
            wire.extend_from_slice(&records[index]);
            wire.extend_from_slice(paths[path_index].as_flattened());
        }
        wire
    };
    CourtFixture {
        body,
        relation: Qf1TerminalRelation::ReadoutChunk,
        cases: vec![(wire(0, false), false), (wire(2, false), true)],
        rejected: vec![(wire(2, true), "unauthenticated QF1 Readout record")],
    }
}
