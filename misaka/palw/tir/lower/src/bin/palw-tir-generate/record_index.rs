//! Replay a regular JSON file one checked record at a time. Keep the open inode and a
//! digest of each originally observed object so in-place edits cannot change later jobs.
use super::ExecutionControl;
use serde::{
    Deserialize, Deserializer,
    de::{self, DeserializeOwned, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Value, value::RawValue};
use std::{
    cell::Cell,
    collections::VecDeque,
    fmt,
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::Path,
};

#[derive(Deserialize)]
pub(super) struct JobBatch<R> {
    pub records: R,
    pub decoder_spec: Option<Value>,
    #[serde(default)]
    pub readout: Value,
}

struct ControlledFile<'a>(&'a mut File, &'a ExecutionControl);

impl Read for ControlledFile<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.1.check().map_err(io::Error::other)?;
        self.0.read(buf)
    }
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
    backing: Backing,
}

enum Backing {
    Indexed(File, Vec<Span>),
    Stream(VecDeque<Box<RawValue>>),
}

impl Records {
    pub fn len(&self) -> usize {
        match &self.backing {
            Backing::Indexed(_, spans) => spans.len(),
            Backing::Stream(rows) => rows.len(),
        }
    }

    /// Once admission has finished, release each sequential record from nonseekable inputs.
    pub fn consume<T: DeserializeOwned>(&mut self, index: usize, control: &ExecutionControl) -> Result<T, String> {
        if let Backing::Stream(rows) = &mut self.backing {
            control.check()?;
            let raw = rows.pop_front().ok_or("missing streamed job record")?;
            return serde_json::from_str(raw.get()).map_err(|e| e.to_string());
        }
        self.parse(index, control)
    }

    pub fn parse<T: DeserializeOwned>(&mut self, index: usize, control: &ExecutionControl) -> Result<T, String> {
        control.check()?;
        match &mut self.backing {
            Backing::Stream(rows) => serde_json::from_str(rows[index].get()).map_err(|e| e.to_string()),
            Backing::Indexed(file, spans) => {
                let span = &spans[index];
                file.seek(SeekFrom::Start(span.start)).map_err(|e| e.to_string())?;
                let mut bytes = vec![0; span.len];
                for chunk in bytes.chunks_mut(64 << 10) {
                    control.check()?;
                    file.read_exact(chunk).map_err(|e| format!("reading indexed record {index}: {e}"))?;
                }
                if digest(&bytes) != span.digest {
                    return Err(format!("input record {index} changed since the batch was opened"));
                }
                serde_json::from_slice(&bytes).map_err(|e| e.to_string())
            }
        }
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

struct Array<'a>(&'a Cell<u64>);

impl<'de> DeserializeSeed<'de> for Array<'_> {
    type Value = Vec<Span>;
    fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
        de.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Array<'_> {
    type Value = Vec<Span>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an array of job objects")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut spans = Vec::new();
        while let Some(raw) = seq.next_element::<Box<RawValue>>()? {
            let bytes = raw.get().as_bytes();
            if bytes.first() != Some(&b'{') {
                return Err(de::Error::custom("job record must be an object"));
            }
            // JSON objects are self-delimiting: their closing brace is the last consumed byte.
            let start = self.0.get().checked_sub(bytes.len() as u64).ok_or_else(|| de::Error::custom("invalid record offset"))?;
            spans.push(Span { start, len: bytes.len(), digest: digest(bytes) });
        }
        Ok(spans)
    }
}

struct Envelope<'a>(&'a Cell<u64>);

impl<'de> Visitor<'de> for Envelope<'_> {
    type Value = JobBatch<Vec<Span>>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a decoder job batch")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let (mut records, mut spec, mut readout) = (None, None, None);
        while let Some(name) = map.next_key::<String>()? {
            match name.as_str() {
                "records" if records.is_none() => records = Some(map.next_value_seed(Array(self.0))?),
                "decoder_spec" if spec.is_none() => spec = Some(map.next_value::<Option<Value>>()?),
                "readout" if readout.is_none() => readout = Some(map.next_value()?),
                "records" | "decoder_spec" | "readout" => return Err(de::Error::custom(format!("duplicate field {name}"))),
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(JobBatch {
            records: records.ok_or_else(|| de::Error::missing_field("records"))?,
            decoder_spec: spec.flatten(),
            readout: readout.unwrap_or_default(),
        })
    }
}

pub(super) fn open(path: &Path, control: &ExecutionControl) -> Result<JobBatch<Records>, String> {
    let context = |err: &dyn fmt::Display| format!("{}: {err}", path.display());
    let mut file = File::open(path).map_err(|e| context(&e))?;
    let regular = file.metadata().map_err(|e| context(&e))?.is_file();
    let reader = BufReader::new(ControlledFile(&mut file, control));
    let (backing, decoder_spec, readout) = if regular {
        let end = Cell::new(0);
        let mut de = serde_json::Deserializer::from_reader(Counted { inner: reader, end: &end });
        let batch = de.deserialize_map(Envelope(&end)).map_err(|e| context(&e))?;
        de.end().map_err(|e| context(&e))?;
        (Backing::Indexed(file, batch.records), batch.decoder_spec, batch.readout)
    } else {
        let batch: JobBatch<VecDeque<Box<RawValue>>> = serde_json::from_reader(reader).map_err(|e| context(&e))?;
        (Backing::Stream(batch.records), batch.decoder_spec, batch.readout)
    };
    Ok(JobBatch { records: Records { backing }, decoder_spec, readout })
}
