//! Optional local TRACE material. Each generation has sequential record and
//! offset files and one sequential digest file per tree level.
use super::super::{RetainedFileUsage, RunControl};
use super::{TraceOpening, TreeBuilder, TreeKind, TreeRoot};
use kaspa_consensus_core::palw_qf1;
use std::{
    fs::{self, File},
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
use tempfile::TempDir;

mod recovery;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use recovery::generation_handle;
pub use recovery::recover_retained_generations;
use recovery::{GENERATION_PREFIX, PENDING_MANIFEST};

const TRACE_ONLY: &[u8; 8] = b"QF1TRC01";
const MAGIC: &[u8; 8] = b"QF1TRC02";
const IO: usize = 8192;
const END_BYTES: u64 = 297;
const MANIFEST_BYTES: u64 = 8 + 32 + 4 * (8 + 64) + 32;

pub(super) struct Plan {
    parent: PathBuf,
    reservation: Option<tempfile::NamedTempFile>,
    file_bytes: u64,
    values: u64,
    records: u64,
    count: u64,
    padded: u64,
}

struct Shape {
    records: u64,
    padded: u64,
    total: u64,
}

// Openings are only requested for real leaves. At a given height they can
// reference the prefix covering those leaves plus its final right sibling.
// Keep the original level offsets so previously shipped readers still work.
fn retained_nodes(count: u64, height: u32) -> u64 {
    let width = 1u64 << height;
    if width >= count { 1 } else { count.div_ceil(width).next_multiple_of(2) }
}

impl Shape {
    fn new(body: u64, chunks: u32, count: u64) -> Result<Self, &'static str> {
        if count == 0 {
            return Err("empty TRACE");
        }
        let records = body.checked_add(18 + 84 * u64::from(chunks) + END_BYTES).ok_or("TRACE records overflow")?;
        let padded = count.checked_next_power_of_two().ok_or("TRACE index overflow")?;
        let nodes: u128 = (0..=padded.ilog2()).map(|h| u128::from(retained_nodes(count, h))).sum();
        let total = u128::from(records) + 8 * u128::from(count) + nodes * 64 + u128::from(MANIFEST_BYTES);
        Ok(Self { records, padded, total: u64::try_from(total).map_err(|_| "TRACE archive size overflow")? })
    }
}

/// Upper bound on regular-file payloads, excluding the transient producer spool and filesystem metadata.
pub fn retained_trace_file_bytes(body_bytes: u64, chunks: u32, max_leaves: u64) -> Result<u64, &'static str> {
    Ok(Shape::new(body_bytes, chunks, max_leaves)?.total)
}

/// Canonical token and Readout leaves saved with a complete generation.
pub fn retained_value_bytes(prompt: u32, limit: u32) -> Result<u64, &'static str> {
    palw_qf1::check_capacity(prompt, limit)?;
    Ok(4 * (u64::from(prompt) + u64::from(limit)) + 64)
}

impl Plan {
    pub(super) fn new(parent: &Path, budget: u64, body: u64, chunks: u32, count: u64, values: u64) -> Result<Self, String> {
        let Shape { records, padded, total } = Shape::new(body, chunks, count)?;
        let total = total.checked_add(values).ok_or("QF1 retained Original size overflow")?;
        if total > budget {
            return Err(format!("QF1 retained TRACE requires {total} file bytes; provided {budget}"));
        }
        Ok(Self { parent: parent.to_owned(), reservation: None, file_bytes: total, records, count, padded, values })
    }
    pub(super) fn reserve(&mut self, directory: &Path, capacity: std::num::NonZeroU64, control: &RunControl) -> io::Result<()> {
        use super::super::storage::{RETAINED_POOL, reserve_disk};
        self.reservation = Some(reserve_disk(directory, RETAINED_POOL, capacity, self.file_bytes, control)?);
        Ok(())
    }
    pub(super) fn storage(&self) -> (&Path, u64) {
        (&self.parent, self.file_bytes)
    }
    pub(super) fn host_bytes(&self) -> u64 {
        writer_buffer_bytes(self.padded)
    }
}

pub(super) fn writer_buffer_bytes(padded: u64) -> u64 {
    (u64::from(padded.ilog2()) + 4) * (IO as u64 + 256) + 4096
}

struct Output {
    buf: BufWriter<File>,
    used: u64,
    capacity: u64,
}

