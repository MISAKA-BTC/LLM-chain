//! **The device executor: a whole program, one position at a time, every value on the device.**
//!
//! [`GpuExecutor`] is `misaka_palw_tir_exec::TirExecutor` with its storage on a GPU: the same
//! occurrences in schedule order, the same nodes in index order, the same refined plans
//! (`TirPlan::refine` with the actual ranges of the params it holds), the same views, and the same
//! rule for effects — `Fixed` states double-buffered and swapped, `Hist` rows appended, `pos`
//! advanced — only after the whole step succeeded (spec 04b §9.1). Params and consts are uploaded
//! once; a step submits its dispatches in one recording and reads back once: the status words and
//! the committed lanes together.
//!
//! **Per-node fallback.** A node the device does not run ([`Unsupported`] — an `i128` working type
//! or stored value, a `Fast128`/`Pn128` sum) runs on the CPU executor's kernel under the same plan:
//! the recording is submitted, the status words read (a failure of an EARLIER node is the step's
//! error, exactly as the CPU would have stopped there), the operands downloaded, the kernel run, and
//! its result uploaded (or kept on the host when it is an `i128` the device cannot hold). The
//! fallback is the CPU executor itself, so it cannot disagree with it; it only costs a round trip.
//!
//! **Failures** are reported as the CPU executor reports them: the first failing node in slot order,
//! and within it the first failing element (the status words of [`crate::kernels`]).

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

use misaka_palw_tir::program::StateKind;
use misaka_palw_tir::{DType, Prim, Ref, TirError, TirErrorKind, TirResult};
use misaka_palw_tir_exec::elem::{Buf, Elem, Slice};
use misaka_palw_tir_exec::kernels::{Opd, Scratch, elementwise, matmul, misc, reduce};
use misaka_palw_tir_exec::layout::{Layout, numel};
use misaka_palw_tir_exec::plan::{BlockPlan, NodePlan, TirPlan};
use misaka_palw_tir_exec::{NodeValue, StepSink, TirParams};

use crate::device::GpuDevice;
use crate::kernels::{DeviceFailure, Recorder, Unsupported};
use crate::tensor::{DevTensor, Form, unpack};
use crate::wgsl::EwOp;

/// Parameter and constant views borrow the authenticated plan or parameter storage.
#[derive(Clone, Debug)]
enum HostData<'a> {
    Borrowed(Slice<'a>),
    Owned(Arc<Buf>),
}

impl HostData<'_> {
    fn slice(&self) -> Slice<'_> {
        match self {
            Self::Borrowed(data) => *data,
            Self::Owned(buf) => buf.slice(),
        }
    }
}

/// A value during a step, with views sharing their original storage.
#[derive(Clone, Debug)]
enum Val<'a> {
    Dev(DevTensor),
    Host(HostData<'a>, Layout),
}

impl<'a> Val<'a> {
    fn layout(&self) -> Layout {
        match self {
            Val::Dev(t) => t.layout,
            Val::Host(_, l) => *l,
        }
    }
    fn with_layout(&self, l: Layout) -> Val<'a> {
        match self {
            Val::Dev(t) => Val::Dev(t.view(l)),
            Val::Host(b, _) => Val::Host(b.clone(), l),
        }
    }
}

enum HistoryStorage {
    Device(Arc<wgpu::Buffer>),
    Host(Arc<Buf>),
}

/// A `Hist` instance: rows `start .. start + rows` of `buf` are the visible prior
/// rows; this step's row sits just past them until the step succeeds.
struct History {
    storage: HistoryStorage,
    max_cap: usize,
    form: Form,
    dtype: DType,
    row: usize,
    row_shape: Vec<usize>,
    cap: usize,
    start: usize,
    rows: usize,
    window: u32,
    pending: bool,
}

/// What ran where, over the executor's life.
#[derive(Clone, Debug, Default)]
pub struct ExecStats {
    pub steps: u64,
    /// Node evaluations computed by a device kernel.
    pub device_nodes: u64,
    /// Node evaluations that were views (no kernel).
    pub views: u64,
    /// Node evaluations run by the CPU kernel, by reason.
    pub fallback: BTreeMap<String, u64>,
    pub dispatches: u64,
    /// Mid-step synchronisations (one per fallback node).
    pub syncs: u64,
    /// Host time recording dispatches (params, bind groups, outputs), in nanoseconds.
    pub record_ns: u64,
    /// Time from the step's submission to its status and lanes being read back.
    pub wait_ns: u64,
}

/// Runs one program over positions on a device, holding its run state there.
pub struct GpuExecutor<'a> {
    dev: &'a GpuDevice,
    plan: &'a TirPlan,
    occ_plans: Vec<BlockPlan>,
    dparams: BTreeMap<(u16, Option<u16>), Val<'a>>,
    consts: Vec<Option<Val<'a>>>,
    cell_scope: Option<Range<usize>>,
    pos: u32,
    fixed: Vec<Option<Val<'a>>>,
    fixed_next: Vec<Option<Val<'a>>>,
    written: Vec<bool>,
    hist: Vec<Option<History>>,
    logits: Buf,
    logits_shape: Vec<usize>,
    /// This step's token and position, as the host knows them (a gather by the token is a view).
    inputs_host: [u32; 2],
    pub stats: ExecStats,
}

/// A value the step will hand to the sink once it has succeeded.
struct Pending<'a> {
    slot: u32,
    block: u8,
    layer: Option<u16>,
    node: u16,
    commit: bool,
    dtype: DType,
    shape: Vec<usize>,
    source: Observation<'a>,
}

enum Observation<'a> {
    Staged(usize),
    Direct(Val<'a>),
}

fn missing(what: String) -> TirError {
    TirError::new(TirErrorKind::Missing, what)
}

