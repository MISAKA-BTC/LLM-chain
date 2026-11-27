//! Keep submitted records encoded until execution. Admission reads only the fields needed
//! to bind every record to its independent job before the first inference step.
use super::{Args, AttemptFrame, ExecutionControl, ReadoutFile, token_ids};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, value::RawValue};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, BufReader, Read},
    path::Path,
};

#[derive(Deserialize)]
pub(super) struct JobBatch {
    pub records: Vec<Box<RawValue>>,
    pub decoder_spec: Option<Value>,
    #[serde(default)]
    pub readout: Value,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Inputs {
    input_ids: Value,
    job_input_ids: Value,
    attempt: Value,
    work: Value,
}

#[derive(Deserialize)]
struct FixedJobs {
    records: Vec<Inputs>,
}

struct ControlledFile<'a>(File, &'a ExecutionControl);

impl Read for ControlledFile<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.1.check().map_err(io::Error::other)?;
        self.0.read(buf)
    }
}

pub(super) fn read<T: DeserializeOwned>(path: &Path, control: &ExecutionControl) -> Result<T, String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_reader(BufReader::new(ControlledFile(file, control))).map_err(|e| format!("{}: {e}", path.display()))
}

pub(super) fn check(
    args: &Args,
    records: &[Box<RawValue>],
    frame: Option<&AttemptFrame>,
    readout: Option<&ReadoutFile<'_>>,
    vocab: u32,
    history_bound: u32,
    control: &ExecutionControl,
) -> Result<(), String> {
    if frame.is_some() && records.is_empty() {
        return Err("framed work requires at least one job".into());
    }
    let fixed: Option<FixedJobs> = args.replay_inputs.as_ref().map(|path| read(path, control)).transpose()?;
    if fixed.as_ref().is_some_and(|jobs| jobs.records.len() != records.len()) {
        return Err("replay input record count mismatch".into());
    }
    if fixed.is_none() && frame.is_none() {
        return Ok(());
    }
    #[cfg(feature = "node-runtime")]
    let target = args.fixed_target.map(|t| Value::String(t.to_decimal_string()));
    let decisions = if args.eos.is_some() { 1 } else { args.new_tokens as u64 };
    let mut minimum = 0u128;
    let mut seen = HashSet::new();
    for (index, raw) in records.iter().enumerate() {
        control.check()?;
        let rec: Inputs = serde_json::from_str(raw.get()).map_err(|e| e.to_string())?;
        if frame.is_some() && !seen.insert(rec.attempt.as_str().ok_or("missing job attempt")?.to_owned()) {
            return Err("the same attempt appears more than once in this batch".into());
        }
        if let Some(jobs) = &fixed {
            let expected = &jobs.records[index];
            #[cfg(feature = "node-runtime")]
            if rec.work.get("fixed_target_decimal") != target.as_ref() {
                return Err(format!("fixed target differs from producer at record {index}"));
            }
            let job = token_ids(&expected.input_ids, vocab)?;
            let ids = if let Some(frame) = frame {
                if rec.attempt != expected.attempt || token_ids(&rec.job_input_ids, vocab)? != job {
                    return Err(format!("attempt or job differs from fixed input at record {index}"));
                }
                frame.render(expected.attempt.as_str().ok_or("missing fixed attempt")?, &job, args.new_tokens, history_bound)?
            } else {
                job
            };
            if token_ids(&rec.input_ids, vocab)? != ids {
                return Err(format!("replay input differs from fixed job at record {index}"));
            }
        }
        if let (Some(_), Some(frame), Some(rows)) = (args.output_budget_bytes, frame, readout) {
            let job = if fixed.is_some() { &rec.job_input_ids } else { &rec.input_ids };
            let n = job.as_array().ok_or("missing job token IDs")?.len();
            let input = frame.input_len(n, args.new_tokens, history_bound)? as u64;
            let row_bytes = if fixed.is_some() { 0 } else { u64::from(rows.source.width) * 4 };
            minimum += u128::from(input + decisions - 1) * 128 + u128::from(decisions) * u128::from(row_bytes);
        }
    }
    if let Some(budget) = args.output_budget_bytes
        && minimum > u128::from(budget)
    {
        return Err(format!(
            "job output byte budget exceeded before execution: Trace roots and Readout require at least {minimum} bytes, budget {budget}"
        ));
    }
    Ok(())
}
