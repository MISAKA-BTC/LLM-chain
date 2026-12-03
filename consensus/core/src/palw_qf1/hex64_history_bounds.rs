//! Conservative per-output-lane bounds for the public history codec. Count
//! both alternatives of value-dependent operations, stopping at committed
//! operands, as the demand evaluator does. Saturation only increases a refusal.
use misaka_palw_tir::{Block, Prim, Ref, TirProgramV1, demand::history_length_v1, validate::ProgramInfo};
use super::hex64_history::{LIMITS, MAX_PIECES, MAX_TILES, PARAM_FRAGMENT_BYTES, MAX_COURT_BYTES};

#[derive(Clone, Copy, Default)]
struct Cost { elements: u64, terms: u64, openings: u64, pieces: u64 }

impl Cost {
    fn add(&mut self, part: Self, times: u64) {
        self.elements = self.elements.saturating_add(part.elements.saturating_mul(times));
        self.terms = self.terms.saturating_add(part.terms.saturating_mul(times));
        self.openings = self.openings.saturating_add(part.openings.saturating_mul(times));
        self.pieces = self.pieces.saturating_add(part.pieces.saturating_mul(times));
    }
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

/// Applies after structural validation; all indices and arities below are typed.
pub(crate) fn check(p: &TirProgramV1, info: &ProgramInfo, last: u32, inventory: u32, headers: usize)
    -> Result<u128, &'static str> {
    let mut work = Vec::with_capacity(p.blocks.len());
    let leaf = Cost { elements: 1, openings: 1, ..Cost::default() };
    // Recurrent operands must be directly openable at the previous position.
    for b in &p.blocks {
        if b.carry_out.iter().any(|&id| !b.nodes[id as usize].commit)
            || b.nodes.iter().any(|n| matches!(n.prim, Prim::StateWrite { .. }) && !n.commit) {
            return Err("Court cannot open a carry or fixed-state writer");
        }
    }
    for (id, block) in p.blocks.iter().enumerate() {
        let h = history_length_v1(info, id as u8, last).ok_or("invalid maximum history height")?;
        let mut block_work = 0u128;
        let mut costs: Vec<Cost> = Vec::with_capacity(block.nodes.len());
        for n in &block.nodes {
            if matches!(n.prim, Prim::HistAppend { .. }) && !matches!(n.inputs.first(),
                Some(Ref::Node(id)) if block.nodes[*id as usize].commit) && !matches!(n.inputs.first(), Some(Ref::CarryIn(_))) {
                return Err("historical KV rows have no authenticated writer");
            }
            let shape = || dimensions(p, block, n.inputs[0], h);
            let terms = match &n.prim {
                Prim::MatMul => *shape().last().ok_or("scalar matrix operand")? as u64,
                Prim::ReduceSum { axis } | Prim::ReduceMax { axis } | Prim::TopK { axis, .. } =>
                    *shape().get(*axis as usize).ok_or("invalid reduction axis")? as u64,
                _ => 0,
            };
            let fan = terms.max(1);
            let lanes = n.out.shape.iter().try_fold(1u128, |v, dim| v.checked_mul(dim.at(h) as u128))
                .ok_or("replay extent overflow")?;
            // Charge the elements and all potential operand reads. TopK also orders its input.
            let order = if matches!(n.prim, Prim::TopK { .. }) { u64::from(u64::BITS - fan.leading_zeros()) + 1 } else { 1 };
            let per_lane = 1 + u128::from(fan) * (n.inputs.len() as u128 + 1) * u128::from(order);
            block_work = block_work.checked_add(lanes.checked_mul(per_lane).ok_or("replay cost overflow")?)
                .ok_or("replay cost overflow")?;
            let mut cost = Cost { elements: 1, terms, ..Cost::default() };
            if matches!(n.prim, Prim::HistAppend { .. }) { cost.add(leaf, 1); }
            for &r in &n.inputs {
                let operand = match r {
                    Ref::Node(j) => costs[j as usize],
                    Ref::Param(_) => Cost { pieces: 1, ..Cost::default() },
                    Ref::Input(0) | Ref::CarryIn(_) => leaf,
                    Ref::State(_) => Cost { terms: u64::from(last), ..leaf },
                    _ => Cost::default(),
                };
                cost.add(operand, fan);
            }
            if n.commit {
                let pieces = cost.pieces.min(u64::from(inventory));
                if !n.out.dtype.committable() || pieces > MAX_PIECES as u64 || cost.openings > MAX_TILES as u64
                    || cost.terms > LIMITS.max_terms || cost.elements > LIMITS.max_elements
                    || (headers as u64).saturating_add(pieces.saturating_mul(PARAM_FRAGMENT_BYTES as u64)) > MAX_COURT_BYTES as u64 {
                    return Err("maximum local TIR relation exceeds the admitted Court codec");
                }
                costs.push(leaf);
            } else { costs.push(cost); }
        }
        work.push(block_work);
    }
    std::iter::once(&p.schedule.pre).chain(&p.schedule.layers).chain(std::iter::once(&p.schedule.post))
        .try_fold(0u128, |n, id| n.checked_add(work[*id as usize])).ok_or("scheduled replay cost overflow")
}
