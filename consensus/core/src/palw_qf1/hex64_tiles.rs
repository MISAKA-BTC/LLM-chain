//! Ticket-authenticated HEX64 tensor tiles and final-carry Readout openings.
use super::hex64_terminal::{MAX_READOUT_OPENING_BYTES, array, hash, headers, path_top, read_descriptor, take};
use crate::{
    Hash64,
    palw_artifact::{PalwArtifactMultiproofV1, reconstruct_artifact_multiproof_root_v1},
};
use misaka_palw_tir::{TirError, TirErrorKind, TirResult};

pub mod greedy;

pub const TILE_DOMAIN: &str = "MISAKA/PALW/TIR/local-decoder-trace/tile/v1";
pub const POSITION_DOMAIN: &[u8] = b"MISAKA/PALW/TIR/local-decoder-trace/position/v1";

pub fn position_root(key: &[u8; 64], pos: u32, count: u64, root: Hash64) -> Hash64 {
    let mut h = blake2b_simd::Params::new().key(POSITION_DOMAIN).to_state();
    h.update(key).update(&pos.to_le_bytes()).update(&count.to_le_bytes()).update(&root.as_bytes());
    Hash64::from_bytes(*h.finalize().as_array())
}

/// Authenticate the selected tile's framed bytes against a previously fixed position root.
pub fn verify_tile<'a>(
    key: &[u8; 64],
    pos: u32,
    index: u32,
    expected_root: Hash64,
    opening: &'a PalwArtifactMultiproofV1,
) -> TirResult<&'a [u8]> {
    let bytes = authenticate_tile(key, pos, index, expected_root, opening)?;
    if bytes.len() > MAX_NUMERIC_TILE_BYTES {
        return Err(invalid("oversized numerical tile"));
    }
    if bytes.get(..4) != Some(pos.to_le_bytes().as_slice()) {
        return Err(invalid("incorrect decoder trace tile position"));
    }
    Ok(bytes)
}

pub(crate) fn authenticate_tile<'a>(
    key: &[u8; 64],
    pos: u32,
    index: u32,
    expected_root: Hash64,
    opening: &'a PalwArtifactMultiproofV1,
) -> TirResult<&'a [u8]> {
    let [(at, operand)] = opening.opened.as_slice() else {
        return Err(invalid("expected one decoder trace tile"));
    };
    if *at != index
        || operand.tensor_name != TILE_DOMAIN
        || operand.layer.is_some()
        || operand.row_start != 0
        || operand.bytes.len() > crate::palw_tb1::panel_material::MAX_TRACE_RECORD_BYTES
        || opening.siblings.len() > 32
    {
        return Err(invalid("incorrect decoder trace tile coordinates"));
    }
    let root = reconstruct_artifact_multiproof_root_v1(opening).map_err(|_| invalid("invalid decoder tile path"))?;
    if position_root(key, pos, u64::from(opening.leaf_count), root) != expected_root {
        return Err(invalid("decoder tile does not match position root"));
    }
    Ok(&operand.bytes)
}

pub struct ReadoutCoordinates {
    pub block: u8,
    pub layer: u16,
    pub node: u16,
    pub slot: u32,
    pub width: u32,
}

/// Parse one authenticated tile against the decoder's canonical Readout coordinates.
pub fn readout_fragment<'a>(frame: &'a [u8], pos: u32, source: &ReadoutCoordinates, first_lane: u32) -> TirResult<&'a [u8]> {
    if first_lane >= source.width || !first_lane.is_multiple_of(64) {
        return Err(invalid("unaligned or out-of-range Readout lane"));
    }
    let count = (source.width - first_lane).min(64) as u8;
    // Encode the expected canonical producer independently of the observation sink.
    let mut header = Vec::with_capacity(24);
    header.extend(pos.to_le_bytes());
    header.extend(source.slot.to_le_bytes());
    header.push(source.block);
    header.extend(source.layer.to_le_bytes());
    header.extend(source.node.to_le_bytes());
    header.extend([misaka_palw_tir::DType::I32.tag(), 1]);
    header.extend(source.width.to_le_bytes());
    header.extend(first_lane.to_le_bytes());
    header.push(count);
    frame
        .strip_prefix(header.as_slice())
        .filter(|v| v.len() == usize::from(count) * 4)
        .ok_or_else(|| invalid("incorrect authenticated Readout producer coordinates"))
}

