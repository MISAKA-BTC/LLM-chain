//! Deterministic evaluation of a disclosed QF1 TIR lane.
use super::{
    TreeKind, TreeRoot,
    readout_court::{ReadoutRegistration, read_opening, trace_geometry},
    terminal::{Qf1TerminalContext, TerminalOutcome},
};
use crate::{
    palw_native_resource_v1::{preflight_native_value_v1, reserve_native_requests_v1},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::exec_registration::ExecRegistration,
    palw_tir_admission_v1::PalwTirClassRecordV1,
    palw_tir_court_v1::{PalwTirInventoryIndexV1, PalwTirParamOpeningV1, authenticate_tir_inventory_params},
    palw_tir_step_v1::{PalwTirJobShapeV1, PalwTirStepSpaceV1},
};
use misaka_palw_tir::{
    DType, TirError, TirErrorKind, TirResult,
    demand::{DemandContext, DemandLimits, DemandRequest, DemandSource, DemandTarget, StateSupply, eval_demanded, hist_row_node_v1},
};
use std::collections::BTreeMap;

pub(crate) const MAX_DISCLOSURE_BYTES: usize = 256 * 1024;
// This isolated one-lane case only admits cones within these element and reduction budgets.
const LIMITS: DemandLimits = DemandLimits { max_elements: 1 << 18, max_terms: 1 << 20 };

pub(crate) fn judge_registered_tir(
    terminal: &Qf1TerminalContext<'_>,
    parent: &PalwChainStateV2,
    registration: &ExecRegistration<'_>,
    wire: &[u8],
) -> Result<TerminalOutcome, &'static str> {
    let (model, record) = ReadoutRegistration::from_native(parent, registration)?;
    model.judge_tir(terminal, record, wire)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Coordinate {
    pub(super) context: DemandContext,
    pub(super) node: u16,
    pub(super) tile: u32,
}

fn take<'a, const N: usize>(wire: &mut &'a [u8]) -> Result<&'a [u8; N], &'static str> {
    let (field, rest) = wire.split_first_chunk::<N>().ok_or("short QF1 TIR witness")?;
    *wire = rest;
    Ok(field)
}

impl Coordinate {
    fn read(wire: &mut &[u8]) -> Result<Self, &'static str> {
        let pos = u32::from_le_bytes(*take(wire)?);
        let occurrence = u16::from_le_bytes(*take(wire)?);
        let node = u16::from_le_bytes(*take(wire)?);
        let tile = u32::from_le_bytes(*take(wire)?);
        Ok(Self { context: DemandContext { pos, occurrence }, node, tile })
    }

    pub(super) fn locate(self, space: &PalwTirStepSpaceV1, job: PalwTirJobShapeV1) -> Option<Tile> {
        let DemandContext { pos, occurrence } = self.context;
        let occurrence = usize::from(occurrence);
        let &(_, layer) = space.occurrences().get(occurrence)?;
        let post = occurrence + 1 == space.occurrences().len();
        if pos >= job.positions || (post && !job.runs_post(pos)) {
            return None;
        }
        let (within, dtype, lanes) = space.commit_geometry_at(pos, occurrence, self.node, self.tile)?;
        let start = self.tile.checked_mul(64)?;
        let decisions_before = pos.saturating_sub(job.prefill - 1);
        let index = 1 + space.running_commit_tiles(&job, pos) + u128::from(decisions_before) + u128::from(within);
        let stage = if post { 2 } else { u8::from(layer.is_some()) };
        Some(Tile { index: u64::try_from(index).ok()?, dtype, lanes, start, stage, layer: layer.unwrap_or(u16::MAX) })
    }
}

pub(super) struct Tile {
    index: u64,
    pub(super) dtype: DType,
    pub(super) lanes: u32,
    start: u32,
    stage: u8,
    layer: u16,
}

