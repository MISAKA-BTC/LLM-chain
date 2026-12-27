//! Local HEX64 decoder work product. Tree kinds 1..4 are input, answer, Readout and Trace.
//! The frame profile fixes this codec. No registry state or consensus eligibility is inferred.
use kaspa_consensus_core::{Hash64, palw_artifact::PalwArtifactMerkleFrontierV1};

use kaspa_consensus_core::palw_qf1::hex64_terminal::hash;
pub use kaspa_consensus_core::palw_qf1::hex64_terminal::{
    MAX_READOUT_OPENING_BYTES, TerminalOutcome, check_ticket_end, check_ticket_interior_eos, hex64_work_ticket,
};

pub use kaspa_consensus_core::palw_qf1::hex64_tiles::{
    MAX_TICKET_TILE_BYTES, ReadoutDifference, check_position_token, check_ticket_readout, greedy, open_ticket_tile,
};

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

    /// Input is fixed at construction. A local checkpoint can rebind it
    /// without allocating an executor or evaluating any decoder positions.
    pub fn input_commitment(&self) -> Result<(u64, Hash64), String> {
        Ok((self.trees[0].leaf_count(), self.root(1)?))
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
