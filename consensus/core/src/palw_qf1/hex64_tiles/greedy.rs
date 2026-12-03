//! Compare two vocabulary lanes of the pinned post-block logits with the
//! answer selected at the same decision. A better candidate refutes selection.
use super::{OpenTile, TileIndex, array, check_token_path, open_position_tile, read_descriptor, take};
use misaka_palw_tir::{DType, TirProgramV1, demand::history_length_v1};

pub struct DecisionLogits {
    spec: [u8; 64],
    position: u32,
    block: u8,
    node: u16,
    layer: u16,
    slot: u32,
    first_tile: u32,
    tiles: u32,
    width: u32,
    shape: Vec<u32>,
    dtype: DType,
}

impl DecisionLogits {
    pub fn resolve(spec: &[u8; 64], position: u32, data: &[u8]) -> Result<Self, String> {
        let p = Self::program(spec, data)?;
        let info = misaka_palw_tir::validate::validate(&p).map_err(|e| e.to_string())?;
        Self::for_node(spec, position, &p, &info, p.schedule.layers.len() + 1, p.logits)
    }

    pub fn program(spec: &[u8; 64], mut data: &[u8]) -> Result<TirProgramV1, String> {
        if data.len() > super::MAX_READOUT_OPENING_BYTES || take(&mut data, 8)? != b"PALWLOG1" {
            return Err("invalid decision program evidence".into());
        }
        let desc = read_descriptor(spec, &mut data)?;
        if blake2b_simd::blake2b(data).as_bytes() != desc.program_digest {
            return Err("decision program digest mismatch".into());
        }
        TirProgramV1::decode_canonical(data).map_err(|e| e.to_string())
    }

    pub fn for_node(
        spec: &[u8; 64],
        position: u32,
        p: &TirProgramV1,
        info: &misaka_palw_tir::validate::ProgramInfo,
        occurrence: usize,
        node: u16,
    ) -> Result<Self, String> {
        let schedule = &p.schedule;
        let blocks = std::iter::once(&schedule.pre).chain(&schedule.layers).chain(std::iter::once(&schedule.post));
        let block = *blocks.clone().nth(occurrence).ok_or("unknown block occurrence")?;
        let layer = if (1..=schedule.layers.len()).contains(&occurrence) {
            u16::try_from(occurrence - 1).map_err(|_| "layer overflow")?
        } else {
            u16::MAX
        };
        let target = p.blocks[block as usize].nodes.get(node as usize).ok_or("unknown committed vector node")?;
        if position >= p.history_bound {
            return Err("position outside decoder history bound".into());
        }
        let h = history_length_v1(info, block, position).ok_or("invalid history block")?;
        let shape: Vec<u32> = target.out.shape.iter().map(|d| d.at(h) as u32).collect();
        let width = shape.iter().try_fold(1u32, |n, d| n.checked_mul(*d)).ok_or("tensor lane offset overflow")?;
        if !target.commit
            || (occurrence == schedule.layers.len() + 1 && node == p.logits && shape.as_slice() != [p.token_bound])
            || !target.out.dtype.committable()
        {
            return Err("invalid position, width or type for committed vector".into());
        }
        // Count each block's committed geometry once even when many layers reuse it.
        let mut per_block = Vec::new();
        let mut node_offset = 0;
        for (b, body) in p.blocks.iter().enumerate() {
            let h = history_length_v1(info, b as u8, position).ok_or("invalid history block")?;
            let mut tiles = 0u32;
            for (n, op) in body.nodes.iter().enumerate().filter(|(_, op)| op.commit) {
                if b == block as usize && n == node as usize {
                    node_offset = tiles;
                }
                let lanes = op.out.shape.iter().try_fold(1usize, |a, d| a.checked_mul(d.at(h))).ok_or("shape overflow")?;
                let count = u32::try_from(lanes.div_ceil(64).max(1)).map_err(|_| "tile count overflow")?;
                tiles = tiles.checked_add(count).ok_or("tile count overflow")?;
            }
            per_block.push(tiles);
        }
        let mut slot = u32::from(node);
        let mut prefix = 0u32;
        for b in blocks.clone().take(occurrence) {
            prefix = prefix.checked_add(per_block[*b as usize]).ok_or("position tile count overflow")?;
            slot = slot.checked_add(p.blocks[*b as usize].nodes.len() as u32).ok_or("node slot overflow")?;
        }
        let total = blocks
            .skip(occurrence)
            .try_fold(prefix, |n, b| n.checked_add(per_block[*b as usize]))
            .ok_or("position tile count overflow")?;
        Ok(Self {
            spec: *spec,
            position,
            block,
            node,
            slot,
            layer,
            width,
            shape,
            dtype: target.out.dtype,
            first_tile: prefix.checked_add(node_offset).ok_or("vector tile overflow")?,
            tiles: total,
        })
    }