impl Tile {
    pub(super) fn open<'a>(&self, coordinate: Coordinate, trace: &TreeRoot, wire: &mut &'a [u8]) -> Result<&'a [u8], &'static str> {
        let len = self.dtype.width() * self.lanes as usize;
        let record = read_opening(trace, self.index, 23 + len, wire)?;
        let mut header = [0; 23];
        header[0] = 1;
        header[1..5].copy_from_slice(&((18 + len) as u32).to_le_bytes());
        header[5..9].copy_from_slice(&coordinate.context.pos.to_le_bytes());
        header[9] = self.stage;
        header[10..12].copy_from_slice(&self.layer.to_le_bytes());
        header[12..16].copy_from_slice(&u32::from(coordinate.node).to_le_bytes());
        header[16..20].copy_from_slice(&self.start.to_le_bytes());
        header[20..22].copy_from_slice(&(self.lanes as u16).to_le_bytes());
        header[22] = self.dtype.tag();
        let (carried, values) = record.split_at(23);
        if carried != header || (self.dtype == DType::I16 && values.chunks_exact(2).any(|v| v == i16::MIN.to_le_bytes())) {
            return Err("QF1 TIR values differ from the canonical tile");
        }
        Ok(values)
    }
}

impl ReadoutRegistration {
    pub fn judge_tir(
        &self,
        terminal: &Qf1TerminalContext<'_>,
        record: &PalwTirClassRecordV1,
        wire: &[u8],
    ) -> Result<TerminalOutcome, &'static str> {
        if wire.len() > MAX_DISCLOSURE_BYTES {
            return Err("QF1 TIR witness exceeds carrier limit");
        }
        let (space, _, mut wire) = self.open_program(record, wire)?;
        let (job, _, _, trace) = trace_geometry(terminal, &space, self.max_leaves)?;
        let target = Coordinate::read(&mut wire)?;
        let lane = usize::from(u16::from_le_bytes(*take(&mut wire)?));
        let tile = target.locate(&space, job).ok_or("invalid QF1 TIR target")?;
        if lane >= tile.lanes as usize {
            return Err("QF1 TIR target lane outside tile");
        }
        let committed = tile.open(target, &trace, &mut wire)?;
        let claimed = decode_lane(tile.dtype, committed, lane).ok_or("missing QF1 TIR target lane")?;
        let mut nodes = BTreeMap::new();
        let count = u16::from_le_bytes(*take(&mut wire)?);
        let mut previous = 0;
        for _ in 0..count {
            let operand = Coordinate::read(&mut wire)?;
            let source = operand.locate(&space, job).ok_or("invalid QF1 TIR operand tile")?;
            if source.index <= previous || source.index >= tile.index {
                return Err("QF1 TIR operand must be unique and precede its target");
            }
            previous = source.index;
            nodes.insert(operand, (source.dtype, source.open(operand, &trace, &mut wire)?));
        }
        let tokens = open_tokens(terminal, job, &mut wire)?;
        let shape = preflight_native_value_v1::<PalwTirParamOpeningV1>(wire, wire.len() as u64)
            .map_err(|_| "invalid QF1 TIR parameter carriage")?;
        let _lease = reserve_native_requests_v1(shape.logical_requests_v1()).map_err(|_| "QF1 TIR parameter carriage budget")?;
        let proof = borsh::from_slice(wire).map_err(|_| "invalid QF1 TIR parameter evidence")?;
        let inventory = PalwTirInventoryIndexV1::new_native_v1(&space.program).map_err(|_| "invalid QF1 TIR inventory")?;
        let params = authenticate_tir_inventory_params(&space.program, self.artifact, &inventory, &proof)
            .map_err(|_| "unauthenticated QF1 TIR parameter evidence")?;
        let mut source = Source { space: &space, nodes, inventory: &inventory, params, tokens };
        let target = DemandTarget::Node { ctx: target.context, node: target.node };
        let elements = [tile.start as usize + lane];
        let (expected, _) =
            eval_demanded(&space.program, &space.info, &DemandRequest { target, elements: &elements }, &mut source, &LIMITS)
                .map_err(|_| "QF1 TIR lane could not be adjudicated within the supplied evidence and work budget")?;
        Ok(if expected.as_slice() == [claimed] {
            TerminalOutcome::ChallengeNotEstablished
        } else {
            TerminalOutcome::ComputationRefuted
        })
    }
}

