//! Transient canonical body records. Stop fixes the leaf count before replay.
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::fs::File;
use std::io::Read;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::io::{BufReader, BufWriter, Seek, Write};

// Largest TirValue envelope: 5 framing bytes, 18 coordinate bytes, 64 i32 lanes.
const MAX_RECORD: usize = 5 + 18 + 64 * 4;
const IO_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy)]
pub(super) struct SpoolPlan {
    limit: usize,
}

impl SpoolPlan {
    pub(super) fn new(bytes: u64, budget: usize) -> Result<Self, String> {
        if bytes > budget as u64 {
            return Err(format!("QF1 body spool reservation requires {bytes} bytes; provided {budget}"));
        }
        Ok(Self { limit: bytes as usize })
    }
    fn on_disk(self) -> bool {
        cfg!(any(target_os = "linux", target_os = "macos")) && self.limit > IO_BYTES
    }
    pub(super) fn file_bytes(self) -> u64 {
        if self.on_disk() { self.limit as u64 } else { 0 }
    }
    pub(super) fn host_bytes(self) -> u64 {
        if self.on_disk() { (IO_BYTES + MAX_RECORD + 2 * size_of::<blake2b_simd::State>()) as u64 } else { self.limit as u64 }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TraceSpoolUsage {
    pub reserved_bytes: u64,
    pub written_bytes: u64,
    pub file_backed: bool,
    /// True when the spool occupies the prefix of the retained records file.
    pub shares_retained_records: bool,
    /// Additional filesystem blocks charged to the spool, excluding retained files.
    pub allocated_file_bytes: Option<u64>,
}

/// Successful data reads from the producer's spool file. The OS can serve them from cache.
#[derive(Clone, Copy, Debug, Default)]
pub struct SpoolReadTimings {
    pub bytes: u64,
    pub reads: u64,
    pub file_read: std::time::Duration,
    pub checksum: std::time::Duration,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
struct CheckedReader {
    file: std::io::Take<File>,
    digest: blake2b_simd::State,
    timings: SpoolReadTimings,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Read for CheckedReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let start = std::time::Instant::now();
        let n = self.file.read(buf)?;
        if n > 0 {
            self.timings.file_read += start.elapsed();
            let hash_start = std::time::Instant::now();
            self.digest.update(&buf[..n]);
            self.timings.checksum += hash_start.elapsed();
            self.timings.bytes += n as u64;
            self.timings.reads += 1;
        }
        Ok(n)
    }
}

enum Storage {
    Memory(Vec<u8>),
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    File(BufWriter<File>, Box<blake2b_simd::State>),
}

pub(super) struct BodySpool {
    storage: Storage,
    shares_retained_records: bool,
    allocated_file_bytes: Option<u64>,
    limit: usize,
    used: usize,
}

pub(super) struct Mark {
    used: usize,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    digest: Option<Box<blake2b_simd::State>>,
}

impl BodySpool {
    pub(super) fn open(plan: SpoolPlan, _archive: Option<&super::archive::Writer>) -> Result<Self, String> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if plan.on_disk() {
            let (file, allocated_file_bytes) = if let Some(archive) = _archive {
                (archive.spool_handle().map_err(|e| e.to_string())?, Some(0))
            } else {
                let file = tempfile::tempfile().map_err(|e| format!("QF1 create trace spool: {e}"))?;
                super::super::storage::reserve_file(&file, plan.limit as u64)
                    .map_err(|e| format!("QF1 reserve {} trace spool bytes: {e}", plan.limit))?;
                let allocated = super::super::storage::allocated_file_bytes(&file);
                (file, allocated)
            };
            return Ok(Self {
                storage: Storage::File(BufWriter::with_capacity(IO_BYTES, file), Box::new(blake2b_simd::State::new())),
                allocated_file_bytes,
                shares_retained_records: _archive.is_some(),
                limit: plan.limit,
                used: 0,
            });
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(plan.limit).map_err(|_| "QF1 reserve trace memory")?;
        Ok(Self {
            storage: Storage::Memory(bytes),
            shares_retained_records: false,
            allocated_file_bytes: Some(0),
            limit: plan.limit,
            used: 0,
        })
    }

    pub(super) fn usage(&self) -> TraceSpoolUsage {
        TraceSpoolUsage {
            allocated_file_bytes: self.allocated_file_bytes,
            shares_retained_records: self.shares_retained_records,
            reserved_bytes: self.limit as u64,
            written_bytes: self.used as u64,
            file_backed: !matches!(self.storage, Storage::Memory(_)),
        }
    }

    pub(super) fn mark(&self) -> Mark {
        Mark {
            used: self.used,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            digest: match &self.storage {
                Storage::File(_, hash) => Some(hash.clone()),
                Storage::Memory(_) => None,
            },
        }
    }

    pub(super) fn rewind_to(&mut self, mark: Mark) -> Result<(), String> {
        match &mut self.storage {
            Storage::Memory(bytes) => bytes.truncate(mark.used),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Storage::File(writer, digest) => {
                writer.seek(std::io::SeekFrom::Start(mark.used as u64)).map_err(|e| format!("QF1 restore body spool: {e}"))?;
                *digest = mark.digest.ok_or("missing QF1 body checksum checkpoint")?;
            }
        }
        self.used = mark.used;
        Ok(())
    }

    pub(super) fn push(&mut self, record: &[u8]) -> Result<(), &'static str> {
        let next = self.used.checked_add(record.len()).ok_or("QF1 body spool size overflow")?;
        if record.len() > MAX_RECORD || next > self.limit {
            return Err("QF1 producer trace exceeds body spool reservation");
        }
        match &mut self.storage {
            Storage::Memory(bytes) => bytes.extend_from_slice(record),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Storage::File(file, digest) => {
                file.write_all(record).map_err(|_| "QF1 write trace spool")?;
                digest.update(record);
            }
        }
        self.used = next;
        Ok(())
    }

    pub(super) fn replay(
        self,
        count: u64,
        push: impl FnMut(&[u8]) -> Result<(), &'static str>,
    ) -> Result<Option<SpoolReadTimings>, String> {
        match self.storage {
            Storage::Memory(bytes) => replay(bytes.as_slice(), count, push).map(|()| None),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Storage::File(writer, expected) => {
                let mut file = writer.into_inner().map_err(|e| format!("QF1 flush trace spool: {e}"))?;
                file.rewind().map_err(|e| format!("QF1 rewind trace spool: {e}"))?;
                let mut reader = CheckedReader {
                    file: file.take(self.used as u64),
                    digest: blake2b_simd::State::new(),
                    timings: SpoolReadTimings::default(),
                };
                replay(BufReader::with_capacity(IO_BYTES, &mut reader), count, push)?;
                if reader.digest.finalize() != expected.finalize() {
                    return Err("QF1 body spool checksum mismatch".into());
                }
                Ok(Some(reader.timings))
            }
        }
    }
}

fn replay(mut source: impl Read, count: u64, mut push: impl FnMut(&[u8]) -> Result<(), &'static str>) -> Result<(), String> {
    let mut record = [0; MAX_RECORD];
    for _ in 0..count {
        source.read_exact(&mut record[..5]).map_err(|e| format!("QF1 read trace header: {e}"))?;
        let length = u32::from_le_bytes(record[1..5].try_into().unwrap()) as usize;
        let payload = record[5..].get_mut(..length).ok_or("QF1 oversized spool record")?;
        source.read_exact(payload).map_err(|e| format!("QF1 read trace payload: {e}"))?;
        push(&record[..5 + length])?;
    }
    if source.read(&mut record[..1]).map_err(|e| format!("QF1 read trace tail: {e}"))? != 0 {
        return Err("QF1 extra body spool records".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_body_replays_exact_bytes_for_both_sizes() {
        let mut record = [0xa7; MAX_RECORD];
        record[1..5].copy_from_slice(&((MAX_RECORD - 5) as u32).to_le_bytes());
        for count in [1, 512] {
            let plan = SpoolPlan::new(count * MAX_RECORD as u64, 1 << 20).unwrap();
            if plan.on_disk() {
                assert!(plan.host_bytes() < plan.limit as u64);
            }
            let mut spool = BodySpool::open(plan, None).unwrap();
            for i in 0..count {
                record[5..13].copy_from_slice(&i.to_le_bytes());
                spool.push(&record).unwrap();
            }
            assert!(spool.push(&record).is_err());
            let mut index = 0u64;
            let timings = spool
                .replay(count, |bytes| {
                    record[5..13].copy_from_slice(&index.to_le_bytes());
                    assert_eq!(bytes, record);
                    index += 1;
                    Ok(())
                })
                .unwrap();
            assert_eq!(index, count);
            assert_eq!(timings.is_some(), plan.on_disk());
            if let Some(io) = timings {
                assert_eq!(io.bytes, count * MAX_RECORD as u64);
                assert!(io.reads > 0 && io.reads < count);
            }
        }
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn same_length_disk_corruption_fails_seal() {
        let mut spool = BodySpool::open(SpoolPlan::new(512 * MAX_RECORD as u64, 1 << 20).unwrap(), None).unwrap();
        spool.push(&[1, 1, 0, 0, 0, 17]).unwrap();
        let Storage::File(writer, _) = &mut spool.storage else { panic!("expected disk spool") };
        writer.flush().unwrap();
        writer.get_mut().rewind().unwrap();
        writer.get_mut().write_all(&[2]).unwrap();
        assert_eq!(spool.replay(1, |_| Ok(())).unwrap_err(), "QF1 body spool checksum mismatch");
    }

    #[test]
    fn rewind_failed_position_preserves_prior_records_and_checksum() {
        for limit in [512, 2 * IO_BYTES] {
            let mut spool = BodySpool::open(SpoolPlan::new(limit as u64, limit).unwrap(), None).unwrap();
            let prefix = [0, 0, 0, 0, 0];
            let accepted = [1, 1, 0, 0, 0, 42];
            spool.push(&prefix).unwrap();
            let mark = spool.mark();
            for _ in 0..(limit - prefix.len()) / accepted.len() {
                spool.push(&[1, 1, 0, 0, 0, 255]).unwrap();
            }
            spool.rewind_to(mark).unwrap();
            spool.push(&accepted).unwrap();
            assert_eq!(spool.usage().written_bytes, (prefix.len() + accepted.len()) as u64);
            let mut records = Vec::new();
            spool
                .replay(2, |r| {
                    records.push(r.to_vec());
                    Ok(())
                })
                .unwrap();
            assert_eq!(records, [prefix.to_vec(), accepted.to_vec()]);
        }
    }

    #[test]
    fn malformed_body_cannot_be_sealed() {
        for body in [&[1, 0][..], &[1, 2, 0, 0, 0, 42], &[1, 255, 255, 255, 255], &[1, 0, 0, 0, 0, 42]] {
            assert!(replay(body, 1, |_| Ok(())).is_err());
        }
    }
}
