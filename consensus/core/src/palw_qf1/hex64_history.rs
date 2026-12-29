//! Node-side evaluation of a registered HEX64 history lane. All tile coordinates
//! are derived by the TIR evaluator, including rows read from earlier positions.
use super::{decoder_spec::DecoderSpec, hex64_tiles::greedy::DecisionLogits};
use crate::{Hash64, palw_artifact::{PalwArtifactOpeningV1, PalwArtifactOperandV1,
    palw_artifact_opening_path_len_v1, verify_artifact_opening_v1}, palw_tir_court_v1::PalwTirInventoryIndexV1};
use misaka_palw_tir::{TirError, TirErrorKind, TirProgramV1, TirResult,
    demand::{DemandContext, DemandLimits, DemandRequest, DemandSource, DemandTarget, DemandWork, StateSupply, eval_demanded, hist_row_node_v1},
    validate::{validate, ProgramInfo}};
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

pub(crate) mod packed;
mod native;
use crate::palw_native_resource_v1::{NativeDecodeErrorV1, NativeRetainedV1};
use native::{HistoryFailure, legacy_reason};

pub type Reader<'a> = dyn FnMut(u16, Option<u16>, usize) -> Result<i128, String> + 'a;

pub const MAX_PIECES: usize = 16;
pub const MAX_COURT_BYTES: usize = 1 << 20;

pub fn coords(
    p: &TirProgramV1,
    index: &PalwTirInventoryIndexV1,
    j: u16,
    layer: Option<u16>,
    element: usize,
) -> Result<(u32, u64), String> {
    let width = p.params.get(usize::from(j)).ok_or("unknown HEX64 parameter")?.dtype.width();
    let byte = u64::try_from(element.checked_mul(width).ok_or("parameter byte overflow")?).map_err(|_| "parameter offset")?;
    Ok((index.leaf_of(j, layer, byte).ok_or("parameter outside inventory")?, byte))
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

pub const PARAM_FRAGMENT_BYTES: usize = 4 + crate::palw_tir_artifact_v1::PALW_TIR_ROW_PIECE_BYTES_V1 as usize + 32 * 64;

/// One canonical inventory fragment, including its leaf number and native path.
fn read_piece<'a>(p: &TirProgramV1, index: &PalwTirInventoryIndexV1, root: Hash64, wire: &mut &'a [u8])
    -> Result<(u32, u32, &'a [u8]), String> {
    let leaf = word(wire)?;
    let (j, layer, start, len) = index.piece_of(leaf).ok_or("invalid parameter leaf")?;
    let bytes = take(wire, len as usize)?;
    let depth = palw_artifact_opening_path_len_v1(index.leaf_count(), leaf).ok_or("invalid inventory path")?;
    let mut path = Vec::with_capacity(depth as usize);
    for _ in 0..depth { path.push(Hash64::from_bytes(super::hex64_terminal::array(wire)?)); }
    let operand = PalwArtifactOperandV1 { tensor_name: p.params[j as usize].name.clone(), layer, row_start: start, bytes: bytes.to_vec() };
    verify_artifact_opening_v1(&PalwArtifactOpeningV1 { operand, leaf_index: leaf, leaf_count: index.leaf_count(), path }, root)
        .map_err(|e| e.to_string())?;
    Ok((leaf, start, bytes))
}

pub fn verify_parameter_piece(program: &[u8], root: Hash64, wire: &[u8]) -> Result<u32, String> {
    verify_parameter_piece_native_v1(program, root, wire).map_err(legacy_reason)
}
pub fn verify_parameter_piece_native_v1(program: &[u8], root: Hash64, wire: &[u8]) -> Result<u32, NativeDecodeErrorV1<String>> {
    verify_parameter_piece_impl_v1(program, root, wire).map_err(HistoryFailure::into_native)
}
fn verify_parameter_piece_impl_v1(program: &[u8], root: Hash64, mut wire: &[u8]) -> Result<u32, HistoryFailure> {
    if wire.len() > PARAM_FRAGMENT_BYTES { return Err("parameter fragment too large".into()); }
    let p = TirProgramV1::decode_canonical(program).map_err(|e| e.to_string())?;
    let index = PalwTirInventoryIndexV1::new_native_v1(&p)?;
    let (leaf, _, _) = read_piece(&p, &index, root, &mut wire)?;
    if !wire.is_empty() { return Err("trailing parameter fragment bytes".into()); }
    Ok(leaf)
}

