//! Build the native one-lane filing from the first differing committed tile.
use super::{LocalInstance, RetainedOriginal, TraceOpening};
use crate::node::inventory::{TirByteSourceV1, TirParamOpenerV1};
use kaspa_consensus_core::{
    palw_qf1::{
        TreeKind,
        tir_court::{Coordinate, LIMITS},
    },
    palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation,
    palw_tir_court_v1::{PalwTirInventoryIndexV1, PalwTirParamOpeningV1},
    palw_tir_step_v1::PalwTirJobShapeV1,
};
use misaka_palw_tir::{
    TirError, TirErrorKind, TirResult,
    demand::{DemandContext, DemandRequest, DemandSource, DemandTarget, StateSupply, eval_demanded, hist_row_node_v1},
};
use std::collections::{BTreeMap, BTreeSet};

fn missing(e: impl ToString) -> TirError {
    TirError::new(TirErrorKind::Missing, e.to_string())
}

fn append_coordinate(out: &mut Vec<u8>, c: Coordinate) {
    out.extend(c.context.pos.to_le_bytes());
    out.extend(c.context.occurrence.to_le_bytes());
    out.extend(c.node.to_le_bytes());
    out.extend(c.tile.to_le_bytes());
}

fn opening_bytes(opening: TraceOpening) -> Vec<u8> {
    let mut bytes = opening.record;
    for sibling in opening.siblings {
        bytes.extend(sibling);
    }
    bytes
}

struct WitnessSource<'a, 'b> {
    instance: &'a LocalInstance<'b>,
    archive: &'a RetainedOriginal,
    job: PalwTirJobShapeV1,
    target_index: u64,
    inventory: PalwTirInventoryIndexV1,
    nodes: BTreeMap<u64, (Coordinate, Vec<u8>)>,
    tokens: BTreeMap<u32, Vec<u8>>,
    pieces: BTreeSet<u32>,
    remaining: usize,
}

impl WitnessSource<'_, '_> {
    fn charge(&mut self, n: usize) -> TirResult<()> {
        self.remaining = self.remaining.checked_sub(n).ok_or_else(|| missing("TIR filing exceeds carrier capacity"))?;
        Ok(())
    }
}

impl DemandSource for WitnessSource<'_, '_> {
    fn node(&mut self, context: DemandContext, node: u16, index: usize) -> TirResult<i128> {
        let coordinate = Coordinate { context, node, tile: u32::try_from(index / 64).map_err(missing)? };
        let tile = coordinate.locate(&self.instance.space, self.job).ok_or_else(|| missing("unknown TIR operand"))?;
        if tile.index >= self.target_index {
            return Err(missing("TIR dependency order"));
        }
        if !self.nodes.contains_key(&tile.index) {
            let bytes = opening_bytes(self.archive.opening(TreeKind::Trace, tile.index).map_err(missing)?);
            self.charge(12 + bytes.len())?;
            let mut wire = bytes.as_slice();
            tile.open(coordinate, &self.archive.roots()[3], &mut wire).map_err(missing)?;
            if !wire.is_empty() {
                return Err(missing("trailing TIR operand bytes"));
            }
            self.nodes.insert(tile.index, (coordinate, bytes));
        }
        let width = tile.dtype.width();
        let lane = index % 64;
        if lane >= tile.lanes as usize {
            return Err(missing("operand lane outside tile"));
        }
        let start = 23 + lane * width;
        Ok(tile.dtype.decode_le(&self.nodes[&tile.index].1[start..start + width]))
    }

    fn param(&mut self, param: u16, layer: Option<u16>, index: usize) -> TirResult<i128> {
        let dtype = self.instance.space.program.params.get(usize::from(param)).ok_or_else(|| missing("unknown parameter"))?.dtype;
        let offset = index.checked_mul(dtype.width()).ok_or_else(|| missing("parameter offset overflow"))? as u64;
        let leaf = self.inventory.leaf_of(param, layer, offset).ok_or_else(|| missing("unknown parameter piece"))?;
        if self.pieces.insert(leaf) {
            let (_, _, _, len) = self.inventory.piece_of(leaf).ok_or_else(|| missing("unknown parameter shape"))?;
            self.charge(len as usize)?;
        }
        let mut value = [0; 16];
        self.instance.artifact.read_bytes(param, layer, offset, &mut value[..dtype.width()]).map_err(missing)?;
        Ok(dtype.decode_le(&value[..dtype.width()]))
    }

    fn state(&mut self, pos: u32, _: u16, _: Option<u16>, _: usize) -> TirResult<StateSupply> {
        Ok(if pos == 0 { StateSupply::Value(0) } else { StateSupply::Replay })
    }

    fn hist_row(&mut self, _: u32, state: u16, layer: Option<u16>, row: u32, index: usize) -> TirResult<i128> {
        let (ctx, node) =
            hist_row_node_v1(&self.instance.space.program, state, layer, row).ok_or_else(|| missing("missing history writer"))?;
        self.node(ctx, node, index)
    }

    fn token(&mut self, pos: u32) -> TirResult<u32> {
        if pos >= self.job.positions {
            return Err(missing("token outside job"));
        }
        if !self.tokens.contains_key(&pos) {
            let (kind, at) = if pos < self.job.prefill { (TreeKind::Input, pos) } else { (TreeKind::Answer, pos - self.job.prefill) };
            let bytes = opening_bytes(self.archive.opening(kind, u64::from(at)).map_err(missing)?);
            self.charge(4 + bytes.len())?;
            self.tokens.insert(pos, bytes);
        }
        Ok(u32::from_le_bytes(self.tokens[&pos][..4].try_into().expect("verified token width")))
    }
}

