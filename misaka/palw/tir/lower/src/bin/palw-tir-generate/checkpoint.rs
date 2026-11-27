//! Private prefill restart files. The job digest includes the native byte order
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

pub fn binding(a: &Args, record: &serde_json::Value, ids: &[u32]) -> Vec<u8> {
    let fields = serde_json::json!([
        "PALW-local-prefill-v1",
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

pub fn save(
    path: &Path,
    binding: &[u8],
    entries: &[serde_json::Value],
    exec: &mut DecoderSession<'_>,
    control: &ExecutionControl,
    budget: u64,
) -> Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    let mut output = Checked::new(BufWriter::new(BudgetWriter { inner: file.as_file_mut(), remaining: budget }));
    output.write_all(binding)?;
    output.write_all(&exec.pos().to_le_bytes())?;
    for entry in entries {
        output.write_all(&entry["tiles"].as_u64().ok_or("invalid checkpoint tile count")?.to_le_bytes())?;
        output.write_all(entry["root"].as_str().ok_or("invalid checkpoint trace")?.as_bytes())?;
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
    exec: DecoderSession<'a>,
    control: &ExecutionControl,
) -> Result<(DecoderSession<'a>, Vec<serde_json::Value>)> {
    let mut input = Checked::new(BufReader::new(File::open(path)?));
    let mut saved = [0; 64];
    input.read_exact(&mut saved)?;
    if binding != saved {
        return Err("prefill checkpoint belongs to another job or role".into());
    }
    let mut count = [0; 4];
    input.read_exact(&mut count)?;
    let count = u32::from_le_bytes(count);
    if count == 0 || count as usize >= input_len {
        return Err("invalid prefill checkpoint position".into());
    }
    let mut entries = Vec::new();
    for pos in 0..count {
        control.check()?;
        let mut tiles = [0; 8];
        let mut root = [0; 128];
        input.read_exact(&mut tiles)?;
        input.read_exact(&mut root)?;
        entries.push(serde_json::json!({"position":pos,"tiles":u64::from_le_bytes(tiles),"root":std::str::from_utf8(&root)?}));
    }
    let exec = exec.restore_prefill_state(count, &mut input, &|| check(control)).map_err(|e| e.to_string())?;
    let mut digest = [0; 32];
    input.stream.read_exact(&mut digest)?;
    if digest != input.hash.finalize().as_bytes() || input.stream.read(&mut [0])? != 0 {
        return Err("prefill checkpoint checksum or length mismatch".into());
    }
    Ok((exec, entries))
}
