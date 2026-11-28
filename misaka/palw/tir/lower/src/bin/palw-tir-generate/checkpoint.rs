//! Private decoder restart files. The job digest includes the native byte order
//! of the KV payload. The trailing digest detects partial or damaged files.
use super::*;
use std::fs::File;
use std::io;

struct Checked<T> {
    stream: T,
    hash: blake2b_simd::State,
}

impl<T> Checked<T> {
    fn new(stream: T) -> Self {
        Self { stream, hash: blake2b_simd::Params::new().hash_length(32).to_state() }
    }
}
impl<T: Read> Read for Checked<T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.stream.read(buf)?;
        self.hash.update(&buf[..n]);
        Ok(n)
    }
}
impl<T: Write> Write for Checked<T> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.stream.write(buf)?;
        self.hash.update(&buf[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn binding(a: &Args, record: &serde_json::Value, ids: &[u32], decode: bool) -> Vec<u8> {
    let fields = serde_json::json!([
        if decode { "PALW-local-decisions-v1" } else { "PALW-local-prefill-v1" },
        cfg!(target_endian = "little"),
        a.expect_decoder,
        record["attempt"],
        ids,
        a.new_tokens,
        a.eos,
        a.replay_readout.is_some()
    ]);
    blake2b_simd::blake2b(&serde_json::to_vec(&fields).unwrap()).as_bytes().to_vec()
}

pub struct Capture {
    path: PathBuf,
    binding: Vec<u8>,
    budget: u64,
    prefill_position: Option<u32>,
    decode_decision: Option<u32>,
    observed_rows: blake2b_simd::State,
    start_row: u64,
    completed_record: bool,
}

impl Capture {
    pub fn new(args: &Args, record: &serde_json::Value, ids: &[u32], start_row: u64) -> Option<Self> {
        let path = args.save_prefill.clone().or_else(|| args.save_decode.clone())?;
        Some(Self {
            path,
            binding: binding(args, record, ids, args.save_decode.is_some()),
            budget: args.checkpoint_budget_bytes.unwrap_or(u64::MAX),
            prefill_position: args.prefill_position.map(|n| n.get()),
            decode_decision: args.decode_decision.map(|n| n.get()),
            observed_rows: blake2b_simd::Params::new().hash_length(32).to_state(),
            start_row,
            completed_record: false,
        })
    }

    pub fn completed(path: PathBuf, binding: Vec<u8>, start_row: u64, budget: u64) -> Self {
        Self {
            path,
            binding,
            budget,
            prefill_position: None,
            decode_decision: None,
            observed_rows: blake2b_simd::Params::new().hash_length(32).to_state(),
            start_row,
            completed_record: true,
        }
    }

    pub fn seal(
        &self,
        positions: &[serde_json::Value],
        decisions: &[u32],
        writer: &ReadoutFile<'_>,
        exec: &mut DecoderSession<'_>,
        control: &ExecutionControl,
    ) -> Result<u64> {
        let file = match &writer.io {
            ReadoutIo::Write(w, _) => w.inner.reopen()?,
            ReadoutIo::Replay(reader, _) => {
                reader.get_ref().regular().ok_or("saving replay decision rows requires seekable Readout")?.try_clone()?
            }
        };
        let offset = self.start_row.checked_mul(u64::from(writer.source.width) * 4).ok_or("Readout offset overflow")?;
        let rows = CheckpointRows { file, offset };
        save(
            &self.path,
            &self.binding,
            positions,
            decisions,
            Some(DecisionRows { source: Checked::new(rows), width: writer.source.width, expected: self.observed_rows.finalize() }),
            exec,
            control,
            self.budget,
            self.completed_record,
        )
    }

    pub fn record_restored_row(&mut self, bytes: &[u8]) {
        self.observed_rows.update(bytes);
    }

    pub fn observe(
        &mut self,
        exec: &mut DecoderSession<'_>,
        positions: &[serde_json::Value],
        generated: &[u32],
        decision: bool,
        checked_token: impl FnOnce(u32) -> std::result::Result<u32, String>,
        writer: &ReadoutFile<'_>,
        control: &ExecutionControl,
    ) -> Result<()> {
        if self.completed_record {
            if decision {
                self.record_restored_row(&writer.row);
            }
            return Ok(());
        }
        if self.prefill_position == Some(exec.pos()) {
            save(&self.path, &self.binding, positions, &[], None, exec, control, self.budget, false)?;
            eprintln!("saved decoder prefill positions={}", exec.pos());
            return Ok(());
        }
        let Some(target) = self.decode_decision else { return Ok(()) };
        if !decision || generated.len() >= target as usize {
            return Ok(());
        }
        let count = generated.len() + 1;
        // Save one identity for all rows observed by this worker. When copying
        // the prefix into its checkpoint, verify those actual bytes in the same pass.
        self.observed_rows.update(&writer.row);
        if count == target as usize {
            let mut decisions = generated.to_vec();
            decisions.push(checked_token(greedy(exec))?);
            self.seal(positions, &decisions, writer, exec, control)?;
            eprintln!("saved decoder decisions={count}");
        }
        Ok(())
    }
}

// A duplicated file descriptor shares the live replay cursor. Positional reads keep
// its BufReader valid and bind the copy to the inode that supplied the submitted rows.
struct CheckpointRows {
    file: File,
    offset: u64,
}

impl Read for CheckpointRows {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        #[cfg(unix)]
        {
            let n = std::os::unix::fs::FileExt::read_at(&self.file, buf, self.offset)?;
            self.offset = self.offset.checked_add(n as u64).ok_or_else(|| io::Error::other("Readout offset overflow"))?;
            Ok(n)
        }
        #[cfg(not(unix))]
        Err(io::Error::new(io::ErrorKind::Unsupported, "job publication requires Unix"))
    }
}

struct DecisionRows {
    source: Checked<CheckpointRows>,
    width: u32,
    expected: blake2b_simd::Hash,
}

// Binding (64), position count (4), final checksum (32). Every position has an
// 8-byte tile count and a 128-byte hexadecimal root. Decisions also store a tile
// index, token ID and one full i32 Readout row.
fn record_bytes(positions: usize, decisions: usize, width: u32) -> u128 {
    100 + positions as u128 * 136 + decisions as u128 * (12 + u128::from(width) * 4)
}

pub fn check_record_space(
    a: &Args,
    plan: &TirPlan,
    input: usize,
    width: u32,
    batch_remaining: Option<u64>,
    selected: bool,
) -> std::result::Result<(), String> {
    let at_decision = |n: usize| input.checked_sub(1).and_then(|prefix| prefix.checked_add(n)).ok_or("checkpoint position overflow");
    if let Some(remaining) = batch_remaining {
        let n = if a.eos.is_some() { 1 } else { a.new_tokens };
        let required = record_bytes(at_decision(n)?, n, width);
        if required > u128::from(remaining) {
            return Err(format!(
                "batch checkpoint budget exceeded before record execution: need at least {required} bytes, {remaining} remaining"
            ));
        }
    }
    if selected && let Some(budget) = a.checkpoint_budget_bytes {
        let (positions, decisions) = if let Some(pos) = a.prefill_position {
            (pos.get() as usize, 0)
        } else if let Some(n) = a.decode_decision.filter(|n| a.eos.is_none() || n.get() == 1) {
            (at_decision(n.get() as usize)?, n.get() as usize)
        } else {
            // EOS may end this run before the requested snapshot.
            return Ok(());
        };
        let pos = u32::try_from(positions).map_err(|_| "checkpoint position exceeds u32")?;
        let state = misaka_palw_tir_exec::readout::decoder_checkpoint_state_bytes(plan, pos).map_err(|e| e.to_string())?;
        let required = record_bytes(positions, decisions, width) + state;
        if required > u128::from(budget) {
            return Err(format!(
                "position checkpoint budget exceeded before record execution: need {required} bytes, {budget} remaining"
            ));
        }
    }
    Ok(())
}

fn save(
    path: &Path,
    binding: &[u8],
    entries: &[serde_json::Value],
    decisions: &[u32],
    mut rows: Option<DecisionRows>,
    exec: &mut DecoderSession<'_>,
    control: &ExecutionControl,
    budget: u64,
    completed: bool,
) -> Result<u64> {
    control.check()?;
    let width = rows.as_ref().map_or(0, |r| r.width);
    let core_bytes = if completed { 0 } else { exec.prefill_state_bytes()? };
    let required = record_bytes(entries.len(), decisions.len(), width) + core_bytes;
    let budget_error = if completed { "batch checkpoint budget exceeded" } else { "position checkpoint budget exceeded" };
    if required > u128::from(budget) {
        return Err(format!("{budget_error} before writing: need {required} bytes, {budget} remaining").into());
    }
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    // Batch::open already reclaims abandoned record writes under its directory lease.
    // A standalone snapshot instead needs a recoverable stage associated with its own destination.
    let stage;
    let mut file = if completed {
        tempfile::Builder::new().prefix(".palw-batch-pending-").tempfile_in(parent)?
    } else {
        stage = publication::stage(path)?;
        tempfile::NamedTempFile::new_in(stage.path())?
    };
    let mut output = Checked::new(BufWriter::new(BudgetWriter { error: budget_error, inner: file.as_file_mut(), remaining: budget }));
    output.write_all(binding)?;
    output.write_all(&exec.pos().to_le_bytes())?;
    let mut decision = 0;
    let mut row = vec![0; rows.as_ref().map_or(0, |r| r.width as usize * 4)];
    for entry in entries {
        control.check()?;
        output.write_all(&entry["tiles"].as_u64().ok_or("invalid checkpoint tile count")?.to_le_bytes())?;
        output.write_all(entry["root"].as_str().ok_or("invalid checkpoint trace")?.as_bytes())?;
        if let Some(first) = entry["readout_first_tile"].as_u64() {
            output.write_all(&first.to_le_bytes())?;
            output.write_all(&decisions.get(decision).ok_or("missing decision")?.to_le_bytes())?;
            rows.as_mut().ok_or("missing Readout")?.source.read_exact(&mut row)?;
            output.write_all(&row)?;
            decision += 1;
        }
    }
    if decision != decisions.len() {
        return Err("checkpoint decision count mismatch".into());
    }
    if rows.is_some_and(|r| r.source.hash.finalize() != r.expected) {
        return Err("Readout changed while saving decoder checkpoint".into());
    }
    if !completed {
        exec.write_prefill_state(&mut output, &|| check(control)).map_err(|e| e.to_string())?;
    }
    output.stream.write_all(output.hash.finalize().as_bytes())?;
    output.flush()?;
    drop(output);
    file.as_file().sync_all()?;
    control.check()?;
    let bytes = file.as_file().metadata()?.len();
    if u128::from(bytes) != required {
        return Err("checkpoint size differs from serialized layout".into());
    }
    file.persist_noclobber(path)?;
    File::open(parent)?.sync_all()?;
    Ok(bytes)
}

fn check(control: &ExecutionControl) -> misaka_palw_tir::TirResult<()> {
    control.check().map_err(|e| misaka_palw_tir::TirError::new(misaka_palw_tir::TirErrorKind::Operand, e))
}

pub fn load<'a>(
    path: &Path,
    binding: &[u8],
    input_len: usize,
    generation_limit: Option<usize>,
    completed: bool,
    width: u32,
    exec: DecoderSession<'a>,
    control: &ExecutionControl,
    mut consume: impl FnMut(u32, serde_json::Value, Option<(u32, &[u8])>) -> std::result::Result<(), String>,
) -> Result<DecoderSession<'a>> {
    let mut input = Checked::new(BufReader::new(InputFile::open(path, control)?));
    let mut saved = [0; 64];
    input.read_exact(&mut saved)?;
    if binding != saved {
        return Err("decoder checkpoint belongs to another job or role".into());
    }
    let mut count = [0; 4];
    input.read_exact(&mut count)?;
    let count = u32::from_le_bytes(count);
    let allowed = match generation_limit {
        None => (count as usize) < input_len,
        Some(limit) => (count as usize) >= input_len && (count as usize - input_len) < limit,
    };
    if count == 0 || !allowed {
        return Err("invalid decoder checkpoint position".into());
    }
    let mut row = Vec::new();
    for pos in 0..count {
        control.check()?;
        let mut tiles = [0; 8];
        let mut root = [0; 128];
        input.read_exact(&mut tiles)?;
        input.read_exact(&mut root)?;
        let mut entry = serde_json::json!({"position":pos,"tiles":u64::from_le_bytes(tiles),"root":std::str::from_utf8(&root)?});
        let decision = if pos as usize >= input_len - 1 {
            let mut first = [0; 8];
            let mut id = [0; 4];
            input.read_exact(&mut first)?;
            input.read_exact(&mut id)?;
            row.resize(width as usize * 4, 0);
            input.read_exact(&mut row)?;
            entry["readout_first_tile"] = u64::from_le_bytes(first).into();
            Some((u32::from_le_bytes(id), row.as_slice()))
        } else {
            None
        };
        consume(pos, entry, decision)?;
    }
    let exec =
        if completed { exec } else { exec.restore_prefill_state(count, &mut input, &|| check(control)).map_err(|e| e.to_string())? };
    let mut digest = [0; 32];
    input.stream.read_exact(&mut digest)?;
    if digest != input.hash.finalize().as_bytes() || input.stream.read(&mut [0])? != 0 {
        return Err("decoder checkpoint checksum or length mismatch".into());
    }
    Ok(exec)
}

