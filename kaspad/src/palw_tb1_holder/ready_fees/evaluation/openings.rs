//! Optional, separately funded LastChunk and End requests for an assigned
//! non-paying evaluation. Never infer permission from the filing fee pair.
use super::{ConsensusApi, Hash64, PanelMaterialFunding, current, invalid};
use kaspa_consensus_core::{
    config::Config,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        bootstrap::{holder_panel_policy_at, holder_public_end_request_at},
        panel_material::PublicEndRecord,
        panel_reply_carrier::PanelReplayDuty,
    },
    tx::TransactionOutpoint,
};
use misaka_palw_remote::tb1_exposure::exec_input::material_request::public_end_material_request;
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Fees {
    last_chunk: [String; 2],
    end: [String; 2],
}

#[derive(Clone, Copy)]
pub(crate) struct Points {
    last_chunk: [TransactionOutpoint; 2],
    end: [TransactionOutpoint; 2],
}

impl Fees {
    /// The caller uses the same duplicate-source inventory as every other
    /// fee operation, including the two inputs of the terminal filing.
    pub(crate) fn parse(&self, parse: &mut impl FnMut(&str) -> io::Result<TransactionOutpoint>) -> io::Result<Points> {
        Ok(Points {
            last_chunk: [parse(&self.last_chunk[0])?, parse(&self.last_chunk[1])?],
            end: [parse(&self.end[0])?, parse(&self.end[1])?],
        })
    }
}

pub(crate) struct View {
    tip: Hash64,
    epoch: u64,
    generation: Option<u64>,
    daa: u64,
}

