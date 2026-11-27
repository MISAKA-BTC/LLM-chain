//! Bounded replay of the pre-block carry from authenticated parameter pieces and the job token.
//! The reference evaluator walks the pinned TIR graph; the witness cannot select an operation.
use super::{
    TirArtifactV1,
    decoder_spec::DecoderSpec,
    decoder_work::{check_position_token, open_ticket_tile},
    inventory::{TirByteSourceV1, individual_openings},
    residency::{InstanceBytes, authenticate_instance},
};
use kaspa_consensus_core::{
    Hash64,
    palw_artifact::{
        PalwArtifactMultiproofStreamV1, PalwArtifactOpeningV1, PalwArtifactOperandV1, palw_artifact_opening_path_len_v1,
        verify_artifact_multiproof_v1, verify_artifact_opening_v1,
    },
    palw_tir_court_v1::PalwTirInventoryIndexV1,
};
use misaka_palw_tir::{
    Dim, TirError, TirErrorKind, TirProgramV1, TirResult,
    demand::{DemandContext, DemandLimits, DemandRequest, DemandSource, DemandTarget, StateSupply, eval_demanded, history_length_v1},
};
use std::collections::{BTreeMap, BTreeSet};

pub mod history;
pub mod projection;

type Reader<'a> = dyn FnMut(u16, Option<u16>, usize) -> Result<i128, String> + 'a;

const MAX_PIECES: usize = 16;
pub const MAX_COURT_BYTES: usize = 1 << 20;

pub struct PreCarryRequest {
    pub position: u32,
    /// Taken independently from the fixed job input or the preceding generated tokens.
    pub token: u32,
    pub first_lane: u32,
}

struct Params<F, N> {
    input: Option<(u32, u32)>,
    node_value: N,
    read: F,
}

fn missing() -> TirError {
    TirError::new(TirErrorKind::Missing, "missing committed node, token or state in local calculation")
}

impl<F: FnMut(u16, Option<u16>, usize) -> Result<i128, String>, N: FnMut(DemandContext, u16, usize) -> TirResult<i128>> DemandSource
    for Params<F, N>
{
    fn param(&mut self, param: u16, layer: Option<u16>, idx: usize) -> TirResult<i128> {
        (self.read)(param, layer, idx).map_err(|e| TirError::new(TirErrorKind::Missing, e))
    }
    fn node(&mut self, ctx: DemandContext, node: u16, i: usize) -> TirResult<i128> {
        (self.node_value)(ctx, node, i)
    }
    fn state(&mut self, _: u32, _: u16, _: Option<u16>, _: usize) -> TirResult<StateSupply> {
        Err(missing())
    }
    fn hist_row(&mut self, _: u32, _: u16, _: Option<u16>, _: u32, _: usize) -> TirResult<i128> {
        Err(missing())
    }
    fn token(&mut self, pos: u32) -> TirResult<u32> {
        self.input.filter(|(at, _)| *at == pos).map(|(_, t)| t).ok_or_else(missing)
    }
}

struct ExpectedTile {
    index: u32,
    header: Vec<u8>,
    values: Vec<i128>,
    dtype: misaka_palw_tir::DType,
}