/// An exclusively used private directory. A committed record contains only
/// replay material, so recovery never reserves a second copy of the finished KV.
pub struct Batch {
    dir: PathBuf,
    _lease: File,
    pub remaining: u64,
}

impl Batch {
    pub fn open(dir: &Path, budget: u64, control: &ExecutionControl) -> Result<Self> {
        let mut create = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            create.mode(0o700);
        }
        match create.create(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        if !dir.symlink_metadata()?.is_dir() {
            return Err("batch checkpoint path must be a directory".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = dir.metadata()?;
            // The worker trusts cached numerical state. Another account must not be able to replace entries.
            if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
                return Err("batch checkpoint directory must be owned by this user and writable only by its owner".into());
            }
        }
        let lease = File::open(dir)?;
        if !publication::lock(&lease)? {
            return Err("batch checkpoint directory in use".into());
        }
        let marker = dir.join(".palw-record-cache-v1");
        if !marker.try_exists()? {
            if dir.read_dir()?.next().is_some() {
                return Err("batch checkpoint directory must be empty on first use".into());
            }
            File::options().write(true).create_new(true).open(&marker)?.sync_all()?;
            lease.sync_all()?;
        }
        if !marker.symlink_metadata()?.is_file() {
            return Err("invalid batch cache marker".into());
        }
        let mut remaining = budget;
        for entry in dir.read_dir()? {
            control.check()?;
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_str().ok_or("unexpected file in batch checkpoint directory")?;
            if name == ".palw-record-cache-v1" {
                continue;
            }
            if !entry.file_type()?.is_file() {
                return Err("unexpected entry in batch checkpoint directory".into());
            }
            if name.starts_with(".palw-batch-pending-") {
                std::fs::remove_file(entry.path())?;
                continue;
            }
            if !name.strip_suffix(".record").is_some_and(|s| s.len() == 128 && s.bytes().all(|b| b.is_ascii_hexdigit())) {
                return Err("batch checkpoint directory must be dedicated to record files".into());
            }
            remaining = remaining.checked_sub(entry.metadata()?.len()).ok_or("batch checkpoint budget exceeded")?;
        }
        Ok(Self { dir: dir.to_owned(), _lease: lease, remaining })
    }

    pub fn location(&self, a: &Args, record: &serde_json::Value, ids: &[u32]) -> (PathBuf, Vec<u8>) {
        let key = blake2b_simd::Params::new().key(b"PALW-local-completed-record-v1").hash(&binding(a, record, ids, true));
        (self.dir.join(format!("{}.record", key.to_hex())), key.as_bytes().to_vec())
    }
}