impl View {
    pub(crate) fn check(&self, native: &dyn ConsensusApi) -> io::Result<()> {
        current(native, self.tip, self.epoch)?;
        if self.daa != native.get_virtual_daa_score() || self.generation != native.palw_producer_read_generation_v1() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

pub(crate) struct Request {
    pub(crate) view: View,
    pub(crate) points: [TransactionOutpoint; 2],
    pub(crate) packets: [Vec<u8>; 2],
    // Exclude a concurrent evaluator publishing a direct filing during
    // preparation. The guard is released before submitting to the network.
    _guard: File,
}

fn next_record(requested: [bool; 2], answered: [bool; 2]) -> Option<PublicEndRecord> {
    // Re-evaluate against the selected state after each restart/reorg.
    // A locally missed reply or elapsed response deadline is not an answer.
    if requested != answered {
        return None;
    }
    match answered {
        [false, _] => Some(PublicEndRecord::LastChunk),
        [true, false] => Some(PublicEndRecord::End),
        [true, true] => None,
    }
}

fn selected(
    state: &PalwChainStateV2,
    view: &View,
    chain: [u8; 64],
    claim: Hash64,
) -> io::Result<Option<(PanelReplayDuty, PublicEndRecord)>> {
    let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
    if point.block != view.tip || point.daa_score > view.daa {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    // G14 evaluation intake has exclusions, but no winner/public Final
    // entitlement or paid clock. Never issue a retained batch for that role.
    if state.qf1_evaluation_actor(claim).is_none()
        || state.qf1_deadlines(claim).is_some()
        || !state.qf1_evaluation_reply_open(claim)
        || !state.qf1_filing_open_at(claim, view.daa)
        || !view.daa.checked_add(1).is_some_and(|at| state.qf1_hard_open_at(claim, at))
        || !state.qf1_service_tail_fits(claim, view.daa, 1)
    {
        return Ok(None);
    }
    let draw = state
        .qf1_bound_panel_draw(chain, claim, view.tip)
        .ok_or_else(|| invalid("QF1 evaluation draw differs from current network"))?;
    let records = [PublicEndRecord::LastChunk, PublicEndRecord::End];
    let requested = records.map(|r| state.qf1_material_request_exists(claim, r.request_key(claim)));
    let answered = records.map(|r| state.qf1_public_answer_request(claim, r).is_some());
    Ok(next_record(requested, answered).map(|record| (draw, record)))
}

fn present(path: &Path, directory: bool) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) if (directory && meta.is_dir()) || (!directory && meta.is_file()) => Ok(true),
        Ok(_) => Err(invalid("unexpected evaluation handoff file type")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// The holder never creates the worker's lock, duties or result files. A
/// saved wait must equal the entire selected duty, not just its Claim ID.
fn waiting(root: &Path, draw: &PanelReplayDuty) -> io::Result<Option<File>> {
    let dir = root.join(draw.original.to_string());
    let path = dir.join(format!("evaluation-{}.waiting", Hash64::from_bytes(draw.duty)));
    if !present(root, true)? || !present(&dir, true)? || !present(&path, false)? {
        return Ok(None);
    }
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let guard = OpenOptions::new().read(true).write(true).custom_flags(flags).open(dir.join("evaluation.lock"))?;
    if !guard.metadata()?.is_file() {
        return Err(invalid("expected regular evaluation lock"));
    }
    guard.try_lock().map_err(io::Error::from)?;
    for suffix in ["candidate", "filing"] {
        if present(&dir.join(format!("evaluation-{}.{suffix}", draw.original_block)), false)? {
            return Ok(None);
        }
    }
    let expected = borsh::to_vec(draw)?;
    let file = OpenOptions::new().read(true).custom_flags(flags).open(path)?;
    if !file.metadata()?.is_file() {
        return Err(invalid("expected regular evaluation waiting record"));
    }
    let mut bytes = Vec::new();
    file.take(expected.len() as u64 + 1).read_to_end(&mut bytes)?;
    if bytes != expected {
        return Err(invalid("waiting evaluation differs from the selected assignment"));
    }
    Ok(Some(guard))
}

pub(crate) fn prepare(
    native: &dyn ConsensusApi,
    config: &Config,
    tip: Hash64,
    epoch: u64,
    spec: &PanelMaterialFunding,
    fees: Points,
) -> io::Result<Option<Request>> {
    let claim = spec.original.ok_or_else(|| invalid("unnamed evaluation opening"))?;
    let root = spec.evaluation_filing_directory.as_deref().ok_or_else(|| invalid("missing evaluation directory"))?;
    let view = View { tip, epoch, generation: native.palw_producer_read_generation_v1(), daa: native.get_virtual_daa_score() };
    view.check(native)?;
    let params = &config.params;
    if !params.palw_qf1_evaluation_transport_at(view.daa)
        || !holder_public_end_request_at(params, view.daa)
        || holder_panel_policy_at(params, view.daa).is_none()
    {
        return Ok(None);
    }
    // Do not let a speculative read of the schedule delay an already
    // prepared filing. Recheck both paths under the lock before requesting.
    let dir = root.join(claim.to_string());
    if !present(root, true)? || !present(&dir, true)? {
        return Ok(None);
    }
    let Some(receipt) = native.palw_qf1_original_block(tip, claim)? else { return Ok(None) };
    if present(&dir.join(format!("evaluation-{receipt}.filing")), false)?
        || present(&dir.join(format!("evaluation-{receipt}.candidate")), false)?
    {
        return Ok(None);
    }
    let chain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let mut projection = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if projection.is_some() {
            projection = Some(Err(io::ErrorKind::InvalidData.into()));
            return Err(invalid("repeated QF1 evaluation state callback"));
        }
        projection = Some(selected(state, &view, chain.as_bytes(), claim));
        Ok(())
    })?;
    view.check(native)?;
    let Some((draw, record)) = projection.ok_or(io::ErrorKind::WouldBlock)?? else { return Ok(None) };
    if draw.original_block != receipt {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let Some(guard) = waiting(root, &draw)? else { return Ok(None) };
    view.check(native)?;
    if native.palw_qf1_public_end_original(tip, claim, record)? != Some(draw.original_block) {
        return Ok(None);
    }
    let Some(packets) = public_end_material_request(native, tip, claim, record)? else { return Ok(None) };
    view.check(native)?;
    let points = match record {
        PublicEndRecord::LastChunk => fees.last_chunk,
        PublicEndRecord::End => fees.end,
    };
    Ok(Some(Request { view, points, packets, _guard: guard }))
}

#[cfg(test)]
mod tests;