impl<'a> GpuExecutor<'a> {
    /// An executor at position 0 with the initial state; every param instance the plan reads is
    /// uploaded (in its packed form) now.
    pub fn new(dev: &'a GpuDevice, plan: &'a TirPlan, params: &'a TirParams<'a>) -> TirResult<Self> {
        params.check_complete(plan)?;
        Self::build(dev, plan, params, None)
    }

    /// **An executor for the occurrences `occ` only** (RFC-0006, a cell's): the params those occurrences read are uploaded, and
    /// nothing else — a shard seat holds its own layers' weights. An instance an occurrence outside `occ` reads is never read
    /// by [`Self::step_cell`] over `occ`.
    pub fn new_cell(dev: &'a GpuDevice, plan: &'a TirPlan, params: &'a TirParams<'a>, occ: std::ops::Range<usize>) -> TirResult<Self> {
        Self::build(dev, plan, params, Some(occ))
    }

    fn build(
        dev: &'a GpuDevice,
        plan: &'a TirPlan,
        params: &'a TirParams<'a>,
        cell_scope: Option<Range<usize>>,
    ) -> TirResult<Self> {
        let touched = cell_scope.as_ref().map(|scope| plan.cell_state_instances(scope)).transpose()?;
        let mut cell_params = BTreeSet::new();
        let mut cell_consts = BTreeSet::new();
        if let Some(scope) = &cell_scope {
            for &(block, layer) in &plan.occurrences[scope.clone()] {
                for node in &plan.program.blocks[block as usize].nodes {
                    for input in &node.inputs {
                        match *input {
                            Ref::Param(j) => {
                                let l = if plan.program.params[j as usize].per_layer { layer } else { None };
                                cell_params.insert((j, l));
                            }
                            Ref::Const(j) => { cell_consts.insert(j as usize); }
                            _ => {}
                        }
                    }
                }
            }
        }
        let occ_plans = plan.refine(&|j, l| params.range(j, l));
        let max = dev.storage_binding_limit();
        let mut dparams = BTreeMap::new();
        for &(j, layer) in &plan.param_instances {
            if cell_scope.is_some() && !cell_params.contains(&(j, layer)) {
                continue;
            }
            let s = params.get(j, layer).ok_or_else(|| missing(format!("param {j} at {layer:?}")))?;
            let decl = &plan.program.params[j as usize];
            let shape: Vec<usize> = decl.shape.iter().map(|d| *d as usize).collect();
            let form = Form::param(decl.dtype).expect("params are never i128");
            let v = if form.bytes(s.len()) <= max && s.len() < u32::MAX as usize {
                Val::Dev(dev.upload(s, form, &shape))
            } else {
                Val::Host(HostData::Borrowed(s), Layout::contiguous(&shape))
            };
            dparams.insert((j, layer), v);
        }
        let consts = plan
            .consts
            .iter()
            .zip(&plan.program.consts)
            .enumerate()
            .map(|(i, (b, c))| {
                if cell_scope.is_some() && !cell_consts.contains(&i) { return None; }
                let shape: Vec<usize> = c.shape.iter().map(|d| *d as usize).collect();
                Some(match Form::computed(b.dtype()) {
                    Some(f) if f.bytes(b.len()) <= max => Val::Dev(dev.upload(b.slice(), f, &shape)),
                    _ => Val::Host(HostData::Borrowed(b.slice()), Layout::contiguous(&shape)),
                })
            })
            .collect();
        let n = plan.instances.len();
        let mut fixed = Vec::with_capacity(n);
        let mut hist = Vec::with_capacity(n);
        for (k, inst) in plan.instances.iter().enumerate() {
            if touched.as_ref().is_some_and(|set| !set.contains(&k)) {
                fixed.push(None);
                hist.push(None);
                continue;
            }
            let form = Form::computed(inst.dtype).expect("states are i8, i16 or i32");
            match inst.kind {
                StateKind::Fixed { .. } => {
                    let len = numel(&inst.shape);
                    let layout = Layout::contiguous(&inst.shape);
                    let value = if form.bytes(len) <= max {
                        Val::Dev(DevTensor { buf: dev.alloc(form, len), form, dtype: inst.dtype, layout })
                    } else {
                        Val::Host(HostData::Owned(Arc::new(Buf::zeros(inst.dtype, len))), layout)
                    };
                    fixed.push(Some(value));
                    hist.push(None);
                }
                StateKind::Hist { window } => {
                    fixed.push(None);
                    let row = numel(&inst.shape);
                    let device_rows = ((max / 16 * 4) / row as u64).min(u64::from(u32::MAX) / row as u64) as usize;
                    let active_rows = window.min(plan.program.history_bound) as usize;
                    let on_device = active_rows <= device_rows;
                    let max_cap = if on_device { device_rows } else { usize::MAX / row };
                    let cap = active_rows.min(8).max(1);
                    let storage = if on_device {
                        HistoryStorage::Device(dev.alloc(form, cap * row))
                    } else {
                        HistoryStorage::Host(Arc::new(Buf::zeros(inst.dtype, cap * row)))
                    };
                    hist.push(Some(History {
                        storage,
                        max_cap,
                        form,
                        dtype: inst.dtype,
                        row,
                        row_shape: inst.shape.clone(),
                        cap,
                        start: 0,
                        rows: 0,
                        window,
                        pending: false,
                    }));
                }
            }
        }
        Ok(GpuExecutor {
            dev,
            plan,
            occ_plans,
            cell_scope,
            dparams,
            consts,
            pos: 0,
            fixed_next: vec![None; n],
            fixed,
            written: vec![false; n],
            hist,
            logits: Buf::default(),
            logits_shape: Vec::new(),
            inputs_host: [0, 0],
            stats: ExecStats::default(),
        })
    }

    pub(crate) fn wide_logits_q24(&self) -> bool {
        self.plan.program.wide_logits_q24()
    }

    pub fn pos(&self) -> u32 {
        self.pos
    }

    /// The last successful step's logits.
    pub fn logits(&self) -> (&[usize], &Buf) {
        (&self.logits_shape, &self.logits)
    }