fn invalid(msg: &'static str) -> TirError {
    TirError::new(TirErrorKind::Operand, msg)
}

/// Authenticate the token consumed at this position against the same work headers as the numerical tile.
/// Prefill consumes x[pos]. Subsequent positions consume y[pos - len(x)].
pub fn check_position_token(
    spec: &[u8; 64],
    attempt: &[u8; 32],
    ticket: &[u8; 32],
    pos: u32,
    token: u32,
    mut tile: &[u8],
    siblings: &[u8],
) -> Result<(), String> {
    if siblings.len() > 32 * 64 || take(&mut tile, 8)? != b"PALWTOP1" {
        return Err("invalid token opening".into());
    }
    let (counts, roots) = headers(spec, attempt, ticket, &mut tile)?;
    let pos = u64::from(pos);
    if pos >= counts[3] - 1 || counts[3] > u64::from(u32::MAX) + 1 {
        return Err("token position outside trace".into());
    }
    let (kind, at) = if pos < counts[0] { (1u8, pos) } else { (2u8, pos - counts[0]) };
    let k = usize::from(kind - 1);
    check_token_path(spec, attempt, kind, at, counts[k], roots[k], token, siblings)
}

fn check_token_path(
    spec: &[u8; 64],
    attempt: &[u8; 32],
    kind: u8,
    at: u64,
    count: u64,
    root: Hash64,
    token: u32,
    mut siblings: &[u8],
) -> Result<(), String> {
    let leaf = hash(b"MISAKA/PALW/TIR/hex64-work/leaf/v1", &[&[kind], &at.to_le_bytes(), &token.to_le_bytes()]);
    let top = path_top(at, count, leaf, &mut siblings)?;
    if !siblings.is_empty()
        || hash(b"MISAKA/PALW/TIR/hex64-work/root/v1", &[spec, attempt, &[kind], &count.to_le_bytes(), &top.as_bytes()]) != root
    {
        return Err("position token differs from work ticket".into());
    }
    Ok(())
}

/// Check one numerical tile against a caller-pinned local work ticket. The witness contains
/// only the four tree headers, a position path and a tile path. No weights or full report.
pub fn open_ticket_tile<'a>(
    spec: &[u8; 64],
    attempt: &[u8; 32],
    ticket: &[u8; 32],
    pos: u32,
    index: u32,
    witness: &'a [u8],
) -> Result<&'a [u8], String> {
    Ok(open_position_tile(spec, attempt, ticket, pos, TileIndex::Absolute(index), witness)?.bytes)
}

/// Authenticate a disclosed tile even when its own position field is the disputed byte range.
pub fn authenticate_ticket_tile<'a>(
    spec: &[u8; 64],
    attempt: &[u8; 32],
    ticket: &[u8; 32],
    pos: u32,
    index: u32,
    witness: &'a [u8],
) -> Result<&'a [u8], String> {
    Ok(open_position_tile(spec, attempt, ticket, pos, TileIndex::Geometry(index), witness)?.bytes)
}