pub fn split_parameters<'a>(wire: &'a [u8], spec: &[u8; 64]) -> Result<Vec<(u32, &'a [u8])>, String> {
    split_parameters_native_v1(wire, spec).map_err(legacy_reason)
}
pub fn split_parameters_native_v1<'a>(wire: &'a [u8], spec: &[u8; 64]) -> Result<Vec<(u32, &'a [u8])>, NativeDecodeErrorV1<String>> {
    split_parameters_impl_v1(wire, spec).map_err(HistoryFailure::into_native)
}
fn split_parameters_impl_v1<'a>(mut wire: &'a [u8], spec: &[u8; 64]) -> Result<Vec<(u32, &'a [u8])>, HistoryFailure> {
    if wire.len() > MAX_COURT_BYTES || take(&mut wire, 8)? != b"PALWHIS1" { return Err("invalid parameter stream".into()); }
    let base = read_field(&mut wire)?;
    let frame = read_field(&mut wire)?;
    let desc = DecoderSpec::from_hex64_preimages(spec, base, frame)?;
    let program = read_field(&mut wire)?;
    if blake2b_simd::blake2b(program).as_bytes() != desc.program_digest { return Err("incorrect history program".into()); }
    let p = TirProgramV1::decode_canonical(program).map_err(|e| e.to_string())?;
    let index = PalwTirInventoryIndexV1::new_native_v1(&p)?;
    let n = usize::from(take(&mut wire, 1)?[0]);
    if n > MAX_PIECES || desc.inventory_leaves != index.leaf_count() { return Err("invalid parameter inventory shape".into()); }
    let mut pieces = Vec::with_capacity(n);
    for _ in 0..n {
        let start = wire;
        let (leaf, _, _) = read_piece(&p, &index, Hash64::from_bytes(desc.inventory_root), &mut wire)?;
        if pieces.last().is_some_and(|(prev, _)| *prev >= leaf) { return Err("unordered inventory fragments".into()); }
        pieces.push((leaf, &start[..start.len()-wire.len()]));
    }
    if !wire.is_empty() { return Err("trailing parameter stream".into()); }
    Ok(pieces)
}

