//! Local check of one fixed-scale Readout compression from an authenticated retained Original.
use super::{INVENTORY_ROOT, TOKENIZER, fixed_readout_parameters, layout, program};
use kaspa_consensus_core::{
    Hash64,
    palw_qf1::{
        ROLES, ReadoutBinding, TreeKind, WIDTH,
        readout_chunks::{CHUNK_BYTES, HashChunk, encoded_len, record_count},
    },
    palw_tir_class_v1::{PALW_TIR_CLASS_VERSION_V1, PalwTirClassV1},
    palw_tir_step_v1::{PalwTirJobShapeV1, PalwTirStepSpaceV1},
};
use misaka_palw_tir_exec::node::qf1::RetainedOriginal;

const DOMAIN: &[u8] = b"misaka/palw/qf1/readout/v1\0";
const STEP_BYTES: usize = 5 + 2 * ROLES * WIDTH;

fn chunk(record: &[u8]) -> Result<HashChunk, String> {
    if record.len() != 84 || record[..5] != [4, 79, 0, 0, 0] || record[19] > 1 {
        return Err("invalid ReadoutChunk envelope".into());
    }
    Ok(HashChunk {
        index: u32::from_le_bytes(record[5..9].try_into().unwrap()),
        consumed: u64::from_le_bytes(record[9..17].try_into().unwrap()),
        length: u16::from_le_bytes(record[17..19].try_into().unwrap()),
        final_flag: record[19] == 1,
        chain_after: record[20..84].try_into().unwrap(),
    })
}

// Init comes before all tiles; each earlier decision adds a DecodeDecision record.
fn producer_base(
    space: &PalwTirStepSpaceV1,
    job: &PalwTirJobShapeV1,
    step: u32,
    role: usize,
    producer: (u8, u16),
) -> Result<u64, String> {
    let position = job.prefill - 1 + step;
    let mut leaf =
        1 + u64::from(step) + u64::try_from(space.running_commit_tiles(job, position)).map_err(|_| "TRACE position overflow")?;
    for (occurrence, &(block, _)) in space.occurrences().iter().enumerate() {
        let h = space.info.blocks[block as usize].window.map_or(1, |w| (position + 1).min(w));
        for (node, value) in space.program.blocks[block as usize].nodes.iter().enumerate() {
            if occurrence == role + 1 && (block, node as u16) == producer {
                return Ok(leaf);
            }
            if value.commit {
                leaf += value.out.elements_at(u64::from(h)).div_ceil(64);
            }
        }
    }
    Err("registered Readout producer is absent".into())
}

fn source_payload(record: &[u8], position: u32, role: usize, node: u16, tile: usize) -> Result<&[u8], String> {
    let (stage, layer) = if role + 1 == ROLES { (2, u16::MAX) } else { (1, role as u16) };
    if record.len() != 151
        || record[..5] != [1, 146, 0, 0, 0]
        || record[5..9] != position.to_le_bytes()
        || record[9] != stage
        || record[10..12] != layer.to_le_bytes()
        || record[12..16] != u32::from(node).to_le_bytes()
        || record[16..20] != ((tile * 64) as u32).to_le_bytes()
        || record[20..23] != [64, 0, 1]
        || record[23..].chunks_exact(2).any(|v| v == [0, 128])
    {
        return Err("TirValue differs from the registered Readout source".into());
    }
    Ok(&record[23..])
}

/// Return whether this chunk agrees with its preceding chain and its registered source bytes.
/// The external caller supplies the EXEC context and registered generation limit.
pub fn check(archive: &RetainedOriginal, context: Hash64, limit: u32, index: u32) -> Result<bool, String> {
    let model = program()?;
    let class = PalwTirClassV1 {
        version: PALW_TIR_CLASS_VERSION_V1,
        program: model.program.encode(),
        layout: layout(&model.program),
        tokenizer_id: TOKENIZER.parse().map_err(|_| "invalid pinned tokenizer")?,
    };
    let space = PalwTirStepSpaceV1::new(&class).map_err(|e| e.to_string())?;
    let binding = ReadoutBinding::from_step_space(&space, model.final_norm)?;
    let (manifest, scales) = fixed_readout_parameters();
    let descriptor = binding.instance_descriptor(
        manifest,
        class.class_id(&INVENTORY_ROOT.parse().map_err(|_| "invalid pinned inventory")?),
        &scales,
    );
    archive.check_context(context, descriptor, limit).map_err(|e| e.to_string())?;
    let [prompt, answer, _, trace] = archive.roots();
    let prompt = u32::try_from(prompt.count()).map_err(|_| "invalid prompt length")?;
    let steps = u32::try_from(answer.count()).map_err(|_| "invalid answer length")?;
    if steps > limit || index >= record_count(steps)? {
        return Err("chunk outside admitted answer".into());
    }
    let job = PalwTirJobShapeV1 { prefill: prompt, positions: prompt + steps - 1 };
    let tiles = space.running_commit_tiles(&job, job.positions);
    let first_chunk = u64::try_from(tiles + u128::from(steps) + 2).map_err(|_| "TRACE index overflow")?;
    if first_chunk + u64::from(record_count(steps)?) + 1 != trace.count() {
        return Err("Original TRACE count differs from the registered program".into());
    }
    let open = |i| archive.opening(TreeKind::Trace, i).map(|o| o.record).map_err(|e| e.to_string());
    let at = first_chunk + u64::from(index);
    let current = chunk(&open(at)?)?;
    let previous = if index > 0 { Some(chunk(&open(at - 1)?)?) } else { None };
    let mut offset = index as usize * CHUNK_BYTES;
    let end = (offset + CHUNK_BYTES).min(encoded_len(steps)? as usize);
    let mut source = Vec::with_capacity(end - offset);
    let mut cached_producer = None;
    while offset < end {
        let mut header = [1, 0, 0, 0, 0];
        let record;
        let bytes = if offset < DOMAIN.len() {
            &DOMAIN[offset..]
        } else {
            let relative = offset - DOMAIN.len();
            let step = (relative / STEP_BYTES) as u32;
            let within = relative % STEP_BYTES;
            if step == steps || within < header.len() {
                if step == steps {
                    header[0] = 255;
                }
                header[1..].copy_from_slice(&step.to_le_bytes());
                &header[within..]
            } else {
                let byte = within - header.len();
                let role = byte / (2 * WIDTH);
                let tile = byte % (2 * WIDTH) / 128;
                let producer = binding.producers()[role];
                let base = match cached_producer {
                    Some((key, leaf)) if key == (step, role) => leaf,
                    _ => {
                        let leaf = producer_base(&space, &job, step, role, producer)?;
                        cached_producer = Some(((step, role), leaf));
                        leaf
                    }
                };
                record = open(base + tile as u64)?;
                &source_payload(&record, prompt - 1 + step, role, producer.1, tile)?[byte % 128..]
            }
        };
        let n = bytes.len().min(end - offset);
        source.extend_from_slice(&bytes[..n]);
        offset += n;
    }
    Ok(current.verify(steps, index, previous.as_ref(), &source))
}
