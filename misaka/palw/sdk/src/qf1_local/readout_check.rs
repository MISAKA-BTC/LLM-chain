//! Authenticated Readout and history sources in a pinned QF1 Original.
use super::{INVENTORY_ROOT, TOKENIZER, fixed_readout_parameters, layout, program, residual_tiles};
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
    position: u32,
    role: usize,
    producer: (u8, u16),
) -> Result<u64, String> {
    let decisions = position.saturating_sub(job.prefill - 1);
    let mut leaf =
        1 + u64::from(decisions) + u64::try_from(space.running_commit_tiles(job, position)).map_err(|_| "TRACE position overflow")?;
    for (occurrence, &(block, _)) in space.occurrences().iter().enumerate() {
        let h = space.info.blocks[block as usize].window.map_or(1, |w| (position + 1).min(w));
        for (node, value) in space.program.blocks[block as usize].nodes.iter().enumerate() {
            if occurrence == role + 1 && value.commit && (block, node as u16) == producer {
                return Ok(leaf);
            }
            if value.commit {
                leaf += value.out.elements_at(u64::from(h)).div_ceil(64);
            }
        }
    }
    Err("registered tile producer is absent".into())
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
        return Err("TirValue differs from the registered source coordinates or lane encoding".into());
    }
    Ok(&record[23..])
}

struct OriginalLayout {
    space: PalwTirStepSpaceV1,
    binding: ReadoutBinding,
    job: PalwTirJobShapeV1,
    steps: u32,
    first_chunk: u64,
}

#[derive(Clone, Copy)]
pub enum Profile {
    FixedScale,
    PortableTiles,
}

fn original_layout(archive: &RetainedOriginal, context: Hash64, limit: u32, profile: Profile) -> Result<OriginalLayout, String> {
    let (model, inventory, (manifest, scales)) = match profile {
        Profile::FixedScale => (program()?, INVENTORY_ROOT, fixed_readout_parameters()),
        Profile::PortableTiles => {
            (residual_tiles::program()?, residual_tiles::FULL_ROOT, residual_tiles::portable_readout_parameters()?)
        }
    };
    let class = PalwTirClassV1 {
        version: PALW_TIR_CLASS_VERSION_V1,
        program: model.program.encode(),
        layout: layout(&model.program),
        tokenizer_id: TOKENIZER.parse().map_err(|_| "invalid pinned tokenizer")?,
    };
    let space = PalwTirStepSpaceV1::new(&class).map_err(|e| e.to_string())?;
    let binding = ReadoutBinding::from_step_space(&space, model.final_norm)?;
    let descriptor =
        binding.instance_descriptor(manifest, class.class_id(&inventory.parse().map_err(|_| "invalid pinned inventory")?), &scales);
    archive.check_context(context, descriptor, limit).map_err(|e| e.to_string())?;
    let [prompt, answer, _, trace] = archive.roots();
    let prompt = u32::try_from(prompt.count()).map_err(|_| "invalid prompt length")?;
    let steps = u32::try_from(answer.count()).map_err(|_| "invalid answer length")?;
    if steps == 0 || steps > limit {
        return Err("invalid Original answer length".into());
    }
    let job = PalwTirJobShapeV1 { prefill: prompt, positions: prompt + steps - 1 };
    let tiles = space.running_commit_tiles(&job, job.positions);
    let first_chunk = u64::try_from(tiles + u128::from(steps) + 2).map_err(|_| "TRACE index overflow")?;
    if first_chunk + u64::from(record_count(steps)?) + 1 != trace.count() {
        return Err("Original TRACE count differs from the registered program".into());
    }
    Ok(OriginalLayout { space, binding, job, steps, first_chunk })
}

/// Return the named 64-lane i16 tile written by the registered HistAppend at this position.
/// This authenticates the append source, including for prefill positions before the first decision.
pub fn kv_tile(
    archive: &RetainedOriginal,
    context: Hash64,
    limit: u32,
    position: u32,
    layer: usize,
    history: &str,
    tile: usize,
) -> Result<[u8; 128], String> {
    kv_tile_for(Profile::FixedScale, archive, context, limit, position, layer, history, tile)
}

pub fn kv_tile_for(
    profile: Profile,
    archive: &RetainedOriginal,
    context: Hash64,
    limit: u32,
    position: u32,
    layer: usize,
    history: &str,
    tile: usize,
) -> Result<[u8; 128], String> {
    if !matches!(history, "key" | "value") {
        return Err("expected key or value history".into());
    }
    let OriginalLayout { space, job, .. } = original_layout(archive, context, limit, profile)?;
    if position >= job.positions || layer >= space.program.schedule.layers.len() {
        return Err("KV coordinate outside Original".into());
    }
    let block = space.program.schedule.layers[layer];
    let nodes = &space.program.blocks[usize::from(block)].nodes;
    let mut producers = nodes.iter().filter_map(|node| {
        let misaka_palw_tir::Prim::HistAppend { state } = node.prim else { return None };
        let state = &space.program.states[usize::from(state)];
        let [misaka_palw_tir::Ref::Node(source)] = node.inputs.as_slice() else { return None };
        (state.name == history && state.per_layer && state.dtype == misaka_palw_tir::DType::I16 && state.shape == [1024])
            .then_some(*source)
    });
    let (Some(node), None) = (producers.next(), producers.next()) else {
        return Err("expected one registered KV append source".into());
    };
    if tile >= 16 {
        return Err("KV tile outside registered row".into());
    }
    let base = producer_base(&space, &job, position, layer, (block, node))?;
    let opening = archive.opening(TreeKind::Trace, base + tile as u64).map_err(|e| e.to_string())?;
    source_payload(&opening.record, position, layer, node, tile)?.try_into().map_err(|_| "invalid KV tile width".into())
}

/// Check one Readout compression against its registered source bytes and preceding chain.
pub fn check_for(profile: Profile, archive: &RetainedOriginal, context: Hash64, limit: u32, index: u32) -> Result<bool, String> {
    let OriginalLayout { space, binding, job, steps, first_chunk } = original_layout(archive, context, limit, profile)?;
    if index >= record_count(steps)? {
        return Err("chunk outside admitted answer".into());
    }
    let prompt = job.prefill;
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
                        let leaf = producer_base(&space, &job, prompt - 1 + step, role, producer)?;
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

pub fn check(archive: &RetainedOriginal, context: Hash64, limit: u32, index: u32) -> Result<bool, String> {
    check_for(Profile::FixedScale, archive, context, limit, index)
}