pub fn with_parameters<T>(
    spec: &[u8; 64], evidence: &[u8], tag: &[u8; 8],
    evaluate: impl FnOnce(&TirProgramV1, &mut Reader<'_>) -> Result<T, String>,
) -> Result<T, String> {
    with_parameters_native_v1(spec, evidence, tag, evaluate).map_err(legacy_reason)
}
pub fn with_parameters_native_v1<T>(
    spec: &[u8; 64], evidence: &[u8], tag: &[u8; 8],
    evaluate: impl FnOnce(&TirProgramV1, &mut Reader<'_>) -> Result<T, String>,
) -> Result<T, NativeDecodeErrorV1<String>> {
    with_parameters_index_v1(spec, evidence, tag, evaluate, PalwTirInventoryIndexV1::new_native_v1).map_err(HistoryFailure::into_native)
}
fn with_parameters_index_v1<T>(
    spec: &[u8; 64],
    mut evidence: &[u8],
    tag: &[u8; 8],
    evaluate: impl FnOnce(&TirProgramV1, &mut Reader<'_>) -> Result<T, String>,
    index: impl FnOnce(&TirProgramV1) -> Result<NativeRetainedV1<PalwTirInventoryIndexV1>, NativeDecodeErrorV1<String>>,
) -> Result<T, HistoryFailure> {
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
    let index = index(&p)?;
    if index.leaf_count() != desc.inventory_leaves {
        return Err("inventory count mismatch".into());
    }
    let n = usize::from(take(&mut evidence, 1)?[0]);
    if n > MAX_PIECES {
        return Err("excessive parameter pieces".into());
    }
    let mut pieces = BTreeMap::new();
    for _ in 0..n {
        let (leaf, start, bytes) = read_piece(&p, &index, Hash64::from_bytes(desc.inventory_root), &mut evidence)?;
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

fn missing() -> TirError { TirError::new(TirErrorKind::Missing, "missing HEX64 history operand") }

pub(crate) const MAX_TILES: usize = 512;
/// No tree with a u32 tile count can contain this index.
pub const TOKEN_OPERAND: u32 = u32::MAX;

pub fn token_position(inputs: u64, pos: u32) -> crate::palw_tb1::panel_material::PublicOpening {
    let pos = u64::from(pos);
    let (tree, index) = if pos < inputs { (super::TreeKind::Input, pos) } else { (super::TreeKind::Answer, pos - inputs) };
    crate::palw_tb1::panel_material::PublicOpening { tree, index, tile: None }
}

pub fn token_operand(counts: &[u64; 4], roots: &[Hash64; 4], record: &[u8], path: &[u8]) -> Result<Vec<u8>, String> {
    if record.len() != 4 || path.len() > 64 * 64 || path.len() % 64 != 0 { return Err("invalid work token fragment".into()); }
    let mut wire = Vec::with_capacity(288 + 4 + path.len());
    for (count, root) in counts.iter().zip(roots) {
        wire.extend(count.to_le_bytes());
        wire.extend(root.as_byte_slice());
    }
    wire.extend(record);
    wire.extend(path);
    Ok(wire)
}

fn verify_token(q: &Request, pos: u32, mut wire: &[u8]) -> Result<u32, String> {
    let (counts, roots) = super::hex64_terminal::headers(&q.spec, &q.attempt, &q.ticket, &mut wire)?;
    if u64::from(pos) >= counts[3] - 1 { return Err("no decoder step at token position".into()); }
    let opening = token_position(counts[0], pos);
    let kind = opening.tree as u8;
    let tree = usize::from(kind - 1);
    let bytes = super::hex64_terminal::array::<4>(&mut wire)?;
    super::hex64_terminal::verify_work_leaf(&q.spec, &q.attempt, kind, counts[tree], opening.index, &bytes, roots[tree], &mut wire)?;
    if !wire.is_empty() { return Err("trailing token path".into()); }
    Ok(u32::from_le_bytes(bytes))
}
pub(crate) const LIMITS: DemandLimits = DemandLimits { max_elements: 131072, max_terms: 131072 };
pub type LoadTile<'a> = dyn FnMut(u32, u32) -> Result<Vec<u8>, String> + 'a;

/// Occurrence selectors above the validated TIR layer range.
pub const PRE_BLOCK: u16 = u16::MAX;
pub const POST_BLOCK: u16 = u16::MAX - 1;

pub struct Request {
    pub spec: [u8; 64],
    pub attempt: [u8; 32],
    pub ticket: [u8; 32],
    pub position: u32,
    pub layer: u16,
    pub node: u16,
    pub lane: u32,
}

struct Source<'a, 'params, 'tiles> {
    p: &'a TirProgramV1,
    info: &'a ProgramInfo,
    q: &'a Request,
    read: &'a mut Reader<'params>,
    load: Option<&'a mut LoadTile<'tiles>>,
    vectors: BTreeMap<(u32, u16, u16), DecisionLogits>,
    values: BTreeMap<(u32, u32), Vec<i128>>,
    tokens: BTreeMap<u32, u32>,
    writers: BTreeMap<(u16, Option<u16>), (u16, u16)>,
}

impl Source<'_, '_, '_> {
    fn lane(&mut self, ctx: DemandContext, node: u16, i: usize) -> Result<i128, String> {
        let lane = u32::try_from(i).map_err(|_| "vector lane overflow")?;
        let vector = match self.vectors.entry((ctx.pos, ctx.occurrence, node)) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => {
                e.insert(DecisionLogits::for_node(&self.q.spec, ctx.pos, self.p, self.info, ctx.occurrence as usize, node)?)
            }
        };
        let index = vector.index(lane)?;
        let count = self.values.len();
        let values = match self.values.entry((ctx.pos, index)) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => {
                if count + self.tokens.len() >= MAX_TILES {
                    return Err("history opening budget exceeded".into());
                }
                let values = if let Some(load) = self.load.as_mut() {
                    vector.values(&self.q.attempt, &self.q.ticket, lane, &load(ctx.pos, index)?)?
                } else {
                    vec![0; 64]
                };
                e.insert(values)
            }
        };
        values.get((lane % 64) as usize).copied().ok_or_else(|| "absent HEX64 operand lane".into())
    }
}
fn refused(e: String) -> TirError {
    TirError::new(TirErrorKind::Missing, e)
}
impl DemandSource for Source<'_, '_, '_> {
    fn param(&mut self, j: u16, layer: Option<u16>, i: usize) -> TirResult<i128> {
        (self.read)(j, layer, i).map_err(refused)
    }
    fn node(&mut self, ctx: DemandContext, node: u16, i: usize) -> TirResult<i128> {
        self.lane(ctx, node, i).map_err(refused)
    }
    fn hist_row(&mut self, pos: u32, state: u16, layer: Option<u16>, row: u32, i: usize) -> TirResult<i128> {
        if row >= pos || pos > self.q.position {
            return Err(missing());
        }
        let (occ, node) = match self.writers.entry((state, layer)) {
            Entry::Occupied(e) => *e.get(),
            Entry::Vacant(e) => {
                let (ctx, node) = hist_row_node_v1(self.p, state, layer, row).ok_or_else(missing)?;
                *e.insert((ctx.occurrence, node))
            }
        };
        self.node(DemandContext { pos: row, occurrence: occ }, node, i)
    }
    fn state(&mut self, pos: u32, state: u16, layer: Option<u16>, _: usize) -> TirResult<StateSupply> {
        Ok(if pos == 0 || misaka_palw_tir::demand::state_writer_v1(self.p, state, layer).is_none() { StateSupply::Value(0) } else { StateSupply::Replay })
    }
    fn token(&mut self, pos: u32) -> TirResult<u32> {
        if let Some(&token) = self.tokens.get(&pos) { return Ok(token); }
        if self.tokens.len() + self.values.len() >= MAX_TILES { return Err(refused("history opening budget exceeded".into())); }
        let token = match self.load.as_mut() {
            Some(load) => verify_token(self.q, pos, &load(pos, TOKEN_OPERAND).map_err(refused)?).map_err(refused)?,
            None => 0,
        };
        self.tokens.insert(pos, token);
        Ok(token)
    }
}