    pub(crate) fn position_layout(&self) -> (u64, u64) {
        (u64::from(self.tiles), u64::from(self.first_tile))
    }

    pub fn index(&self, token: u32) -> Result<u32, String> {
        if token >= self.width {
            return Err("token outside vocabulary".into());
        }
        self.first_tile.checked_add(token / 64).ok_or_else(|| "logit index overflow".into())
    }

    fn lane<'a>(&self, attempt: &[u8; 32], ticket: &[u8; 32], token: u32, evidence: &'a [u8]) -> Result<(OpenTile<'a>, i128), String> {
        let (opened, data) = self.fragment(attempt, ticket, token, evidence)?;
        let at = (token % 64) as usize * self.dtype.width();
        Ok((opened, self.dtype.decode_le(&data[at..at + self.dtype.width()])))
    }

    pub fn values(&self, attempt: &[u8; 32], ticket: &[u8; 32], first: u32, evidence: &[u8]) -> Result<Vec<i128>, String> {
        let (_, data) = self.fragment(attempt, ticket, first, evidence)?;
        Ok(data.chunks_exact(self.dtype.width()).map(|b| self.dtype.decode_le(b)).collect())
    }

    fn fragment<'a>(
        &self,
        attempt: &[u8; 32],
        ticket: &[u8; 32],
        token: u32,
        evidence: &'a [u8],
    ) -> Result<(OpenTile<'a>, &'a [u8]), String> {
        let opened =
            open_position_tile(&self.spec, attempt, ticket, self.position, TileIndex::Absolute(self.index(token)?), evidence)?;
        let data = self.payload(token, opened.tiles, opened.bytes)?;
        Ok((opened, data))
    }

    /// The verifier authenticates the absolute tile before interpreting any bytes as a tensor.
    /// Only a contradiction inside that authenticated payload is returned as a finding.
    pub fn check_geometry(&self, attempt: &[u8; 32], ticket: &[u8; 32], lane: u32, evidence: &[u8]) -> Result<Option<String>, String> {
        let index = if self.width == 0 && lane == 0 { self.first_tile } else { self.index(lane)? };
        let opened = open_position_tile(&self.spec, attempt, ticket, self.position, TileIndex::Geometry(index), evidence)?;
        Ok(self.payload(lane, opened.tiles, opened.bytes).err())
    }

    fn payload<'a>(&self, token: u32, tiles: u32, mut data: &'a [u8]) -> Result<&'a [u8], String> {
        if tiles != self.tiles {
            return Err("invalid number of tiles for decision program".into());
        }
        let first = token / 64 * 64;
        let count = (self.width - first).min(64);
        if u32::from_le_bytes(array(&mut data)?) != self.position
            || u32::from_le_bytes(array(&mut data)?) != self.slot
            || take(&mut data, 1)? != [self.block]
            || u16::from_le_bytes(array(&mut data)?) != self.layer
            || u16::from_le_bytes(array(&mut data)?) != self.node
            || take(&mut data, 2)? != [self.dtype.tag(), self.shape.len() as u8]
        {
            return Err("incorrect committed tensor coordinates".into());
        }
        for &extent in &self.shape {
            if u32::from_le_bytes(array(&mut data)?) != extent {
                return Err("incorrect committed tensor shape".into());
            }
        }
        if u32::from_le_bytes(array(&mut data)?) != first
            || take(&mut data, 1)? != [count as u8]
            || data.len() != count as usize * self.dtype.width()
        {
            return Err("incorrect committed vector coordinates".into());
        }
        Ok(data)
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