    /// One position: `token` at [`Self::pos`]. On success the state advances; on failure it is
    /// exactly as before. The sink receives the committed values (every node's, when it asks) in
    /// slot order once the step has succeeded.
    pub fn step(&mut self, token: u32, sink: &mut dyn StepSink) -> TirResult<()> {
        self.step_opt(token, sink, true)
    }

    /// Run a prefill body without the stateless post block, or a full decision
    /// position including logits. A successful body leaves no logits to consume.
    pub fn step_opt(&mut self, token: u32, sink: &mut dyn StepSink, run_post: bool) -> TirResult<()> {
        if self.cell_scope.is_some() {
            return Err(TirError::new(TirErrorKind::Operand, "a cell executor must use step_cell within its scope"));
        }
        let end = self.plan.occurrences.len() - usize::from(!run_post);
        self.step_range(token, 0..end, Vec::new(), sink)?;
        if !run_post {
            self.logits_shape.clear();
            self.logits = Buf::default();
        }
        Ok(())
    }

    /// **One position of a cell** (RFC-0006): occurrences `occ` of the position [`Self::pos`], from `carry_in` (the committed
    /// carry-out lanes of occurrence `occ.start − 1`, one vector per carry; empty when `occ` starts at `pre`). On success the state
    /// advances and the LAST occurrence's carry-out is returned (empty when `occ` ends at `post`: its logits are
    /// [`Self::logits`]); on failure the state is exactly as before. The reference is `TirExecutor::step_cell`.
    pub fn step_cell(
        &mut self,
        token: u32,
        occ: std::ops::Range<usize>,
        carry_in: &[Vec<i128>],
        sink: &mut dyn StepSink,
    ) -> TirResult<Vec<Vec<i128>>> {
        let n = self.plan.occurrences.len();
        if occ.start >= occ.end || occ.end > n || self.cell_scope.as_ref().is_some_and(|scope| occ.start < scope.start || occ.end > scope.end) {
            return Err(TirError::new(TirErrorKind::Operand, format!("a cell of occurrences {occ:?} of {n}")));
        }
        let mut initial: Vec<Val<'a>> = Vec::new();
        if occ.start > 0 {
            let (block, _) = self.plan.occurrences[occ.start];
            let want = &self.plan.program.blocks[block as usize].carry_in;
            if carry_in.len() != want.len() {
                return Err(TirError::new(
                    TirErrorKind::Operand,
                    format!("{} carry-ins for an occurrence that takes {}", carry_in.len(), want.len()),
                ));
            }
            for (t, lanes) in want.iter().zip(carry_in) {
                let shape: Vec<usize> = t.shape.iter().map(|d| d.at(1)).collect();
                if lanes.len() != numel(&shape) {
                    return Err(TirError::new(
                        TirErrorKind::Operand,
                        format!("a carry-in of {} lanes for a type of {}", lanes.len(), numel(&shape)),
                    ));
                }
                let buf = Buf::from_i128s(t.dtype, lanes);
                initial.push(match Form::computed(t.dtype) {
                    Some(f) if f.bytes(buf.len()) <= self.dev.storage_binding_limit() => Val::Dev(self.dev.upload(buf.slice(), f, &shape)),
                    _ => Val::Host(HostData::Owned(Arc::new(buf)), Layout::contiguous(&shape)),
                });
            }
        }
        let carry = self.step_range(token, occ.clone(), initial, sink)?;
        if occ.end == n {
            // The cell ends at `post`: nothing is carried on (its logits are `Self::logits`).
            return Ok(Vec::new());
        }
        Ok(carry
            .into_iter()
            .map(|v| match v {
                Val::Dev(t) => self.dev.download(&t).to_i128s(),
                Val::Host(b, l) => host_gather(b.slice(), &l).to_i128s(),
            })
            .collect())
    }

    /// The `Fixed` instance of `(state, layer)` after the last successful step, on the host.
    pub fn fixed_value(&self, state: u16, layer: Option<u16>) -> Option<Buf> {
        let k = self.plan.instance(state, layer)? as usize;
        self.fixed[k].as_ref().map(|v| match v {
            Val::Dev(t) => self.dev.download(t),
            Val::Host(b, layout) => host_gather(b.slice(), layout),
        })
    }

    /// Expose the selected fixed lanes in the little-endian i32 format of a cell opening.
    pub(crate) fn fixed_lane_bytes(&self, state: u16, layer: Option<u16>, first: usize, n: usize) -> Option<Vec<u8>> {
        let k = self.plan.instance(state, layer)? as usize;
        let fixed = self.fixed[k].as_ref()?;
        let end = first.checked_add(n)?;
        if end > fixed.layout().numel() { return None; }
        Some(match fixed {
            Val::Dev(t) => self.dev.read_rows(&t.buf, first as u64 * 4, n as u64 * 4, n as u64 * 4, 1),
            Val::Host(data, layout) => {
                let data = data.slice();
                (first..end).flat_map(|i| (data.get(layout.offset + i) as i32).to_le_bytes()).collect()
            }
        })
    }

    pub(crate) fn hist_lane_bytes(
        &self, state: u16, layer: Option<u16>, rows: usize, first: usize, n: usize,
    ) -> Option<Vec<u8>> {
        let k = self.plan.instance(state, layer)? as usize;
        let h = self.hist[k].as_ref()?;
        if rows > h.rows || first.checked_add(n)? > h.row { return None; }
        let start = (h.start + h.rows - rows) * h.row + first;
        Some(match &h.storage {
            HistoryStorage::Device(buf) => self.dev.read_rows(buf, start as u64 * 4, h.row as u64 * 4, n as u64 * 4, rows as u64),
            HistoryStorage::Host(buf) => {
                let data = buf.slice();
                let mut bytes = Vec::with_capacity(rows * n * 4);
                for r in 0..rows {
                    let at = start + r * h.row;
                    for lane in at..at + n { bytes.extend_from_slice(&(data.get(lane) as i32).to_le_bytes()); }
                }
                bytes
            }
        })
    }