impl Output {
    fn new(path: &Path, capacity: u64) -> io::Result<Self> {
        let file = File::create_new(path)?;
        super::super::storage::reserve_file(&file, capacity)?;
        Ok(Self { buf: BufWriter::with_capacity(IO, file), used: 0, capacity })
    }
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        if data.len() as u64 > self.capacity - self.used {
            return Err(io::Error::other("TRACE reservation exceeded"));
        }
        self.buf.write_all(data)?;
        self.used += data.len() as u64;
        Ok(())
    }
    fn rewind(&mut self, used: u64) -> io::Result<()> {
        if used > self.used {
            return Err(io::Error::other("invalid retained file checkpoint"));
        }
        if used < self.used {
            self.buf.seek(SeekFrom::Start(used))?;
            self.used = used;
        }
        Ok(())
    }
    fn seal(mut self, usage: &mut RetainedFileUsage) -> io::Result<()> {
        self.buf.flush()?;
        self.buf.get_ref().set_len(self.used)?;
        self.buf.get_ref().sync_all()?;
        usage.record(self.buf.get_ref(), self.used);
        Ok(())
    }
}

pub(super) struct Writer {
    dir: TempDir,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    _writer_lock: File,
    manifest: tempfile::NamedTempFile,
    records: Output,
    values: Output,
    offsets: Output,
    levels: Vec<Output>,
    failed: bool,
}

impl Writer {
    pub(super) fn open(plan: Plan, prompt: &[u32], control: &RunControl) -> io::Result<Self> {
        control.check().map_err(io::Error::other)?;
        let mut builder = tempfile::Builder::new();
        builder.prefix(GENERATION_PREFIX);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let dir = builder.tempdir_in(&plan.parent)?;
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let writer_lock = {
            let guard = generation_handle(dir.path())?;
            rustix::fs::flock(&guard, rustix::fs::FlockOperation::NonBlockingLockExclusive)?;
            guard
        };
        let manifest = tempfile::Builder::new().prefix(PENDING_MANIFEST).rand_bytes(0).tempfile_in(dir.path())?;
        if let Some(reservation) = plan.reservation {
            super::super::storage::transfer_retained(reservation, dir.path())?;
        }
        super::super::storage::reserve_file(manifest.as_file(), MANIFEST_BYTES)?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        writer_lock.sync_all()?;
        let records = Output::new(&dir.path().join("records"), plan.records)?;
        let mut values = Output::new(&dir.path().join("values"), plan.values)?;
        for token in prompt {
            values.write(&token.to_le_bytes())?;
        }
        control.check().map_err(io::Error::other)?;
        let offsets = Output::new(&dir.path().join("offsets"), plan.count * 8)?;
        let mut levels = Vec::new();
        for h in 0..=plan.padded.ilog2() {
            control.check().map_err(io::Error::other)?;
            levels.push(Output::new(&dir.path().join(format!("level-{h}")), retained_nodes(plan.count, h) * 64)?);
        }
        Ok(Self {
            dir,
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            _writer_lock: writer_lock,
            manifest,
            records,
            values,
            offsets,
            levels,
            failed: false,
        })
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn spool_handle(&self) -> io::Result<File> {
        // Called before any archive records are buffered. The spool owns the
        // shared file cursor until its bounded checksum replay has finished.
        self.records.buf.get_ref().try_clone()
    }

    pub(super) fn index_existing(&mut self, tree: &mut TreeBuilder<4>, record: &[u8]) -> Result<(), &'static str> {
        let offset = self.records.used;
        let end = offset
            .checked_add(record.len() as u64)
            .filter(|&n| n <= self.records.capacity)
            .ok_or("retained body exceeds file reservation")?;
        self.offsets.write(&offset.to_le_bytes()).map_err(|_| "QF1 retained offset write failed")?;
        self.records.used = end;
        self.push_digest(tree, record)
    }

    pub(super) fn finish_body_replay(&mut self, bytes: u64) -> io::Result<()> {
        if self.records.used != bytes {
            return Err(io::Error::other("retained body replay length mismatch"));
        }
        self.records.buf.seek(SeekFrom::Start(bytes))?;
        Ok(())
    }

    pub(super) fn record_bytes(&self) -> u64 {
        self.records.used
    }

