//! Private, per-attempt KV scratch. An occurrence borrows its complete windows;
//! only the successful position advances the executor's logical history lengths.
use super::{StepSink, TirExecutor};
use crate::{Buf, TirPlan, layout::numel, with_buf_mut};
use misaka_palw_tir::{Prim, TirError, TirErrorKind, TirResult, program::StateKind};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};

fn error(msg: impl ToString) -> TirError {
    TirError::new(TirErrorKind::Operand, format!("QF1 KV spill: {}", msg.to_string()))
}

struct Extent {
    offset: u64,
    row_bytes: usize,
    digests: Vec<[u8; 32]>,
}

#[derive(Clone, Copy, Debug)]
pub struct KvSpillUsage {
    pub capacity: KvSpillCapacity,
    /// Filesystem blocks charged at reservation.
    pub allocated_file_bytes: Option<u64>,
    pub read_bytes: u64,
    pub written_bytes: u64,
    pub verified_rows: u64,
}

pub(crate) struct KvSpill {
    pub(crate) usage: KvSpillUsage,
    file: File,
    by_occurrence: Vec<Vec<usize>>,
    extents: Vec<Extent>,
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    blake2b_simd::Params::new().hash_length(32).hash(bytes).as_bytes().try_into().expect("32-byte digest")
}

// Only the private temporary file uses native endian. Buf consists exclusively
// of initialized integer elements for which all bit patterns are valid.
fn bytes_mut(buf: &mut Buf) -> &mut [u8] {
    with_buf_mut!(buf, v => unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr().cast(), std::mem::size_of_val(v.as_slice())) })
}

#[derive(Clone, Copy, Debug)]
pub struct KvSpillCapacity {
    pub host_payload_bytes: u64,
    pub disk_bytes: u64,
    pub largest_occurrence_bytes: u64,
    pub checksum_bytes: u64,
}

impl KvSpillCapacity {
    pub(crate) fn check_budget(&self, host_budget: u64, disk_budget: u64) -> TirResult<()> {
        let host = self.host_payload_bytes;
        let disk = self.disk_bytes;
        if disk > disk_budget || host > host_budget {
            return Err(error(format!(
                "requires {host} KV host payload bytes and {disk} disk bytes, budgets {host_budget} and {disk_budget}"
            )));
        }
        Ok(())
    }
}

struct Placement {
    extents: Vec<Extent>,
    by_occurrence: Vec<Vec<usize>>,
    capacity: KvSpillCapacity,
}

pub fn kv_spill_capacity(plan: &TirPlan, positions: u32) -> TirResult<KvSpillCapacity> {
    Ok(Placement::new(plan, positions)?.capacity)
}

impl Placement {
    fn new(plan: &TirPlan, positions: u32) -> TirResult<Self> {
        if positions == 0 || positions > plan.program.history_bound {
            return Err(error("position count outside compiled program bound"));
        }
        let mut extents = Vec::with_capacity(plan.instances.len());
        let mut disk = 0u64;
        let mut digest_bytes = 0u64;
        for inst in &plan.instances {
            let offset = disk;
            let mut row_bytes = 0;
            if matches!(inst.kind, StateKind::Hist { .. }) {
                row_bytes = numel(&inst.shape).checked_mul(inst.dtype.width()).ok_or_else(|| error("row overflow"))?;
                disk = (row_bytes as u64)
                    .checked_mul(positions.into())
                    .and_then(|n| disk.checked_add(n))
                    .ok_or_else(|| error("file size overflow"))?;
                digest_bytes = digest_bytes.checked_add(u64::from(positions) * 32).ok_or_else(|| error("digest size overflow"))?;
            }
            extents.push(Extent { offset, row_bytes, digests: Vec::new() });
        }
        let mut owner = vec![false; extents.len()];
        let mut by_occurrence = Vec::with_capacity(plan.occurrences.len());
        let mut peak = 0;
        for (occ, &(block, layer)) in plan.occurrences.iter().enumerate() {
            let mut active = Vec::new();
            let mut window_bytes = 0u64;
            for k in plan.cell_state_instances(&(occ..occ + 1))? {
                let StateKind::Hist { window } = plan.instances[k].kind else { continue };
                let writes = plan.blocks[block as usize]
                    .nodes
                    .iter()
                    .filter(|n| matches!(n.prim, Prim::HistAppend { state } if plan.instance(state, layer) == Some(k as u32)))
                    .count();
                if writes != 1 || std::mem::replace(&mut owner[k], true) {
                    return Err(error("requires one append and one occurrence owner per history"));
                }
                window_bytes += u64::from(window.min(positions)) * extents[k].row_bytes as u64;
                active.push(k);
            }
            peak = peak.max(window_bytes);
            by_occurrence.push(active);
        }
        let host = digest_bytes.checked_add(peak).ok_or_else(|| error("host size overflow"))?;
        Ok(Self {
            extents,
            by_occurrence,
            capacity: KvSpillCapacity {
                host_payload_bytes: host,
                disk_bytes: disk,
                largest_occurrence_bytes: peak,
                checksum_bytes: digest_bytes,
            },
        })
    }
}