enum TileIndex {
    Absolute(u32),
    Geometry(u32),
    Readout { chunk: u32, chunks: u32 },
}
struct OpenTile<'a> {
    outer_path: &'a [u8],
    inner_path: &'a [u8],
    position_fields: &'a [u8],
    tiles: u32,
    bytes: &'a [u8],
    counts: [u64; 4],
    roots: [Hash64; 4],
}
fn open_position_tile<'a>(
    spec: &[u8; 64],
    attempt: &[u8; 32],
    ticket: &[u8; 32],
    pos: u32,
    selection: TileIndex,
    mut witness: &'a [u8],
) -> Result<OpenTile<'a>, String> {
    use crate::palw_artifact::{PalwArtifactMultiproofV1, PalwArtifactOperandV1};

    let geometry = matches!(selection, TileIndex::Geometry(_));
    let max_tile = if geometry { crate::palw_tb1::panel_material::MAX_TRACE_RECORD_BYTES } else { MAX_NUMERIC_TILE_BYTES };
    if witness.len() > MAX_TICKET_TILE_BYTES - MAX_NUMERIC_TILE_BYTES + max_tile || take(&mut witness, 8)? != b"PALWTOP1" {
        return Err("invalid ticket opening header".into());
    }
    let (counts, roots) = headers(spec, attempt, ticket, &mut witness)?;
    let count = counts[3];
    if u64::from(pos) >= count - 1 || count > u64::from(u32::MAX) + 1 {
        return Err("selected position outside trace".into());
    }
    let tiles = u32::from_le_bytes(array(&mut witness)?);
    let position_fields = witness;
    let position_root = Hash64::from_bytes(array(&mut witness)?);
    let decision = u64::from(pos) >= counts[0] - 1;
    let marker = take(&mut witness, 1)?;
    if marker != [u8::from(decision)] {
        return Err("incorrect decision marker".into());
    }
    let first = if decision { take(&mut witness, 8)? } else { &[] };
    let index = match selection {
        TileIndex::Absolute(i) | TileIndex::Geometry(i) => i,
        TileIndex::Readout { chunk, chunks } => {
            let first = u64::from_le_bytes(first.try_into().map_err(|_| "position has no Readout")?);
            if chunk >= chunks || first.checked_add(u64::from(chunks)).is_none_or(|end| end > u64::from(tiles)) {
                return Err("Readout range outside position".into());
            }
            (first + u64::from(chunk)) as u32
        }
    };
    if index >= tiles || (decision && u64::from_le_bytes(first.try_into().expect("8 bytes")) >= u64::from(tiles)) {
        return Err("tile outside position".into());
    }
    let at = u64::from(pos);
    let node = hash(
        b"MISAKA/PALW/TIR/hex64-work/leaf/v1",
        &[
            &[4],
            &at.to_le_bytes(),
            &[1],
            &pos.to_le_bytes(),
            &u64::from(tiles).to_le_bytes(),
            &position_root.as_bytes(),
            marker,
            first,
        ],
    );
    let position_fields = &position_fields[..position_fields.len() - witness.len()];
    let path = witness;
    let node = path_top(at, count, node, &mut witness)?;
    let outer_path = &path[..path.len() - witness.len()];
    if hash(b"MISAKA/PALW/TIR/hex64-work/root/v1", &[spec, attempt, &[4], &count.to_le_bytes(), &node.as_bytes()]) != roots[3] {
        return Err("position differs from ticket Trace root".into());
    }
    let len = u16::from_le_bytes(array(&mut witness)?) as usize;
    if len > max_tile || witness.len() < len || !(witness.len() - len).is_multiple_of(64) || (witness.len() - len) / 64 > 32 {
        return Err("invalid numerical tile or sibling length".into());
    }
    let bytes = take(&mut witness, len)?;
    let siblings = witness.chunks_exact(64).map(|s| Hash64::from_bytes(s.try_into().expect("64-byte sibling"))).collect();
    let operand = PalwArtifactOperandV1 { tensor_name: TILE_DOMAIN.into(), layer: None, row_start: 0, bytes: bytes.to_vec() };
    let proof = PalwArtifactMultiproofV1 { leaf_count: tiles, opened: vec![(index, operand)], siblings };
    if matches!(selection, TileIndex::Geometry(_)) {
        authenticate_tile(spec, pos, index, position_root, &proof)
    } else {
        verify_tile(spec, pos, index, position_root, &proof)
    }
    .map_err(|e| e.to_string())?;
    Ok(OpenTile { outer_path, inner_path: witness, position_fields, bytes, counts, roots, tiles })
}