    pub(super) fn rewind(&mut self, leaves: u64, bytes: u64) -> io::Result<()> {
        if self.failed {
            return Err(io::Error::other("QF1 retained digest write failed"));
        }
        self.records.rewind(bytes)?;
        self.offsets.rewind(leaves * 8)?;
        // Before padding, height h contains one digest per complete group of 2^h leaves.
        for (h, level) in self.levels.iter_mut().enumerate() {
            level.rewind((leaves >> h) * 64)?;
        }
        Ok(())
    }

    fn node(&mut self, h: u32, i: u64, digest: &[u8; 64]) {
        if !self.failed {
            let level = &mut self.levels[h as usize];
            self.failed = level.used / 64 != i || level.write(digest).is_err();
        }
    }
    pub(super) fn push(&mut self, tree: &mut TreeBuilder<4>, record: &[u8]) -> Result<(), &'static str> {
        self.offsets
            .write(&self.records.used.to_le_bytes())
            .and_then(|()| self.records.write(record))
            .map_err(|_| "QF1 retained record write failed")?;
        self.push_digest(tree, record)
    }
    fn push_digest(&mut self, tree: &mut TreeBuilder<4>, record: &[u8]) -> Result<(), &'static str> {
        tree.push_observing(record, |h, i, d| self.node(h, i, d))?;
        if self.failed {
            return Err("QF1 retained digest write failed");
        }
        Ok(())
    }
    pub(super) fn finish_tree(
        &mut self,
        tree: TreeBuilder<4>,
        control: &RunControl,
        mut observe: impl FnMut(u32, u64),
    ) -> Result<(TreeRoot, [Vec<[u8; 64]>; 4]), String> {
        let count = self.offsets.used / 8;
        if count == 0 {
            return Err("empty retained TRACE".into());
        }
        let limits: Vec<_> = (0..=count.next_power_of_two().ilog2()).map(|h| retained_nodes(count, h)).collect();
        let result = tree.finish_with_check(
            |h, i, d| {
                if i < limits[h as usize] {
                    self.node(h, i, d);
                }
                observe(h, i);
            },
            || control.check(),
        )?;
        if self.failed {
            return Err("QF1 retained digest write failed".into());
        }
        Ok(result)
    }
    pub(super) fn publish(
        mut self,
        attempt: [u8; 32],
        roots: &[TreeRoot; 4],
        ticket: [u8; 32],
        answer: &super::LocalAnswer,
        control: &RunControl,
    ) -> io::Result<(PathBuf, RetainedFileUsage)> {
        let mut usage = RetainedFileUsage { logical_bytes: 0, allocated_bytes: Some(0) };
        let count = roots[3].count();
        let padded = count.next_power_of_two();
        if self.offsets.used != count * 8 {
            return Err(io::Error::other("TRACE record count mismatch"));
        }
        if self.values.used != 4 * roots[0].count() || answer.tokens.len() as u64 != roots[1].count() {
            return Err(io::Error::other("QF1 retained token count mismatch"));
        }
        for token in &answer.tokens {
            self.values.write(&token.to_le_bytes())?;
        }
        self.values.write(&answer.z)?;
        self.values.seal(&mut usage)?;
        self.records.seal(&mut usage)?;
        self.offsets.seal(&mut usage)?;
        for (h, level) in self.levels.into_iter().enumerate() {
            control.check().map_err(io::Error::other)?;
            let expected = if h <= padded.ilog2() as usize { retained_nodes(count, h as u32) * 64 } else { 0 };
            if level.used != expected {
                return Err(io::Error::other("TRACE level length mismatch"));
            }
            if expected != 0 {
                level.seal(&mut usage)?;
            } else {
                drop(level);
                fs::remove_file(self.dir.path().join(format!("level-{h}")))?;
            }
        }
        let mut manifest = self.manifest;
        manifest.write_all(MAGIC)?;
        manifest.write_all(&attempt)?;
        for root in roots {
            manifest.write_all(&root.count().to_le_bytes())?;
            manifest.write_all(&root.digest)?;
        }
        manifest.write_all(&ticket)?;
        manifest.as_file().sync_all()?;
        usage.record(manifest.as_file(), MANIFEST_BYTES);
        control.check().map_err(io::Error::other)?;
        manifest.persist_noclobber(self.dir.path().join("manifest"))?;
        File::open(self.dir.path())?.sync_all()?;
        File::open(self.dir.path().parent().ok_or_else(|| io::Error::other("missing generation parent"))?)?.sync_all()?;
        Ok((self.dir.into_path(), usage))
    }
}

