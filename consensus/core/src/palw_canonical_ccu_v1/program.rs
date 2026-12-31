//! Checked TIR structure accounting. No legacy saturating cost is used.
use super::{CanonicalCostTableV1, CanonicalJobGeometryV1, CanonicalMeterPolicyV1, invalid, unsupported};
use crate::palw_tir_work_v1::{PalwTirWorkKindV1, palw_tir_work_kinds_v1};
use misaka_palw_tir::{DType, Dim, TensorType, TirProgramV1, prim::Prim, program::Ref};
use std::io;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Affine {
    constant: u128,
    history: u128,
}
impl Affine {
    fn fixed(n: u128) -> Self {
        Self { constant: n, history: 0 }
    }
    fn add(self, other: Self) -> io::Result<Self> {
        Ok(Self {
            constant: self.constant.checked_add(other.constant).ok_or_else(|| invalid("CCU addition overflow"))?,
            history: self.history.checked_add(other.history).ok_or_else(|| invalid("CCU history addition overflow"))?,
        })
    }
    fn times(self, n: u128) -> io::Result<Self> {
        Ok(Self {
            constant: self.constant.checked_mul(n).ok_or_else(|| invalid("CCU multiplication overflow"))?,
            history: self.history.checked_mul(n).ok_or_else(|| invalid("CCU history multiplication overflow"))?,
        })
    }
    fn product(self, other: Self) -> io::Result<Self> {
        if self.history != 0 && other.history != 0 {
            return Err(unsupported("non-affine history work requires a new checked meter"));
        }
        Ok(Self {
            constant: self.constant.checked_mul(other.constant).ok_or_else(|| invalid("CCU product overflow"))?,
            history: self
                .constant
                .checked_mul(other.history)
                .and_then(|a| self.history.checked_mul(other.constant).and_then(|b| a.checked_add(b)))
                .ok_or_else(|| invalid("CCU affine product overflow"))?,
        })
    }
    fn sum(self, window: Option<u32>, first: u32, end: u32) -> io::Result<u128> {
        if first > end {
            return Err(invalid("reversed canonical range"));
        }
        let count = u128::from(end - first);
        let sum_h = match window {
            None => count,
            Some(w) => {
                let prefix = |n: u32| -> io::Result<u128> {
                    let n = u128::from(n);
                    let w = u128::from(w);
                    if n <= w {
                        n.checked_mul(n.checked_add(1).ok_or_else(|| invalid("CCU range overflow"))?)
                            .map(|v| v / 2)
                            .ok_or_else(|| invalid("CCU triangular sum overflow"))
                    } else {
                        w.checked_mul(w + 1)
                            .map(|v| v / 2)
                            .and_then(|v| (n - w).checked_mul(w).and_then(|q| v.checked_add(q)))
                            .ok_or_else(|| invalid("CCU window sum overflow"))
                    }
                };
                prefix(end)?.checked_sub(prefix(first)?).ok_or_else(|| invalid("CCU window sum underflow"))?
            }
        };
        self.constant
            .checked_mul(count)
            .and_then(|v| self.history.checked_mul(sum_h).and_then(|q| v.checked_add(q)))
            .ok_or_else(|| invalid("CCU range aggregate overflow"))
    }
}
fn width(d: DType) -> u128 {
    match d {
        DType::I8 => 1,
        DType::I16 => 2,
        DType::I32 => 4,
        DType::I64 => 8,
        DType::I128 => 16,
        DType::Idx => 4,
    }
}
fn elements(t: &TensorType) -> io::Result<Affine> {
    t.shape.iter().try_fold(Affine::fixed(1), |n, d| {
        n.product(match d {
            Dim::Fixed(v) => Affine::fixed(u128::from(*v)),
            Dim::H => Affine { constant: 0, history: 1 },
        })
    })
}
fn ref_type(p: &TirProgramV1, b: usize, r: Ref) -> TensorType {
    let block = &p.blocks[b];
    match r {
        Ref::Node(n) => block.nodes[n as usize].out.clone(),
        Ref::CarryIn(n) => block.carry_in[n as usize].clone(),
        Ref::Param(n) => TensorType::fixed(p.params[n as usize].dtype, &p.params[n as usize].shape),
        Ref::Const(n) => TensorType::fixed(p.consts[n as usize].dtype, &p.consts[n as usize].shape),
        Ref::State(n) => TensorType::fixed(p.states[n as usize].dtype, &p.states[n as usize].shape),
        Ref::Input(_) => TensorType::scalar(DType::Idx),
    }
}