impl LocalInstance<'_> {
    /// The replay identifies a candidate location. Only the producer's openings
    /// and authenticated parameter pieces are included in the Court disclosure.
    pub fn retained_tir_refutation(&self, claim: &RetainedOriginal, replay: &RetainedOriginal) -> Result<Option<Vec<u8>>, String> {
        let roots = claim.roots();
        if roots.map(|r| r.count()) != replay.roots().map(|r| r.count()) {
            return Ok(None);
        }
        let Some((target, expected)) = claim.first_difference(replay, TreeKind::Trace).map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        let Some((header, values)) = expected.record.split_first_chunk::<23>() else { return Ok(None) };
        if header[0] != 1 || target.record.get(..23) != Some(header.as_slice()) || target.record.len() != expected.record.len() {
            return Ok(None);
        }
        let pos = u32::from_le_bytes(header[5..9].try_into().unwrap());
        let layer = u16::from_le_bytes(header[10..12].try_into().unwrap());
        let occurrences = self.space.occurrences();
        let occurrence = match header[9] {
            0 => 0,
            1 => occurrences.iter().position(|(_, item)| *item == Some(layer)).ok_or("unknown TIR layer")?,
            2 => occurrences.len().checked_sub(1).ok_or("missing post occurrence")?,
            _ => return Ok(None),
        };
        let occurrence = u16::try_from(occurrence).map_err(|_| "TIR occurrence overflow")?;
        let node = u16::try_from(u32::from_le_bytes(header[12..16].try_into().unwrap())).map_err(|_| "TIR node overflow")?;
        let start = u32::from_le_bytes(header[16..20].try_into().unwrap());
        let c = Coordinate { context: DemandContext { pos, occurrence }, node, tile: start / 64 };
        let prefill = u32::try_from(roots[0].count()).map_err(|_| "input count overflow")?;
        let answer = u32::try_from(roots[1].count()).map_err(|_| "answer count overflow")?;
        if prefill == 0 || answer == 0 {
            return Err("empty TIR job shape".into());
        }
        let job = PalwTirJobShapeV1 { prefill, positions: prefill.checked_add(answer - 1).ok_or("position overflow")? };
        let tile = c.locate(&self.space, job).ok_or("unknown target tile")?;
        if tile.index != target.index {
            return Ok(None);
        }
        let target_bytes = opening_bytes(target);
        let claimed = tile.open(c, &roots[3], &mut target_bytes.as_slice())?;
        let width = tile.dtype.width();
        let Some(lane) = claimed.chunks_exact(width).zip(values.chunks_exact(width)).position(|(a, b)| a != b) else {
            return Ok(None);
        };
        let mut wire = self.program_disclosure()?;
        append_coordinate(&mut wire, c);
        wire.extend((lane as u16).to_le_bytes());
        wire.extend(target_bytes.iter().copied());
        let cap = Qf1TerminalRelation::TirLane.max_disclosure_bytes();
        let inventory = PalwTirInventoryIndexV1::new(&self.space.program).ok_or("invalid TIR inventory")?;
        let mut source = WitnessSource {
            instance: self,
            archive: claim,
            job,
            target_index: tile.index,
            inventory,
            nodes: BTreeMap::new(),
            tokens: BTreeMap::new(),
            pieces: BTreeSet::new(),
            remaining: cap.checked_sub(wire.len() + 4).ok_or("TIR target exceeds carrier capacity")?,
        };
        let elements = [start as usize + lane];
        let request = DemandRequest { target: DemandTarget::Node { ctx: c.context, node }, elements: &elements };
        let (actual, _) =
            eval_demanded(&self.space.program, &self.space.info, &request, &mut source, &LIMITS).map_err(|e| e.to_string())?;
        let expected_value = tile.dtype.decode_le(&values[lane * width..(lane + 1) * width]);
        if actual.as_slice() != [expected_value] {
            return Err("TIR demanded lane differs from independent replay".into());
        }
        if expected_value == tile.dtype.decode_le(&claimed[lane * width..(lane + 1) * width]) {
            return Ok(None);
        }
        wire.extend(u16::try_from(source.nodes.len()).map_err(|_| "too many TIR operands")?.to_le_bytes());
        for (_, (coordinate, bytes)) in source.nodes {
            append_coordinate(&mut wire, coordinate);
            wire.extend(bytes);
        }
        wire.extend(u16::try_from(source.tokens.len()).map_err(|_| "too many TIR tokens")?.to_le_bytes());
        for (pos, bytes) in source.tokens {
            wire.extend(pos.to_le_bytes());
            wire.extend(bytes);
        }
        let params = if source.pieces.is_empty() {
            PalwTirParamOpeningV1::None
        } else {
            self.artifact.param_carriage(&source.pieces.into_iter().collect::<Vec<_>>()).ok_or("parameter openings unavailable")?
        };
        if borsh::object_length(&params).map_err(|e| e.to_string())? > cap - wire.len() {
            return Err("TIR parameters exceed carrier capacity".into());
        }
        borsh::to_writer(&mut wire, &params).map_err(|e| e.to_string())?;
        self.artifact.check_weights_unmodified()?;
        Ok(Some(wire))
    }
}