pub struct Evaluation {
    pub computed: i128,
    pub output: DecisionLogits,
    pub coords: Vec<(u32, u32)>,
}
pub fn evaluate(p: &TirProgramV1, q: &Request, read: &mut Reader<'_>, load: Option<&mut LoadTile<'_>>) -> Result<Evaluation, String> {
    evaluate_with_work(p, q, read, load).map(|(result, _)| result)
}

fn evaluate_with_work(
    p: &TirProgramV1, q: &Request, read: &mut Reader<'_>, load: Option<&mut LoadTile<'_>>,
) -> Result<(Evaluation, DemandWork), String> {
    let info = validate(p).map_err(|e| e.to_string())?;
    let occurrence = match q.layer {
        PRE_BLOCK => 0,
        POST_BLOCK => u16::try_from(p.schedule.layers.len() + 1).map_err(|_| "schedule overflow")?,
        layer if usize::from(layer) < p.schedule.layers.len() => layer + 1,
        _ => return Err("unknown decoder occurrence".into()),
    };
    let ctx = DemandContext { pos: q.position, occurrence };
    let output = DecisionLogits::for_node(&q.spec, q.position, p, &info, ctx.occurrence as usize, q.node)?;
    let out_index = output.index(q.lane)?;
    let mut source =
        Source { p, info: &info, q, read, load, vectors: BTreeMap::new(), values: BTreeMap::new(), tokens: BTreeMap::new(), writers: BTreeMap::new() };
    let elements = [q.lane as usize];
    let (v, work) = eval_demanded(
        p,
        &info,
        &DemandRequest { target: DemandTarget::Node { ctx, node: q.node }, elements: &elements },
        &mut source,
        &LIMITS,
    )
    .map_err(|e| e.to_string())?;
    let mut coords: Vec<_> = source.values.into_keys().chain(source.tokens.into_keys().map(|pos| (pos, TOKEN_OPERAND))).collect();
    coords.push((q.position, out_index));
    Ok((Evaluation { computed: v[0], output, coords }, work))
}

pub fn check(params: &[u8], q: &Request, load: &mut LoadTile<'_>) -> Result<(i128, i128), String> {
    check_native_v1(params, q, load).map_err(legacy_reason)
}
pub fn check_native_v1(params: &[u8], q: &Request, load: &mut LoadTile<'_>) -> Result<(i128, i128), NativeDecodeErrorV1<String>> {
    check_with_work_native_v1(params, q, load).map(|(computed, recorded, _)| (computed, recorded))
}

fn check_with_work_native_v1(
    params: &[u8], q: &Request, load: &mut LoadTile<'_>,
) -> Result<(i128, i128, DemandWork), NativeDecodeErrorV1<String>> {
    with_parameters_native_v1(&q.spec, params, b"PALWHIS1", |p, read| {
        let (result, work) = evaluate_with_work(p, q, read, Some(load))?;
        let bytes = load(q.position, result.output.index(q.lane)?)?;
        let values = result.output.values(&q.attempt, &q.ticket, q.lane, &bytes)?;
        Ok((result.computed, values[(q.lane % 64) as usize], work))
    })
}


/// The wire orders ticket openings by the evaluator's first demand. A missing,
/// repeated or reordered opening fails authentication or leaves trailing bytes.
pub const MAX_FILING_BYTES: usize = super::tir_court::MAX_DISCLOSURE_BYTES;

