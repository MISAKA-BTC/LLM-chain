//! Compare two vocabulary lanes of the pinned post-block logits with the
//! answer selected at the same decision. A better candidate refutes selection.
use super::{OpenTile, TileIndex, array, check_token_path, open_position_tile, read_descriptor, take};
use misaka_palw_tir::{DType, Dim, TirProgramV1, demand::history_length_v1};

pub struct DecisionLogits {
    spec: [u8; 64],
    position: u32,
    block: u8,
    node: u16,
    slot: u32,
    first_tile: u32,
    tiles: u32,
    vocab: u32,
    dtype: DType,
}

impl DecisionLogits {
    pub fn resolve(spec: &[u8; 64], position: u32, mut data: &[u8]) -> Result<Self, String> {
        if data.len() > super::super::decoder_court::MAX_COURT_BYTES || take(&mut data, 8)? != b"PALWLOG1" {
            return Err("invalid decision program evidence".into());
        }
        let desc = read_descriptor(spec, &mut data)?;
        if blake2b_simd::blake2b(data).as_bytes() != desc.program_digest {
            return Err("decision program digest mismatch".into());
        }
        let p = TirProgramV1::decode_canonical(data).map_err(|e| e.to_string())?;
        let info = misaka_palw_tir::validate::validate(&p).map_err(|e| e.to_string())?;
        let block = p.schedule.post;
        let node = p.logits;
        let target = &p.blocks[block as usize].nodes[node as usize];
        if position >= p.history_bound || target.out.shape != [Dim::Fixed(p.token_bound)] || !target.out.dtype.committable() {
            return Err("decision checker requires committed vocabulary-vector logits at a valid position".into());
        }
        // Count each block's committed geometry once even when many layers reuse it.
        let mut per_block = Vec::new();
        let mut logits_offset = 0;
        for (b, body) in p.blocks.iter().enumerate() {
            let h = history_length_v1(&info, b as u8, position).ok_or("invalid history block")?;
            let mut tiles = 0u32;
            for (n, op) in body.nodes.iter().enumerate().filter(|(_, op)| op.commit) {
                if b == block as usize && n == node as usize {
                    logits_offset = tiles;
                }
                let lanes = op.out.shape.iter().try_fold(1usize, |a, d| a.checked_mul(d.at(h))).ok_or("shape overflow")?;
                let count = u32::try_from(lanes.div_ceil(64).max(1)).map_err(|_| "tile count overflow")?;
                tiles = tiles.checked_add(count).ok_or("tile count overflow")?;
            }
            per_block.push(tiles);
        }
        let mut slot = u32::from(node);
        let mut prefix = 0u32;
        for b in std::iter::once(&p.schedule.pre).chain(&p.schedule.layers) {
            prefix = prefix.checked_add(per_block[*b as usize]).ok_or("position tile count overflow")?;
            slot = slot.checked_add(p.blocks[*b as usize].nodes.len() as u32).ok_or("node slot overflow")?;
        }
        Ok(Self {
            spec: *spec,
            position,
            block,
            node,
            slot,
            vocab: p.token_bound,
            dtype: target.out.dtype,
            first_tile: prefix.checked_add(logits_offset).ok_or("logits tile overflow")?,
            tiles: prefix.checked_add(per_block[block as usize]).ok_or("position tile count overflow")?,
        })
    }

    pub fn index(&self, token: u32) -> Result<u32, String> {
        if token >= self.vocab {
            return Err("token outside vocabulary".into());
        }
        self.first_tile.checked_add(token / 64).ok_or_else(|| "logit index overflow".into())
    }

    fn lane<'a>(&self, attempt: &[u8; 32], ticket: &[u8; 32], token: u32, evidence: &'a [u8]) -> Result<(OpenTile<'a>, i128), String> {
        let opened =
            open_position_tile(&self.spec, attempt, ticket, self.position, TileIndex::Absolute(self.index(token)?), evidence)?;
        if opened.tiles != self.tiles {
            return Err("invalid number of tiles for decision program".into());
        }
        let mut data = opened.bytes;
        let first = token / 64 * 64;
        let count = (self.vocab - first).min(64);
        if u32::from_le_bytes(array(&mut data)?) != self.position
            || u32::from_le_bytes(array(&mut data)?) != self.slot
            || take(&mut data, 1)? != [self.block]
            || u16::from_le_bytes(array(&mut data)?) != u16::MAX
            || u16::from_le_bytes(array(&mut data)?) != self.node
            || take(&mut data, 2)? != [self.dtype.tag(), 1]
            || u32::from_le_bytes(array(&mut data)?) != self.vocab
            || u32::from_le_bytes(array(&mut data)?) != first
            || take(&mut data, 1)? != [count as u8]
            || data.len() != count as usize * self.dtype.width()
        {
            return Err("incorrect committed logit coordinates".into());
        }
        let at = (token - first) as usize * self.dtype.width();
        let value = self.dtype.decode_le(&data[at..at + self.dtype.width()]);
        Ok((opened, value))
    }

    pub fn compare(
        &self,
        attempt: &[u8; 32],
        ticket: &[u8; 32],
        selected: u32,
        candidate: u32,
        chosen_tile: &[u8],
        candidate_tile: &[u8],
        answer_path: &[u8],
    ) -> Result<Comparison, String> {
        if selected == candidate {
            return Err("select a distinct challenger token".into());
        }
        let (opening, actual) = self.lane(attempt, ticket, selected, chosen_tile)?;
        let decision = (u64::from(self.position) + 1).checked_sub(opening.counts[0]).ok_or("position is not a decision")?;
        if decision >= opening.counts[1] || answer_path.len() > 32 * 64 {
            return Err("invalid decision opening".into());
        }
        check_token_path(&self.spec, attempt, 2, decision, opening.counts[1], opening.roots[1], selected, answer_path)?;
        let (_, other) = self.lane(attempt, ticket, candidate, candidate_tile)?;
        Ok(Comparison {
            selected_logit: actual,
            candidate_logit: other,
            contradicted: other > actual || (other == actual && candidate < selected),
        })
    }
}

pub struct Comparison {
    pub selected_logit: i128,
    pub candidate_logit: i128,
    pub contradicted: bool,
}