    /// The newest `n` rows of the history instance of `(state, layer)` after the last successful step, oldest first, as `i32` lanes;
    /// `None` when fewer than `n` rows are held on the device (the window keeps `window − 1`).
    pub fn hist_tail_rows(&self, state: u16, layer: Option<u16>, n: usize) -> Option<Vec<Vec<i32>>> {
        let k = self.plan.instance(state, layer)? as usize;
        let h = self.hist[k].as_ref()?;
        let bytes = self.hist_lane_bytes(state, layer, n, 0, h.row)?;
        Some(bytes.chunks_exact(h.row * 4).map(|row| {
            row.chunks_exact(4).map(|lane| i32::from_le_bytes(lane.try_into().unwrap())).collect()
        }).collect())
    }

    fn step_range(&mut self, token: u32, occ: std::ops::Range<usize>, carry0: Vec<Val<'a>>, sink: &mut dyn StepSink) -> TirResult<Vec<Val<'a>>> {
        let p = &self.plan.program;
        let pos = self.pos;
        if pos >= p.history_bound {
            return Err(TirError::new(TirErrorKind::Position, format!("position {pos} ≥ history_bound {}", p.history_bound)));
        }
        if self.plan.reads_token && token >= p.token_bound {
            return Err(TirError::new(TirErrorKind::Operand, format!("token {token} ≥ token_bound {}", p.token_bound)));
        }
        // The plans are read while the run state is written: hold them apart for the step.
        sink.check_execution()?;
        let occ_plans = std::mem::take(&mut self.occ_plans);
        let r = self.step_inner(token, pos, sink, &occ_plans, occ, carry0);
        self.occ_plans = occ_plans;
        match r {
            Ok(carry) => {
                for k in 0..self.written.len() {
                    if std::mem::replace(&mut self.written[k], false) {
                        std::mem::swap(&mut self.fixed[k], &mut self.fixed_next[k]);
                    }
                }
                for h in self.hist.iter_mut().flatten() {
                    if std::mem::replace(&mut h.pending, false) {
                        let total = h.rows + 1;
                        let keep = total.min(h.window as usize - 1);
                        h.start += total - keep;
                        h.rows = keep;
                    }
                }
                self.pos += 1;
                self.stats.steps += 1;
                Ok(carry)
            }
            Err(e) => {
                self.written.iter_mut().for_each(|w| *w = false);
                self.hist.iter_mut().flatten().for_each(|h| h.pending = false);
                Err(e)
            }
        }
    }

    fn step_inner(
        &mut self,
        token: u32,
        pos: u32,
        sink: &mut dyn StepSink,
        occ_plans: &[BlockPlan],
        occ_range: std::ops::Range<usize>,
        carry0: Vec<Val<'a>>,
    ) -> TirResult<Vec<Val<'a>>> {
        let plan = self.plan;
        let dev = self.dev;
        let every = sink.every_node();
        let t_record = std::time::Instant::now();
        let first_slot = plan.slot_bases[occ_range.start];
        let end_slot = plan.slot_bases.get(occ_range.end).copied().unwrap_or_else(|| plan.slots_per_position());
        let mut rec = Recorder::new(dev, end_slot - first_slot);
        self.inputs_host = [token, pos];
        let inputs = dev.upload(misaka_palw_tir_exec::elem::Slice::Idx(&[token, pos]), Form::U32, &[2]);
        // The committed lanes of this step, staged on the device for one readback.
        let mut lanes_total = 0usize;
        if !every {
            for occ in occ_range.clone() {
                let bp = &occ_plans[occ];
                let h = bp.window.map(|w| (pos as usize + 1).min(w as usize)).unwrap_or(1);
                for node in &bp.nodes {
                    if node.commit && node.out.dtype.width() <= 4 {
                        lanes_total += node.out.shape.iter().map(|d| d.at(h)).product::<usize>();
                    }
                }
            }
        }
        let staging = (lanes_total > 0 && lanes_total <= u32::MAX as usize && Form::S32.bytes(lanes_total) <= dev.storage_binding_limit()).then(|| dev.alloc(Form::S32, lanes_total));
        let mut lanes_at = 0usize;
        let logits_slot = plan.slot_bases.last().unwrap() + u32::from(plan.program.logits);
        let mut pending: Vec<Pending> = Vec::new();
        let mut carry: Vec<Val<'a>> = carry0;
        let mut host_failure: Option<(u32, TirError)> = None;
        'occurrences: for (occ, &(block, layer)) in plan.occurrences.iter().enumerate().take(occ_range.end).skip(occ_range.start) {
            let bp = &occ_plans[occ];
            let h = bp.window.map(|w| (pos as usize + 1).min(w as usize)).unwrap_or(1);
            let base = plan.slot_bases[occ];
            let mut vals: Vec<Val<'a>> = Vec::with_capacity(bp.nodes.len());
            for (ni, node) in bp.nodes.iter().enumerate() {
                let slot = base + ni as u32;
                let out_shape: Vec<usize> = node.out.shape.iter().map(|d| d.at(h)).collect();
                let ins: Vec<Val<'a>> =
                    node.inputs.iter().map(|r| self.ref_val(*r, &vals, &carry, layer, &inputs)).collect::<TirResult<_>>()?;
                let status_slot = slot - first_slot;
                let v = match self.eval_node(&mut rec, node, &ins, &out_shape, status_slot, layer) {
                    Ok(v) => v,
                    Err(e) => {
                        host_failure = Some((slot, e));
                        break 'occurrences;
                    }
                };
                if node.commit || every {
                    let source = if node.commit
                        && node.out.dtype.width() <= 4
                        && let Some(buffer) = &staging
                        && let Val::Dev(t) = &v
                    {
                        let region = Layout::contiguous_at(&out_shape, lanes_at);
                        rec.ew(EwOp::Copy, &out_shape, (buffer, Form::S32, &region), &[(t, t.layout)], &[], &[], None, false, status_slot)
                            .map_err(|u| TirError::new(TirErrorKind::Shape, format!("staging a commit: {u:?}")))?;
                        let at = lanes_at;
                        lanes_at += numel(&out_shape);
                        Observation::Staged(at)
                    } else {
                        Observation::Direct(v.clone())
                    };
                    pending.push(Pending {
                        slot,
                        block,
                        layer,
                        node: ni as u16,
                        commit: node.commit,
                        dtype: node.out.dtype,
                        shape: out_shape.clone(),
                        source,
                    });
                }
                vals.push(v);
            }
            if occ + 1 < plan.occurrences.len() {
                carry = bp.carry_out.iter().map(|c| vals[*c as usize].clone()).collect();
            }
        }
        self.stats.dispatches += rec.dispatches as u64;
        self.stats.record_ns += t_record.elapsed().as_nanos() as u64;
        let t_wait = std::time::Instant::now();
        let status = rec.finish();
        // The first failure in slot order: a device node's, or the host's (a CPU fallback or a
        // scalar index found out of range before the device saw it).
        let device_first = status.iter().enumerate().find_map(|(s, w)| DeviceFailure::decode(*w).map(|f| (first_slot + s as u32, f)));
        match (device_first, host_failure) {
            (Some((s, f)), Some((hs, he))) => return Err(if s < hs { f.to_error("node") } else { he }),
            (Some((_, f)), None) => return Err(f.to_error("node")),
            (None, Some((_, he))) => return Err(he),
            (None, None) => {}
        }
        // One readback of every staged lane; the rest (host values, every-node mode) one by one.
        let bytes = if lanes_at > 0 {
            dev.read_bytes(staging.as_ref().expect("staged commit lanes"), 0, 4 * lanes_at as u64)
        } else {
            Vec::new()
        };
        self.stats.wait_ns += t_wait.elapsed().as_nanos() as u64;
        sink.check_execution()?;
        let mut logits = None;
        for pv in pending {
            sink.check_execution()?;
            let buf = match pv.source {
                Observation::Staged(at) => {
                    let words = bytes[4 * at..4 * (at + numel(&pv.shape))].chunks_exact(4)
                        .map(|word| i32::from_le_bytes(word.try_into().unwrap()));
                    match pv.dtype {
                        DType::I8 => Buf::I8(words.map(|x| x as i8).collect()),
                        DType::I16 => Buf::I16(words.map(|x| x as i16).collect()),
                        DType::I32 => Buf::I32(words.collect()),
                        DType::Idx => Buf::Idx(words.map(|x| x as u32).collect()),
                        _ => unreachable!("wide observations use native storage"),
                    }
                }
                Observation::Direct(Val::Dev(t)) => dev.download(&t),
                Observation::Direct(Val::Host(b, l)) => host_gather(b.slice(), &l),
            };
            sink.try_node(&NodeValue {
                slot: pv.slot,
                block: pv.block,
                layer: pv.layer,
                node: pv.node,
                commit: pv.commit,
                dtype: pv.dtype,
                shape: &pv.shape,
                data: buf.slice(),
            })?;
            if pv.slot == logits_slot {
                logits = Some((pv.shape, buf));
            }
        }
        sink.check_execution()?;
        if let Some((shape, values)) = logits {
            self.logits_shape = shape;
            self.logits = values;
        }
        Ok(carry)
    }

    /// The value a `Ref` names in the running occurrence.
    fn ref_val(&self, r: Ref, vals: &[Val<'a>], carry: &[Val<'a>], layer: Option<u16>, inputs: &DevTensor) -> TirResult<Val<'a>> {
        let p = &self.plan.program;
        Ok(match r {
            Ref::Node(j) => vals[j as usize].clone(),
            Ref::CarryIn(k) => carry.get(k as usize).cloned().ok_or_else(|| missing(format!("carry-in {k}")))?,
            Ref::Param(j) => {
                let l = if p.params[j as usize].per_layer { layer } else { None };
                self.dparams.get(&(j, l)).cloned().ok_or_else(|| missing(format!("param {j} at {l:?}")))?
            }
            Ref::Const(j) => self.consts[j as usize].clone().ok_or_else(|| missing(format!("const {j}")))?,
            Ref::State(j) => {
                let inst = self.plan.instance(j, layer).ok_or_else(|| missing(format!("state {j} at {layer:?}")))?;
                self.fixed[inst as usize].clone().ok_or_else(|| missing(format!("state {j}")))?
            }
            Ref::Input(k) => Val::Dev(inputs.view(Layout::contiguous_at(&[], k as usize))),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_node(
        &mut self,
        rec: &mut Recorder<'_>,
        node: &NodePlan,
        ins: &[Val<'a>],
        out_shape: &[usize],
        slot: u32,
        layer: Option<u16>,
    ) -> TirResult<Val<'a>> {
        // Views: no kernel, on whichever side the operand lives.
        match &node.prim {
            Prim::Reshape if ins[0].layout().is_contiguous() => {
                self.stats.views += 1;
                return Ok(ins[0].with_layout(ins[0].layout().reshaped(out_shape)));
            }
            Prim::Transpose { perm } => {
                self.stats.views += 1;
                return Ok(ins[0].with_layout(ins[0].layout().transposed(perm)));
            }
            Prim::Slice { axis, start } => {
                self.stats.views += 1;
                let a = *axis as usize;
                return Ok(ins[0].with_layout(ins[0].layout().sliced(a, *start as usize, out_shape[a])));
            }
            Prim::Broadcast => {
                self.stats.views += 1;
                return Ok(ins[0].with_layout(ins[0].layout().broadcast_to(out_shape)));
            }
            Prim::Gather { axis, batch_dims: 0 } if ins[1].layout().rank == 0 && self.host_scalar(&node.inputs[1]).is_some() => {
                // One row along the axis by an index the host knows (the token, a const): a view.
                let i = self.host_scalar(&node.inputs[1]).expect("checked");
                let a = *axis as usize;
                let l = ins[0].layout();
                if i < 0 || i >= l.shape[a] as i128 {
                    return Err(TirError::new(TirErrorKind::Index, format!("Gather: index {i} outside [0, {})", l.shape[a])));
                }
                let mut v = l;
                v.offset += i as usize * l.strides[a];
                self.stats.views += 1;
                return Ok(ins[0].with_layout(v.without_axis(a)));
            }
            Prim::Cast | Prim::Clamp { .. }
                if node.identity
                    && matches!(&ins[0], Val::Dev(t) if Some(t.form) == Form::computed(node.store) && t.dtype == node.store) =>
            {
                self.stats.views += 1;
                return Ok(ins[0].clone());
            }
            _ => {}
        }
        if let Prim::HistAppend { state } = node.prim {
            return self.hist_append(rec, state, layer, &ins[0], slot);
        }
        // The device, when every operand is there and the plan allows it.
        let dev_ins: Option<Vec<DevTensor>> = ins
            .iter()
            .map(|v| match v {
                Val::Dev(t) => Some(t.clone()),
                Val::Host(..) => None,
            })
            .collect();
        let tried: Result<Val<'a>, Unsupported> = match (&dev_ins, &node.prim) {
            (None, _) => Err(Unsupported::HostOperand),
            (Some(d), Prim::StateWrite { state }) => self.state_write(rec, node, *state, layer, &d[0], slot),
            (Some(d), _) => {
                let refs: Vec<&DevTensor> = d.iter().collect();
                rec.node(node, &refs, out_shape, slot).map(Val::Dev)
            }
        };
        match tried {
            Ok(v) => {
                self.stats.device_nodes += 1;
                Ok(v)
            }
            Err(u) => {
                *self.stats.fallback.entry(format!("{}: {u:?}", node.prim.name())).or_default() += 1;
                self.fallback(rec, node, ins, out_shape, slot, layer)
            }
        }
    }

    /// The value of a host-known scalar operand: the token, the position, or a scalar const.
    fn host_scalar(&self, r: &Ref) -> Option<i128> {
        match *r {
            Ref::Const(j) => {
                let b = &self.plan.consts[j as usize];
                (b.len() == 1).then(|| b.to_i128s()[0])
            }
            Ref::Input(k) => Some(self.inputs_host[k as usize & 1] as i128),
            _ => None,
        }
    }

    fn state_write(
        &mut self,
        rec: &mut Recorder<'_>,
        node: &NodePlan,
        state: u16,
        layer: Option<u16>,
        x: &DevTensor,
        slot: u32,
    ) -> Result<Val<'a>, Unsupported> {
        let inst = self.plan.instance(state, layer).ok_or(Unsupported::StatePrimitive)? as usize;
        let shape = self.plan.instances[inst].shape.clone();
        let dtype = self.plan.instances[inst].dtype;
        let form = Form::computed(dtype).ok_or(Unsupported::I128Store)?;
        if form.bytes(numel(&shape)) > self.dev.storage_binding_limit() {
            return Err(Unsupported::AdapterLimit);
        }
        let dst = match &self.fixed_next[inst] {
            Some(Val::Dev(t)) => t.clone(),
            Some(Val::Host(..)) => return Err(Unsupported::HostOperand),
            None => {
                let t = DevTensor { buf: self.dev.alloc(form, numel(&shape)), form, dtype, layout: Layout::contiguous(&shape) };
                self.fixed_next[inst] = Some(Val::Dev(t.clone()));
                t
            }
        };
        rec.state_write(node, &self.plan.program.states[state as usize], x, &dst, slot)?;
        self.written[inst] = true;
        Ok(Val::Dev(dst))
    }

    fn hist_append(
        &mut self,
        rec: &mut Recorder<'_>,
        state: u16,
        layer: Option<u16>,
        row: &Val<'a>,
        slot: u32,
    ) -> Result<Val<'a>, TirError> {
        let inst = self.plan.instance(state, layer).ok_or_else(|| missing("history instance".into()))? as usize;
        let pos = self.pos as usize;
        let dev = self.dev;
        let h = self.hist[inst].as_mut().ok_or_else(|| missing("history".into()))?;
        let want = pos.min(h.window as usize - 1);
        if h.rows != want || h.pending {
            return Err(TirError::new(TirErrorKind::Position, format!("history: {} prior rows, want {want}", h.rows)));
        }
        if h.start + h.rows + 1 > h.cap {
            let cap = (2 * (h.rows + 1)).min(h.max_cap);
            match &mut h.storage {
                HistoryStorage::Device(old) => {
                    let buf = dev.alloc(h.form, cap * h.row);
                    if h.rows > 0 {
                        rec.encoder().copy_buffer_to_buffer(old, (h.start * h.row) as u64 * 4, &buf, 0, (h.rows * h.row) as u64 * 4);
                    }
                    *old = buf;
                }
                HistoryStorage::Host(old) => {
                    let from = h.start * h.row;
                    misaka_palw_tir_exec::with_buf_mut!(Arc::make_mut(old), lanes => {
                        lanes.copy_within(from..from + h.rows * h.row, 0);
                        lanes.resize(cap * h.row, Default::default());
                    });
                }
            }
            h.cap = cap;
            h.start = 0;
        }
        let at = (h.start + h.rows) * h.row;
        let mut shape = vec![h.rows + 1];
        shape.extend_from_slice(&h.row_shape);
        let layout = Layout::contiguous_at(&shape, h.start * h.row);
        let value = match &mut h.storage {
            HistoryStorage::Device(buf) => {
                let uploaded;
                let row = match row {
                    Val::Dev(t) => t,
                    Val::Host(b, l) => {
                        let data = host_gather(b.slice(), l);
                        uploaded = dev.upload(data.slice(), h.form, &h.row_shape);
                        &uploaded
                    }
                };
                let region = Layout::contiguous_at(&h.row_shape, at);
                rec.ew(EwOp::Copy, &h.row_shape, (buf, h.form, &region), &[(row, row.layout)], &[], &[], None, false, slot)
                    .map_err(|u| TirError::new(TirErrorKind::Shape, format!("history row: {u:?}")))?;
                self.stats.device_nodes += 1;
                Val::Dev(DevTensor { buf: buf.clone(), form: h.form, dtype: h.dtype, layout })
            }
            HistoryStorage::Host(buf) => {
                let downloaded;
                let operand = match row {
                    Val::Dev(t) => {
                        rec.flush();
                        self.stats.syncs += 1;
                        downloaded = dev.download(t);
                        Opd { data: downloaded.slice(), layout: Layout::contiguous(t.shape()) }
                    }
                    Val::Host(b, l) => Opd { data: b.slice(), layout: *l },
                };
                misaka_palw_tir_exec::with_dtype!(h.dtype, T => {
                    let lanes = T::vec_of(Arc::make_mut(buf)).expect("allocated in history dtype");
                    let mut dst = at;
                    operand.layout.for_each_run(|start, n, stride| {
                        for i in 0..n {
                            lanes[dst] = T::from_i128(operand.data.get(start + i * stride));
                            dst += 1;
                        }
                    });
                });
                *self.stats.fallback.entry("HistAppend: host history".into()).or_default() += 1;
                Val::Host(HostData::Owned(buf.clone()), layout)
            }
        };
        h.pending = true;
        Ok(value)
    }

    /// Run `node` on the CPU executor's kernel: synchronise (an earlier device failure wins), bring
    /// the operands to the host, run, and send the result back when the device can hold it.
    fn fallback(
        &mut self,
        rec: &mut Recorder<'_>,
        node: &NodePlan,
        ins: &[Val<'a>],
        out_shape: &[usize],
        slot: u32,
        layer: Option<u16>,
    ) -> TirResult<Val<'a>> {
        let dev = self.dev;
        rec.flush();
        self.stats.syncs += 1;
        let status = unpack(&dev.read_bytes(&rec.status, 0, 4 * rec.slots as u64), Form::U32, rec.slots as usize);
        for (s, w) in status.iter().enumerate().take(slot as usize) {
            if let Some(f) = DeviceFailure::decode(*w as u32) {
                return Err(f.to_error(&format!("slot {s}")));
            }
        }
        let host: Vec<(HostData<'_>, Layout)> = ins.iter().map(|v| match v {
            Val::Dev(t) => (HostData::Owned(Arc::new(dev.download(t))), Layout::contiguous(t.shape())),
            Val::Host(b, layout) => (b.clone(), *layout),
        }).collect();
        let opds: Vec<_> = host.iter().map(|(buf, layout)| Opd { data: buf.slice(), layout: *layout }).collect();
        let mut out = Buf::default();
        let mut scratch = Scratch::default();
        let states = &self.plan.program.states;
        match &node.prim {
            Prim::Add | Prim::Sub | Prim::Mul | Prim::Div { .. } | Prim::Compare { .. } => {
                elementwise::binary(node, &opds[0], &opds[1], out_shape, &mut out, &mut scratch)?
            }
            Prim::Select => elementwise::select(node, &opds[0], &opds[1], &opds[2], out_shape, &mut out, &mut scratch)?,
            Prim::Cast
            | Prim::Clamp { .. }
            | Prim::Log2Floor
            | Prim::IntExp
            | Prim::IntRsqrt
            | Prim::IntLn
            | Prim::StateWrite { .. } => elementwise::unary(node, &opds[0], &mut out, &mut scratch, states)?,
            Prim::MatMul => matmul::matmul(node, &opds[0], &opds[1], out_shape, &mut out, &mut scratch)?,
            Prim::ReduceSum { .. } | Prim::ReduceMax { .. } => reduce::reduce(node, &opds[0], &mut out, &mut scratch)?,
            Prim::TopK { .. } => misc::topk(node, &opds[0], &mut out, &mut scratch)?,
            Prim::Gather { .. } => misc::gather(node, &opds[0], &opds[1], &mut out, &mut scratch)?,
            Prim::Concat { .. } => misc::concat(node, &opds, out_shape, &mut out)?,
            Prim::Iota { .. } => misc::iota(node, out_shape, &mut out)?,
            Prim::Reshape => misaka_palw_tir_exec::kernels::materialize(&opds[0], &mut out),
            other => return Err(TirError::new(TirErrorKind::Shape, format!("{} has no CPU fallback here", other.name()))),
        }
        let value = match Form::computed(out.dtype()) {
            Some(f) if f.bytes(out.len()) <= dev.storage_binding_limit() => Val::Dev(dev.upload(out.slice(), f, out_shape)),
            _ => Val::Host(HostData::Owned(Arc::new(out)), Layout::contiguous(out_shape)),
        };
        if let Prim::StateWrite { state } = node.prim {
            let inst = self.plan.instance(state, layer).ok_or_else(|| missing("state instance".into()))? as usize;
            self.fixed_next[inst] = Some(value.clone());
            self.written[inst] = true;
        }
        Ok(value)
    }
}