/// Read a sealed generation using the TRACE identity supplied by the Original.
pub struct RetainedTrace {
    control: RunControl,
    dir: PathBuf,
    manifest: Manifest,
}

/// Sealed generation components are seekable regular files. Inspect the open
/// descriptor before reading, including on Unix where opening a pipe can wait.
fn open_component(path: PathBuf) -> io::Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "expected regular QF1 generation file"));
    }
    Ok(file)
}

fn array<const N: usize>(file: &mut File) -> io::Result<[u8; N]> {
    let mut data = [0; N];
    file.read_exact(&mut data)?;
    Ok(data)
}

struct Manifest {
    attempt: [u8; 32],
    roots: [TreeRoot; 4],
    ticket: [u8; 32],
    has_values: bool,
}

const MAX_OPENINGS: usize = 16;

impl RetainedTrace {
    pub fn open(dir: &Path, expected: TreeRoot) -> io::Result<Self> {
        Self::open_controlled(dir, expected, RunControl::new(None))
    }

    pub fn open_controlled(dir: &Path, expected: TreeRoot, control: RunControl) -> io::Result<Self> {
        control.check().map_err(io::Error::other)?;
        let mut file = open_component(dir.join("manifest"))?;
        let magic = array::<8>(&mut file)?;
        if file.metadata()?.len() != MANIFEST_BYTES || (&magic != MAGIC && &magic != TRACE_ONLY) {
            return Err(io::Error::other("invalid QF1 TRACE manifest"));
        }
        let attempt = array(&mut file)?;
        let mut roots = [expected; 4];
        for (i, kind) in [TreeKind::Input, TreeKind::Answer, TreeKind::Readout, TreeKind::Trace].into_iter().enumerate() {
            let count = u64::from_le_bytes(array(&mut file)?);
            roots[i] = TreeRoot::from_claimed_digest(attempt, kind, count, array(&mut file)?).map_err(io::Error::other)?;
        }
        let ticket = array::<32>(&mut file)?;
        if roots[3] != expected || ticket != palw_qf1::ticket(roots.each_ref()).map_err(io::Error::other)? {
            return Err(io::Error::other("QF1 retained generation identity mismatch"));
        }
        control.check().map_err(io::Error::other)?;
        Ok(Self { control, dir: dir.to_owned(), manifest: Manifest { attempt, roots, ticket, has_values: &magic == MAGIC } })
    }
    pub fn opening(&self, index: u64) -> io::Result<TraceOpening> {
        self.openings(&[index])?.pop().ok_or_else(|| io::Error::other("missing QF1 opening"))
    }

    /// Return authenticated records in caller order, opening each level file once.
    pub fn openings(&self, indices: &[u64]) -> io::Result<Vec<TraceOpening>> {
        self.control.check().map_err(io::Error::other)?;
        if indices.is_empty() || indices.len() > MAX_OPENINGS {
            return Err(io::Error::other("expected 1 to 16 QF1 opening indices"));
        }
        let root = self.manifest.roots[3];
        if indices.iter().any(|&i| i >= root.count()) {
            return Err(io::Error::other("TRACE index outside Original"));
        }
        let depth = root.count().next_power_of_two().ilog2();
        let mut offsets = open_component(self.dir.join("offsets"))?;
        let mut records = open_component(self.dir.join("records"))?;
        let mut openings = Vec::with_capacity(indices.len());
        for &index in indices {
            self.control.check().map_err(io::Error::other)?;
            offsets.seek(SeekFrom::Start(index.checked_mul(8).ok_or_else(|| io::Error::other("TRACE offset overflow"))?))?;
            records.seek(SeekFrom::Start(u64::from_le_bytes(array(&mut offsets)?)))?;
            let header = array::<5>(&mut records)?;
            let len = u32::from_le_bytes(header[1..].try_into().unwrap()) as usize;
            if len > END_BYTES as usize - 5 {
                return Err(io::Error::other("oversized retained record"));
            }
            let mut record = header.to_vec();
            record.resize(5 + len, 0);
            records.read_exact(&mut record[5..])?;
            openings.push(TraceOpening { index, record, siblings: Vec::with_capacity(depth as usize) });
        }
        let mut order: Vec<_> = (0..indices.len()).collect();
        order.sort_unstable_by_key(|&i| indices[i]);
        for h in 0..depth {
            let mut level = open_component(self.dir.join(format!("level-{h}")))?;
            let mut previous = None;
            for &i in &order {
                self.control.check().map_err(io::Error::other)?;
                let sibling = (indices[i] >> h) ^ 1;
                let hash = match previous {
                    Some((node, hash)) if node == sibling => hash,
                    _ => {
                        let offset = sibling.checked_mul(64).ok_or_else(|| io::Error::other("TRACE digest offset overflow"))?;
                        level.seek(SeekFrom::Start(offset))?;
                        let hash = array(&mut level)?;
                        previous = Some((sibling, hash));
                        hash
                    }
                };
                openings[i].siblings.push(hash);
            }
        }
        for opening in &openings {
            self.control.check().map_err(io::Error::other)?;
            if !root.verify_opening(opening.index, &opening.record, &opening.siblings) {
                return Err(io::Error::other("retained TRACE opening differs from Original"));
            }
        }
        self.control.check().map_err(io::Error::other)?;
        Ok(openings)
    }
}