/// Every operand is requested at most once by evaluate, followed by the target.
pub const MAX_HISTORY_STREAM_BYTES: usize = MAX_COURT_BYTES + (MAX_TILES + 1) * super::hex64_tiles::MAX_TICKET_TILE_BYTES;

fn committed_accesses(params: &[u8], q: &Request, load: &mut LoadTile<'_>) -> Result<(bool, [u8; 64]), HistoryFailure> {
    use sha3::{Digest, Sha3_512};
    let mut digest = Sha3_512::new().chain_update(b"MISAKA/PALW/HEX64/history-openings/v1")
        .chain_update(q.spec).chain_update(q.attempt).chain_update(q.ticket)
        .chain_update(q.position.to_le_bytes()).chain_update(q.layer.to_le_bytes())
        .chain_update(q.node.to_le_bytes()).chain_update(q.lane.to_le_bytes())
        .chain_update((params.len() as u64).to_le_bytes()).chain_update(params);
    let mut seen = BTreeSet::new();
    let mut total = params.len();
    let (expected, claimed) = check_native_v1(params, q, &mut |pos, tile| {
        if !seen.insert((pos, tile)) || seen.len() > MAX_TILES + 1 { return Err("duplicate or excessive history opening".into()); }
        let part = load(pos, tile)?;
        total = total.checked_add(part.len()).filter(|&n| n <= MAX_HISTORY_STREAM_BYTES).ok_or("history stream oversized")?;
        digest.update(pos.to_le_bytes());
        digest.update(tile.to_le_bytes());
        digest.update((part.len() as u32).to_le_bytes());
        digest.update(&part);
        Ok(part)
    })?;
    digest.update((total as u64).to_le_bytes());
    digest.update((seen.len() as u32).to_le_bytes());
    Ok((expected != claimed, digest.finalize().into()))
}

/// Compact final transaction after the independently authenticated public replies.
pub fn retained_filing(params: &[u8], q: &Request, load: &mut LoadTile<'_>) -> Result<Option<Vec<u8>>, String> {
    retained_filing_native_v1(params, q, load).map_err(legacy_reason)
}
pub fn retained_filing_native_v1(params: &[u8], q: &Request, load: &mut LoadTile<'_>) -> Result<Option<Vec<u8>>, NativeDecodeErrorV1<String>> {
    assemble_filing(params, q, load, PARAM_FRAGMENT_BYTES).map_err(HistoryFailure::into_native)
}

/// Build a bounded self-contained witness from directly acquired material.
/// Native submission authenticates it and selects the next admissible carrier.
pub fn local_filing(params: &[u8], q: &Request, load: &mut LoadTile<'_>) -> Result<Option<Vec<u8>>, String> {
    local_filing_native_v1(params, q, load).map_err(legacy_reason)
}
pub fn local_filing_native_v1(params: &[u8], q: &Request, load: &mut LoadTile<'_>) -> Result<Option<Vec<u8>>, NativeDecodeErrorV1<String>> {
    local_filing_impl_v1(params, q, load).map_err(HistoryFailure::into_native)
}
fn local_filing_impl_v1(params: &[u8], q: &Request, load: &mut LoadTile<'_>) -> Result<Option<Vec<u8>>, HistoryFailure> {
    let wire = assemble_filing(params, q, load, MAX_LOCAL_FILING_BYTES)?;
    if wire.as_ref().is_some_and(|bytes| !bytes.starts_with(b"PALWHCW1")) {
        return Err("local arithmetic witness exceeds the profile limit".into());
    }
    Ok(wire)
}

