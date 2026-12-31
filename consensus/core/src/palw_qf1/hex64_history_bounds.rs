//! Conservative per-output-lane bounds for the public history codec. Count
//! both alternatives of value-dependent operations, stopping at committed
//! operands, as the demand evaluator does. Saturation only increases a refusal.
use super::hex64_history::{LIMITS, MAX_COURT_BYTES, MAX_PIECES, MAX_TILES, PARAM_FRAGMENT_BYTES};
use crate::palw_tir_artifact_v1::{PALW_TIR_ROW_PIECE_BYTES_V1, palw_tir_instance_leaves_v1, palw_tir_row_bytes_v1};
use misaka_palw_tir::{Block, Dim, Node, Prim, Ref, TirProgramV1, demand::history_length_v1, validate::ProgramInfo};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Default)]
struct Cost {
    elements: u64,
    terms: u64,
    openings: u64,
    historical_openings: u64,
    pieces: u64,
}

impl Cost {
    fn add(&mut self, part: Self, times: u64) {
        self.elements = self.elements.saturating_add(part.elements.saturating_mul(times));
        self.terms = self.terms.saturating_add(part.terms.saturating_mul(times));
        self.openings = self.openings.saturating_add(part.openings.saturating_mul(times));
        self.historical_openings = self.historical_openings.saturating_add(part.historical_openings.saturating_mul(times));
        self.pieces = self.pieces.saturating_add(part.pieces.saturating_mul(times));
    }
}

// The reader keys a vector by (position, absolute tile) and a token by position.
fn opening_count(cost: Cost, current_coordinates: u64) -> u64 {
    cost.openings.min(current_coordinates).saturating_add(cost.historical_openings)
}

/// Count only current-position inputs reachable before the next committed cut.
fn reachable_tiles(block: &Block, inputs: &[Ref], h: usize) -> Result<u64, &'static str> {
    let mut seen = BTreeSet::new();
    let mut pending = inputs.to_vec();
    let mut tiles = 0u64;
    while let Some(input) = pending.pop() {
        if !seen.insert(input) {
            continue;
        }
        let shape = match input {
            Ref::Node(j) => {
                let source = &block.nodes[j as usize];
                if !source.commit {
                    pending.extend_from_slice(&source.inputs);
                    continue;
                }
                &source.out.shape
            }
            Ref::CarryIn(k) => &block.carry_in[k as usize].shape,
            Ref::Input(0) => {
                tiles += 1;
                continue;
            }
            _ => continue,
        };
        let lanes = shape.iter().try_fold(1u64, |v, d| v.checked_mul(d.at(h) as u64)).ok_or("tile extent overflow")?;
        tiles = tiles.checked_add(lanes.div_ceil(64).max(1)).ok_or("tile count overflow")?;
    }
    Ok(tiles)
}

// A symbol identifies a single coordinate shared by every demand on that axis.
type FixedAxes = [Option<(usize, usize)>; misaka_palw_tir::types::MAX_RANK];

fn operand_axes(node: &Node, operand: usize, shape: &[Dim], axes: FixedAxes) -> FixedAxes {
    let output = &node.out.shape;
    let mut result = FixedAxes::default();
    for (axis, dim) in shape.iter().enumerate() {
        let mapped = match &node.prim {
            Prim::Transpose { perm } => perm.iter().position(|&p| usize::from(p) == axis),
            Prim::MatMul if shape.len() == output.len() && axis + 2 < shape.len() => Some(axis),
            Prim::ReduceSum { axis: reduced } | Prim::ReduceMax { axis: reduced } if axis != usize::from(*reduced) => Some(axis),
            Prim::Add | Prim::Sub | Prim::Mul | Prim::Div { .. } | Prim::Compare { .. } | Prim::Select => {
                output.len().checked_sub(shape.len()).map(|offset| offset + axis)
            }
            Prim::Reshape | Prim::Cast | Prim::Clamp { .. } | Prim::IntExp | Prim::IntRsqrt | Prim::IntLn | Prim::Log2Floor => {
                output.len().checked_sub(shape.len() - axis).filter(|&k| output[k..] == shape[axis..])
            }
            // With a one-dimensional lookup table, a non-batched axis-zero gather
            // takes its index directly at the output coordinate.
            Prim::Gather { axis: 0, batch_dims: 0 } if operand == 1 && shape == output.as_slice() => Some(axis),
            _ => None,
        };
        if let Some(k) = mapped
            && output.get(k) == Some(dim)
        {
            result[axis] = axes[k];
        }
    }
    result
}