impl KvSpill {
    pub(crate) fn open(exec: &mut TirExecutor<'_>, positions: u32, host_budget: u64, disk_budget: u64) -> TirResult<Self> {
        if exec.cell_occ.is_some() || exec.run.tail_rows != 0 {
            return Err(error("requires a complete QF1 executor without an auxiliary tail capture"));
        }
        let plan = exec.plan;
        let Placement { extents, by_occurrence, capacity } = Placement::new(plan, positions)?;
        let disk = capacity.disk_bytes;
        let count = positions as usize;
        capacity.check_budget(host_budget, disk_budget)?;
        let file = tempfile::tempfile().map_err(error)?;
        crate::node::qf1::storage::reserve_file(&file, disk).map_err(error)?;
        let allocated_file_bytes = crate::node::qf1::storage::allocated_file_bytes(&file);
        let mut pager = Self {
            file,
            extents,
            by_occurrence,
            usage: KvSpillUsage { capacity, allocated_file_bytes, read_bytes: 0, written_bytes: 0, verified_rows: 0 },
        };
        for (k, e) in pager.extents.iter_mut().enumerate().filter(|(_, e)| e.row_bytes != 0) {
            e.digests.try_reserve_exact(count).map_err(error)?;
            e.digests.resize(count, [0; 32]);
            let h = &mut exec.run.hist[k];
            let first = exec.run.pos as usize - h.rows;
            let data = bytes_mut(&mut h.data);
            for n in 0..h.rows {
                let at = (h.start + n) * e.row_bytes;
                e.write(&mut pager.file, first + n, &data[at..at + e.row_bytes])?;
                pager.usage.written_bytes += e.row_bytes as u64;
            }
            h.start = 0;
            h.data = Buf::empty(plan.instances[k].dtype);
        }
        Ok(pager)
    }

    pub(crate) fn step(&mut self, exec: &mut TirExecutor<'_>, token: u32, sink: &mut dyn StepSink, post: bool) -> TirResult<()> {
        let to = exec.begin_step(token, post)?;
        let pos = exec.pos() as usize;
        let result = (|| {
            for (occ, active) in self.by_occurrence.iter().take(to).enumerate() {
                for &k in active {
                    let h = &mut exec.run.hist[k];
                    let e = &self.extents[k];
                    let first = pos.checked_sub(h.rows).ok_or_else(|| error("invalid logical history"))?;
                    h.start = 0;
                    let len = (h.rows + 1).checked_mul(h.row).ok_or_else(|| error("window exceeds address space"))?;
                    h.data = Buf::empty(exec.plan.instances[k].dtype);
                    with_buf_mut!(&mut h.data, v => {
                        v.try_reserve_exact(len).map_err(error)?;
                        v.resize(len, Default::default());
                    });
                    let data = &mut bytes_mut(&mut h.data)[..h.rows * e.row_bytes];
                    self.file.seek(SeekFrom::Start(e.offset + first as u64 * e.row_bytes as u64)).map_err(error)?;
                    self.file.read_exact(data).map_err(error)?;
                    self.usage.read_bytes += data.len() as u64;
                    for (n, row) in data.chunks_exact(e.row_bytes).enumerate() {
                        if digest(row) != e.digests[first + n] {
                            return Err(error("history checksum mismatch"));
                        }
                    }
                    self.usage.verified_rows += h.rows as u64;
                }
                exec.run_occurrences(occ, occ + 1, sink)?;
                for &k in active {
                    let h = &mut exec.run.hist[k];
                    let e = &mut self.extents[k];
                    if h.pending != 1 {
                        return Err(error("missing tentative history row"));
                    }
                    let row = &bytes_mut(&mut h.data)[h.rows * e.row_bytes..(h.rows + 1) * e.row_bytes];
                    e.write(&mut self.file, pos, row)?;
                    self.usage.written_bytes += e.row_bytes as u64;
                    h.data = Buf::empty(exec.plan.instances[k].dtype);
                }
            }
            Ok(())
        })();
        if result.is_err() {
            for (k, h) in exec.run.hist.iter_mut().enumerate() {
                if self.extents[k].row_bytes != 0 {
                    h.data = Buf::empty(exec.plan.instances[k].dtype);
                }
            }
        }
        exec.end_step(result)
    }
}

impl Extent {
    fn write(&mut self, file: &mut File, pos: usize, row: &[u8]) -> TirResult<()> {
        let tag = self.digests.get_mut(pos).ok_or_else(|| error("position outside reservation"))?;
        file.seek(SeekFrom::Start(self.offset + pos as u64 * self.row_bytes as u64)).map_err(error)?;
        file.write_all(row).map_err(error)?;
        *tag = digest(row);
        Ok(())
    }
}