fn assemble_filing(params: &[u8], q: &Request, load: &mut LoadTile<'_>, inline_limit: usize) -> Result<Option<Vec<u8>>, HistoryFailure> {
    let mut direct = b"PALWHCW1".to_vec();
    direct.extend(q.position.to_le_bytes());
    direct.extend(q.layer.to_le_bytes());
    direct.extend(q.node.to_le_bytes());
    direct.extend(q.lane.to_le_bytes());
    let mut inline = Some(direct);
    let mut append = |bytes: &[u8]| {
        if let Some(wire) = &mut inline {
            if bytes.len().checked_add(wire.len() + 4).is_some_and(|n| n <= inline_limit) {
                wire.extend((bytes.len() as u32).to_le_bytes());
                wire.extend(bytes);
            } else {
                inline = None;
            }
        }
    };
    append(params);
    let (mismatch, digest) = committed_accesses(params, q, &mut |pos, tile| {
        let part = load(pos, tile)?;
        append(&part);
        Ok(part)
    })?;
    if !mismatch { return Ok(None); }
    if inline.is_some() { return Ok(inline); }
    let indirect = params.len().checked_add(88).is_none_or(|n| n > PARAM_FRAGMENT_BYTES);
    let mut wire = (if indirect { b"PALWHCR2" } else { b"PALWHCR1" }).to_vec();
    wire.extend(q.position.to_le_bytes());
    wire.extend(q.layer.to_le_bytes());
    wire.extend(q.node.to_le_bytes());
    wire.extend(q.lane.to_le_bytes());
    if indirect {
        let pieces = split_parameters_native_v1(params, &q.spec)?;
        wire.push(pieces.len() as u8);
        for (leaf, _) in pieces { wire.extend(leaf.to_le_bytes()); }
    } else {
        wire.extend((params.len() as u32).to_le_bytes());
        wire.extend(params);
    }
    wire.extend(digest);
    Ok(Some(wire))
}

/// Maximum size of the local inline witness, including the framing of each operand.
/// Transport uses separately bounded native transactions.
pub const MAX_LOCAL_FILING_BYTES: usize = MAX_HISTORY_STREAM_BYTES + 24 + 4 * (MAX_TILES + 1);

pub(crate) fn unpack_direct_filing_native_v1<'a>(work: &crate::palw_tb1::qf1_terminal_carrier::HistoryWork, raw: &'a [u8],
    visit: impl FnMut(crate::palw_tb1::panel_material::PublicOpening, &[u8], &[u8]) -> Result<(), String>)
    -> Result<Option<(&'a [u8], Vec<u8>)>, NativeDecodeErrorV1<String>> {
    unpack_direct_filing_impl_v1(work, raw, visit).map_err(HistoryFailure::into_native)
}
fn unpack_direct_filing_impl_v1<'a>(work: &crate::palw_tb1::qf1_terminal_carrier::HistoryWork, mut raw: &'a [u8],
    mut visit: impl FnMut(crate::palw_tb1::panel_material::PublicOpening, &[u8], &[u8]) -> Result<(), String>)
    -> Result<Option<(&'a [u8], Vec<u8>)>, HistoryFailure> {
    if raw.len() > MAX_LOCAL_FILING_BYTES || take(&mut raw, 8)? != b"PALWHCW1" { return Err("invalid local witness".into()); }
    let q = Request { spec: work.descriptor.as_bytes(), attempt: work.attempt, ticket: work.ticket,
        position: word(&mut raw)?, layer: u16::from_le_bytes(super::hex64_terminal::array(&mut raw)?),
        node: u16::from_le_bytes(super::hex64_terminal::array(&mut raw)?), lane: word(&mut raw)? };
    let params = read_field(&mut raw)?;
    let filing = retained_filing_native_v1(params, &q, &mut |pos, tile| {
        let wire = read_field(&mut raw)?;
        if tile == TOKEN_OPERAND {
            let token = verify_token(&q, pos, wire)?;
            visit(token_position(work.counts[0], pos), &token.to_le_bytes(), &wire[4 * 72 + 4..])?;
        } else {
            super::hex64_tiles::visit_ticket_opening(&q.spec, &q.attempt, &q.ticket, pos, tile, wire, &mut visit)?;
        }
        Ok(wire.to_vec())
    })?;
    if !raw.is_empty() { return Err("trailing local history witness".into()); }
    Ok(filing.map(|wire| (params, wire)))
}

pub struct SelectedParts<'a> {
    pub state: &'a crate::palw_state_v2::PalwChainStateV2,
    pub claim: Hash64,
    pub close: &'a crate::block::Block,
    pub counts: [u64; 4],
    pub roots: [Hash64; 4],
}

