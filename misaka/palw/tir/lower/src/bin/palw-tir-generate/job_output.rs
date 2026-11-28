//! Stream checked records to the private publication directory. The directory owner
//! makes the completed report and producer Readout visible together after verification.
use super::{BudgetWriter, ReadoutFile, ReadoutIo};
use serde_json::Value;
use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::Path,
};

pub(super) struct Records {
    writer: BudgetWriter<BufWriter<File>>,
}

impl Records {
    pub(super) fn open(path: &Path, budget: Option<u64>) -> io::Result<Self> {
        Ok(Self {
            writer: BudgetWriter {
                error: "job output byte budget exceeded",
                remaining: budget.unwrap_or(u64::MAX),
                inner: BufWriter::new(File::create_new(path)?),
            },
        })
    }

    pub(super) fn append(&mut self, index: usize, record: &Value, readout: Option<&mut ReadoutFile<'_>>) -> io::Result<()> {
        let producer = readout.and_then(|r| match &mut r.io {
            ReadoutIo::Write(rows, _) => Some(rows),
            ReadoutIo::Replay(_, _) => None,
        });
        // Rows and sealed records are written alternately. Transfer the remaining allowance
        // at each boundary so their combined staged size cannot exceed the job budget.
        if let Some(rows) = producer.as_ref() {
            self.writer.remaining = rows.remaining;
        }
        self.writer.write_all(if index == 0 { b"{\"records\":[" } else { b"," })?;
        serde_json::to_writer(&mut self.writer, record)?;
        if let Some(rows) = producer {
            rows.remaining = self.writer.remaining;
        }
        Ok(())
    }

    #[cfg(feature = "node-runtime")]
    pub(super) fn storage_sample(&self) -> Option<Value> {
        file_storage(self.writer.inner.get_ref(), self.writer.inner.buffer().len())
    }

    pub(super) fn close(mut self) -> io::Result<()> {
        self.writer.inner.flush()
    }
}

#[cfg(feature = "node-runtime")]
pub(super) fn file_storage(file: &File, buffered: usize) -> Option<Value> {
    let metadata = file.metadata().ok()?;
    #[cfg(unix)]
    let allocated = {
        use std::os::unix::fs::MetadataExt;
        metadata.blocks().checked_mul(512)
    };
    #[cfg(not(unix))]
    let allocated: Option<u64> = None;
    Some(serde_json::json!({"logical_bytes":metadata.len().checked_add(buffered as u64)?,
                            "buffered_bytes":buffered,"allocated_bytes":allocated}))
}

pub(super) fn finish(path: &Path, readout: Option<&Path>, budget: Option<u64>, metadata: &Value) -> io::Result<()> {
    let file = File::options().append(true).open(path)?;
    let mut remaining = budget.unwrap_or(u64::MAX);
    for used in [file.metadata()?.len(), readout.map(std::fs::metadata).transpose()?.map_or(0, |m| m.len())] {
        remaining = remaining.checked_sub(used).ok_or_else(|| io::Error::other("job output byte budget exceeded"))?;
    }
    let mut writer = BudgetWriter { inner: BufWriter::new(file), remaining, error: "job output byte budget exceeded" };
    writer.write_all(b"]")?;
    for (name, value) in metadata.as_object().ok_or_else(|| io::Error::other("invalid job metadata"))? {
        writer.write_all(b",")?;
        serde_json::to_writer(&mut writer, name)?;
        writer.write_all(b":")?;
        serde_json::to_writer(&mut writer, value)?;
    }
    writer.write_all(b"}")?;
    writer.flush()
}
