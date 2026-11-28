//! Demand-driven verification of a committed layer vector, including historical KV rows.
//! Coordinates come from the scheduled TIR graph.
use super::CourtModel;
use super::{Reader, missing, prepare_parameters, with_parameters};
use crate::node::decoder_work::greedy::DecisionLogits;
use misaka_palw_tir::{
    TirError, TirErrorKind, TirProgramV1, TirResult,
    demand::{DemandContext, DemandLimits, DemandRequest, DemandSource, DemandTarget, StateSupply, eval_demanded, hist_row_node_v1},
    validate::{ProgramInfo, validate},
};
use std::collections::{BTreeMap, btree_map::Entry};

const MAX_TILES: usize = 512;
const LIMITS: DemandLimits = DemandLimits { max_elements: 131072, max_terms: 131072 };
pub type LoadTile<'a> = dyn FnMut(u32, u32) -> Result<Vec<u8>, String> + 'a;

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
                if count >= MAX_TILES {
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
        Ok(values[(lane % 64) as usize])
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
        if row >= pos || pos != self.q.position {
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
    fn state(&mut self, _: u32, _: u16, _: Option<u16>, _: usize) -> TirResult<StateSupply> {
        Err(missing())
    }
    fn token(&mut self, _: u32) -> TirResult<u32> {
        Err(missing())
    }
}

struct Evaluation {
    computed: i128,
    output: DecisionLogits,
    coords: Vec<(u32, u32)>,
}
fn evaluate(p: &TirProgramV1, q: &Request, read: &mut Reader<'_>, load: Option<&mut LoadTile<'_>>) -> Result<Evaluation, String> {
    let info = validate(p).map_err(|e| e.to_string())?;
    p.schedule.layers.get(usize::from(q.layer)).ok_or("unknown decoder layer")?;
    let ctx = DemandContext { pos: q.position, occurrence: q.layer.checked_add(1).ok_or("layer overflow")? };
    let output = DecisionLogits::for_node(&q.spec, q.position, p, &info, ctx.occurrence as usize, q.node)?;
    let out_index = output.index(q.lane)?;
    let mut source =
        Source { p, info: &info, q, read, load, vectors: BTreeMap::new(), values: BTreeMap::new(), writers: BTreeMap::new() };
    let elements = [q.lane as usize];
    let (v, _) = eval_demanded(
        p,
        &info,
        &DemandRequest { target: DemandTarget::Node { ctx, node: q.node }, elements: &elements },
        &mut source,
        &LIMITS,
    )
    .map_err(|e| e.to_string())?;
    let mut coords: Vec<_> = source.values.into_keys().collect();
    coords.push((q.position, out_index));
    Ok(Evaluation { computed: v[0], output, coords })
}

/// Committed fixed vectors whose local dependency graph reads an appended history.
pub fn targets(program: &[u8], spec: &[u8; 64], layer: u16) -> Result<Vec<(u16, u32)>, String> {
    use misaka_palw_tir::{Dim, Prim, Ref};
    let p = DecisionLogits::program(spec, program)?;
    validate(&p).map_err(|e| e.to_string())?;
    let block = *p.schedule.layers.get(usize::from(layer)).ok_or("unknown decoder layer")?;
    let mut historical = Vec::new();
    let mut targets = Vec::new();
    for (i, n) in p.blocks[block as usize].nodes.iter().enumerate() {
        let reads = matches!(n.prim, Prim::HistAppend { .. })
            || n.inputs.iter().any(|r| matches!(r, Ref::Node(id) if historical[*id as usize]));
        if reads
            && n.commit
            && n.out.dtype.committable()
            && let [Dim::Fixed(width)] = n.out.shape.as_slice()
        {
            targets.push((i as u16, *width));
        }
        historical.push(reads && !n.commit);
    }
    Ok(targets)
}

/// Enumerate committed layer tensors with fixed extents in canonical row-major order.
/// Preparation checks the separate parameter, evaluation and opening budgets for the requested lane.
pub fn tensor_targets(program: &[u8], spec: &[u8; 64], layer: u16) -> Result<Vec<(u16, Vec<u32>)>, String> {
    tensor_targets_at(program, spec, layer, None)
}

/// Resolve history-dependent extents at the position of the disputed tile.
pub fn tensor_targets_at(program: &[u8], spec: &[u8; 64], layer: u16, position: Option<u32>) -> Result<Vec<(u16, Vec<u32>)>, String> {
    let p = DecisionLogits::program(spec, program)?;
    let info = validate(&p).map_err(|e| e.to_string())?;
    let block = *p.schedule.layers.get(usize::from(layer)).ok_or("unknown decoder layer")?;
    if position.is_some_and(|pos| pos >= p.history_bound) {
        return Err("position outside decoder history bound".into());
    }
    let height = position.and_then(|pos| misaka_palw_tir::demand::history_length_v1(&info, block, pos));
    Ok(p.blocks[block as usize]
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            if !n.commit || !n.out.dtype.committable() {
                return None;
            }
            let shape = n
                .out
                .shape
                .iter()
                .map(|d| match d {
                    misaka_palw_tir::Dim::Fixed(n) => Some(*n),
                    misaka_palw_tir::Dim::H => height.map(|h| h as u32),
                })
                .collect::<Option<Vec<_>>>()?;
            shape.iter().try_fold(1u32, |prod, n| prod.checked_mul(*n))?;
            Some((i as u16, shape))
        })
        .collect())
}

