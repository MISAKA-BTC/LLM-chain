//! Local HEX64 decoder work product. Tree kinds 1..4 are input, answer, Readout and Trace.
//! The frame profile fixes this codec. No registry state or consensus eligibility is inferred.
use kaspa_consensus_core::{Hash64, palw_artifact::PalwArtifactMerkleFrontierV1};

use kaspa_consensus_core::palw_qf1::hex64_terminal::{array, hash, headers, path_top, read_descriptor, take};
pub use kaspa_consensus_core::palw_qf1::hex64_terminal::{
    MAX_READOUT_OPENING_BYTES, TerminalOutcome, check_ticket_end, check_ticket_interior_eos, hex64_work_ticket,
};

pub mod greedy;

pub struct DecoderWork {
    attempt: [u8; 32],
    spec: [u8; 64],
    trees: [PalwArtifactMerkleFrontierV1; 4],
    positions: u32,
    decisions: u32,
    input_len: u32,
    width: u32,
}

pub struct DecoderWorkResult {
    pub roots: [Hash64; 4],
    pub counts: [u64; 4],
    pub ticket: [u8; 32],
    pub eos: bool,
}

impl DecoderWork {
    pub fn new(attempt: [u8; 32], spec: [u8; 64], input: &[u32], width: u32) -> Result<Self, String> {
        let input_len = u32::try_from(input.len()).map_err(|_| "decoder input count")?;
        if input_len == 0 || width == 0 {
            return Err("empty decoder input or readout".into());
        }
        let mut work = Self { attempt, spec, trees: Default::default(), positions: 0, decisions: 0, input_len, width };
        for id in input {
            work.push(1, &id.to_le_bytes());
        }
        Ok(work)
    }

    fn push(&mut self, kind: u8, bytes: &[u8]) {
        let tree = &mut self.trees[usize::from(kind - 1)];
        tree.push(hash(b"MISAKA/PALW/TIR/hex64-work/leaf/v1", &[&[kind], &tree.leaf_count().to_le_bytes(), bytes]));
    }

    fn root(&self, kind: u8) -> Result<Hash64, String> {
        let tree = &self.trees[usize::from(kind - 1)];
        let top = tree.root().ok_or("empty decoder work tree")?;
        Ok(hash(
            b"MISAKA/PALW/TIR/hex64-work/root/v1",
            &[&self.spec, &self.attempt, &[kind], &tree.leaf_count().to_le_bytes(), &top.as_bytes()],
        ))
    }

    pub fn position(&mut self, pos: u32, tiles: u64, root: Hash64, readout: Option<(u64, &[u8])>) -> Result<(), String> {
        if pos != self.positions || tiles == 0 || readout.is_some() != (pos >= self.input_len - 1) {
            return Err("unexpected decoder work position".into());
        }
        let next = pos.checked_add(1).ok_or("decoder position overflow")?;
        let mut record = Vec::with_capacity(86);
        record.push(1);
        record.extend(pos.to_le_bytes());
        record.extend(tiles.to_le_bytes());
        record.extend(root.as_bytes());
        if let Some((first, bytes)) = readout {
            let chunks = u64::from(self.width).div_ceil(64);
            if bytes.len() as u64 != u64::from(self.width) * 4 || first.checked_add(chunks).is_none_or(|end| end > tiles) {
                return Err("decoder Readout outside committed position".into());
            }
            record.push(1);
            record.extend(first.to_le_bytes());
            let mut chunk = [0u8; 264];
            chunk[..4].copy_from_slice(&self.decisions.to_le_bytes());
            for (tile, data) in bytes.chunks(256).enumerate() {
                chunk[4..8].copy_from_slice(&((tile as u32) * 64).to_le_bytes());
                chunk[8..8 + data.len()].copy_from_slice(data);
                self.push(3, &chunk[..8 + data.len()]);
            }
            self.decisions += 1;
        } else {
            record.push(0);
        }
        self.push(4, &record);
        self.positions = next;
        Ok(())
    }

    pub fn finish(mut self, answer: &[u32], eos: Option<u32>, limit: u32) -> Result<DecoderWorkResult, String> {
        let (&last, previous) = answer.split_last().ok_or("empty decoder work answer")?;
        let stopped = Some(last) == eos;
        if self.decisions as usize != answer.len()
            || self.decisions > limit
            || (!stopped && self.decisions != limit)
            || eos.is_some_and(|id| previous.contains(&id))
        {
            return Err("answer and decoder stop disagree".into());
        }
        for id in answer {
            self.push(2, &id.to_le_bytes());
        }
        let (x, y, z) = (self.root(1)?, self.root(2)?, self.root(3)?);
        let mut end = vec![2, u8::from(stopped)];
        for value in [self.positions, self.decisions, limit, last] {
            end.extend(value.to_le_bytes());
        }
        for root in [x, y, z] {
            end.extend(root.as_bytes());
        }
        self.push(4, &end);
        let roots = [x, y, z, self.root(4)?];
        let counts = self.trees.map(|t| t.leaf_count());
        let ticket = hex64_work_ticket(&self.spec, &self.attempt, &counts, &roots)?;
        Ok(DecoderWorkResult { roots, counts, ticket, eos: stopped })
    }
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

enum TileIndex {
    Absolute(u32),
    Readout { chunk: u32, chunks: u32 },
}
struct OpenTile<'a> {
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
    use super::decoder_trace::{TILE_DOMAIN, verify_tile};
    use kaspa_consensus_core::palw_artifact::{PalwArtifactMultiproofV1, PalwArtifactOperandV1};