/// A reshape preserves row-major order. For [H, groups, width] with one
/// fixed group, aligned groups occupy exactly width / 64 writer tiles per row.
fn historical_tiles(reader: &Node, writer: &Node, fixed: FixedAxes, height: u64, reads: u64) -> u64 {
    if height <= 1 {
        return 0;
    }
    if matches!(reader.prim, Prim::Reshape)
        && fixed[1].is_some()
        && let [Dim::H, Dim::Fixed(groups), Dim::Fixed(width)] = reader.out.shape.as_slice()
        && let [Dim::H, Dim::Fixed(row)] = writer.out.shape.as_slice()
        && groups.checked_mul(*width) == Some(*row)
        && *width % 64 == 0
    {
        return reads.min((height - 1).saturating_mul(u64::from(*width) / 64));
    }
    reads
}

/// Demand memoises each (context, node, element). Accumulate incoming reads
/// before charging a shared ancestor, and stop at committed operand openings.
/// Fixed-state lookups may enter other contexts; keep the existing bound there.
fn memoised_work(block: &Block, geometry: &[(u64, u64)], height: u64) -> Option<(u64, u64, u64)> {
    let target = geometry.len().checked_sub(1)?;
    let mut requested = vec![0u64; geometry.len()];
    requested[target] = 1;
    let mut axes = vec![FixedAxes::default(); geometry.len()];
    // Each non-target HistAppend is charged on every incoming edge; summing
    // separate reader bounds also covers different fixed groups on those edges.
    let mut history = u64::from(height > 1 && matches!(block.nodes[target].prim, Prim::HistAppend { .. }));
    let mut elements = 0u64;
    let mut terms = 0u64;
    for j in (0..=target).rev() {
        let n = &block.nodes[j];
        let (extent, reduction) = geometry[j];
        let mut partition = extent;
        for (axis, dim) in n.out.shape.iter().enumerate() {
            if let Dim::Fixed(width) = *dim
                && axes[j][axis].is_some()
            {
                partition /= u64::from(width);
            }
        }
        let count = requested[j].min(partition);
        if count == 0 || (j != target && n.commit) {
            continue;
        }
        elements = elements.saturating_add(count);
        terms = terms.saturating_add(count.saturating_mul(reduction));
        let reads = count.saturating_mul(reduction.max(1));
        let mut fixed = axes[j];
        if count == 1 {
            for (axis, dim) in n.out.shape.iter().enumerate() {
                if matches!(dim, Dim::Fixed(width) if *width > 1) {
                    fixed[axis].get_or_insert((j, axis));
                }
            }
        }
        for (operand, input) in n.inputs.iter().enumerate() {
            match *input {
                Ref::Node(k) => {
                    let k = k as usize;
                    if !block.nodes[k].commit && matches!(block.nodes[k].prim, Prim::HistAppend { .. }) {
                        history = history.saturating_add(historical_tiles(n, &block.nodes[k], fixed, height, reads));
                    }
                    let incoming = operand_axes(n, operand, &block.nodes[k].out.shape, fixed);
                    if requested[k] == 0 {
                        axes[k] = incoming;
                    } else {
                        for (prior, next) in axes[k].iter_mut().zip(incoming) {
                            if *prior != next {
                                *prior = None;
                            }
                        }
                    }
                    requested[k] = requested[k].saturating_add(reads);
                }
                Ref::State(_) => return None,
                _ => {}
            }
        }
    }
    Some((elements, terms, history))
}

fn dimensions(p: &TirProgramV1, b: &Block, input: Ref, h: usize) -> Vec<usize> {
    match input {
        Ref::Node(j) => b.nodes[j as usize].out.shape.iter().map(|d| d.at(h)).collect(),
        Ref::CarryIn(j) => b.carry_in[j as usize].shape.iter().map(|d| d.at(h)).collect(),
        Ref::Param(j) => p.params[j as usize].shape.iter().map(|n| *n as usize).collect(),
        Ref::State(j) => p.states[j as usize].shape.iter().map(|n| *n as usize).collect(),
        Ref::Const(j) => p.consts[j as usize].shape.iter().map(|n| *n as usize).collect(),
        Ref::Input(_) => Vec::new(),
    }
}

