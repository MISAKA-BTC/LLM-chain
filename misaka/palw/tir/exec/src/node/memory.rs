//! Local admission for retained jobs, executor work and full proof trees. The daemon
//! supplies its existing shared host ledger; standalone SDK tools may supply a probe.
//! Requested-storage envelopes are operational policy, not measured RSS/fee proofs.

mod process_budget;
pub use crate::shared_pool::{AdmissionCheck, HostPriority, SharedHostAdmission};
pub use process_budget::{ProcessMemoryBudget, ProcessMemoryUsage};

use std::sync::{Arc, OnceLock};

use kaspa_consensus_core::{
    Hash64,
    palw_tir_class_v1::PalwTirClassV1,
    palw_tir_step_v1::{PalwTirStepSpaceV1, PalwTirStepSpaceV2},
    palw_v2::PalwJobContextV2,
};
use misaka_palw_tir::program::StateKind;

use super::{evidence::TirRetainedJobV1, run::TirResumePointV1};
use crate::TirPlan;

pub type TirMemoryLeaseV1 = Box<dyn Send + Sync>;
pub type TirMemoryReserverV1 = Arc<dyn Fn(&'static str, Hash64, Hash64, u64) -> Result<TirMemoryLeaseV1, String> + Send + Sync>;
struct HostReserver {
    executor: TirMemoryReserverV1,
    // The daemon accounts for artifact placement in its own loader.
    standalone: Option<Arc<ProcessMemoryBudget>>,
}
static RESERVER: OnceLock<HostReserver> = OnceLock::new();

pub(super) fn standalone_weight_lease(bytes: u64) -> Result<Option<TirMemoryLeaseV1>, String> {
    RESERVER.get().and_then(|r| r.standalone.as_ref()).map(|pool| pool.reserve("tir-weight-placement", bytes)).transpose()
}

/// Charge the file-backed decoder KV payload when its worker installed a standalone host ledger.
pub fn standalone_decoder_kv_lease(bytes: u64) -> Result<TirMemoryLeaseV1, String> {
    let pool = RESERVER.get().and_then(|r| r.standalone.as_ref()).ok_or("decoder KV requires an installed host pool")?;
    pool.reserve("tir-decoder-kv", bytes)
}

/// Installed once by the daemon. The callback must reserve before returning and its
/// owned guard must release on Drop. No consensus flag, object or price is changed.
pub fn set_tir_memory_reserver_v1(reserver: TirMemoryReserverV1) -> bool {
    RESERVER.set(HostReserver { executor: reserver, standalone: None }).is_ok()
}
pub(crate) fn memory_reserver_v1() -> Option<TirMemoryReserverV1> {
    RESERVER.get().map(|r| r.executor.clone())
}
pub(crate) fn reserver_id_v1(reserver: &Option<TirMemoryReserverV1>) -> usize {
    reserver.as_ref().map_or(0, |r| Arc::as_ptr(r) as *const () as usize)
}
pub(crate) fn reserve_v1(
    reserver: &Option<TirMemoryReserverV1>,
    role: &'static str,
    class: Hash64,
    ctx: &PalwJobContextV2,
    bytes: u64,
) -> Result<Option<TirMemoryLeaseV1>, String> {
    reserver.as_ref().map(|r| r(role, class, ctx.context_hash(), bytes)).transpose()
}
fn bytes(n: u128) -> Result<u64, String> {
    u64::try_from(n).map_err(|_| "the TIR requested storage exceeds u64".into())
}
fn add(a: u128, b: u128) -> Result<u128, String> {
    a.checked_add(b).ok_or_else(|| "the TIR requested storage overflows".into())
}
fn mul(a: u128, b: u128) -> Result<u128, String> {
    a.checked_mul(b).ok_or_else(|| "the TIR requested storage overflows".into())
}
fn triangle(n: u128) -> Result<u128, String> {
    Ok(mul(n, add(n, 1)?)? / 2)
}

/// Sum min(k * checkpoint_interval, limit), k in 1..=count, without walking context.
fn checkpoint_rows(count: u128, interval: u128, limit: u128) -> Result<u128, String> {
    let rising = count.min(limit / interval);
    add(mul(interval, triangle(rising)?)?, mul(count - rising, limit)?)
}

/// Native full tree leaf entries + all levels + per-level Vec headers, with no N-leaf
/// temporary allocation. Includes an extra hash vector for dense construction.
pub fn tir_full_tree_storage_need_v1(count: u64) -> Result<u64, String> {
    let mut width = u128::from(count);
    let (mut nodes, mut levels) = (width, 0u128); // tree's independent leaves vector
    while width > 0 {
        nodes = add(nodes, width)?;
        levels += 1;
        if width == 1 {
            break;
        }
        width = width.div_ceil(2);
    }
    bytes(add(
        add(
            mul(nodes, std::mem::size_of::<Option<Hash64>>() as u128)?,
            mul(u128::from(count), std::mem::size_of::<Hash64>() as u128)?,
        )?,
        add(mul(levels, 2 * std::mem::size_of::<Vec<Option<Hash64>>>() as u128)?, 16 << 10)?,
    )?)
}

/// Persistent fold hashes and root-fold scratch, including vector growth. This
/// reservation stays with the Arc that owns the hashes after executor work ends.
pub fn tir_fold_hash_storage_need_v1(count: u64) -> Result<u64, String> {
    bytes(add(mul(u128::from(count), 4 * std::mem::size_of::<Hash64>() as u128)?, 16 << 10)?)
}

/// Persistent inventory levels and their construction. Resident streaming keeps two
/// <=32-MiB chunks plus leaf-coordinate/hash vectors; tiny tensor rows can have many
/// leaves per chunk, so their closed-form count must be charged too. No weights are read.
pub fn tir_inventory_tree_storage_need_v1(program: &misaka_palw_tir::TirProgramV1, resident: bool) -> Result<u64, String> {
    // Guard the legacy inventory arithmetic before asking for its leaf count.
    for d in &program.params {
        let tensor = d.shape.iter().try_fold(d.dtype.width() as u128, |n, dim| mul(n, u128::from(*dim)))?;
        if tensor > u128::from(u32::MAX) {
            return Err("an inventory tensor exceeds its u32 byte coordinates".into());
        }
    }
    let count = kaspa_consensus_core::palw_tir_artifact_v1::palw_tir_inventory_leaf_count_v1(program).map_err(|e| e.to_string())?;
    if count == 0 {
        return Err("an empty inventory has no tree".into());
    }
    let mut need = add(mul(u128::from(count), 4 * std::mem::size_of::<Hash64>() as u128)?, 16 << 20)?;
    need = add(need, mul(program.encode().len() as u128, 64)?)?;
    if resident {
        const CHUNK: u128 = 32 << 20;
        let piece = kaspa_consensus_core::palw_tir_artifact_v1::PALW_TIR_ROW_PIECE_BYTES_V1 as u128;
        let (mut largest_chunk, mut most_leaves) = (0, 0);
        for d in &program.params {
            let tensor = d.shape.iter().try_fold(d.dtype.width() as u128, |n, dim| mul(n, u128::from(*dim)))?;
            let row = if d.shape.len() < 2 {
                tensor
            } else {
                d.shape[1..].iter().try_fold(d.dtype.width() as u128, |n, dim| mul(n, u128::from(*dim)))?
            };
            if row == 0 || tensor == 0 {
                continue;
            }
            let chunk = if row <= CHUNK { (CHUNK / row * row).min(tensor) } else { CHUNK.min(tensor) };
            let leaves = if row <= CHUNK { mul(chunk / row, row.div_ceil(piece))? } else { chunk.div_ceil(piece) };
            largest_chunk = largest_chunk.max(chunk);
            most_leaves = most_leaves.max(leaves);
        }
        need = add(need, add(mul(largest_chunk, 2)?, mul(most_leaves, 2 * (16 + 64))?)?)?;
    }
    bytes(need)
}

pub(crate) struct TirFoldHashesLeaseV1 {
    pub(crate) hashes: Vec<Hash64>,
    pub(crate) admission_id: usize,
    pub(crate) _lease: Option<TirMemoryLeaseV1>,
    pub(crate) _reserver: Option<TirMemoryReserverV1>,
}
impl std::ops::Deref for TirFoldHashesLeaseV1 {
    type Target = Vec<Hash64>;
    fn deref(&self) -> &Self::Target {
        &self.hashes
    }
}

/// Retained hashes/trace/prompt and checkpoint copies. Accounts native vector headers,
/// possible vector capacity growth, global/per-layer Fixed and Hist, and token prefixes.
/// No position/leaf enumeration and no parameter acquisition is performed here.
pub fn tir_retained_storage_need_v1(
    space: &PalwTirStepSpaceV1,
    class: &PalwTirClassV1,
    ctx: &PalwJobContextV2,
    cap: u64,
) -> Result<u64, String> {
    let job = space.job_shape(ctx).map_err(|e| e.to_string())?;
    let count = u128::from(space.leaf_count_capped(ctx, cap).map_err(|e| e.to_string())?);
    let interval = u128::from(space.layout.checkpoint_interval);
    let checkpoints = u128::from(job.positions) / interval;
    let mut points = mul(checkpoints, 2 * std::mem::size_of::<TirResumePointV1>() as u128)?;
    for fixed in space.fixed_instances() {
        points = add(points, mul(checkpoints, add(mul(u128::from(fixed.elements), 16)?, 24)?)?)?;
    }
    for hist in space.hist_instances() {
        let StateKind::Hist { window } = space.program.states[hist.state as usize].kind else {
            return Err("a non-Hist instance".into());
        };
        // max(window suffix, tile tail) <= sum of their lengths; deliberately conservative.
        let rows = add(
            checkpoint_rows(checkpoints, interval, u128::from(window))?,
            checkpoint_rows(checkpoints, interval, u128::from(space.layout.h_tile))?,
        )?;
        points = add(points, add(mul(rows, add(mul(u128::from(hist.elements), 4)?, 24)?)?, mul(checkpoints, 24)?)?)?;
    }
    let prefix = u128::from(job.prefill - 1);
    let first = (prefix / interval).min(checkpoints);
    let token_prefixes = mul(interval, triangle(checkpoints)? - triangle(first)?)?
        .checked_sub(mul(checkpoints - first, prefix)?)
        .ok_or("the checkpoint token count runs backwards")?;
    points = add(points, mul(token_prefixes, 4)?)?;
    let post = space.program.schedule.post as usize;
    let logits = space.program.blocks[post].nodes[space.program.logits as usize].out.elements_at(1) as u128;
    let decode = u128::from(ctx.exact_decode_tokens);
    let trace = mul(decode, add(mul(logits, 12)?, 24 + 4)?)?;
    let data = add(add(mul(count, 256)?, mul(points, 2)?)?, add(trace, mul(u128::from(job.prefill), 4)?)?)?;
    bytes(add(data, add(mul(class.program.len() as u128, 64)?, 16 << 20)?)?)
}

/// A conservative reservation for full executor working buffers and checkpoint
/// export/conversion scratch. Weights already held by the artifact are not counted;
/// the largest parameter's transient materialization is counted. This unmeasured
/// envelope is separate from retained data and full-tree reservations.
pub fn tir_executor_storage_need_v1(space: &PalwTirStepSpaceV1, plan: &TirPlan, ctx: &PalwJobContextV2) -> Result<u64, String> {
    let job = space.job_shape(ctx).map_err(|e| e.to_string())?;
    executor_storage_need(plan, job.positions, space.layout.h_tile, None, None)
}

/// The same conservative working-buffer envelope for the explicit wide Q24
/// geometry. Uses the original borrowed plan, without converting a wide space
/// to V1 or cloning/re-executing its program. Wide retained rows/hash vectors
/// and trace/root construction require separate reservation by the run owner.
/// This quote supplies no native admission or computation-credit authority.
pub fn tir_executor_storage_need_wide_q24_v2(
    space: &PalwTirStepSpaceV2,
    plan: &TirPlan,
    ctx: &PalwJobContextV2,
) -> Result<u64, String> {
    if space.program() != &plan.program {
        return Err("the wide step geometry and executor plan name different programs".into());
    }
    let job = space.job_shape(ctx).map_err(|e| e.to_string())?;
    executor_storage_need(plan, job.positions, space.layout().h_tile, None, None)
}

/// Working-buffer envelope for a QF1 run starting from empty file-backed history.
pub fn qf1_spilled_executor_storage_need(space: &PalwTirStepSpaceV1, plan: &TirPlan, ctx: &PalwJobContextV2) -> Result<u64, String> {
    let job = space.job_shape(ctx).map_err(|e| e.to_string())?;
    let kv = super::qf1::kv_spill_capacity(plan, job.positions).map_err(|e| e.to_string())?;
    executor_storage_need(plan, job.positions, space.layout.h_tile, Some(kv.host_payload_bytes), None)
}

/// Empty-history QF1 execution with both file-backed KV and strictly row-served weights.
/// Placement comes from the same validated artifact used to compile the plan.
pub fn qf1_streamed_executor_storage_need(
    space: &PalwTirStepSpaceV1,
    plan: &TirPlan,
    ctx: &PalwJobContextV2,
    placement: &crate::tiers::TirResidencyArithmeticV1,
) -> Result<u64, String> {
    let job = space.job_shape(ctx).map_err(|e| e.to_string())?;
    let kv = super::qf1::kv_spill_capacity(plan, job.positions).map_err(|e| e.to_string())?;
    executor_storage_need(
        plan,
        job.positions,
        space.layout.h_tile,
        Some(kv.host_payload_bytes),
        Some(streamed_operand_bound(placement)),
    )
}

/// Row-served weights with the ordinary in-memory history and window materializations.
pub fn qf1_resident_kv_streamed_executor_storage_need(
    space: &PalwTirStepSpaceV1,
    plan: &TirPlan,
    ctx: &PalwJobContextV2,
    placement: &crate::tiers::TirResidencyArithmeticV1,
) -> Result<u64, String> {
    let job = space.job_shape(ctx).map_err(|e| e.to_string())?;
    executor_storage_need(plan, job.positions, space.layout.h_tile, None, Some(streamed_operand_bound(placement)))
}

fn streamed_operand_bound(placement: &crate::tiers::TirResidencyArithmeticV1) -> u64 {
    // Gather results are counted as node outputs. Projections share one tile.
    placement.pinned_bytes.max(placement.projection_tile_bytes)
}

/// A single append in the spilled occurrence returns a contiguous view. Follow
/// only unobserved views whose sole consumer ultimately reads that window with
/// the generic strided MatMul. Branches, materializations and fusions retain
/// the full workspace allowance.
fn borrowed_kv_nodes(plan: &TirPlan, block: usize) -> Vec<bool> {
    use misaka_palw_tir::{Prim, Ref};
    let bp = &plan.blocks[block];
    let n = bp.nodes.len();
    let mut users = vec![(0usize, 0usize); n];
    for (consumer, node) in bp.nodes.iter().enumerate() {
        for input in &node.inputs {
            if let Ref::Node(i) = *input {
                users[i as usize].0 += 1;
                users[i as usize].1 = consumer;
            }
        }
    }
    for &i in &bp.carry_out {
        users[i as usize].0 += 1;
    }
    if block == usize::from(plan.program.schedule.post) {
        users[plan.program.logits as usize].0 += 1;
    }
    let mut fused = vec![false; n];
    for region in &plan.fused_regions()[block] {
        for &i in &region.nodes {
            fused[i as usize] = true;
        }
    }
    let mut borrowed = vec![false; n];
    for (start, node) in bp.nodes.iter().enumerate() {
        if !matches!(node.prim, Prim::HistAppend { .. }) {
            continue;
        }
        let mut path = Vec::new();
        let mut current = start;
        let mut contiguous = true;
        while users[current].0 == 1 && !bp.nodes[current].commit && !fused[current] {
            path.push(current);
            let next = users[current].1;
            if next <= current || fused[next] {
                break;
            }
            match bp.nodes[next].prim {
                Prim::Reshape if contiguous => (),
                Prim::Transpose { .. } => contiguous = false,
                Prim::MatMul => {
                    for i in path {
                        borrowed[i] = true;
                    }
                    break;
                }
                _ => break,
            }
            current = next;
        }
    }
    borrowed
}

fn executor_storage_need(
    plan: &TirPlan,
    positions: u32,
    h_tile: u32,
    spilled_kv_bytes: Option<u64>,
    streamed_operand: Option<u64>,
) -> Result<u64, String> {
    let mut values = 0u128;
    for (bi, block) in plan.blocks.iter().enumerate() {
        let h = u64::from(block.window.unwrap_or(1).min(positions));
        let borrowed = spilled_kv_bytes.is_some().then(|| borrowed_kv_nodes(plan, bi));
        for (i, node) in block.nodes.iter().enumerate() {
            if borrowed.as_ref().is_some_and(|slots| slots[i]) {
                continue;
            }
            values = add(values, mul(u128::from(node.out.elements_at(h)), 16)?)?;
        }
        for carry in &block.carry_in {
            values = add(values, mul(u128::from(carry.elements_at(1)), 32)?)?;
        }
    }
    for instance in &plan.instances {
        let elements = instance.shape.iter().try_fold(1u128, |n, d| mul(n, *d as u128))?;
        let rows = match instance.kind {
            StateKind::Fixed { .. } => 2,
            StateKind::Hist { .. } if spilled_kv_bytes.is_some() => continue,
            StateKind::Hist { window } => {
                u128::from(window.min(positions)).checked_add(u128::from(h_tile)).ok_or("state rows overflow")?
            }
        };
        values = add(values, mul(mul(elements, rows)?, 16)?)?;
    }
    let largest_param = plan.program.params.iter().try_fold(0u128, |largest, p| {
        let elements = p.shape.iter().try_fold(1u128, |n, d| mul(n, u128::from(*d)))?;
        Ok::<_, String>(largest.max(mul(elements, p.dtype.width() as u128)?))
    })?;
    values = add(values, streamed_operand.map_or(largest_param, |bound| largest_param.min(u128::from(bound))))?;
    // Counting the same canonical Borsh bytes preserves the legacy numerical
    // envelope while avoiding an encoded-program allocation before admission.
    let program_bytes = borsh::object_length(&plan.program).map_err(|error| format!("TIR executor metadata length: {error}"))?;
    let metadata = mul(mul(program_bytes as u128, 64)?, plan.occurrences.len().max(1) as u128)?;
    let work = add(add(mul(values, 32)?, metadata)?, (16 << 20) + u128::from(spilled_kv_bytes.unwrap_or(0)))?;
    #[cfg(all(feature = "metal", target_os = "macos"))]
    let work = if crate::fused::metal::metal_enabled() {
        // Parameter ranges can refine a MatMul to Fast64 when the executor binds.
        let gqa_enabled = crate::fused::metal::metal_scores_enabled();
        let tiled_kernel = plan.blocks.iter().flat_map(|block| &block.nodes).any(|n| {
            use misaka_palw_tir::{DType, Prim};
            if gqa_enabled && n.prim == Prim::IntExp {
                return true;
            }
            let [lhs, rhs] = n.in_types.as_slice() else { return false };
            n.prim == Prim::MatMul
                && rhs.dtype == DType::I16
                && (lhs.dtype == DType::I8 || (gqa_enabled && matches!(lhs.dtype, DType::I16 | DType::I32)))
        });
        let cap = crate::fused::metal::metal_buffer_stats().budget_bytes;
        let matmul_bytes = (crate::fused::metal::MATMUL_TILE_BYTES + 3 * (16 << 10)) as u64;
        // All commands share one synchronous dispatch slot. Include the unified
        // heap once in the host lease; fused row and GDN buffers can fill it.
        let shared = if cap > 0 && (tiled_kernel || plan.fused_regions().iter().any(|b| !b.is_empty())) {
            cap
        } else if tiled_kernel {
            matmul_bytes
        } else {
            0
        };
        add(work, u128::from(shared))?
    } else {
        work
    };
    bytes(work)
}

/// Retained data and its host reservation share ONE Arc owner. Memo eviction releases
/// neither while another request still owns this object; last Arc drop releases both.
/// The wrapper intentionally has no Clone that would copy payload without a new lease.
pub struct TirRetainedJobLeaseV1 {
    inner: TirRetainedJobV1,
    pub(crate) admission_id: usize,
    pub(crate) _lease: Option<TirMemoryLeaseV1>,
    // Keep provider identity alive so a scoped callback address cannot be reused
    // while an old memo still carries admission under that identity.
    _reserver: Option<TirMemoryReserverV1>,
    pub reserved_bytes: u64,
}
impl TirRetainedJobLeaseV1 {
    pub(crate) fn new(
        inner: TirRetainedJobV1,
        reserver: Option<TirMemoryReserverV1>,
        lease: Option<TirMemoryLeaseV1>,
        reserved_bytes: u64,
    ) -> Self {
        Self { inner, admission_id: reserver_id_v1(&reserver), _lease: lease, _reserver: reserver, reserved_bytes }
    }
}
impl std::ops::Deref for TirRetainedJobLeaseV1 {
    type Target = TirRetainedJobV1;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}
impl std::fmt::Debug for TirRetainedJobLeaseV1 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TirRetainedJobLeaseV1")
            .field("binding", &self.inner.binding)
            .field("reserved_bytes", &self.reserved_bytes)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checkpoint_storage_sums_match_walk_and_refuse_overflow() {
        for c in [1, 2, 7, 4096] {
            for count in 0..64 {
                for limit in [0, 1, 3, 8, 1024] {
                    assert_eq!(checkpoint_rows(count, c, limit).unwrap(), (1..=count).map(|k| (k * c).min(limit)).sum::<u128>());
                }
            }
        }
        assert!(checkpoint_rows(u128::MAX, 1, u128::MAX).is_err());
        assert!(tir_full_tree_storage_need_v1(u64::MAX).is_err());
    }
}