fn recompute(
    p: &TirProgramV1,
    q: &PreCarryRequest,
    read: impl FnMut(u16, Option<u16>, usize) -> Result<i128, String>,
) -> Result<ExpectedTile, String> {
    let info = misaka_palw_tir::validate::validate(p).map_err(|e| e.to_string())?;
    let block = p.schedule.pre;
    let b = &p.blocks[block as usize];
    let node = *b.carry_out.first().ok_or("no pre-block carry")?;
    let target = &b.nodes[node as usize];
    let [Dim::Fixed(width)] = target.out.shape.as_slice() else { return Err("pre-carry must be a fixed vector".into()) };
    if !target.commit
        || !target.out.dtype.committable()
        || !q.first_lane.is_multiple_of(64)
        || q.first_lane >= *width
        || q.position >= p.history_bound
        || q.token >= p.token_bound
    {
        return Err("invalid pre-carry request".into());
    }
    let h = history_length_v1(&info, block, q.position).ok_or("invalid history")?;
    let mut index = q.first_lane / 64;
    for n in b.nodes[..node as usize].iter().filter(|n| n.commit) {
        let lanes = n.out.shape.iter().try_fold(1usize, |a, d| a.checked_mul(d.at(h))).ok_or("shape overflow")?;
        index = index
            .checked_add(u32::try_from(lanes.div_ceil(64).max(1)).map_err(|_| "tile count overflow")?)
            .ok_or("tile index overflow")?;
    }
    let count = (*width - q.first_lane).min(64);
    let lanes: Vec<_> = (q.first_lane..q.first_lane + count).map(|i| i as usize).collect();
    let request =
        DemandRequest { target: DemandTarget::Node { ctx: DemandContext { pos: q.position, occurrence: 0 }, node }, elements: &lanes };
    let mut source = Params { input: Some((q.position, q.token)), node_value: |_, _, _| Err(missing()), read };
    let (v, _) = eval_demanded(p, &info, &request, &mut source, &DemandLimits { max_elements: 4096, max_terms: 8192 })
        .map_err(|e| e.to_string())?;
    let mut header = q.position.to_le_bytes().to_vec();
    header.extend(u32::from(node).to_le_bytes()); // pre is occurrence zero, with slot base zero
    header.push(block);
    header.extend(u16::MAX.to_le_bytes());
    header.extend(node.to_le_bytes());
    header.extend([target.out.dtype.tag(), 1]);
    header.extend(width.to_le_bytes());
    header.extend(q.first_lane.to_le_bytes());
    header.push(count as u8);
    Ok(ExpectedTile { index, header, values: v, dtype: target.out.dtype })
}

fn coords(
    p: &TirProgramV1,
    index: &PalwTirInventoryIndexV1,
    j: u16,
    layer: Option<u16>,
    element: usize,
) -> Result<(u32, u64), String> {
    let width = p.params[j as usize].dtype.width();
    let byte = u64::try_from(element.checked_mul(width).ok_or("parameter byte overflow")?).map_err(|_| "parameter offset")?;
    Ok((index.leaf_of(j, layer, byte).ok_or("parameter outside inventory")?, byte))
}

fn field(out: &mut Vec<u8>, data: &[u8]) -> Result<(), String> {
    out.extend(u32::try_from(data.len()).map_err(|_| "field too large")?.to_le_bytes());
    out.extend(data);
    Ok(())
}

/// Build the source-data side of a challenge. The separate ticket tile can be obtained from a replay.
pub fn prepare_pre_carry(
    model: &TirArtifactV1,
    limit: u32,
    eos: Option<u32>,
    frame: &[u8],
    q: &PreCarryRequest,
) -> Result<Vec<u8>, String> {
    prepare_parameters(model, limit, eos, frame, b"PALWPRE1", |p, read| recompute(p, q, read).map(|_| ()))
}