/// Charge every execution position. A history axis grows from 1 up to the
/// block window, then stays there. Other axes and the per-lane cost may still
/// be conservatively priced at their final extent.
fn scheduled_lanes(lanes_at_last: u128, shape: &[Dim], positions: u64, final_history: usize) -> Option<u128> {
    let positions = u128::from(positions);
    let h = final_history as u128;
    if h == 0 || h > positions {
        return None;
    }
    if !shape.contains(&Dim::H) {
        return lanes_at_last.checked_mul(positions);
    }
    // For H^k, replacing k-1 axes by their final extent gives an upper bound.
    let summed_history = h.checked_mul(h + 1)?.checked_div(2)?.checked_add((positions - h).checked_mul(h)?)?;
    (lanes_at_last / h).checked_mul(summed_history)
}

pub(crate) struct WitnessBounds {
    pub full_replay: u128,
    pub max_parameter_pieces: u64,
    pub max_inline_bytes: u64,
}

/// Applies after structural validation. Returns the full scheduled replay cost
/// across positions 0 through last; all indices and arities below are typed.
pub(crate) fn check(
    p: &TirProgramV1,
    info: &ProgramInfo,
    last: u32,
    inventory: u32,
    headers: usize,
    operand_bytes: u64,
) -> Result<WitnessBounds, &'static str> {
    let mut max_parameter_pieces = 0;
    let mut max_inline_bytes = 0;
    let mut work = Vec::with_capacity(p.blocks.len());
    let leaf = Cost { elements: 1, openings: 1, ..Cost::default() };
    // Recurrent operands must be directly openable at the previous position.
    for b in &p.blocks {
        if b.carry_out.iter().any(|&id| !b.nodes[id as usize].commit)
            || b.nodes.iter().any(|n| matches!(n.prim, Prim::StateWrite { .. }) && !n.commit)
        {
            return Err("Court cannot open a carry or fixed-state writer");
        }
    }
    for (id, block) in p.blocks.iter().enumerate() {
        let h = history_length_v1(info, id as u8, last).ok_or("invalid maximum history height")?;
        let historical_leaf = Cost { elements: 1, historical_openings: 1, ..Cost::default() };
        let mut geometry = Vec::with_capacity(block.nodes.len());
        let mut block_work = 0u128;
        let mut costs: Vec<Cost> = Vec::with_capacity(block.nodes.len());
        // Each cone runs within one occurrence. Carry, history and committed node
        // operands use tile openings and do not recurse into another layer's parameters.
        let mut piece_sources: Vec<Option<BTreeMap<u16, u64>>> = Vec::with_capacity(block.nodes.len());
        for n in &block.nodes {
            if matches!(n.prim, Prim::HistAppend { .. })
                && !matches!(n.inputs.first(),
                Some(Ref::Node(id)) if block.nodes[*id as usize].commit)
                && !matches!(n.inputs.first(), Some(Ref::CarryIn(_)))
            {
                return Err("historical KV rows have no authenticated writer");
            }
            let shape = || dimensions(p, block, n.inputs[0], h);
            let terms = match &n.prim {
                Prim::MatMul => *shape().last().ok_or("scalar matrix operand")? as u64,
                Prim::ReduceSum { axis } | Prim::ReduceMax { axis } | Prim::TopK { axis, .. } => {
                    *shape().get(*axis as usize).ok_or("invalid reduction axis")? as u64
                }
                _ => 0,
            };
            let fan = terms.max(1);
            let lanes =
                n.out.shape.iter().try_fold(1u128, |v, dim| v.checked_mul(dim.at(h) as u128)).ok_or("replay extent overflow")?;
            geometry.push((u64::try_from(lanes).map_err(|_| "node extent overflow")?, terms));
            // Charge the elements and all potential operand reads. TopK also orders its input.
            let order = if matches!(n.prim, Prim::TopK { .. }) { u64::from(u64::BITS - fan.leading_zeros()) + 1 } else { 1 };
            let per_lane = 1 + u128::from(fan) * (n.inputs.len() as u128 + 1) * u128::from(order);
            let all_lanes = scheduled_lanes(lanes, &n.out.shape, u64::from(last) + 1, h).ok_or("replay extent overflow")?;
            block_work = block_work
                .checked_add(all_lanes.checked_mul(per_lane).ok_or("replay cost overflow")?)
                .ok_or("replay cost overflow")?;
            let mut cost = Cost { elements: 1, terms, ..Cost::default() };
            if matches!(n.prim, Prim::HistAppend { .. }) {
                cost.add(historical_leaf, 1);
            }
            let mut sources = Some(BTreeMap::<u16, u64>::new());
            for (input, &r) in n.inputs.iter().enumerate() {
                let operand = match r {
                    Ref::Node(j) => costs[j as usize],
                    Ref::Param(_) => Cost { pieces: 1, ..Cost::default() },
                    Ref::Input(0) | Ref::CarryIn(_) => leaf,
                    Ref::State(_) => Cost { terms: u64::from(last), ..historical_leaf },
                    _ => Cost::default(),
                };
                cost.add(operand, fan);
                if let Some(counts) = &mut sources {
                    match r {
                        Ref::Param(j) => {
                            // For a rank-two left matrix, one output lane contracts one inventory row.
                            // The right matrix can span many rows, even with the same logical shape.
                            let reads = if input == 0 && matches!(n.prim, Prim::MatMul) && p.params[j as usize].shape.len() == 2 {
                                fan.min(palw_tir_row_bytes_v1(p, j).div_ceil(PALW_TIR_ROW_PIECE_BYTES_V1))
                            } else {
                                fan
                            };
                            let count = counts.entry(j).or_default();
                            *count = count.saturating_add(reads).min(palw_tir_instance_leaves_v1(p, j));
                        }
                        Ref::Node(j) => match &piece_sources[j as usize] {
                            Some(prior) => {
                                for (&param, &reads) in prior {
                                    let count = counts.entry(param).or_default();
                                    *count =
                                        count.saturating_add(reads.saturating_mul(fan)).min(palw_tir_instance_leaves_v1(p, param));
                                }
                            }
                            None => sources = None,
                        },
                        _ => {}
                    }
                }
                // Fall back to the scalar upper bound for wide cones.
                if sources.as_ref().is_some_and(|counts| counts.len() > MAX_PIECES) {
                    sources = None;
                }
            }
            if let Some(counts) = &sources {
                cost.pieces = cost.pieces.min(counts.values().copied().fold(0, u64::saturating_add));
            }
            if n.commit {
                if (cost.elements > LIMITS.max_elements || cost.terms > LIMITS.max_terms || cost.historical_openings > 0)
                    && let Some((elements, terms, history)) = memoised_work(block, &geometry, h as u64)
                {
                    cost.elements = cost.elements.min(elements);
                    cost.terms = cost.terms.min(terms);
                    cost.historical_openings = cost.historical_openings.min(history);
                }
                let pieces = cost.pieces.min(u64::from(inventory));
                max_parameter_pieces = max_parameter_pieces.max(pieces);
                let mut openings = cost.openings.saturating_add(cost.historical_openings);
                if openings > MAX_TILES as u64 && cost.historical_openings <= MAX_TILES as u64 {
                    openings = opening_count(cost, reachable_tiles(block, &n.inputs, h)?);
                }
                if !n.out.dtype.committable()
                    || pieces > MAX_PIECES as u64
                    || openings > MAX_TILES as u64
                    || cost.terms > LIMITS.max_terms
                    || cost.elements > LIMITS.max_elements
                    || (headers as u64).saturating_add(pieces.saturating_mul(PARAM_FRAGMENT_BYTES as u64)) > MAX_COURT_BYTES as u64
                {
                    return Err("maximum local TIR relation exceeds the admitted Court codec");
                }
                // PALWHCW1 header + parameter field, then one length-prefixed
                // full Ticket opening per demanded coordinate and the target.
                let params = headers as u64 + pieces * PARAM_FRAGMENT_BYTES as u64;
                max_inline_bytes = max_inline_bytes.max(24 + params + (openings + 1) * (4 + operand_bytes));
                piece_sources.push(Some(BTreeMap::new()));
                costs.push(leaf);
            } else {
                piece_sources.push(sources);
                costs.push(cost);
            }
        }
        work.push(block_work);
    }
    let full_replay = std::iter::once(&p.schedule.pre)
        .chain(&p.schedule.layers)
        .chain(std::iter::once(&p.schedule.post))
        .try_fold(0u128, |n, id| n.checked_add(work[*id as usize]))
        .ok_or("scheduled replay cost overflow")?;
    Ok(WitnessBounds { full_replay, max_parameter_pieces, max_inline_bytes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_prices_the_history_ramp_and_every_position_after_the_window_fills() {
        assert_eq!(scheduled_lanes(12, &[Dim::Fixed(4), Dim::H], 5, 3), Some(4 * (1 + 2 + 3 + 3 + 3)));
        assert_eq!(scheduled_lanes(4, &[Dim::Fixed(4)], 5, 3), Some(20));
        for positions in 1..=12u64 {
            for h in 1..=positions {
                let actual: u128 = (1..=positions).map(|p| u128::from(p.min(h)).pow(2)).sum();
                let peak = u128::from(h).pow(2);
                let upper = scheduled_lanes(peak, &[Dim::H, Dim::H], positions, h as usize).unwrap();
                assert!(actual <= upper && upper <= peak * u128::from(positions));
            }
        }
        assert_eq!(scheduled_lanes(u128::MAX, &[], 2, 1), None);
    }

    #[test]
    fn historical_rows_use_group_bound_only_for_matching_aligned_layouts() {
        use misaka_palw_tir::{DType, TensorType};
        let mut reader = Node {
            prim: Prim::Reshape,
            inputs: vec![Ref::Node(0)],
            out: TensorType::new(DType::I32, vec![Dim::H, Dim::Fixed(32), Dim::Fixed(64)]),
            commit: false,
        };
        let writer = Node {
            prim: Prim::HistAppend { state: 0 },
            inputs: vec![],
            out: TensorType::new(DType::I32, vec![Dim::H, Dim::Fixed(2048)]),
            commit: false,
        };
        let fixed = [None, Some((3, 0)), None, None];
        assert_eq!(historical_tiles(&reader, &writer, fixed, 98, 6272), 97);
        assert_eq!(historical_tiles(&reader, &writer, FixedAxes::default(), 98, 6272), 6272);
        assert_eq!(historical_tiles(&reader, &writer, fixed, 1, 64), 0);
        reader.out.shape[2] = Dim::Fixed(63);
        assert_eq!(historical_tiles(&reader, &writer, fixed, 98, 6272), 6272);
    }

    #[test]
    fn matmul_preserves_batch_coordinate_and_transpose_moves_it() {
        use misaka_palw_tir::{DType, TensorType};
        let mut node = Node { prim: Prim::MatMul, inputs: vec![], out: TensorType::fixed(DType::I32, &[32, 1, 98]), commit: false };
        let fixed = [Some((19, 0)), None, Some((19, 2)), None];
        let operand = TensorType::fixed(DType::I32, &[32, 64, 98]);
        assert_eq!(operand_axes(&node, 1, &operand.shape, fixed), [fixed[0], None, None, None]);
        node.prim = Prim::Transpose { perm: vec![1, 2, 0] };
        let operand = TensorType::fixed(DType::I32, &[98, 32, 1]);
        assert_eq!(operand_axes(&node, 0, &operand.shape, fixed), [fixed[2], fixed[0], None, None]);
    }

    #[test]
    fn memoised_work_bounds_shared_inputs_and_preserves_state_fallback() {
        use misaka_palw_tir::{DType, Node, TensorType};
        let node = |inputs| Node { prim: Prim::Add, inputs, out: TensorType::scalar(DType::I32), commit: false };
        let mut block = Block {
            name: String::new(),
            carry_in: vec![],
            carry_out: vec![],
            nodes: vec![node(vec![Ref::Input(0), Ref::Input(0)]), node(vec![Ref::Node(0), Ref::Node(0)])],
        };
        assert_eq!(memoised_work(&block, &[(1, 0), (1, 0)], 1), Some((2, 0, 0)));
        block.nodes[0].inputs[0] = Ref::State(0);
        assert_eq!(memoised_work(&block, &[(1, 0), (1, 0)], 1), None);
    }

    #[test]
    fn tile_bound_follows_both_branches_and_stops_at_commits() {
        use misaka_palw_tir::{DType, Node, TensorType};
        let vector = TensorType::fixed(DType::I32, &[65]);
        let node = |inputs, commit| Node { prim: Prim::Add, inputs, out: vector.clone(), commit };
        let block = Block {
            name: String::new(),
            carry_in: vec![vector.clone()],
            nodes: vec![node(vec![Ref::Input(0)], true), node(vec![Ref::Node(0), Ref::CarryIn(0)], false)],
            carry_out: vec![],
        };
        assert_eq!(reachable_tiles(&block, &[Ref::Node(1), Ref::Node(0)], 1), Ok(4));
        assert_eq!(reachable_tiles(&block, &[Ref::Node(1), Ref::Input(0)], 1), Ok(5));
    }

    #[test]
    fn current_coordinate_bound_does_not_discount_earlier_positions() {
        let cost = Cost { openings: 12_289, historical_openings: 480, ..Cost::default() };
        assert_eq!(opening_count(cost, 32), 512);
        assert_eq!(opening_count(cost, 33), 513);
        assert_eq!(opening_count(Cost { openings: 2, ..cost }, 32), 482);
    }
}