/// Decompose an authenticated local ticket witness into its two canonical ledger records.
pub(super) fn visit_ticket_opening(
    spec: &[u8; 64],
    attempt: &[u8; 32],
    ticket: &[u8; 32],
    pos: u32,
    tile: u32,
    witness: &[u8],
    visit: &mut impl FnMut(crate::palw_tb1::panel_material::PublicOpening, &[u8], &[u8]) -> Result<(), String>,
) -> Result<(), String> {
    use crate::palw_tb1::panel_material::PublicOpening;
    let opened = open_position_tile(spec, attempt, ticket, pos, TileIndex::Absolute(tile), witness)?;
    let mut record = vec![1];
    record.extend(pos.to_le_bytes());
    record.extend(u64::from(opened.tiles).to_le_bytes());
    record.extend(opened.position_fields);
    let outer = PublicOpening { tree: super::TreeKind::Trace, index: u64::from(pos), tile: None };
    visit(outer, &record, opened.outer_path)?;
    visit(PublicOpening { tile: Some(tile), ..outer }, opened.bytes, opened.inner_path)
}

/// Header, two paths of at most 32 siblings each and at most 2048 bytes of tile data.
const MAX_NUMERIC_TILE_BYTES: usize = 2048;
pub const MAX_GEOMETRY_TILE_BYTES: usize =
    MAX_TICKET_TILE_BYTES - MAX_NUMERIC_TILE_BYTES + crate::palw_tb1::panel_material::MAX_TRACE_RECORD_BYTES;
pub const MAX_TICKET_TILE_BYTES: usize = 8 + 4 * 72 + 4 + 64 + 1 + 8 + 2 * 32 * 64 + 2 + MAX_NUMERIC_TILE_BYTES;

pub struct ReadoutDifference {
    pub lane: u32,
    pub trace: i32,
    pub readout: i32,
}

/// Compare the committed Readout against its committed numerical source in the same ticket.
pub fn check_ticket_readout(
    spec: &[u8; 64],
    attempt: &[u8; 32],
    ticket: &[u8; 32],
    pos: u32,
    lane: u32,
    tile: &[u8],
    mut row: &[u8],
) -> Result<Option<ReadoutDifference>, String> {
    if row.len() > MAX_READOUT_OPENING_BYTES || take(&mut row, 8)? != b"PALWROW1" {
        return Err("invalid Readout opening".into());
    }
    let desc = read_descriptor(spec, &mut row)?;
    if lane >= desc.width || !lane.is_multiple_of(64) {
        return Err("invalid Readout lane".into());
    }
    let chunks = desc.width.div_ceil(64);
    let t = open_position_tile(spec, attempt, ticket, pos, TileIndex::Readout { chunk: lane / 64, chunks }, tile)?;
    let source = ReadoutCoordinates { block: desc.block, layer: desc.layer, node: desc.node, slot: desc.slot, width: desc.width };
    let values = readout_fragment(t.bytes, pos, &source, lane).map_err(|e| e.to_string())?;
    let decision = u64::from(pos) + 1 - t.counts[0];
    if t.counts[1] > u64::from(desc.max_new_tokens) || t.counts[1].checked_mul(u64::from(chunks)) != Some(t.counts[2]) {
        return Err("invalid number of Readout leaves".into());
    }
    let at = decision * u64::from(chunks) + u64::from(lane / 64);
    let raw = take(&mut row, values.len())?;
    let leaf = hash(
        b"MISAKA/PALW/TIR/hex64-work/leaf/v1",
        &[&[3], &at.to_le_bytes(), &(decision as u32).to_le_bytes(), &lane.to_le_bytes(), raw],
    );
    let top = path_top(at, t.counts[2], leaf, &mut row)?;
    if !row.is_empty()
        || hash(b"MISAKA/PALW/TIR/hex64-work/root/v1", &[spec, attempt, &[3], &t.counts[2].to_le_bytes(), &top.as_bytes()])
            != t.roots[2]
    {
        return Err("Readout fragment differs from ticket root".into());
    }
    for (i, (a, b)) in values.chunks_exact(4).zip(raw.chunks_exact(4)).enumerate() {
        if a != b {
            return Ok(Some(ReadoutDifference {
                lane: lane + i as u32,
                trace: i32::from_le_bytes(a.try_into().expect("i32")),
                readout: i32::from_le_bytes(b.try_into().expect("i32")),
            }));
        }
    }
    Ok(None)
}

