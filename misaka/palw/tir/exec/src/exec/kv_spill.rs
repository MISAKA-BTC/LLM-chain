//! Private, per-attempt KV scratch. An occurrence borrows its complete windows;
//! only the successful position advances the executor's logical history lengths.
use super::{StepSink, TirExecutor};
use crate::{Buf, TirPlan, layout::numel, with_buf_mut};
use misaka_palw_tir::{Prim, TirError, TirErrorKind, TirResult, program::StateKind};
use rayon::prelude::*;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};

mod checkpoint;
pub use checkpoint::decoder_checkpoint_state_bytes;
mod prefill;
pub(crate) use prefill::prefill_carry_quote;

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
    /// Occurrence window allocations reused after their payload was flushed.
    pub reused_host_windows: u64,
    /// Completed file-level read batches. One batch can require several underlying reads.
    pub read_pages: u64,
    pub prefill_batches: u64,
    pub batched_positions: u64,
    /// Completed file-level write batches, including checkpoint import and tentative rows.
    pub written_pages: u64,
}

pub(crate) struct KvSpill {
    pub(crate) usage: KvSpillUsage,
    file: File,
    released_windows: Vec<Buf>,
    by_occurrence: Vec<Vec<usize>>,
    extents: Vec<Extent>,
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    blake2b_simd::Params::new().hash_length(32).hash(bytes).as_bytes().try_into().expect("32-byte digest")
}