/// The elements a host layout names, row-major, as a contiguous buffer of its dtype.
fn host_gather(data: Slice<'_>, l: &Layout) -> Buf {
    let mut out = Buf::default();
    misaka_palw_tir_exec::kernels::materialize(&Opd { data, layout: *l }, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{Geo, map_params, qwen2_program};

    struct RejectObservation;
    impl StepSink for RejectObservation {
        fn node(&mut self, _: &NodeValue<'_>) {}
        fn try_node(&mut self, _: &NodeValue<'_>) -> TirResult<()> {
            Err(missing("cancelled".into()))
        }
    }

    #[test]
    fn oversized_embedding_and_its_row_share_the_bound_parameter() {
        let Ok(mut dev) = GpuDevice::new() else { return };
        dev.limits.max_buffer_size = 4096;
        let geo = Geo { layers: 1, d: 64, heads: 4, kv: 2, hd: 16, ff: 96, vocab: 384 };
        let (program, fills) = qwen2_program(&geo);
        let plan = TirPlan::compile(&program).unwrap();
        let params = TirParams::from_map(&plan, &map_params(&program, &fills, 17)).unwrap();
        let exec = GpuExecutor::new(&dev, &plan, &params).unwrap();
        let embedding = &exec.dparams[&(0, None)];
        let row = embedding.with_layout(embedding.layout().sliced(0, 37, 1).without_axis(0));
        let Some(Slice::I8(input)) = params.get(0, None) else { panic!("expected i8 embedding") };
        let Val::Host(HostData::Borrowed(Slice::I8(view)), layout) = row else { panic!("expected borrowed host view") };
        assert!(std::ptr::eq(view, input));
        assert_eq!(layout.offset, 37 * 64);
        assert_eq!(layout.shape(), &[64]);
    }

    #[test]
    fn host_fixed_state_preserves_clamping_rollback_and_lane_openings() {
        use misaka_palw_tir::{TensorType, builder::ProgramBuilder};
        use misaka_palw_tir_exec::{NoSink, TirExecutor};

        let Ok(mut dev) = GpuDevice::new() else { return };
        dev.limits.max_buffer_size = 4096;
        let mut p = ProgramBuilder::new(4, 1 << 18);
        let state = p.fixed_state("accumulator", DType::I16, &[2048], -3, 3, false);
        let delta = p.konst(DType::I16, &[2048], &vec![-2; 2048]);
        let mut pre = p.block("update", vec![]);
        let sum = pre.add(Ref::State(state), delta, DType::I32);
        let next = pre.state_write(state, sum);
        let pre = pre.finish(&[next]);
        let mut post = p.block("head", vec![TensorType::fixed(DType::I16, &[2048])]);
        let y = post.cast(Ref::CarryIn(0), DType::I32);
        let Ref::Node(logits) = post.commit(y) else { unreachable!() };
        let post = post.finish(&[]);
        let plan = TirPlan::compile(&p.finish(pre, vec![], post, logits)).unwrap();
        let params = TirParams::new(&plan);
        let mut cpu = TirExecutor::new(&plan, &params).unwrap();
        let mut gpu = GpuExecutor::new(&dev, &plan, &params).unwrap();
        assert!(matches!(&gpu.fixed[0], Some(Val::Host(..))));
        for expected in [-2i32, -3] {
            let before = gpu.fixed_value(state, None).unwrap();
            assert!(gpu.step(0, &mut RejectObservation).is_err());
            assert_eq!(gpu.fixed_value(state, None).unwrap(), before);
            gpu.step(0, &mut NoSink).unwrap();
            cpu.step(0, &mut NoSink).unwrap();
            assert_eq!(gpu.logits().1.to_i128s(), cpu.logits().1.to_i128s());
            assert_eq!(gpu.fixed_value(state, None).unwrap().to_i128s(), cpu.fixed_value(state, None).unwrap().to_i128s());
            assert_eq!(gpu.fixed_lane_bytes(state, None, 2046, 2).unwrap(), expected.to_le_bytes().repeat(2));
            assert!(gpu.fixed_lane_bytes(state, None, 2047, 2).is_none());
        }
    }


    #[test]
    fn sliding_history_opens_committed_rows_across_host_and_device_limits() {
        use misaka_palw_tir::{Dim, TensorType, builder::ProgramBuilder};
        use misaka_palw_tir_exec::{NoSink, TirExecutor};

        let Ok(mut dev) = GpuDevice::new() else { return };
        let mut p = ProgramBuilder::new(32, 1 << 18);
        let history = p.hist_state("keys", DType::I16, &[600], 3, false);
        let mut pre = p.block("window", vec![]);
        let token = pre.cast(Ref::Input(0), DType::I16);
        let row = pre.broadcast(token, &[Dim::Fixed(600)]);
        let window = pre.hist_append(history, row);
        let sum = pre.reduce_sum(window, 0, DType::I32);
        let pre = pre.finish(&[sum]);
        let mut post = p.block("head", vec![TensorType::fixed(DType::I32, &[1, 600])]);
        let y = post.reshape_fixed(Ref::CarryIn(0), &[600]);
        let Ref::Node(logits) = post.commit(y) else { unreachable!() };
        let post = post.finish(&[]);
        let plan = TirPlan::compile(&p.finish(pre, vec![], post, logits)).unwrap();
        let params = TirParams::new(&plan);
        for limit in [4096, 8192] {
            dev.limits.max_buffer_size = limit;
            let mut cpu = TirExecutor::new(&plan, &params).unwrap();
            let mut gpu = GpuExecutor::new(&dev, &plan, &params).unwrap();
            assert_eq!(matches!(&gpu.hist[0].as_ref().unwrap().storage, HistoryStorage::Host(_)), limit == 4096);
            for token in 1..12 {
                if token > 2 {
                    let before = gpu.hist_lane_bytes(history, None, 2, 599, 1).unwrap();
                    assert!(gpu.step(31, &mut RejectObservation).is_err());
                    assert_eq!(gpu.hist_lane_bytes(history, None, 2, 599, 1).unwrap(), before);
                }
                gpu.step(token, &mut NoSink).unwrap();
                cpu.step(token, &mut NoSink).unwrap();
                assert_eq!(gpu.logits().1.to_i128s(), cpu.logits().1.to_i128s());
                if token >= 2 {
                    let expected = [(token - 1).to_le_bytes(), token.to_le_bytes()].concat();
                    assert_eq!(gpu.hist_lane_bytes(history, None, 2, 599, 1).unwrap(), expected);
                    assert!(gpu.hist_lane_bytes(history, None, 3, 599, 1).is_none());
                }
            }
        }
    }

}
