//! Optional local TRACE material. Each generation has sequential record and
//! offset files and one sequential digest file per tree level.
use super::{TraceOpening, TreeBuilder, TreeKind, TreeRoot};
use std::{
    fs::{self, File},
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
use tempfile::TempDir;

const MAGIC: &[u8; 8] = b"QF1TRC01";
const IO: usize = 8192;
const END_BYTES: u64 = 297;
const MANIFEST_BYTES: u64 = 8 + 32 + 4 * (8 + 64) + 32;

pub(super) struct Plan {
    parent: PathBuf,
    records: u64,
    count: u64,
    padded: u64,
}

struct Shape {
    records: u64,
    padded: u64,
    total: u64,
}

impl Shape {
    fn new(body: u64, chunks: u32, count: u64) -> Result<Self, &'static str> {
        if count == 0 {
            return Err("empty TRACE");
        }
        let records = body.checked_add(18 + 84 * u64::from(chunks) + END_BYTES).ok_or("TRACE records overflow")?;
        let padded = count.checked_next_power_of_two().ok_or("TRACE index overflow")?;
        let total = u128::from(records) + 8 * u128::from(count) + (2 * u128::from(padded) - 1) * 64 + u128::from(MANIFEST_BYTES);
        Ok(Self { records, padded, total: u64::try_from(total).map_err(|_| "TRACE archive size overflow")? })
    }
}

/// Upper bound on regular-file payloads, excluding the transient producer spool and filesystem metadata.
pub fn retained_trace_file_bytes(body_bytes: u64, chunks: u32, max_leaves: u64) -> Result<u64, &'static str> {
    Ok(Shape::new(body_bytes, chunks, max_leaves)?.total)
}

impl Plan {
    pub(super) fn new(parent: &Path, budget: u64, body: u64, chunks: u32, count: u64) -> Result<Self, String> {
        let Shape { records, padded, total } = Shape::new(body, chunks, count)?;
        if total > budget {
            return Err(format!("QF1 retained TRACE requires {total} file bytes; provided {budget}"));
        }
        Ok(Self { parent: parent.to_owned(), records, count, padded })
    }
    pub(super) fn host_bytes(&self) -> u64 {
        (u64::from(self.padded.ilog2()) + 3) * (IO as u64 + 256) + 4096
    }
}

struct Output {
    buf: BufWriter<File>,
    used: u64,
    capacity: u64,
}