fn word(wire: &mut &[u8]) -> Result<u32, String> {
    Ok(u32::from_le_bytes(array(wire)?))
}

fn ticket_tile<'a>(wire: &mut &'a [u8]) -> Result<&'a [u8], String> {
    let len = word(wire)? as usize;
    if len > MAX_TICKET_TILE_BYTES {
        return Err("oversize HEX64 ticket tile".into());
    }
    take(wire, len)
}

/// LE position, first lane, length-prefixed numerical tile and the remaining Readout opening.
pub fn judge_readout(spec: &[u8; 64], attempt: &[u8; 32], ticket: &[u8; 32], mut wire: &[u8]) -> Result<bool, String> {
    let position = word(&mut wire)?;
    let lane = word(&mut wire)?;
    let tile = ticket_tile(&mut wire)?;
    Ok(check_ticket_readout(spec, attempt, ticket, position, lane, tile, wire)?.is_some())
}

/// LE position, selected ID, candidate ID, two length-prefixed tiles, then the Answer path.
/// The class program is supplied by the node's authenticated registration.
pub fn judge_decision(
    spec: &[u8; 64],
    attempt: &[u8; 32],
    ticket: &[u8; 32],
    class: &crate::palw_tir_admission_v1::PalwTirClassRecordV1,
    mut wire: &[u8],
) -> Result<bool, String> {
    let position = word(&mut wire)?;
    let selected = word(&mut wire)?;
    let candidate = word(&mut wire)?;
    let chosen = ticket_tile(&mut wire)?;
    let other = ticket_tile(&mut wire)?;
    if wire.len() > 32 * 64 || !wire.len().is_multiple_of(64) {
        return Err("invalid HEX64 Answer path length".into());
    }
    class.check_program_v1()?;
    let program = misaka_palw_tir::TirProgramV1::decode_canonical(&class.program).map_err(|e| e.to_string())?;
    let info = misaka_palw_tir::validate::validate(&program).map_err(|e| e.to_string())?;
    let logits = greedy::DecisionLogits::for_node(spec, position, &program, &info, program.schedule.layers.len() + 1, program.logits)?;
    Ok(logits.compare(attempt, ticket, selected, candidate, chosen, other, wire)?.contradicted)
}

