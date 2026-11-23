use kaspa_consensus_core::{
    Hash64,
    palw_qf1::{ROLES, Readout, ReadoutBinding, ReadoutMetadata, TreeBuilder, TreeKind, TreeRoot, WIDTH, ticket},
    palw_tir_attempt_v1::{PalwTirJobFactsV1, palw_tir_job_context_v1},
    palw_tir_class_v1::PalwTirClassV1,
    palw_tir_step_v1::{PalwTirJobShapeV1, PalwTirLeafKindV1, PalwTirStepSpaceV1},
};
use misaka_palw_remote::tb1_exposure::exec_input::LocalOriginalBody;

pub(super) struct ReadoutFixture {
    pub body: LocalOriginalBody,
    pub valid: Vec<u8>,
    pub refuted: Vec<u8>,
    pub wrong_path: Vec<u8>,
}

pub(super) fn committed_disclosures(
    class: &PalwTirClassV1,
    metadata: &ReadoutMetadata,
    attempt: [u8; 32],
    limit: u32,
) -> ReadoutFixture {
    // Give the first residual distinct values so the compression check depends
    // on reading the right byte in the right tile, including inside an i16.
    let residual: Vec<_> = (0..WIDTH).map(|i| (i as i16) * 3 - 4000).collect();
    let zero = [0; WIDTH];
    let mut vectors = [&zero[..]; ROLES];
    vectors[0] = &residual;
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
    let mut openings = [None; 131];
    for leaf in leaves {
        if let PalwTirLeafKindV1::Commit { layer: Some(layer @ (0 | 1)), node, first_element, .. } = leaf.kind
            && node == binding.producers()[usize::from(layer)].1
        {
            openings[usize::from(layer) * 64 + (first_element / 64) as usize] = Some(leaf.index + 1);
        }
    }
    assert!(openings[..128].iter().all(Option::is_some));
    for (index, opening) in openings[128..].iter_mut().enumerate() {
        *opening = Some(first_chunk + index as u64);
    }

    let records: [Vec<u8>; 131] = std::array::from_fn(|i| {
        let mut bytes;
        if i < 128 {
            let layer = i / 64;
            let tile = i % 64;
            let (_, producer) = binding.producers()[layer];
            bytes = vec![1];
            bytes.extend_from_slice(&146u32.to_le_bytes());
            bytes.extend_from_slice(&0u32.to_le_bytes());
            bytes.push(1);
            bytes.extend_from_slice(&(layer as u16).to_le_bytes());
            bytes.extend_from_slice(&u32::from(producer).to_le_bytes());
            bytes.extend_from_slice(&((tile * 64) as u32).to_le_bytes());
            bytes.extend_from_slice(&64u16.to_le_bytes());
            bytes.push(1);
            for value in &vectors[layer][tile * 64..(tile + 1) * 64] {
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
    let wire = |chunk: u32, substitute: bool| {
        let mut wire = (layout.len() as u32).to_le_bytes().to_vec();
        wire.extend_from_slice(&layout);
        wire.extend_from_slice(&metadata);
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
    ReadoutFixture { body, valid: wire(0, false), refuted: wire(2, false), wrong_path: wire(2, true) }
}