fn weight_source(p: &TirProgramV1, b: usize, n: usize, kind: PalwTirWorkKindV1) -> io::Result<(u128, Affine)> {
    if !matches!(kind, PalwTirWorkKindV1::DenseMatmul | PalwTirWorkKindV1::RoutedExpertMatmul) {
        return Ok((1, Affine::default()));
    }
    let block = &p.blocks[b];
    for input in &block.nodes[n].inputs {
        if let Some(param) = crate::palw_tir_work_v1::param_view(block, *input) {
            let w = width(p.params[param as usize].dtype);
            return Ok((w, elements(&ref_type(p, b, *input))?.times(w)?));
        }
        if let Some(gather) = crate::palw_tir_work_v1::routed_view(block, *input) {
            let t = &block.nodes[gather as usize].out;
            let w = width(t.dtype);
            return Ok((w, elements(t)?.times(w)?));
        }
    }
    Err(invalid("classified weight matmul has no canonical weight source"))
}
/// [dense, routed, norm, recurrence, attention, other, weight bytes, KV read, KV write].
fn node_work(p: &TirProgramV1, b: usize, n: usize, kind: PalwTirWorkKindV1, table: CanonicalCostTableV1) -> io::Result<[Affine; 9]> {
    let node = &p.blocks[b].nodes[n];
    let out = elements(&node.out)?;
    let input = |i: usize| ref_type(p, b, node.inputs[i]);
    let mut mac = Affine::default();
    let mut elem = Affine::default();
    let mut trans = Affine::default();
    let mut kv_read = Affine::default();
    let mut kv_write = Affine::default();
    match &node.prim {
        Prim::MatMul => {
            let a = input(0);
            let k = a.shape.last().ok_or_else(|| invalid("matmul without contraction axis"))?;
            mac = out.product(match k {
                Dim::Fixed(n) => Affine::fixed(u128::from(*n)),
                Dim::H => Affine { constant: 0, history: 1 },
            })?;
        }
        Prim::ReduceSum { .. } | Prim::ReduceMax { .. } => elem = elements(&input(0))?,
        Prim::IntExp | Prim::IntRsqrt | Prim::IntLn => trans = out,
        Prim::TopK { k, .. } => elem = elements(&input(0))?.times(u128::from(*k))?,
        Prim::HistAppend { .. } => {
            elem = out;
            kv_read = out.times(width(node.out.dtype))?;
            let t = input(0);
            kv_write = elements(&t)?.times(width(t.dtype))?;
        }
        Prim::Select => return Err(unsupported("dynamic Select lacks canonical active-branch accounting")),
        Prim::Reshape
        | Prim::Transpose { .. }
        | Prim::Slice { .. }
        | Prim::Concat { .. }
        | Prim::Broadcast
        | Prim::Iota { .. }
        | Prim::Gather { .. }
        | Prim::Cast
        | Prim::Add
        | Prim::Sub
        | Prim::Mul
        | Prim::Div { .. }
        | Prim::Clamp { .. }
        | Prim::Log2Floor
        | Prim::Compare { .. }
        | Prim::StateWrite { .. } => elem = out,
    }
    let (weight_width, weight_bytes) = weight_source(p, b, n, kind)?;
    let w = if table.weight_dtype_priced { weight_width } else { 1 };
    let scalar = mac
        .times(w)?
        .times(u128::from(table.matmul_mac))?
        .add(elem.times(u128::from(table.elementwise))?)?
        .add(trans.times(u128::from(table.transcendental))?)?;
    let index = match kind {
        PalwTirWorkKindV1::DenseMatmul => 0,
        PalwTirWorkKindV1::RoutedExpertMatmul => 1,
        PalwTirWorkKindV1::Normalization => 2,
        PalwTirWorkKindV1::Recurrence => 3,
        PalwTirWorkKindV1::Attention => 4,
        PalwTirWorkKindV1::Other => 5,
    };
    let mut result = [Affine::default(); 9];
    result[index] = scalar;
    result[6] = weight_bytes;
    result[7] = kv_read;
    result[8] = kv_write;
    Ok(result)
}
/// Commit-only padding is not a useful sink. Follow actual logits, carry and
/// live state dependencies, including the preceding position's state writer.
fn live_occurrences(p: &TirProgramV1, occ: &[(u8, Option<u16>)], limit: u32) -> io::Result<Vec<Vec<bool>>> {
    let count = occ
        .iter()
        .try_fold(0u64, |a, (b, _)| a.checked_add(p.blocks[*b as usize].nodes.len() as u64))
        .ok_or_else(|| invalid("CCU logical node count overflows"))?;
    if count > u64::from(limit) {
        return Err(unsupported("CCU logical graph exceeds adopted meter capacity"));
    }
    let mut live: Vec<Vec<bool>> = occ.iter().map(|(b, _)| vec![false; p.blocks[*b as usize].nodes.len()]).collect();
    let mut stack = vec![(occ.len() - 1, p.logits as usize)];
    while let Some((o, n)) = stack.pop() {
        if std::mem::replace(&mut live[o][n], true) {
            continue;
        }
        let b = &p.blocks[occ[o].0 as usize];
        let node = &b.nodes[n];
        for r in &node.inputs {
            match *r {
                Ref::Node(j) => stack.push((o, j as usize)),
                Ref::CarryIn(k) => {
                    let previous = o.checked_sub(1).ok_or_else(|| invalid("pre block has a carry input"))?;
                    let b = &p.blocks[occ[previous].0 as usize];
                    stack.push((
                        previous,
                        *b.carry_out.get(k as usize).ok_or_else(|| invalid("canonical carry dependency missing"))? as usize,
                    ));
                }
                Ref::State(state) => {
                    let declaration = &p.states[state as usize];
                    let writer_occ = if declaration.per_layer { o } else { 0 };
                    let writer = &p.blocks[occ[writer_occ].0 as usize];
                    let writer = writer
                        .nodes
                        .iter()
                        .position(|n| matches!(n.prim,Prim::StateWrite{state:s} if s==state))
                        .ok_or_else(|| unsupported("live state has no canonical update for CCU"))?;
                    stack.push((writer_occ, writer));
                }
                Ref::Param(_) | Ref::Const(_) | Ref::Input(_) => {}
            }
        }
    }
    Ok(live)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CanonicalWorkVectorV1 {
    /// dense, routed, attention prefill, attention decode, recurrence, norm, other.
    pub arithmetic: [u128; 7],
    pub weight_traffic_bytes: u128,
    pub kv_read_bytes: u128,
    pub kv_write_bytes: u128,
}
impl CanonicalWorkVectorV1 {
    pub fn ccu(&self) -> io::Result<u128> {
        self.arithmetic.into_iter().try_fold(0u128, |a, b| a.checked_add(b)).ok_or_else(|| invalid("CCU scalar overflows"))
    }
}
/// Derive once from the registered graph; per-Job sums are closed form.
pub struct CheckedTirMeterV1 {
    pub(super) program: crate::palw_native_resource_v1::NativeRetainedV1<TirProgramV1>,
    _workspace: Option<crate::palw_native_resource_v1::NativeDemandLeaseV1>,
    pub(super) policy: CanonicalMeterPolicyV1,
    pub(super) occurrences: Vec<(u8, Option<u16>)>,
    pub(super) live: Vec<Vec<bool>>,
    windows: Vec<Option<u32>>,
    costs: Vec<[Affine; 9]>,
}
/// Inventory beside the owner includes the actual unrolled occurrence graph,
/// liveness stack, classified blocks and retained affine output arrays.
fn meter_workspace(p: &TirProgramV1) -> Result<u64, crate::palw_native_resource_v1::NativeCoverageV1> {
    use crate::palw_native_resource_v1::{NativeCoverageV1, TirNativeRequestsV1};
    let mut q = TirNativeRequestsV1::new();
    q.add_v1(crate::palw_tir_work_v1::palw_tir_work_native_workspace_v1(p)?)?;
    let occurrences = (p.schedule.layers.len() as u64)
        .checked_add(2)
        .ok_or_else(|| NativeCoverageV1::overflow::<CheckedTirMeterV1>("CCU occurrences"))?;
    q.vec_v1::<(u8, Option<u16>)>(occurrences)?;
    q.vec_v1::<Vec<bool>>(occurrences)?;
    q.exact_v1::<Option<u32>>(occurrences)?;
    q.exact_v1::<[Affine; 9]>(occurrences)?;
    q.vec_v1::<Vec<PalwTirWorkKindV1>>(p.blocks.len() as u64)?;
    let mut logical_edges = 0u64;
    for b in std::iter::once(p.schedule.pre).chain(p.schedule.layers.iter().copied()).chain(std::iter::once(p.schedule.post)) {
        let block = &p.blocks[b as usize];
        q.exact_v1::<bool>(block.nodes.len() as u64)?;
        for n in &block.nodes {
            logical_edges = logical_edges
                .checked_add(n.inputs.len() as u64)
                .ok_or_else(|| NativeCoverageV1::overflow::<CheckedTirMeterV1>("CCU liveness edges"))?;
        }
    }
    q.vec_v1::<(usize, usize)>(
        logical_edges.checked_add(1).ok_or_else(|| NativeCoverageV1::overflow::<CheckedTirMeterV1>("CCU liveness root"))?,
    )?;
    Ok(q.bytes_v1())
}
impl CheckedTirMeterV1 {
    pub fn compile(bytes: &[u8], policy: CanonicalMeterPolicyV1) -> io::Result<Self> {
        policy.validate().map_err(invalid)?;
        if bytes.len() > policy.max_program_bytes as usize {
            return Err(unsupported("CCU program exceeds common byte capacity"));
        }
        use crate::palw_native_resource_v1::{NativeRetainedV1, reserve_native_pending_requests_v1, standalone_tir_program_shape_v1};
        let shape = standalone_tir_program_shape_v1(bytes)?;
        let program_owner = reserve_native_pending_requests_v1(shape.program_requests_v1()).map_err(io::Error::other)?;
        let parsed = TirProgramV1::decode_canonical(bytes).map_err(|_| invalid("CCU requires canonical validated TIR"))?;
        let program = NativeRetainedV1::from_owner_reserved_v1(parsed, program_owner);
        let workspace =
            reserve_native_pending_requests_v1(meter_workspace(&program).map_err(io::Error::other)?).map_err(io::Error::other)?;
        if program.prim_set_id != policy.primitive_set.as_bytes() {
            return Err(unsupported("CCU primitive set is not the adopted set"));
        }
        let info = misaka_palw_tir::validate::validate(&program).map_err(|_| invalid("CCU graph validation failed"))?;
        let occurrences = program.occurrences();
        let live = live_occurrences(&program, &occurrences, policy.max_logical_nodes)?;
        let kinds: Vec<_> = (0..program.blocks.len()).map(|b| palw_tir_work_kinds_v1(&program, b)).collect();
        let mut costs = Vec::with_capacity(occurrences.len());
        let mut windows = Vec::with_capacity(occurrences.len());
        for (o, (b, _)) in occurrences.iter().enumerate() {
            let b = *b as usize;
            let mut sum = [Affine::default(); 9];
            for (n, active) in live[o].iter().enumerate() {
                if !*active {
                    continue;
                }
                let work = node_work(&program, b, n, kinds[b][n], policy.table)?;
                for (out, value) in sum.iter_mut().zip(work) {
                    *out = out.add(value)?;
                }
            }
            costs.push(sum);
            windows.push(info.blocks[b].window);
        }
        if let Some(lease) = &workspace {
            lease.materialized_v1();
        }
        Ok(Self { program, _workspace: workspace, policy, occurrences, live, windows, costs })
    }
    pub fn work(&self, geometry: CanonicalJobGeometryV1) -> io::Result<CanonicalWorkVectorV1> {
        let end = geometry.positions()?;
        if end > self.policy.max_positions || end > self.program.history_bound {
            return Err(invalid("Job exceeds canonical context envelope"));
        }
        let mut out = CanonicalWorkVectorV1::default();
        for (o, cost) in self.costs.iter().enumerate() {
            let first = if o + 1 == self.costs.len() { geometry.input_tokens - 1 } else { 0 };
            let split = geometry.input_tokens.min(end);
            let mut add = |first: u32, end: u32, prefill: bool| -> io::Result<()> {
                if first >= end {
                    return Ok(());
                }
                let map = [0, 1, 5, 4, if prefill { 2 } else { 3 }, 6];
                for (i, to) in map.into_iter().enumerate() {
                    out.arithmetic[to] = out.arithmetic[to]
                        .checked_add(cost[i].sum(self.windows[o], first, end)?)
                        .ok_or_else(|| invalid("CCU component overflows"))?;
                }
                out.weight_traffic_bytes = out
                    .weight_traffic_bytes
                    .checked_add(cost[6].sum(self.windows[o], first, end)?)
                    .ok_or_else(|| invalid("weight traffic overflows"))?;
                out.kv_read_bytes = out
                    .kv_read_bytes
                    .checked_add(cost[7].sum(self.windows[o], first, end)?)
                    .ok_or_else(|| invalid("history read traffic overflows"))?;
                out.kv_write_bytes = out
                    .kv_write_bytes
                    .checked_add(cost[8].sum(self.windows[o], first, end)?)
                    .ok_or_else(|| invalid("history write traffic overflows"))?;
                Ok(())
            };
            add(first, split, true)?;
            add(first.max(split), end, false)?;
        }
        let ccu = out.ccu()?;
        if ccu == 0 || ccu > self.policy.max_ccu {
            return Err(invalid("Job CCU is zero or exceeds common cap"));
        }
        Ok(out)
    }
    pub fn policy(&self) -> &CanonicalMeterPolicyV1 {
        &self.policy
    }
    pub fn program(&self) -> &TirProgramV1 {
        &self.program
    }
    pub fn live_node(&self, occurrence: usize, node: usize) -> bool {
        self.live.get(occurrence).and_then(|v| v.get(node)).copied().unwrap_or(false)
    }
    pub fn history_at(&self, occurrence: usize, position: u32) -> Option<u32> {
        self.windows.get(occurrence).and_then(|w| position.checked_add(1).map(|n| w.map_or(1, |w| n.min(w))))
    }
    pub fn occurrences(&self) -> &[(u8, Option<u16>)] {
        &self.occurrences
    }
}

#[cfg(test)]
mod range_tests {
    use super::*;
    #[test]
    fn checked_window_sums_include_each_prefill_and_decode_position_once() {
        let cost = Affine { constant: 5, history: 3 };
        assert_eq!(cost.sum(Some(2), 0, 4).unwrap(), 41);
        assert_eq!(cost.sum(Some(2), 0, 3).unwrap(), 30);
        assert_eq!(cost.sum(Some(2), 3, 4).unwrap(), 11);
        assert!(cost.sum(Some(2), 4, 3).is_err());
        assert!(Affine { constant: u128::MAX, history: 1 }.sum(Some(2), 0, 1).is_err());
        let traffic = CanonicalWorkVectorV1 {
            arithmetic: [1, 2, 3, 4, 5, 6, 7],
            weight_traffic_bytes: u128::MAX,
            kv_read_bytes: u128::MAX,
            kv_write_bytes: u128::MAX,
        };
        assert_eq!(traffic.ccu().unwrap(), 28);
    }
}
