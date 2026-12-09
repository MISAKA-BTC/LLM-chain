//! Allocation requests for the native registered-decoder and full-width input owner.
//! This is local capacity only. It neither authenticates a class nor creates work.
use crate::{
    Hash64,
    palw_native_resource_v1::{
        NativeCoverageV1, NativeDemandLeaseV1, NativeWireReaderV1, NativeWireScanV1,
        TirNativeRequestsV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1,
        standalone_tir_program_shape_v1,
    },
    palw_tir_class_v1::PalwTirLayoutV1,
};

/// Call before cloning/decoding the actual registered class or collecting O2 IDs.
/// Retain the lease until every class/input/scratch value has been dropped and
/// mark it materialized only after construction. Immutable stored input bytes
/// are already owned by the native state/body readers and are not copied here.
pub fn reserve_input_workspace(
    program: &[u8], layout: &[u8], job_tokens: u32,
) -> Result<Option<NativeDemandLeaseV1>, NativeCoverageV1> {
    let bad = |why: &str| NativeCoverageV1::unsupported::<super::Runtime>("GC2 input workspace", why);
    let shape = standalone_tir_program_shape_v1(program).map_err(|_| bad("actual registered program scan failed"))?;
    let mut reader = NativeWireReaderV1::new(layout, layout.len() as u64);
    let layout_shape = PalwTirLayoutV1::scan_native_wire_v1(&mut reader).map_err(|_| bad("actual registered layout scan failed"))?;
    if reader.remaining() != 0 { return Err(bad("trailing registered layout bytes")); }
    let mut q = TirNativeRequestsV1::new();
    q.add_v1(shape.program_requests_v1())?;
    q.add_v1(crate::palw_tir_step_v1::native_tir_step_space_additional_requests_v1(&shape)?)?;
    q.add_v1(crate::palw_tir_court_v1::native_tir_inventory_index_requests_v1(&shape)?)?;
    q.exact_v1::<u8>(program.len() as u64)?; // temporary PalwTirClass program clone
    q.add_v1(layout_shape.heap.checked_mul(2).ok_or_else(|| bad("layout clone request overflow"))?)?;
    // class_id/layout_digest serializes one layout at a time using a growing Borsh writer.
    q.vec_v1::<u8>((layout.len() as u64).max(1024))?;
    let total = u64::from(job_tokens).checked_add(u64::from(super::SEED_TOKENS))
        .ok_or_else(|| bad("input token count overflow"))?;
    q.exact_v1::<u32>(u64::from(job_tokens))?; // original O2 opening
    q.exact_v1::<u32>(total)?; // canonical seed64 + actual job
    // Existing prompt root implementation retains leaves, one level and its next
    // level simultaneously. The largest tree is the full numerical input.
    let tiles = crate::palw_prompt_ids_v1::prompt_ids_tile_count_v1(total)
        .ok_or_else(|| bad("input exceeds the existing prompt tree"))?;
    q.exact_v1::<Hash64>(tiles)?;
    q.exact_v1::<Hash64>(tiles)?;
    q.exact_v1::<Hash64>(tiles.div_ceil(2))?;
    q.exact_v1::<u8>(4 * u64::from(crate::palw_prompt_ids_v1::PALW_PROMPT_IDS_TILE_LEN))?;
    q.vec_v1::<Option<Hash64>>(64)?; // numerical Input merkle frontier
    // Fixed alphabet duplicate check and largest fixed GC2 commitment writer.
    q.add_v1(256u64.checked_mul(btree_node_envelope_bytes_v1::<u32, ()>() as u64)
        .ok_or_else(|| bad("alphabet request overflow"))?)?;
    q.vec_v1::<u8>((20 * 64 + 8 + 33).max(1024))?;
    reserve_native_pending_requests_v1(q.bytes_v1())
}