fn prepare_parameters(
    model: &TirArtifactV1,
    limit: u32,
    eos: Option<u32>,
    frame: &[u8],
    tag: &[u8; 8],
    evaluate: impl FnOnce(&TirProgramV1, &mut Reader<'_>) -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    let decoder = DecoderSpec::from_artifact(model, limit, eos)?;
    if !frame.starts_with(decoder.digest().as_bytes()) || frame.len() > MAX_COURT_BYTES {
        return Err("frame does not bind decoder".into());
    }
    let p = &model.plan().program;
    let index = PalwTirInventoryIndexV1::new(p).ok_or("invalid inventory")?;
    if model.composite_ref().is_some() || index.leaf_count() != decoder.inventory_leaves {
        return Err("expected a single weight inventory matching the decoder".into());
    }
    let mut pieces = BTreeMap::new();
    evaluate(p, &mut |j, l, i| {
        let (leaf, offset) = coords(p, &index, j, l, i)?;
        let count = pieces.len();
        let piece = match pieces.entry(leaf) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                if count >= MAX_PIECES {
                    return Err("parameter operand budget exceeded".into());
                }
                let (param, layer, start, len) = index.piece_of(leaf).ok_or("unknown parameter piece")?;
                let mut bytes = vec![0u8; len as usize];
                model.read_bytes(param, layer, u64::from(start), &mut bytes)?;
                entry.insert(PalwArtifactOperandV1 {
                    tensor_name: p.params[param as usize].name.clone(),
                    layer,
                    row_start: start,
                    bytes,
                })
            }
        };
        let dtype = p.params[j as usize].dtype;
        let start = offset.checked_sub(u64::from(piece.row_start)).ok_or("invalid piece")?;
        let at = usize::try_from(start).map_err(|_| "invalid offset")?;
        Ok(dtype.decode_le(piece.bytes.get(at..at + dtype.width()).ok_or("invalid parameter range")?))
    })?;
    let mut out = tag.to_vec();
    field(&mut out, &decoder.encode())?;
    field(&mut out, frame)?;
    field(&mut out, &model.header().program)?;
    out.push(pieces.len() as u8);
    if !pieces.is_empty() {
        // The demanded leaves are known now. Keep their sibling branches while scanning weights.
        let draw: Vec<_> = pieces.keys().copied().collect();
        let mut stream = PalwArtifactMultiproofStreamV1::new(index.leaf_count(), &draw).ok_or("invalid parameter draw")?;
        let mut tile = vec![0u8; 64 << 10];
        let read = |j, l, start, buf: &mut [u8]| model.read_bytes(j, l, start, buf);
        for (j, l) in model.plan().param_instances_in_order() {
            authenticate_instance(
                p,
                j,
                l,
                InstanceBytes::Paged { tile: &mut tile, read: &read },
                &|| Ok(()),
                &mut |hash| stream.push(hash),
                &mut |_, _| {},
            )?;
        }
        let operands = pieces.into_iter().collect::<Vec<_>>();
        let proof = stream.finish(&operands).ok_or("parameter bytes differ from scanned inventory")?;
        verify_artifact_multiproof_v1(&proof, Hash64::from_bytes(decoder.inventory_root)).map_err(|e| e.to_string())?;
        for (leaf, opening) in individual_openings(proof)? {
            out.extend(leaf.to_le_bytes());
            out.extend_from_slice(&opening.opened[0].1.bytes);
            for hash in opening.siblings {
                out.extend(hash.as_bytes());
            }
        }
    }
    model.check_weights_unmodified()?;
    if out.len() > MAX_COURT_BYTES {
        return Err("oversized parameter evidence".into());
    }
    Ok(out)
}

fn take<'a>(input: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
    let (v, r) = input.split_at_checked(n).ok_or("truncated parameter evidence")?;
    *input = r;
    Ok(v)
}
fn word(input: &mut &[u8]) -> Result<u32, String> {
    Ok(u32::from_le_bytes(take(input, 4)?.try_into().expect("word")))
}
fn read_field<'a>(input: &mut &'a [u8]) -> Result<&'a [u8], String> {
    let n = word(input)?;
    take(input, n as usize)
}

#[derive(Debug, PartialEq, Eq)]
pub enum PreCarryOutcome {
    Matches,
    Mismatch { lane: u32, computed: i128, recorded: i128 },
}

