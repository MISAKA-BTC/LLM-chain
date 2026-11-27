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

pub struct Capture<'a> {
    path: &'a Path,
    binding: Vec<u8>,
    budget: u64,
    prefill_position: Option<u32>,
    decode_decision: Option<u32>,
    submitted_rows: Option<&'a Path>,
    observed_rows: blake2b_simd::State,
}

impl<'a> Capture<'a> {
    pub fn new(args: &'a Args, record: &serde_json::Value, ids: &[u32]) -> Option<Self> {
        Some(Self {
            path: args.save_prefill.as_deref().or(args.save_decode.as_deref())?,
            binding: binding(args, record, ids, args.save_decode.is_some()),
            budget: args.checkpoint_budget_bytes.unwrap_or(u64::MAX),
            prefill_position: args.prefill_position.map(|n| n.get()),
            decode_decision: args.decode_decision.map(|n| n.get()),
            submitted_rows: args.replay_readout.as_deref(),
            observed_rows: blake2b_simd::Params::new().hash_length(32).to_state(),
        })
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
        writer: &ReadoutFile<'_>,
        control: &ExecutionControl,
    ) -> Result<()> {
        use std::io::{Seek, SeekFrom};
        if self.prefill_position == Some(exec.pos()) {
            save(self.path, &self.binding, positions, &[], None, exec, control, self.budget)?;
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
            decisions.push(greedy(exec));
            let mut rows = match &writer.io {
                ReadoutIo::Write(w, _) => w.inner.reopen()?,
                ReadoutIo::Replay(..) => File::open(self.submitted_rows.ok_or("missing submitted Readout")?)?,
            };
            rows.seek(SeekFrom::Start(0))?;
            save(
                self.path,
                &self.binding,
                positions,
                &decisions,
                Some(DecisionRows { source: Checked::new(rows), width: writer.source.width, expected: self.observed_rows.finalize() }),
                exec,
                control,
                self.budget,
            )?;
            eprintln!("saved decoder decisions={count}");
        }
        Ok(())
    }
}

struct DecisionRows {
    source: Checked<File>,
    width: u32,
    expected: blake2b_simd::Hash,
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
) -> Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    let mut output = Checked::new(BufWriter::new(BudgetWriter { inner: file.as_file_mut(), remaining: budget }));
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
    exec.write_prefill_state(&mut output, &|| check(control)).map_err(|e| e.to_string())?;
    output.stream.write_all(output.hash.finalize().as_bytes())?;
    output.flush()?;
    drop(output);
    file.as_file().sync_all()?;
    control.check()?;
    file.persist_noclobber(path)?;
    File::open(parent)?.sync_all()?;
    Ok(())
}

fn check(control: &ExecutionControl) -> misaka_palw_tir::TirResult<()> {
    control.check().map_err(|e| misaka_palw_tir::TirError::new(misaka_palw_tir::TirErrorKind::Operand, e))
}

pub fn load<'a>(
    path: &Path,
    binding: &[u8],
    input_len: usize,
    generation_limit: Option<usize>,
    width: u32,
    exec: DecoderSession<'a>,
    control: &ExecutionControl,
    mut consume: impl FnMut(u32, serde_json::Value, Option<(u32, &[u8])>) -> std::result::Result<(), String>,
) -> Result<DecoderSession<'a>> {
    let mut input = Checked::new(BufReader::new(File::open(path)?));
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
    let exec = exec.restore_prefill_state(count, &mut input, &|| check(control)).map_err(|e| e.to_string())?;
    let mut digest = [0; 32];
    input.stream.read_exact(&mut digest)?;
    if digest != input.hash.finalize().as_bytes() || input.stream.read(&mut [0])? != 0 {
        return Err("decoder checkpoint checksum or length mismatch".into());
    }
    Ok(exec)
}