impl SelectedParts<'_> {
    /// Check a locally assembled indirect filing against the selected public replies
    /// before the submitter spends a fee on the first model fragment.
    pub(crate) fn checks_staged_filing_native_v1(&self, spec: [u8; 64], attempt: [u8; 32], ticket: [u8; 32],
        params: &[u8], evidence: &[u8]) -> Result<bool, NativeDecodeErrorV1<String>> {
        self.checks_staged_filing_impl_v1(spec, attempt, ticket, params, evidence).map_err(HistoryFailure::into_native)
    }

    fn checks_staged_filing_impl_v1(&self, spec: [u8; 64], attempt: [u8; 32], ticket: [u8; 32],
        params: &[u8], evidence: &[u8]) -> Result<bool, HistoryFailure> {
        let mut fields = evidence.strip_prefix(b"PALWHCR2").ok_or("invalid indirect history tag")?;
        let request = Request { spec, attempt, ticket, position: word(&mut fields)?,
            layer: u16::from_le_bytes(super::hex64_terminal::array(&mut fields)?),
            node: u16::from_le_bytes(super::hex64_terminal::array(&mut fields)?), lane: word(&mut fields)? };
        let canonical = retained_filing_native_v1(params, &request, &mut |position, tile| self.load(position, tile))?;
        Ok(canonical.as_deref() == Some(evidence))
    }

    fn load(&self, pos: u32, tile: u32) -> Result<Vec<u8>, String> {
        use crate::palw_tb1::panel_material::PublicOpening;
        if tile == TOKEN_OPERAND {
            let key = token_position(self.counts[0], pos);
            let (record, path) = self.state.qf1_retained_opening(self.claim, key).ok_or("missing committed work token")?;
            return token_operand(&self.counts, &self.roots, record, path.as_ref());
        }
        let outer = PublicOpening { tree: super::TreeKind::Trace, index: u64::from(pos), tile: None };
        let (frame, path) = self.state.qf1_retained_opening(self.claim, outer).ok_or("missing public position fragment")?;
        let inner = PublicOpening { tile: Some(tile), ..outer };
        let (record, siblings) = self.state.qf1_retained_opening(self.claim, inner).ok_or("missing public tile fragment")?;
        if !matches!(frame.len(), 78 | 86) || frame[0] != 1 || frame[1..5] != pos.to_le_bytes() {
            return Err("invalid public position frame".into());
        }
        let n = u32::try_from(u64::from_le_bytes(frame[5..13].try_into().unwrap())).map_err(|_| "invalid position tile count")?;
        let mut wire = b"PALWTOP1".to_vec();
        for (count, root) in self.counts.iter().zip(self.roots.iter()) {
            wire.extend(count.to_le_bytes());
            wire.extend(root.as_byte_slice());
        }
        wire.extend(n.to_le_bytes());
        wire.extend(&frame[13..]);
        wire.extend_from_slice(path.as_ref());
        wire.extend(u16::try_from(record.len()).map_err(|_| "oversized tile")?.to_le_bytes());
        wire.extend(record);
        wire.extend_from_slice(siblings.as_ref());
        Ok(wire)
    }
}

pub fn judge(
    spec: &[u8; 64], attempt: &[u8; 32], ticket: &[u8; 32],
    registration: &crate::palw_tb1::exec_registration::ExecRegistration<'_>,
    class: &crate::palw_tir_admission_v1::PalwTirClassRecordV1, selected: SelectedParts<'_>, wire: &[u8],
) -> Result<bool,String> {
    judge_native_v1(spec, attempt, ticket, registration, class, selected, wire).map_err(legacy_reason)
}

pub fn judge_native_v1(
    spec: &[u8; 64], attempt: &[u8; 32], ticket: &[u8; 32],
    registration: &crate::palw_tb1::exec_registration::ExecRegistration<'_>,
    class: &crate::palw_tir_admission_v1::PalwTirClassRecordV1, selected: SelectedParts<'_>, wire: &[u8],
) -> Result<bool, NativeDecodeErrorV1<String>> {
    judge_bounded(spec, attempt, ticket, registration, class, selected, wire, MAX_FILING_BYTES)
        .map(|(refuted, _)| refuted)
        .map_err(HistoryFailure::into_native)
}


pub(crate) fn judge_split_native_v1(
    spec: &[u8; 64], attempt: &[u8; 32], ticket: &[u8; 32],
    registration: &crate::palw_tb1::exec_registration::ExecRegistration<'_>,
    class: &crate::palw_tir_admission_v1::PalwTirClassRecordV1, selected: SelectedParts<'_>, wire: &[u8],
) -> Result<bool, NativeDecodeErrorV1<String>> {
    judge_split_with_work_native_v1(spec, attempt, ticket, registration, class, selected, wire).map(|(refuted, _)| refuted)
}