fn open_tokens(
    terminal: &Qf1TerminalContext<'_>,
    job: PalwTirJobShapeV1,
    wire: &mut &[u8],
) -> Result<BTreeMap<u32, u32>, &'static str> {
    let roots = [TreeKind::Input, TreeKind::Answer].map(|kind| {
        let index = usize::from(kind == TreeKind::Answer);
        TreeRoot::from_claimed_digest(terminal.attempt, kind, terminal.counts[index], terminal.roots[index].as_bytes())
    });
    let [input, answer] = roots;
    let (input, answer) = (input?, answer?);
    let count = u16::from_le_bytes(*take(wire)?);
    let mut tokens = BTreeMap::new();
    for _ in 0..count {
        let position = u32::from_le_bytes(*take(wire)?);
        if position >= job.positions || tokens.last_key_value().is_some_and(|(&last, _)| position <= last) {
            return Err("invalid QF1 TIR token position");
        }
        let (root, index) = if position < job.prefill { (&input, position) } else { (&answer, position - job.prefill) };
        let bytes = read_opening(root, u64::from(index), 4, wire)?;
        tokens.insert(position, u32::from_le_bytes(bytes.try_into().unwrap()));
    }
    Ok(tokens)
}

pub(super) fn decode_lane(dtype: DType, bytes: &[u8], index: usize) -> Option<i128> {
    let at = index.checked_mul(dtype.width())?;
    Some(dtype.decode_le(bytes.get(at..at.checked_add(dtype.width())?)?))
}

fn missing(what: &'static str) -> TirError {
    TirError::new(TirErrorKind::Missing, what)
}

struct Source<'a> {
    space: &'a PalwTirStepSpaceV1,
    nodes: BTreeMap<Coordinate, (DType, &'a [u8])>,
    inventory: &'a PalwTirInventoryIndexV1,
    params: BTreeMap<u32, (u32, Vec<u8>)>,
    tokens: BTreeMap<u32, u32>,
}

impl DemandSource for Source<'_> {
    fn node(&mut self, context: DemandContext, node: u16, index: usize) -> TirResult<i128> {
        let tile = u32::try_from(index / 64).map_err(|_| missing("QF1 TIR operand tile index"))?;
        let &(dtype, bytes) = self.nodes.get(&Coordinate { context, node, tile }).ok_or_else(|| missing("QF1 TIR operand opening"))?;
        decode_lane(dtype, bytes, index % 64).ok_or_else(|| missing("QF1 TIR operand lane"))
    }

    fn param(&mut self, param: u16, layer: Option<u16>, index: usize) -> TirResult<i128> {
        let dtype = self.space.program.params.get(usize::from(param)).ok_or_else(|| missing("QF1 TIR parameter"))?.dtype;
        let offset = index.checked_mul(dtype.width()).ok_or_else(|| missing("QF1 TIR parameter offset"))?;
        let leaf = self.inventory.leaf_of(param, layer, offset as u64).ok_or_else(|| missing("QF1 TIR parameter coordinate"))?;
        let (base, bytes) = self.params.get(&leaf).ok_or_else(|| missing("QF1 TIR parameter opening"))?;
        let offset = offset.checked_sub(*base as usize).ok_or_else(|| missing("QF1 TIR parameter offset"))?;
        decode_lane(dtype, bytes, offset / dtype.width()).ok_or_else(|| missing("QF1 TIR parameter lane"))
    }

    fn state(&mut self, pos: u32, _: u16, _: Option<u16>, _: usize) -> TirResult<StateSupply> {
        Ok(if pos == 0 { StateSupply::Value(0) } else { StateSupply::Replay })
    }

    fn hist_row(&mut self, _: u32, state: u16, layer: Option<u16>, row_pos: u32, index: usize) -> TirResult<i128> {
        let (context, node) =
            hist_row_node_v1(&self.space.program, state, layer, row_pos).ok_or_else(|| missing("QF1 TIR history writer"))?;
        self.node(context, node, index)
    }

    fn token(&mut self, pos: u32) -> TirResult<u32> {
        self.tokens.get(&pos).copied().ok_or_else(|| missing("QF1 TIR token opening"))
    }
}