/// Model-free reader bound to the ticket and TRACE identity of an external Original.
pub struct RetainedOriginal(RetainedTrace);

impl RetainedOriginal {
    pub fn open(dir: &Path, trace: TreeRoot, ticket: [u8; 32]) -> io::Result<Self> {
        Self::open_controlled(dir, trace, ticket, RunControl::new(None))
    }

    pub fn open_controlled(dir: &Path, trace: TreeRoot, ticket: [u8; 32], control: RunControl) -> io::Result<Self> {
        let reader = RetainedTrace::open_controlled(dir, trace, control)?;
        if !reader.manifest.has_values || reader.manifest.ticket != ticket {
            return Err(io::Error::other("retained Original format or ticket mismatch"));
        }
        Ok(Self(reader))
    }

    /// All four roots are bound to the externally supplied ticket at open.
    pub fn roots(&self) -> [TreeRoot; 4] {
        self.0.manifest.roots
    }

    /// Authenticate Init against the external EXEC context and registered descriptor.
    pub fn check_context(&self, context: super::Hash64, descriptor: super::Hash64, limit: u32) -> io::Result<()> {
        let input = self.roots()[0];
        let len = u32::try_from(input.count()).map_err(io::Error::other)?;
        palw_qf1::check_capacity(len, limit).map_err(io::Error::other)?;
        let init = self.0.opening(0)?;
        let expected = super::init_record(context, descriptor, self.0.manifest.attempt, input, len, limit as u16);
        if init.record != expected {
            return Err(io::Error::other("retained Init differs from EXEC context, descriptor or generation limit"));
        }
        Ok(())
    }

    /// Last Answer and fixed Stop record at the authenticated Original counts.
    pub fn stop_openings(&self) -> io::Result<[TraceOpening; 2]> {
        let counts = self.0.manifest.roots.map(|root| root.count());
        let stop = palw_qf1::terminal::stop_index(counts)?;
        Ok([self.opening(TreeKind::Answer, counts[1] - 1)?, self.0.opening(stop)?])
    }

    /// Last ReadoutChunk and End in canonical Court wire order.
    pub fn end_openings(&self) -> io::Result<[TraceOpening; 2]> {
        let count = self.0.manifest.roots[3].count();
        let chunk = count.checked_sub(2).ok_or_else(|| io::Error::other("absent QF1 End records"))?;
        self.0.openings(&[chunk, chunk + 1])?.try_into().map_err(|_| io::Error::other("missing QF1 End openings"))
    }