/// Mode 0 opens an absolute tile. Mode 1 opens the Trace position record itself,
/// including when a missing tile makes a numerical opening unavailable.
pub fn judge_geometry(
    spec: &[u8; 64],
    attempt: &[u8; 32],
    ticket: &[u8; 32],
    class: &crate::palw_tir_admission_v1::PalwTirClassRecordV1,
    mut wire: &[u8],
) -> Result<bool, String> {
    if wire.len() > MAX_GEOMETRY_TILE_BYTES + 15 {
        return Err("oversized geometry opening".into());
    }
    let mode = take(&mut wire, 1)?[0];
    if mode == 2 {
        let kind = take(&mut wire, 1)?[0];
        let index = u64::from_le_bytes(array(&mut wire)?);
        let (counts, roots) = headers(spec, attempt, ticket, &mut wire)?;
        let len = usize::from(u16::from_le_bytes(array(&mut wire)?));
        if len > 4096 || !(2..=4).contains(&kind) {
            return Err("invalid work record relation".into());
        }
        let record = take(&mut wire, len)?;
        let tree = usize::from(kind - 1);
        super::hex64_terminal::verify_work_leaf(spec, attempt, kind, counts[tree], index, record, roots[tree], &mut wire)?;
        if !wire.is_empty() {
            return Err("trailing work record proof".into());
        }
        if kind == 4 {
            if index != counts[3] - 1 {
                return Err("expected terminal record".into());
            }
            return Ok(len != 210);
        }
        class.check_program_v1()?;
        let p = misaka_palw_tir::TirProgramV1::decode_canonical(&class.program).map_err(|e| e.to_string())?;
        if kind == 2 {
            return Ok(<[u8; 4]>::try_from(record).map_or(true, |bytes| u32::from_le_bytes(bytes) >= p.token_bound));
        }
        let layer = *p.schedule.layers.last().ok_or("missing Readout layer")?;
        let block = p.blocks.get(usize::from(layer)).ok_or("invalid Readout layer")?;
        let carry = *block.carry_out.first().ok_or("missing Readout carry")?;
        let [misaka_palw_tir::Dim::Fixed(width)] =
            block.nodes.get(usize::from(carry)).ok_or("invalid Readout carry")?.out.shape.as_slice()
        else {
            return Err("variable Readout width".into());
        };
        let chunks = u64::from(width.div_ceil(64));
        if chunks == 0 {
            return Err("empty Readout vector".into());
        }
        let decision = u32::try_from(index / chunks).map_err(|_| "decision overflow")?;
        let lane = (index % chunks) as u32 * 64;
        return Ok(len != 8 + 4 * (*width - lane).min(64) as usize
            || record.get(..4) != Some(decision.to_le_bytes().as_slice())
            || record.get(4..8) != Some(lane.to_le_bytes().as_slice()));
    }
    if mode > 1 {
        return Err("unknown geometry opening mode".into());
    }
    let position = word(&mut wire)?;
    class.check_program_v1()?;
    let program = misaka_palw_tir::TirProgramV1::decode_canonical(&class.program).map_err(|e| e.to_string())?;
    let info = misaka_palw_tir::validate::validate(&program).map_err(|e| e.to_string())?;
    if mode == 1 {
        let (counts, roots) = headers(spec, attempt, ticket, &mut wire)?;
        let index = u64::from(position);
        if index >= counts[3] - 1 {
            return Err("expected a position before the end record".into());
        }
        let len = usize::from(u16::from_le_bytes(array(&mut wire)?));
        let record = take(&mut wire, len)?;
        super::hex64_terminal::verify_work_leaf(spec, attempt, 4, counts[3], index, record, roots[3], &mut wire)?;
        if !wire.is_empty() {
            return Err("trailing position proof bytes".into());
        }
        if position >= program.history_bound {
            return Ok(true);
        }
        let block = *program.schedule.layers.last().ok_or("missing final decoder layer")?;
        let node = *program.blocks[usize::from(block)].carry_out.first().ok_or("missing Readout carry")?;
        let carry = greedy::DecisionLogits::for_node(spec, position, &program, &info, program.schedule.layers.len(), node)?;
        let (tiles, first) = carry.position_layout();
        let decision = index >= counts[0] - 1;
        // Bytes 13..77 are the numerical tile root. This relation checks its framing.
        let expected_len = if decision { 86 } else { 78 };
        if record.len() != expected_len {
            return Ok(true);
        }
        return Ok(record[0] != 1
            || record[1..5] != position.to_le_bytes()
            || record[5..13] != tiles.to_le_bytes()
            || record[77] != u8::from(decision)
            || (decision && record[78..86] != first.to_le_bytes()));
    }
    let occurrence = word(&mut wire)? as usize;
    let node = u16::from_le_bytes(array(&mut wire)?);
    let lane = word(&mut wire)?;
    if !lane.is_multiple_of(64) || wire.len() > MAX_GEOMETRY_TILE_BYTES {
        return Err("invalid geometry lane or opening size".into());
    }
    let layout = greedy::DecisionLogits::for_node(spec, position, &program, &info, occurrence, node)?;
    Ok(layout.check_geometry(attempt, ticket, lane, wire)?.is_some())
}
