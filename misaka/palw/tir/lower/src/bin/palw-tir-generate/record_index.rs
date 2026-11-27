//! Replay a regular JSON file one checked record at a time. Keep the open inode and a
//! digest of each originally observed object so in-place edits cannot change later jobs.
use super::{Args, ExecutionControl, InputFile};
#[cfg(feature = "node-runtime")]
use misaka_palw_tir_exec::shared_pool::GrowingScratch;
use serde::{
    Deserializer,
    de::{self, DeserializeOwned, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Value, value::RawValue};
use std::{
    cell::Cell,
    fmt,
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};

pub(super) struct JobBatch<R> {
    pub records: R,
    pub decoder_spec: Option<Value>,
    pub readout: Value,
}

struct Span {
    start: u64,
    len: usize,
    digest: [u8; 32],
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    blake2b_simd::Params::new().hash_length(32).hash(bytes).as_bytes().try_into().expect("32-byte BLAKE2b")
}

pub(super) struct Records {
    file: File,
    spans: Vec<Span>,
    #[cfg(feature = "node-runtime")]
    _scratch: Option<GrowingScratch>,
}

impl Records {
    pub fn len(&self) -> usize {
        self.spans.len()
    }

    pub fn parse<T: DeserializeOwned>(&mut self, index: usize, control: &ExecutionControl) -> Result<T, String> {
        control.check()?;
        let span = &self.spans[index];
        self.file.seek(SeekFrom::Start(span.start)).map_err(|e| e.to_string())?;
        let mut bytes = vec![0; span.len];
        for chunk in bytes.chunks_mut(64 << 10) {
            control.check()?;
            self.file.read_exact(chunk).map_err(|e| format!("reading indexed record {index}: {e}"))?;
        }
        if digest(&bytes) != span.digest {
            return Err(format!("input record {index} changed since the batch was opened"));
        }
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())
    }
}

// Tee nonseekable input into an anonymous file before buffering the JSON reader.
// Both kinds of input then use the same checked offsets and per-record digest.
struct IndexSource<'a> {
    input: InputFile,
    spool: Option<File>,
    remaining: &'a mut u64,
    #[cfg(feature = "node-runtime")]
    args: &'a Args,
    #[cfg(feature = "node-runtime")]
    scratch: Option<GrowingScratch>,
}

impl Read for IndexSource<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.input.read(buf)?;
        if let Some(spool) = &mut self.spool {
            let left = self.remaining.checked_sub(n as u64).ok_or_else(|| io::Error::other("input spool byte budget exceeded"))?;
            #[cfg(feature = "node-runtime")]
            if let Some(scratch) = &mut self.scratch {
                scratch.grow(n as u64).map_err(|e| {
                    super::report_pool_refusal(self.args, "input_spool", &e);
                    io::Error::new(e.kind(), format!("input spool scratch reservation: {e}"))
                })?;
            }
            spool.write_all(&buf[..n])?;
            *self.remaining = left;
        }
        Ok(n)
    }
}

struct Counted<'a, R> {
    inner: R,
    end: &'a Cell<u64>,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(bytes)?;
        self.end.set(self.end.get() + n as u64);
        Ok(n)
    }
}

struct Array<'a> {
    end: &'a Cell<u64>,
    sequences: bool,
}

impl<'de> DeserializeSeed<'de> for Array<'_> {
    type Value = Vec<Span>;
    fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
        de.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Array<'_> {
    type Value = Vec<Span>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(if self.sequences { "an array of token sequences" } else { "an array of job objects" })
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut spans = Vec::new();
        while let Some(raw) = seq.next_element::<Box<RawValue>>()? {
            let bytes = raw.get().as_bytes();
            if self.sequences && bytes.first() != Some(&b'[') {
                return Err(de::Error::custom("expected an array of token ids"));
            }
            if !self.sequences && bytes.first() != Some(&b'{') {
                return Err(de::Error::custom("job record must be an object"));
            }
            // JSON objects and arrays end at the last consumed delimiter.
            let start = self.end.get().checked_sub(bytes.len() as u64).ok_or_else(|| de::Error::custom("invalid record offset"))?;
            spans.push(Span { start, len: bytes.len(), digest: digest(bytes) });
        }
        Ok(spans)
    }
}

struct Envelope<'a> {
    end: &'a Cell<u64>,
    field: &'static str,
}

impl<'de> Visitor<'de> for Envelope<'_> {
    type Value = JobBatch<Vec<Span>>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a decoder job batch")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let (mut records, mut spec, mut readout) = (None, None, None);
        while let Some(name) = map.next_key::<String>()? {
            match name.as_str() {
                field if field == self.field => {
                    if records.is_some() {
                        return Err(de::Error::custom(format!("duplicate field {name}")));
                    }
                    records = Some(map.next_value_seed(Array { end: self.end, sequences: field == "sequences" })?);
                }
                "decoder_spec" if self.field == "records" && spec.is_none() => spec = Some(map.next_value::<Option<Value>>()?),
                "readout" if self.field == "records" && readout.is_none() => readout = Some(map.next_value()?),
                "decoder_spec" | "readout" if self.field == "records" => {
                    return Err(de::Error::custom(format!("duplicate field {name}")));
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(JobBatch {
            records: records.ok_or_else(|| de::Error::missing_field(self.field))?,
            decoder_spec: spec.flatten(),
            readout: readout.unwrap_or_default(),
        })
    }
}

pub(super) fn open(path: &Path, args: &Args, control: &ExecutionControl, remaining: &mut u64) -> Result<JobBatch<Records>, String> {
    let context = |err: &dyn fmt::Display| format!("{}: {err}", path.display());
    let input = InputFile::open(path, control).map_err(|e| context(&e))?;
    let spool = if input.regular().is_none() { Some(tempfile::tempfile().map_err(|e| context(&e))?) } else { None };
    #[cfg(feature = "node-runtime")]
    let scratch = match (&spool, &args.scratch_pool_directory, args.scratch_pool_bytes) {
        (Some(_), Some(directory), Some(capacity)) => {
            let signal = control.clone();
            Some(GrowingScratch::open(directory, capacity, std::sync::Arc::new(move || signal.check())).map_err(|e| context(&e))?)
        }
        _ => None,
    };
    let mut reader = BufReader::with_capacity(
        64 << 10,
        IndexSource {
            input,
            spool,
            remaining,
            #[cfg(feature = "node-runtime")]
            args,
            #[cfg(feature = "node-runtime")]
            scratch,
        },
    );
    let end = Cell::new(0);
    let mut de = serde_json::Deserializer::from_reader(Counted { inner: &mut reader, end: &end });
    let field = if args.sequences.is_some() { "sequences" } else { "records" };
    let batch = de.deserialize_map(Envelope { end: &end, field }).map_err(|e| context(&e))?;
    de.end().map_err(|e| context(&e))?;
    let source = reader.into_inner();
    let file = source.spool.or_else(|| source.input.into_regular()).expect("seekable batch backing");
    Ok(JobBatch {
        records: Records {
            file,
            spans: batch.records,
            #[cfg(feature = "node-runtime")]
            _scratch: source.scratch,
        },
        decoder_spec: batch.decoder_spec,
        readout: batch.readout,
    })
}