/// A numerical disagreement is a valid result. An unauthenticated or incomplete source is an error.
pub fn check_pre_carry(
    spec: &[u8; 64],
    attempt: &[u8; 32],
    ticket: &[u8; 32],
    q: &PreCarryRequest,
    tile: &[u8],
    token_path: &[u8],
    evidence: &[u8],
) -> Result<PreCarryOutcome, String> {
    check_position_token(spec, attempt, ticket, q.position, q.token, tile, token_path)?;
    let expected = with_parameters(spec, evidence, b"PALWPRE1", |p, read| recompute(p, q, read))?;
    let opened = open_ticket_tile(spec, attempt, ticket, q.position, expected.index, tile)?;
    let values = opened.strip_prefix(expected.header.as_slice()).ok_or("wrong pre-carry tile coordinates")?;
    if values.len() != expected.values.len() * expected.dtype.width() {
        return Err("wrong pre-carry lane count".into());
    }
    for (i, (bytes, computed)) in values.chunks_exact(expected.dtype.width()).zip(expected.values).enumerate() {
        let recorded = expected.dtype.decode_le(bytes);
        if recorded != computed {
            return Ok(PreCarryOutcome::Mismatch { lane: q.first_lane + i as u32, computed, recorded });
        }
    }
    Ok(PreCarryOutcome::Matches)
}

fn with_parameters<T>(
    spec: &[u8; 64],
    mut evidence: &[u8],
    tag: &[u8; 8],
    evaluate: impl FnOnce(&TirProgramV1, &mut Reader<'_>) -> Result<T, String>,
) -> Result<T, String> {
    if evidence.len() > MAX_COURT_BYTES || take(&mut evidence, 8)? != tag {
        return Err("invalid parameter evidence".into());
    }
    let base = read_field(&mut evidence)?;
    let frame = read_field(&mut evidence)?;
    let program = read_field(&mut evidence)?;
    let desc = DecoderSpec::from_hex64_preimages(spec, base, frame)?;
    if blake2b_simd::blake2b(program).as_bytes() != desc.program_digest {
        return Err("incorrect TIR program".into());
    }
    let p = TirProgramV1::decode_canonical(program).map_err(|e| e.to_string())?;
    let index = PalwTirInventoryIndexV1::new(&p).ok_or("invalid inventory")?;
    if index.leaf_count() != desc.inventory_leaves {
        return Err("inventory count mismatch".into());
    }
    let n = usize::from(take(&mut evidence, 1)?[0]);
    if n > MAX_PIECES {
        return Err("excessive parameter pieces".into());
    }
    let mut pieces = BTreeMap::new();
    for _ in 0..n {
        let leaf = word(&mut evidence)?;
        let (j, layer, start, len) = index.piece_of(leaf).ok_or("invalid parameter leaf")?;
        let bytes = take(&mut evidence, len as usize)?;
        let path_len = palw_artifact_opening_path_len_v1(desc.inventory_leaves, leaf).ok_or("invalid inventory path")?;
        let mut path = Vec::new();
        for _ in 0..path_len {
            path.push(Hash64::from_bytes(take(&mut evidence, 64)?.try_into().expect("hash")));
        }
        let operand =
            PalwArtifactOperandV1 { tensor_name: p.params[j as usize].name.clone(), layer, row_start: start, bytes: bytes.to_vec() };
        let opening = PalwArtifactOpeningV1 { operand, leaf_index: leaf, leaf_count: desc.inventory_leaves, path };
        verify_artifact_opening_v1(&opening, Hash64::from_bytes(desc.inventory_root)).map_err(|e| e.to_string())?;
        if pieces.insert(leaf, (u64::from(start), bytes)).is_some() {
            return Err("duplicate parameter leaf".into());
        }
    }
    if !evidence.is_empty() {
        return Err("trailing parameter evidence".into());
    }
    let mut used = BTreeSet::new();
    let expected = evaluate(&p, &mut |j, l, i| {
        let (leaf, byte) = coords(&p, &index, j, l, i)?;
        let (start, data) = pieces.get(&leaf).ok_or("missing parameter piece")?;
        let at = usize::try_from(byte.checked_sub(*start).ok_or("invalid piece")?).map_err(|_| "invalid offset")?;
        let dtype = p.params[j as usize].dtype;
        used.insert(leaf);
        Ok(dtype.decode_le(data.get(at..at + dtype.width()).ok_or("invalid parameter range")?))
    })?;
    if used.len() != pieces.len() {
        return Err("unused parameter pieces".into());
    }
    Ok(expected)
}