    /// Canonical disclosure payload for a single terminal relation, authenticated
    /// against this Original. The native caller binds it to the admitted claim.
    pub fn terminal_disclosure(
        &self,
        relation: kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation,
    ) -> io::Result<Vec<u8>> {
        use kaspa_consensus_core::{
            palw_qf1::terminal::{END_BYTES, LAST_CHUNK_BYTES},
            palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation,
        };
        let mut wire = Vec::new();
        match relation {
            Qf1TerminalRelation::Stop => {
                let [answer, stop] = self.stop_openings()?;
                if answer.record.len() != 4 || stop.record.len() != 18 {
                    return Err(io::Error::other("invalid Stop disclosure width"));
                }
                wire.extend_from_slice(&answer.record);
                wire.extend_from_slice(&stop.record);
                for hash in answer.siblings.iter().chain(&stop.siblings) {
                    wire.extend_from_slice(hash);
                }
            }
            Qf1TerminalRelation::End => {
                for (opening, width) in self.end_openings()?.into_iter().zip([LAST_CHUNK_BYTES, END_BYTES]) {
                    if opening.record.len() != width {
                        return Err(io::Error::other("invalid End disclosure width"));
                    }
                    wire.extend_from_slice(&opening.record);
                    for hash in opening.siblings {
                        wire.extend_from_slice(&hash);
                    }
                }
            }
            Qf1TerminalRelation::EarlyEos
            | Qf1TerminalRelation::ReadoutChunk
            | Qf1TerminalRelation::TirLane
            | Qf1TerminalRelation::DecodeDecision
            | Qf1TerminalRelation::ExecInput
            | Qf1TerminalRelation::TraceGeometry => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "retained Stop/End disclosure requires the Stop or End relation",
                ));
            }
        }
        self.0.control.check().map_err(io::Error::other)?;
        Ok(wire)
    }

    /// Check the two local terminal relations. The caller supplies the generation
    /// limit from the external job, just as it supplies the ticket when opening.
    pub fn check_terminal(&self, decode_limit: u32) -> io::Result<[palw_qf1::terminal::TerminalOutcome; 2]> {
        use kaspa_consensus_core::{
            Hash64, palw_qf1::terminal::Qf1TerminalContext, palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation,
        };
        let roots = self.roots();
        let digests = roots.map(|r| Hash64::from_bytes(r.digest));
        let ctx =
            Qf1TerminalContext { attempt: self.0.manifest.attempt, counts: roots.map(|r| r.count()), roots: &digests, decode_limit };
        let [last_answer, stop] = self.stop_openings()?;
        let paths = |opening: &TraceOpening| opening.siblings.iter().copied().map(Hash64::from_bytes).collect::<Vec<_>>();
        let token =
            u32::from_le_bytes(last_answer.record.as_slice().try_into().map_err(|_| io::Error::other("invalid answer width"))?);
        let stop_outcome = ctx.judge_stop(
            token,
            stop.record.as_slice().try_into().map_err(|_| io::Error::other("invalid Stop width"))?,
            &paths(&last_answer),
            &paths(&stop),
        )?;
        let end_outcome = ctx.judge_end(&self.terminal_disclosure(Qf1TerminalRelation::End)?)?;
        self.0.control.check().map_err(io::Error::other)?;
        Ok([stop_outcome, end_outcome])
    }

    pub fn opening(&self, kind: TreeKind, index: u64) -> io::Result<TraceOpening> {
        if kind == TreeKind::Trace {
            return self.0.opening(index);
        }
        self.value_openings(kind, [Some(index)])?.pop().ok_or_else(|| io::Error::other("missing QF1 opening"))
    }

    /// Disclose up to sixteen leaves from one tree, in request order. Value
    /// trees retain one bounded frontier for all requested paths in the scan.
    pub fn openings(&self, kind: TreeKind, indices: &[u64]) -> io::Result<Vec<TraceOpening>> {
        if kind == TreeKind::Trace {
            return self.0.openings(indices);
        }
        self.0.control.check().map_err(io::Error::other)?;
        if indices.is_empty() || indices.len() > MAX_OPENINGS {
            return Err(io::Error::other("expected 1 to 16 QF1 opening indices"));
        }
        if indices.len() == 1 {
            return self.opening(kind, indices[0]).map(|open| vec![open]);
        }
        self.value_openings(kind, std::array::from_fn::<_, MAX_OPENINGS, _>(|i| indices.get(i).copied()))
    }

    /// Find the first unequal real leaf in two authenticated trees of equal shape.
    /// Each opening covers its record and every sibling on the way to its root.
    pub fn first_difference(&self, replay: &Self, kind: TreeKind) -> io::Result<Option<(TraceOpening, TraceOpening)>> {
        let tree = kind as usize - 1;
        let claimed = self.roots()[tree];
        let actual = replay.roots()[tree];
        if self.0.manifest.attempt != replay.0.manifest.attempt || claimed.count() != actual.count() {
            return Err(io::Error::other("QF1 archives have different attempts or tree geometry"));
        }
        if claimed == actual {
            return Ok(None);
        }

        let mut index = 0u64;
        // At each step all earlier leaves match. If this record is equal, the
        // closest differing right sibling spans the earliest remaining difference.
        loop {
            let left = self.opening(kind, index)?;
            let right = replay.opening(kind, index)?;
            if left.record != right.record {
                return Ok(Some((left, right)));
            }
            let next = left
                .siblings
                .iter()
                .zip(&right.siblings)
                .enumerate()
                .find(|(height, (a, b))| a != b && ((index >> *height) & 1) == 0)
                .map(|(height, _)| ((index >> height) + 1) << height)
                .filter(|&at| at > index && at < claimed.count())
                .ok_or_else(|| io::Error::other("differing root has no authenticated real-leaf divergence"))?;
            index = next;
        }
    }

    /// Return the complete Input or Answer in one authenticated pass. The
    /// declared QF1 capacity bounds the vector before any token is collected.
    pub fn token_ids(&self, kind: TreeKind) -> io::Result<Vec<u32>> {
        if !matches!(kind, TreeKind::Input | TreeKind::Answer) {
            return Err(io::Error::other("expected an Input or Answer token tree"));
        }
        let mut ids = Vec::new();
        self.scan_values(kind, [], |_, bytes| {
            let token = u32::from_le_bytes(bytes.try_into().map_err(|_| io::Error::other("invalid token width"))?);
            ids.push(token);
            Ok(())
        })?;
        Ok(ids)
    }

    fn value_openings<const N: usize>(&self, kind: TreeKind, indices: [Option<u64>; N]) -> io::Result<Vec<TraceOpening>> {
        let mut records: [Vec<u8>; N] = std::array::from_fn(|_| Vec::new());
        let paths = self.scan_values(kind, indices, |pos, bytes| {
            for (index, record) in indices.iter().zip(&mut records) {
                if *index == Some(pos) {
                    record.extend_from_slice(bytes);
                }
            }
            Ok(())
        })?;
        Ok(indices
            .into_iter()
            .zip(records)
            .zip(paths)
            .filter_map(|((index, record), siblings)| index.map(|index| TraceOpening { index, record, siblings }))
            .collect())
    }

    fn scan_values<const N: usize>(
        &self,
        kind: TreeKind,
        indices: [Option<u64>; N],
        mut visit: impl FnMut(u64, &[u8]) -> io::Result<()>,
    ) -> io::Result<[Vec<[u8; 64]>; N]> {
        self.0.control.check().map_err(io::Error::other)?;
        let manifest = &self.0.manifest;
        let [x, y, z, _] = manifest.roots;
        let prompt = u32::try_from(x.count()).map_err(io::Error::other)?;
        let steps = u32::try_from(y.count()).map_err(io::Error::other)?;
        let expected_bytes = retained_value_bytes(prompt, steps).map_err(io::Error::other)?;
        let (root, offset, width) = match kind {
            TreeKind::Input => (x, 0, 4),
            TreeKind::Answer => (y, 4 * x.count(), 4),
            TreeKind::Readout => (z, expected_bytes - 64, 64),
            TreeKind::Trace => return Err(io::Error::other("TRACE uses the indexed record file")),
        };
        let mut tree =
            TreeBuilder::with_openings(manifest.attempt, kind, root.count(), root.count(), indices).map_err(io::Error::other)?;
        let mut file = open_component(self.0.dir.join("values"))?;
        if file.metadata()?.len() != expected_bytes {
            return Err(io::Error::other("invalid retained Original leaf file length"));
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut reader = io::BufReader::new(file);
        let mut leaf = [0; 64];
        for pos in 0..root.count() {
            if pos.is_multiple_of(64) {
                self.0.control.check().map_err(io::Error::other)?;
            }
            let bytes = &mut leaf[..width];
            reader.read_exact(bytes)?;
            tree.push(bytes).map_err(io::Error::other)?;
            visit(pos, bytes)?;
        }
        let (actual, paths) = tree.finish_with_check(|_, _, _| {}, || self.0.control.check()).map_err(io::Error::other)?;
        if actual != root {
            return Err(io::Error::other("retained value differs from Original"));
        }
        self.0.control.check().map_err(io::Error::other)?;
        Ok(paths)
    }
}

#[cfg(test)]
mod padding_tests {
    use super::retained_nodes;

    #[test]
    fn retained_prefix_covers_exactly_all_addressable_siblings() {
        for count in 1..=257u64 {
            let depth = count.next_power_of_two().ilog2();
            for h in 0..depth {
                let highest_sibling = (0..count).map(|i| (i >> h) ^ 1).max().unwrap();
                assert_eq!(retained_nodes(count, h), highest_sibling + 1);
            }
            assert_eq!(retained_nodes(count, depth), 1);
        }
    }
}