/// The complete split witness is the only form metered for local adjudication.
/// Keep compact and packed filings on their original authentication paths.
pub(crate) fn judge_split_with_work_native_v1(
    spec: &[u8; 64], attempt: &[u8; 32], ticket: &[u8; 32],
    registration: &crate::palw_tb1::exec_registration::ExecRegistration<'_>,
    class: &crate::palw_tir_admission_v1::PalwTirClassRecordV1, selected: SelectedParts<'_>, wire: &[u8],
) -> Result<(bool, DemandWork), NativeDecodeErrorV1<String>> {
    if !wire.starts_with(b"PALWHCW1") { return Err(NativeDecodeErrorV1::Decode("split Court requires full HEX64 witness".into())); }
    let (refuted, work) = judge_bounded(spec, attempt, ticket, registration, class, selected, wire, MAX_LOCAL_FILING_BYTES)
        .map_err(HistoryFailure::into_native)?;
    Ok((refuted, work.ok_or_else(|| NativeDecodeErrorV1::Decode("missing split Court evaluation".into()))?))
}

fn judge_bounded(
    spec: &[u8; 64], attempt: &[u8; 32], ticket: &[u8; 32],
    registration: &crate::palw_tb1::exec_registration::ExecRegistration<'_>,
    class: &crate::palw_tir_admission_v1::PalwTirClassRecordV1, selected: SelectedParts<'_>, mut wire: &[u8], max_bytes: usize,
) -> Result<(bool, Option<DemandWork>), HistoryFailure> {
    if wire.starts_with(packed::TAG) {
        return packed::judge(spec, attempt, ticket, registration, class, selected, wire).map(|refuted| (refuted, None));
    }
    let indirect = wire.starts_with(b"PALWHCR2");
    let compact = indirect || wire.starts_with(b"PALWHCR1");
    if wire.len() > max_bytes || take(&mut wire, 8)? != (if indirect { b"PALWHCR2" } else if compact { b"PALWHCR1" } else { b"PALWHCW1" }) {
        return Err("invalid HEX64 history filing".into());
    }
    let q = Request { spec: *spec, attempt: *attempt, ticket: *ticket,
        position: word(&mut wire)?, layer: u16::from_le_bytes(super::hex64_terminal::array(&mut wire)?),
        node: u16::from_le_bytes(super::hex64_terminal::array(&mut wire)?), lane: word(&mut wire)? };
    let mut rebuilt = Vec::new();
    let params = if indirect {
        let (decoder, frame) = super::hex64_input::certified_decoder(selected.close, Hash64::from_bytes(*spec), registration)?;
        rebuilt.extend(b"PALWHIS1");
        let base = borsh::to_vec(&decoder.spec).map_err(|_| "invalid registered descriptor")?;
        for field in [base.as_slice(), frame, class.program.as_slice()] {
            if rebuilt.len() + 4 + field.len() > MAX_COURT_BYTES { return Err("registered fields exceed history budget".into()); }
            rebuilt.extend((field.len() as u32).to_le_bytes());
            rebuilt.extend(field);
        }
        let n = take(&mut wire, 1)?[0];
        if usize::from(n) > MAX_PIECES { return Err("too many parameter fragments".into()); }
        rebuilt.push(n);
        let mut previous = None;
        for _ in 0..n {
            let leaf = word(&mut wire)?;
            if previous.is_some_and(|last| last >= leaf) { return Err("unordered parameter fragment".into()); }
            previous = Some(leaf);
            let part = selected.state.qf1_parameter_piece(selected.claim, leaf).ok_or("missing parameter fragment")?;
            if part.get(..4) != Some(leaf.to_le_bytes().as_slice()) || rebuilt.len() + part.len() > MAX_COURT_BYTES {
                return Err("invalid parameter stream extent".into());
            }
            rebuilt.extend(part);
        }
        rebuilt.as_slice()
    } else { read_field(&mut wire)? };
    let mut bound = params;
    if take(&mut bound, 8)? != b"PALWHIS1" { return Err("unknown HEX64 operand encoding".into()); }
    let base = read_field(&mut bound)?;
    let frame = read_field(&mut bound)?;
    super::decoder_spec::RegisteredDecoder::from_certified_exec(Hash64::from_bytes(*spec), registration, base, frame)?;
    if read_field(&mut bound)? != class.program.as_slice() {
        return Err("history program differs from certified class".into());
    }
    if compact {
        let committed: [u8; 64] = wire.try_into().map_err(|_| "incorrect history stream digest length")?;
        let (refuted, digest) = committed_accesses(params, &q, &mut |pos, tile| selected.load(pos, tile))?;
        if digest != committed { return Err("different ordered history fragments".into()); }
        return Ok((refuted, None));
    }
    let (computed, recorded, work) = check_with_work_native_v1(params, &q, &mut |_, _| Ok(read_field(&mut wire)?.to_vec()))?;
    if !wire.is_empty() { return Err("trailing HEX64 history opening".into()); }
    Ok((computed != recorded, Some(work)))
}