    if witness.len() > MAX_TICKET_TILE_BYTES || take(&mut witness, 8)? != b"PALWTOP1" {
        return Err("invalid ticket opening header".into());
    }
    let (counts, roots) = headers(spec, attempt, ticket, &mut witness)?;
    let count = counts[3];
    if u64::from(pos) >= count - 1 || count > u64::from(u32::MAX) + 1 {
        return Err("selected position outside trace".into());
    }
    let tiles = u32::from_le_bytes(array(&mut witness)?);
    let position_root = Hash64::from_bytes(array(&mut witness)?);
    let decision = u64::from(pos) >= counts[0] - 1;
    let marker = take(&mut witness, 1)?;
    if marker != [u8::from(decision)] {
        return Err("incorrect decision marker".into());
    }
    let first = if decision { take(&mut witness, 8)? } else { &[] };
    let index = match selection {
        TileIndex::Absolute(i) => i,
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
    let node = path_top(at, count, node, &mut witness)?;
    if hash(b"MISAKA/PALW/TIR/hex64-work/root/v1", &[spec, attempt, &[4], &count.to_le_bytes(), &node.as_bytes()]) != roots[3] {
        return Err("position differs from ticket Trace root".into());
    }
    let len = u16::from_le_bytes(array(&mut witness)?) as usize;
    if len > 2048 || witness.len() < len || !(witness.len() - len).is_multiple_of(64) || (witness.len() - len) / 64 > 32 {
        return Err("invalid numerical tile or sibling length".into());
    }
    let bytes = take(&mut witness, len)?;
    let siblings = witness.chunks_exact(64).map(|s| Hash64::from_bytes(s.try_into().expect("64-byte sibling"))).collect();
    let operand = PalwArtifactOperandV1 { tensor_name: TILE_DOMAIN.into(), layer: None, row_start: 0, bytes: bytes.to_vec() };
    let proof = PalwArtifactMultiproofV1 { leaf_count: tiles, opened: vec![(index, operand)], siblings };
    verify_tile(spec, pos, index, position_root, &proof).map_err(|e| e.to_string())?;
    Ok(OpenTile { bytes, counts, roots, tiles })
}

/// Header, two paths of at most 32 siblings each and at most 2048 bytes of tile data.
pub const MAX_TICKET_TILE_BYTES: usize = 8 + 4 * 72 + 4 + 64 + 1 + 8 + 2 * 32 * 64 + 2 + 2048;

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
    let source =
        crate::readout::DecoderReadout { block: desc.block, layer: desc.layer, node: desc.node, slot: desc.slot, width: desc.width };
    let values = super::decoder_trace::readout_fragment(t.bytes, pos, &source, lane).map_err(|e| e.to_string())?;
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

#[cfg(test)]
mod ticket_vectors {
    use super::*;

    fn hex<const N: usize>(text: &str) -> [u8; N] {
        assert_eq!(text.len(), 2 * N);
        std::array::from_fn(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
    }

    #[test]
    fn trained_hex64_work_tickets() {
        let data: serde_json::Value =
            serde_json::from_str(include_str!("../../../../../../docs/evidence/palw/pgm1-common-runtime/hex64-ticket-vectors.json"))
                .unwrap();
        let vectors = data["vectors"].as_array().unwrap();
        assert_eq!(vectors.len(), 2);
        for vector in vectors {
            let spec = hex(vector["decoder"].as_str().unwrap());
            let attempt = hex(vector["attempt"].as_str().unwrap());
            let counts = serde_json::from_value(vector["counts"].clone()).unwrap();
            let roots = std::array::from_fn(|i| Hash64::from_bytes(hex(vector["roots"][i].as_str().unwrap())));
            let expected = hex(vector["ticket"].as_str().unwrap());
            assert_eq!(hex64_work_ticket(&spec, &attempt, &counts, &roots).unwrap(), expected);
            for invalid in [[0, 1, 1, 1], [1, 1, 0, 2], [1, 1, 1, 3], [u64::MAX, 1, 1, 1]] {
                assert!(hex64_work_ticket(&spec, &attempt, &invalid, &roots).is_err());
            }
        }
    }
}
