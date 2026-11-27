//! Local HEX64 decoder work product. Tree kinds 1..4 are input, answer, Readout and Trace.
//! The frame profile fixes this codec. No registry state or consensus eligibility is inferred.
use kaspa_consensus_core::{Hash64, palw_artifact::PalwArtifactMerkleFrontierV1};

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

fn hash(key: &[u8], parts: &[&[u8]]) -> Hash64 {
    let mut h = blake2b_simd::Params::new().key(key).to_state();
    for v in parts {
        h.update(v);
    }
    Hash64::from_bytes(*h.finalize().as_array())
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
        let mut h = blake2b_simd::Params::new().hash_length(32).key(b"MISAKA/PALW/TIR/hex64-work/ticket/v1").to_state();
        h.update(&self.spec).update(&self.attempt);
        for (n, r) in counts.iter().zip(roots) {
            h.update(&n.to_le_bytes()).update(&r.as_bytes());
        }
        Ok(DecoderWorkResult { roots, counts, ticket: h.finalize().as_bytes().try_into().expect("32-byte work ticket"), eos: stopped })
    }
}

fn take<'b>(input: &mut &'b [u8], n: usize) -> Result<&'b [u8], String> {
    let (v, rest) = input.split_at_checked(n).ok_or("truncated ticket opening")?;
    *input = rest;
    Ok(v)
}
fn array<const N: usize>(input: &mut &[u8]) -> Result<[u8; N], String> {
    Ok(take(input, N)?.try_into().expect("exact length"))
}

fn headers(spec: &[u8; 64], attempt: &[u8; 32], ticket: &[u8; 32], witness: &mut &[u8]) -> Result<([u64; 4], [Hash64; 4]), String> {
    let mut counts = [0u64; 4];
    let mut roots = [Hash64::from_bytes([0; 64]); 4];
    let mut h = blake2b_simd::Params::new().hash_length(32).key(b"MISAKA/PALW/TIR/hex64-work/ticket/v1").to_state();
    h.update(spec).update(attempt);
    for (n, root) in counts.iter_mut().zip(&mut roots) {
        let bytes = array(witness)?;
        *n = u64::from_le_bytes(bytes);
        *root = Hash64::from_bytes(array(witness)?);
        h.update(&bytes).update(&root.as_bytes());
    }
    if h.finalize().as_bytes() != ticket || counts.contains(&0) || counts[0].checked_add(counts[1]) != Some(counts[3]) {
        return Err("work headers differ from fixed ticket or decoder geometry".into());
    }
    Ok((counts, roots))
}

fn path_top(mut at: u64, mut width: u64, mut node: Hash64, witness: &mut &[u8]) -> Result<Hash64, String> {
    use kaspa_consensus_core::palw_artifact::artifact_node_v1;
    while width > 1 {
        if (at ^ 1) < width {
            let sibling = Hash64::from_bytes(array(witness)?);
            node = if at.is_multiple_of(2) { artifact_node_v1(&node, &sibling) } else { artifact_node_v1(&sibling, &node) };
        }
        at /= 2;
        width = width.div_ceil(2);
    }
    Ok(node)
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
    mut siblings: &[u8],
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
    let leaf = hash(b"MISAKA/PALW/TIR/hex64-work/leaf/v1", &[&[kind], &at.to_le_bytes(), &token.to_le_bytes()]);
    let top = path_top(at, counts[k], leaf, &mut siblings)?;
    if !siblings.is_empty()
        || hash(b"MISAKA/PALW/TIR/hex64-work/root/v1", &[spec, attempt, &[kind], &counts[k].to_le_bytes(), &top.as_bytes()])
            != roots[k]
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
    mut witness: &'a [u8],
) -> Result<&'a [u8], String> {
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
    Ok(bytes)
}

/// Header, two paths of at most 32 siblings each and at most 2048 bytes of tile data.
pub const MAX_TICKET_TILE_BYTES: usize = 8 + 4 * 72 + 4 + 64 + 1 + 8 + 2 * 32 * 64 + 2 + 2048;