impl Output {
    fn new(path: &Path, capacity: u64) -> io::Result<Self> {
        let file = File::create_new(path)?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        rustix::fs::fallocate(&file, rustix::fs::FallocateFlags::empty(), 0, capacity)?;
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        return Err(io::Error::other("TRACE storage reservation unavailable"));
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
    fn seal(mut self) -> io::Result<()> {
        self.buf.flush()?;
        self.buf.get_ref().set_len(self.used)?;
        self.buf.get_ref().sync_all()
    }
}

pub(super) struct Writer {
    dir: TempDir,
    manifest: tempfile::NamedTempFile,
    records: Output,
    offsets: Output,
    levels: Vec<Output>,
    failed: bool,
}

impl Writer {
    pub(super) fn open(plan: Plan) -> io::Result<Self> {
        let mut builder = tempfile::Builder::new();
        builder.prefix("qf1-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let dir = builder.tempdir_in(&plan.parent)?;
        let manifest = tempfile::NamedTempFile::new_in(dir.path())?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        rustix::fs::fallocate(manifest.as_file(), rustix::fs::FallocateFlags::empty(), 0, MANIFEST_BYTES)?;
        let records = Output::new(&dir.path().join("records"), plan.records)?;
        let offsets = Output::new(&dir.path().join("offsets"), plan.count * 8)?;
        let mut levels = Vec::new();
        for h in 0..=plan.padded.ilog2() {
            levels.push(Output::new(&dir.path().join(format!("level-{h}")), (plan.padded >> h) * 64)?);
        }
        Ok(Self { dir, manifest, records, offsets, levels, failed: false })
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
        tree.push_observing(record, |h, i, d| self.node(h, i, d))?;
        if self.failed {
            return Err("QF1 retained digest write failed");
        }
        Ok(())
    }
    pub(super) fn finish_tree(&mut self, tree: TreeBuilder<4>) -> Result<(TreeRoot, [Vec<[u8; 64]>; 4]), String> {
        let result = tree.finish_observing(|h, i, d| self.node(h, i, d))?;
        if self.failed {
            return Err("QF1 retained digest write failed".into());
        }
        Ok(result)
    }
    pub(super) fn publish(self, attempt: [u8; 32], roots: &[TreeRoot; 4], ticket: [u8; 32]) -> io::Result<PathBuf> {
        let count = roots[3].count();
        let padded = count.next_power_of_two();
        if self.offsets.used != count * 8 {
            return Err(io::Error::other("TRACE record count mismatch"));
        }
        self.records.seal()?;
        self.offsets.seal()?;
        for (h, level) in self.levels.into_iter().enumerate() {
            let expected = (padded >> h) * 64;
            if level.used != expected {
                return Err(io::Error::other("TRACE level length mismatch"));
            }
            if expected != 0 {
                level.seal()?;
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
        manifest.persist_noclobber(self.dir.path().join("manifest"))?;
        File::open(self.dir.path())?.sync_all()?;
        File::open(self.dir.path().parent().ok_or_else(|| io::Error::other("missing generation parent"))?)?.sync_all()?;
        Ok(self.dir.into_path())
    }
}

/// Read a sealed generation using the TRACE identity supplied by the Original.
pub struct RetainedTrace {
    dir: PathBuf,
    root: TreeRoot,
}

fn array<const N: usize>(file: &mut File) -> io::Result<[u8; N]> {
    let mut data = [0; N];
    file.read_exact(&mut data)?;
    Ok(data)
}

impl RetainedTrace {
    pub fn open(dir: &Path, expected: TreeRoot) -> io::Result<Self> {
        let mut file = File::open(dir.join("manifest"))?;
        if file.metadata()?.len() != MANIFEST_BYTES || &array::<8>(&mut file)? != MAGIC {
            return Err(io::Error::other("invalid QF1 TRACE manifest"));
        }
        let attempt = array(&mut file)?;
        let mut roots = [expected; 4];
        for (i, kind) in [TreeKind::Input, TreeKind::Answer, TreeKind::Readout, TreeKind::Trace].into_iter().enumerate() {
            let count = u64::from_le_bytes(array(&mut file)?);
            roots[i] = TreeRoot::from_claimed_digest(attempt, kind, count, array(&mut file)?).map_err(io::Error::other)?;
        }
        if roots[3] != expected
            || array::<32>(&mut file)? != kaspa_consensus_core::palw_qf1::ticket(roots.each_ref()).map_err(io::Error::other)?
        {
            return Err(io::Error::other("QF1 retained generation identity mismatch"));
        }
        Ok(Self { dir: dir.to_owned(), root: expected })
    }
    pub fn opening(&self, index: u64) -> io::Result<TraceOpening> {
        if index >= self.root.count() {
            return Err(io::Error::other("TRACE index outside Original"));
        }
        let mut offsets = File::open(self.dir.join("offsets"))?;
        offsets.seek(SeekFrom::Start(index.checked_mul(8).ok_or_else(|| io::Error::other("TRACE offset overflow"))?))?;
        let at = u64::from_le_bytes(array(&mut offsets)?);
        let mut records = File::open(self.dir.join("records"))?;
        records.seek(SeekFrom::Start(at))?;
        let header = array::<5>(&mut records)?;
        let len = u32::from_le_bytes(header[1..].try_into().unwrap()) as usize;
        if len > END_BYTES as usize - 5 {
            return Err(io::Error::other("oversized retained record"));
        }
        let mut record = header.to_vec();
        record.resize(5 + len, 0);
        records.read_exact(&mut record[5..])?;
        let mut siblings = Vec::new();
        for h in 0..self.root.count().next_power_of_two().ilog2() {
            let mut level = File::open(self.dir.join(format!("level-{h}")))?;
            let offset = ((index >> h) ^ 1).checked_mul(64).ok_or_else(|| io::Error::other("TRACE digest offset overflow"))?;
            level.seek(SeekFrom::Start(offset))?;
            siblings.push(array(&mut level)?);
        }
        if !self.root.verify_opening(index, &record, &siblings) {
            return Err(io::Error::other("retained TRACE opening differs from Original"));
        }
        Ok(TraceOpening { index, record, siblings })
    }
}