// Return the canonical first mismatch, including when rows finish out of order.
// Both paths borrow the page directly and use the same per-row checksum.
fn verified_prefix(page: &[u8], row_bytes: usize, tags: &[[u8; 32]]) -> usize {
    debug_assert_eq!(page.len(), row_bytes * tags.len());
    let mismatch = |(row, tag): (&[u8], &[u8; 32])| digest(row) != *tag;
    let first = if page.len() >= 64 * 1024 && tags.len() >= 8 && rayon::current_num_threads() > 1 {
        page.par_chunks_exact(row_bytes).zip(tags.par_iter())
            .with_min_len(8192usize.div_ceil(row_bytes)).position_first(mismatch)
    } else {
        page.chunks_exact(row_bytes).zip(tags).position(mismatch)
    };
    first.unwrap_or(tags.len())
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

/// Logical pager traffic for a complete QF1 run starting with empty histories.
/// Each prefix chunk loads its initial windows once. Each prediction loads its
/// own windows. Filesystem read-ahead, checkpoint import and retries are excluded.
#[derive(Default, Debug)]
pub struct KvSpillTraffic {
    pub read_bytes: u64,
    pub written_bytes: u64,
    pub verified_rows: u64,
    pub read_pages: u64,
    pub written_pages: u64,
}

pub fn kv_spill_traffic(plan: &TirPlan, prompt: u32, decisions: u32, batch: usize) -> TirResult<KvSpillTraffic> {
    if prompt == 0 || decisions == 0 || batch == 0 {
        return Err(error("empty QF1 pager schedule"));
    }
    let prefix = prompt - 1;
    let positions = prefix.checked_add(decisions).ok_or_else(|| error("position count overflow"))?;
    let placement = Placement::new(plan, positions)?;
    if placement.by_occurrence.last().is_some_and(|post| !post.is_empty()) {
        return Err(error("QF1 readout occurrence must not own history"));
    }
    let mut total = KvSpillTraffic::default();
    for &k in placement.by_occurrence.iter().flatten() {
        let StateKind::Hist { window } = plan.instances[k].kind else { continue };
        let extent = &placement.extents[k];
        let page_rows = (extent.page_bytes() / extent.row_bytes) as u64;
        let write_rows = page_rows.min(u64::from(window));
        let mut reads = 0u64;
        let mut read_pages = 0u64;
        let mut write_pages = 0u64;
        // QF1 keeps all KV histories in the layer occurrences shared by both stages.
        let chunks = (0..prefix).step_by(batch).map(|start| (start, ((prefix - start) as usize).min(batch) as u64));
        for (start, count) in chunks.chain((prefix..positions).map(|start| (start, 1))) {
            let rows = u64::from(start.min(window - 1));
            reads += rows;
            read_pages += rows.div_ceil(page_rows);
            write_pages += count.div_ceil(write_rows);
        }
        let add = |sum: &mut u64, count: u64, size: u64| -> TirResult<()> {
            *sum = count.checked_mul(size).and_then(|n| sum.checked_add(n)).ok_or_else(|| error("traffic exceeds byte counter"))?;
            Ok(())
        };
        add(&mut total.read_bytes, reads, extent.row_bytes as u64)?;
        add(&mut total.written_bytes, positions.into(), extent.row_bytes as u64)?;
        add(&mut total.verified_rows, reads, 1)?;
        add(&mut total.read_pages, read_pages, 1)?;
        add(&mut total.written_pages, write_pages, 1)?;
    }
    Ok(total)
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
    pub(crate) fn open(
        exec: &mut TirExecutor<'_>,
        positions: u32,
        host_budget: u64,
        disk_budget: u64,
        check: &dyn Fn() -> TirResult<()>,
    ) -> TirResult<Self> {
        check()?;
        if exec.pos() > positions {
            return Err(error("checkpoint outside reservation"));
        }
        if exec.cell_occ.is_some() || exec.run.tail_rows != 0 {
            return Err(error("requires a complete QF1 executor without an auxiliary tail capture"));
        }
        let plan = exec.plan;
        let Placement { extents, by_occurrence, capacity } = Placement::new(plan, positions)?;
        let disk = capacity.disk_bytes;
        let count = positions as usize;
        capacity.check_budget(host_budget, disk_budget)?;
        let mut released_windows = Vec::new();
        released_windows.try_reserve_exact(by_occurrence.iter().map(Vec::len).max().unwrap_or(0)).map_err(error)?;
        let file = tempfile::tempfile().map_err(error)?;
        crate::node::qf1::storage::reserve_file(&file, disk).map_err(error)?;
        let allocated_file_bytes = crate::node::qf1::storage::allocated_file_bytes(&file);
        let mut pager = Self {
            file,
            released_windows,
            extents,
            by_occurrence,
            usage: KvSpillUsage {
                capacity,
                allocated_file_bytes,
                read_bytes: 0,
                written_bytes: 0,
                verified_rows: 0,
                reused_host_windows: 0,
                read_pages: 0,
                prefill_batches: 0,
                batched_positions: 0,
                written_pages: 0,
            },
        };
        for (k, e) in pager.extents.iter_mut().enumerate().filter(|(_, e)| e.row_bytes != 0) {
            check()?;
            e.digests.try_reserve_exact(count).map_err(error)?;
            e.digests.resize(count, [0; 32]);
            let h = &mut exec.run.hist[k];
            let mut first = exec.run.pos as usize - h.rows;
            let bytes = bytes_mut(&mut h.data);
            let live = &bytes[h.start * e.row_bytes..(h.start + h.rows) * e.row_bytes];
            for page in live.chunks(e.page_bytes()) {
                check()?;
                e.write(&mut pager.file, first, page)?;
                first += page.len() / e.row_bytes;
                pager.usage.written_bytes += page.len() as u64;
                pager.usage.written_pages += 1;
            }
        }
        // A failed migration leaves the caller's resident checkpoint usable.
        check()?;
        for (k, _) in pager.extents.iter().enumerate().filter(|(_, e)| e.row_bytes != 0) {
            let h = &mut exec.run.hist[k];
            h.start = 0;
            h.data = Buf::empty(plan.instances[k].dtype);
        }
        Ok(pager)
    }

    pub(crate) fn step(&mut self, exec: &mut TirExecutor<'_>, token: u32, sink: &mut dyn StepSink, post: bool) -> TirResult<()> {
        let to = exec.begin_step(token, post)?;
        let result = (|| {
            for occ in 0..to {
                self.load_occurrence(exec, occ, 1, sink)?;
                sink.check_execution()?;
                exec.run_occurrences(occ, occ + 1, sink)?;
                self.write_occurrence(exec, occ, 0, true, sink)?;
                self.release_occurrence(exec, occ);
            }
            sink.check_execution()?;
            sink.finish_position()
        })();
        self.released_windows.clear();
        if result.is_err() {
            for (k, h) in exec.run.hist.iter_mut().enumerate() {
                if self.extents[k].row_bytes != 0 {
                    h.data = Buf::empty(exec.plan.instances[k].dtype);
                }
            }
        }
        exec.end_step(result)
    }
    fn load_occurrence(&mut self, exec: &mut TirExecutor<'_>, occ: usize, positions: usize, sink: &dyn StepSink) -> TirResult<()> {
        let pos = exec.pos() as usize;
        if self.released_windows.len() != self.by_occurrence[occ].len() {
            self.released_windows.clear();
        }
        for &k in &self.by_occurrence[occ] {
            sink.check_execution()?;
            let h = &mut exec.run.hist[k];
            let e = &self.extents[k];
            let first = pos.checked_sub(h.rows).ok_or_else(|| error("invalid logical history"))?;
            h.start = 0;
            let len = ((h.rows + positions).min(h.window as usize))
                .checked_mul(h.row)
                .ok_or_else(|| error("window exceeds address space"))?;
            let dtype = exec.plan.instances[k].dtype;
            let live = h.rows * e.row_bytes;
            if self.released_windows.last().is_some_and(|b| b.dtype() == dtype && b.len() == len) {
                h.data = self.released_windows.pop().expect("matched window");
                self.usage.reused_host_windows += 1;
                bytes_mut(&mut h.data)[live..].fill(0);
            } else {
                // Release surplus storage before allocating under this occurrence's quote.
                self.released_windows.clear();
                h.data = Buf::empty(dtype);
                with_buf_mut!(&mut h.data, v => {
                    v.try_reserve_exact(len).map_err(error)?;
                    v.resize(len, Default::default());
                });
            }
            let data = &mut bytes_mut(&mut h.data)[..live];
            self.file.seek(SeekFrom::Start(e.offset + first as u64 * e.row_bytes as u64)).map_err(error)?;
            let mut index = first;
            for page in data.chunks_mut(e.page_bytes()) {
                sink.check_execution()?;
                self.file.read_exact(page).map_err(error)?;
                self.usage.read_pages += 1;
                self.usage.read_bytes += page.len() as u64;
                let rows = page.len() / e.row_bytes;
                let verified = verified_prefix(page, e.row_bytes, &e.digests[index..index + rows]);
                self.usage.verified_rows += verified as u64;
                if verified != rows {
                    return Err(error("history checksum mismatch"));
                }
                index += rows;
            }
        }
        Ok(())
    }

    fn write_occurrence(
        &mut self,
        exec: &mut TirExecutor<'_>,
        occ: usize,
        batch_offset: usize,
        last: bool,
        sink: &dyn StepSink,
    ) -> TirResult<()> {
        let pos = exec.pos() as usize;
        for &k in &self.by_occurrence[occ] {
            sink.check_execution()?;
            let h = &mut exec.run.hist[k];
            let e = &mut self.extents[k];
            if h.pending != 1 {
                return Err(error("missing tentative history row"));
            }
            // Flush when a page fills or a sliding window could discard an
            // unwritten row. The last step also flushes a short page. All rows
            // are contiguous in the active window until commit advances it.
            let page_rows = (e.page_bytes() / e.row_bytes).min(h.window as usize);
            let count = batch_offset % page_rows + 1;
            if count < page_rows && !last {
                continue;
            }
            let end = h.start + h.rows + 1;
            let rows = &bytes_mut(&mut h.data)[(end - count) * e.row_bytes..end * e.row_bytes];
            e.write(&mut self.file, pos + 1 - count, rows)?;
            self.usage.written_bytes += rows.len() as u64;
            self.usage.written_pages += 1;
        }
        Ok(())
    }

    fn release_occurrence(&mut self, exec: &mut TirExecutor<'_>, occ: usize) {
        for &k in self.by_occurrence[occ].iter().rev() {
            let empty = Buf::empty(exec.plan.instances[k].dtype);
            self.released_windows.push(std::mem::replace(&mut exec.run.hist[k].data, empty));
        }
    }
}

impl Extent {
    // A physical I/O page contains whole rows. A single large row remains indivisible.
    fn page_bytes(&self) -> usize {
        (256 * 1024 / self.row_bytes).clamp(1, 128) * self.row_bytes
    }

    fn write(&mut self, file: &mut File, first: usize, rows: &[u8]) -> TirResult<()> {
        let count = rows.len() / self.row_bytes;
        let tags = self
            .digests
            .get_mut(first..)
            .and_then(|tail| tail.get_mut(..count))
            .ok_or_else(|| error("position outside reservation"))?;
        file.seek(SeekFrom::Start(self.offset + first as u64 * self.row_bytes as u64)).map_err(error)?;
        file.write_all(rows).map_err(error)?;
        for (tag, row) in tags.iter_mut().zip(rows.chunks_exact(self.row_bytes)) {
            *tag = digest(row);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NoSink, NodeValue, TirParams};
    use misaka_palw_tir::{
        DType, Ref, RunState, Tensor, TensorType,
        builder::ProgramBuilder,
        program::{HISTORY_BOUND_V1_SMALL, INPUT_POS},
    };
    use std::cell::Cell;

    struct StopOnCheck(Cell<u32>);
    impl StepSink for StopOnCheck {
        fn check_execution(&self) -> TirResult<()> {
            let left = self.0.get();
            self.0.set(left.saturating_sub(1));
            if left == 1 {
                return Err(error("interrupted"));
            }
            Ok(())
        }
        fn node(&mut self, _: &NodeValue<'_>) {}
    }

    #[test]
    fn large_pages_count_only_rows_before_the_first_damaged_row() {
        let row_bytes = 2048;
        let mut page: Vec<u8> = (0..row_bytes * 128).map(|i| (i * 7 + 3) as u8).collect();
        let tags: Vec<_> = page.chunks_exact(row_bytes).map(digest).collect();
        for threads in [1, 4] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
            pool.install(|| {
                assert_eq!(verified_prefix(&page, row_bytes, &tags), 128);
                for row in [127, 32, 1, 0] {
                    page[row * row_bytes] ^= 1;
                    assert_eq!(verified_prefix(&page, row_bytes, &tags), row);
                }
            });
            for row in [127, 32, 1, 0] { page[row * row_bytes] ^= 1; }
        }
    }

    #[test]
    fn checkpoint_import_and_long_window_reads_can_stop_at_page_boundaries() {
        let mut p = ProgramBuilder::new(1, HISTORY_BOUND_V1_SMALL);
        let state = p.hist_state("rows", DType::I32, &[1], 8192, false);
        let mut pre = p.block("pre", vec![]);
        let pos = pre.cast(Ref::Input(INPUT_POS), DType::I32);
        let row = pre.reshape_fixed(pos, &[1]);
        let rows = pre.hist_append(state, row);
        let sum = pre.reduce_sum(rows, 0, DType::I64);
        let sum = pre.clamp(sum, i32::MIN as i64, i32::MAX as i64, DType::I32);
        let sum = pre.reshape_fixed(sum, &[1]);
        let pre = pre.finish(&[sum]);
        let mut post = p.block("post", vec![TensorType::fixed(DType::I32, &[1])]);
        let value = post.reshape_fixed(Ref::CarryIn(0), &[1]);
        let Ref::Node(logits) = post.commit(value) else { unreachable!() };
        let post = post.finish(&[]);
        let plan = TirPlan::compile(&p.finish(pre, vec![], post, logits)).unwrap();
        let params = TirParams::new(&plan);
        let mut exec = TirExecutor::new(&plan, &params).unwrap();
        let mut reference = TirExecutor::new(&plan, &params).unwrap();
        let mut checkpoint = RunState { pos: 8191, ..RunState::default() };
        checkpoint
            .hist
            .insert((state, None), (0..8191).map(|i| Tensor { dtype: DType::I32, shape: vec![1], data: vec![i] }).collect());
        exec.import_state(&checkpoint).unwrap();
        reference.import_state(&checkpoint).unwrap();
        reference.step(0, &mut NoSink).unwrap();

        let cap = kv_spill_capacity(&plan, 8192).unwrap();
        for stop in [4, 67] {
            // during migration and directly before releasing resident state
            let cancel = StopOnCheck(Cell::new(stop));
            assert!(KvSpill::open(&mut exec, 8192, cap.host_payload_bytes, cap.disk_bytes, &|| cancel.check_execution()).is_err());
            assert_eq!(exec.export_state(), checkpoint);
        }
        let mut spill = KvSpill::open(&mut exec, 8192, cap.host_payload_bytes, cap.disk_bytes, &|| Ok(())).unwrap();
        assert_eq!(spill.usage.written_pages, 64);
        let mut cancel = StopOnCheck(Cell::new(3));
        assert!(spill.step(&mut exec, 0, &mut cancel, true).is_err());
        assert_eq!(exec.pos(), 8191);
        assert_eq!((spill.usage.read_pages, spill.usage.verified_rows), (1, 128));

        // Damage the second page. None of this step's tentative work can publish.
        let at = 128 * 4;
        spill.file.seek(SeekFrom::Start(at)).unwrap();
        spill.file.write_all(&[255; 4]).unwrap();
        let err = spill.step(&mut exec, 0, &mut NoSink, true).unwrap_err();
        assert!(err.msg.contains("history checksum mismatch"));
        assert_eq!(exec.pos(), 8191);
        spill.file.seek(SeekFrom::Start(at)).unwrap();
        spill.file.write_all(&128i32.to_ne_bytes()).unwrap();
        // Cancel at the publication boundary, after the tentative row was written.
        struct StopAfterLogits {
            post: u8,
            seen: bool,
        }
        impl StepSink for StopAfterLogits {
            fn node(&mut self, value: &NodeValue<'_>) {
                self.seen |= value.block == self.post;
            }
            fn check_execution(&self) -> TirResult<()> {
                if self.seen { Err(error("cancel after logits")) } else { Ok(()) }
            }
        }
        let writes = spill.usage.written_pages;
        let mut late = StopAfterLogits { post, seen: false };
        assert!(spill.step(&mut exec, 0, &mut late, true).is_err());
        assert_eq!(spill.usage.written_pages, writes + 1);
        assert_eq!(exec.pos(), 8191);
        spill.step(&mut exec, 0, &mut NoSink, true).unwrap();
        assert_eq!(exec.pos(), 8192);
        // The oldest row left the live window. The next checkpoint only stores 8,191 rows.
        let quoted = decoder_checkpoint_state_bytes(&plan, exec.pos()).unwrap();
        let mut saved = Vec::new();
        spill.checkpoint(&mut exec, &mut saved, &|| Ok(())).unwrap();
        assert_eq!(quoted, 8191 * 4);
        assert_eq!(quoted, saved.len() as u128);
        assert_eq!(exec.logits().1.to_i128s(), reference.logits().1.to_i128s());
        assert_eq!(exec.logits().1.to_i128s(), vec![8191 * 8192 / 2]);
    }
}