/// Preview the access path with zero-valued leaves. Data-dependent paths may request different tiles
/// during preparation. Only preparation and checking consume authenticated values.
pub fn preview(program: &[u8], q: &Request) -> Result<Vec<(u32, u32)>, String> {
    let p = DecisionLogits::program(&q.spec, program)?;
    Ok(evaluate(&p, q, &mut |_, _, _| Ok(0), None)?.coords)
}

/// Return a structural contradiction only after authenticating the program and the original tile.
pub fn check_geometry(program: &[u8], q: &Request, evidence: &[u8]) -> Result<Option<String>, String> {
    let p = DecisionLogits::program(&q.spec, program)?;
    let info = validate(&p).map_err(|e| e.to_string())?;
    p.schedule.layers.get(usize::from(q.layer)).ok_or("unknown decoder layer")?;
    let target = DecisionLogits::for_node(&q.spec, q.position, &p, &info, usize::from(q.layer) + 1, q.node)?;
    target.check_geometry(&q.attempt, &q.ticket, q.lane, evidence)
}

pub fn prepare(
    model: &impl CourtModel,
    limit: u32,
    eos: Option<u32>,
    frame: &[u8],
    q: &Request,
    load: &mut LoadTile<'_>,
) -> Result<Vec<u8>, String> {
    prepare_parameters(model, limit, eos, frame, Some(&q.spec), b"PALWHIS1", |p, read| evaluate(p, q, read, Some(load)).map(|_| ()))
}

pub fn check(params: &[u8], q: &Request, load: &mut LoadTile<'_>) -> Result<(i128, i128), String> {
    with_parameters(&q.spec, params, b"PALWHIS1", |p, read| {
        let result = evaluate(p, q, read, Some(load))?;
        let bytes = load(q.position, result.output.index(q.lane)?)?;
        let values = result.output.values(&q.attempt, &q.ticket, q.lane, &bytes)?;
        Ok((result.computed, values[(q.lane % 64) as usize]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_shaped_lane_follows_the_window_at_the_disputed_position() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../../../../../consensus-vectors/tir-v1/programs/hist-window.json")).unwrap();
        let hex = fixture["program_borsh_hex"].as_str().unwrap();
        let bytes: Vec<_> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
        let mut program = TirProgramV1::decode_canonical(&bytes).unwrap();
        let block = &mut program.blocks[program.schedule.layers[0] as usize];
        let node = block.nodes.iter().position(|n| n.out.has_h() && matches!(n.prim, misaka_palw_tir::Prim::Iota { .. })).unwrap();
        block.nodes[node].commit = true;
        // The committed Iota has shape [H, 1] and row values 1, 2, 3 for a window of three.
        for (position, height) in [(0, 1), (1, 2), (2, 3), (19, 3)] {
            let mut q =
                Request { spec: [0; 64], attempt: [0; 32], ticket: [0; 32], position, layer: 0, node: node as u16, lane: height - 1 };
            let result = evaluate(&program, &q, &mut |_, _, _| Err("unexpected parameter".into()), None).unwrap();
            assert_eq!(result.computed, i128::from(height));
            assert_eq!(result.coords, [(position, result.output.index(q.lane).unwrap())]);
            q.lane = height;
            assert!(evaluate(&program, &q, &mut |_, _, _| Ok(0), None).is_err());
        }
    }
}
