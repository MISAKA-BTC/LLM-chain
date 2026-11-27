//! Bind every submitted record to its independent job before the first inference step.
use super::record_index::{Records, open};
use super::{Args, AttemptFrame, ExecutionControl, ReadoutFile, token_ids};
use misaka_palw_tir_lower::attempt_frame::attempt_digits;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Inputs {
    input_ids: Value,
    job_input_ids: Value,
    attempt: Value,
    work: Value,
}

pub(super) fn check(
    args: &Args,
    records: &mut Records,
    frame: Option<&AttemptFrame>,
    readout: Option<&ReadoutFile<'_>>,
    vocab: u32,
    history_bound: u32,
    control: &ExecutionControl,
    spool_remaining: &mut u64,
) -> Result<(), String> {
    if frame.is_some() && records.len() == 0 {
        return Err("framed work requires at least one job".into());
    }
    let mut fixed = args.replay_inputs.as_ref().map(|path| open(path, args, control, spool_remaining)).transpose()?;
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
    for index in 0..records.len() {
        let rec: Inputs = records.parse(index, control)?;
        if frame.is_some() && !seen.insert(*attempt_digits(rec.attempt.as_str().ok_or("missing job attempt")?)?) {
            return Err("the same attempt appears more than once in this batch".into());
        }
        if let Some(jobs) = &mut fixed {
            let expected: Inputs = jobs.records.parse(index, control)?;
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
