//! Drive independent replay, public acquisition and filing from a selected Original.
use kaspa_consensus_core::api::ConsensusApi;
use std::{fs::OpenOptions, io::{self, Read}, os::unix::fs::OpenOptionsExt, path::Path};

fn invalid(reason: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.to_string())
}
use kaspa_consensus_core::{Hash64, palw_qf1::TreeKind, palw_tb1::panel_material::PublicOpening};
use misaka_palw_tir_exec::node::decoder_court::{CourtWeightFile, history};
use crate::tb1_exposure::exec_input::material_request::audit_history_tile;

#[path = "history_discovery.rs"]
mod discovery;
pub use discovery::Replay;

type AuthenticatedOpening = (Vec<u8>, Vec<[u8; 64]>);

/// Direct supplier exports use the same bounded file format as the serving worker.
/// Unavailable or invalid local bytes leave the public acquisition path available.
pub(super) fn acquire(native: &dyn ConsensusApi, tip: Hash64, claim: Hash64,
    work: &kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::HistoryWork,
    directory: Option<&Path>, query: PublicOpening) -> io::Result<Option<AuthenticatedOpening>> {
    use kaspa_consensus_core::palw_tb1::panel_material::{authenticate_direct_opening, material_reply_max_bytes, MAX_TRACE_PATH_DEPTH};
    if let Some(selected) = native.palw_qf1_public_opening(tip, claim, query)? { return Ok(Some(selected)); }
    let Some(directory) = directory else { return Ok(None) };
    let name = match query.tile {
        Some(tile) => format!("trace-{}-{tile}.opening", query.index),
        None => format!("{}-{}.opening", query.tree as u8, query.index),
    };
    let path = directory.join(claim.to_string()).join(name);
    let parent = if query.tile.is_some() {
        acquire(native, tip, claim, work, Some(directory), PublicOpening { tile: None, ..query })?
    } else { None };
    let authenticate = |bytes: &[u8]| {
        authenticate_direct_opening(work, query, parent.as_ref().map(|p| p.0.as_slice()), bytes)
    };
    let cap = material_reply_max_bytes(MAX_TRACE_PATH_DEPTH) as u64;
    let export = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path);
    if let Ok(file) = export
        && file.metadata().is_ok_and(|meta| meta.is_file() && meta.len() <= cap)
    {
        let mut bytes = Vec::new();
        if file.take(cap + 1).read_to_end(&mut bytes).is_ok() && bytes.len() as u64 <= cap
            && let Some(opening) = authenticate(&bytes)
        {
            return Ok(Some(opening));
        }
    }
    if work.local_cache_until.is_some()
        && let Ok(bytes) = super::opening_journal::opening(directory, claim, work, query, None)
    {
        return Ok(authenticate(&bytes));
    }
    Ok(None)
}

struct Lane {
    position: u32,
    layer: u16,
    node: u16,
    lane: u32,
}

pub fn audit_live_original(native: &dyn ConsensusApi, tip: Hash64, claim: Hash64, model: &Path, directory: Option<&Path>, cache: &mut Option<Replay>)
    -> io::Result<Option<[Vec<u8>; 2]>> {
    audit_live_original_for(native, tip, claim, model, directory, cache, None)
}

pub fn audit_live_original_for(native: &dyn ConsensusApi, tip: Hash64, claim: Hash64, model: &Path, directory: Option<&Path>, cache: &mut Option<Replay>, payer: Option<Hash64>)
    -> io::Result<Option<[Vec<u8>; 2]>> {
    let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
    let result = next_pair(native, tip, epoch, claim, model, directory, cache, payer)?;
    super::check_audit_view(native, tip, epoch)?;
    Ok(result)
}

/// A hint about the first unavailable input of a localized arithmetic filing.
#[derive(Clone, Copy)]
struct PendingOperand {
    tip: Hash64,
    epoch: u64,
    opening: PublicOpening,
}

impl PendingOperand {
    fn applies(&self, tip: Hash64, epoch: u64, ancestor: impl FnOnce(Hash64, Hash64) -> io::Result<bool>) -> io::Result<bool> {
        if self.epoch != epoch { return Ok(false); }
        if self.tip == tip { return Ok(true); }
        ancestor(self.tip, tip)
    }
}

fn next_pair(native: &dyn ConsensusApi, tip: Hash64, epoch: u64, claim: Hash64, model: &Path, directory: Option<&Path>, cache: &mut Option<Replay>, payer: Option<Hash64>)
    -> io::Result<Option<[Vec<u8>; 2]>> {
    if matches!(native.palw_qf1_selected_verdict(tip, claim)?,
        Some((kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::Refuted, _))) {
        return Ok(None);
    }
    let Some(work) = native.palw_qf1_history_work(tip, claim)? else { return Ok(None) };
    if let Some(replay) = cache.as_mut() {
        if let Some(wait) = replay.pending_operand.take()
            && replay.claim == claim && replay.original_block == work.original_block
            && wait.applies(tip, epoch, |prior, current| {
                use kaspa_consensus_core::errors::consensus::ConsensusError;
                match native.is_chain_ancestor_of(prior, current) {
                    Ok(value) => Ok(value),
                    Err(ConsensusError::BlockNotFound(_) | ConsensusError::MissingData(_)) => Ok(false),
                    Err(error) => Err(io::Error::other(error)),
                }
            })?
            && acquire(native, tip, claim, &work, directory, wait.opening)?.is_none() {
            // Re-quote on each view: a nested coordinate may first need its
            // parent, and available funding, stock and service windows can move.
            replay.pending_operand = Some(PendingOperand { tip, ..wait });
            return native.palw_qf1_public_opening_request(tip, claim, &[wait.opening]);
        }
    }
    let lane = match discovery::discover(native, tip, claim, model, &work, directory, cache)? {
        discovery::Finding::Filing(wire) => return native.palw_qf1_history_filing_for(tip, claim, &wire, payer),
        discovery::Finding::Lane(lane) => lane,
        discovery::Finding::Request(openings) => {
            return native.palw_qf1_public_opening_request(tip, claim, &openings);
        }
        discovery::Finding::Matches => return Ok(None),
    };
    let q = history::Request { spec: work.descriptor.as_bytes(), attempt: work.attempt, ticket: work.ticket,
        position: lane.position, layer: lane.layer, node: lane.node, lane: lane.lane };
    let model = CourtWeightFile::open(model).map_err(invalid)?;
    let mut missing = None;
    let mut read_error = None;
    let mut load = |position: u32, tile: u32| {
        use kaspa_consensus_core::palw_qf1::hex64_history::{TOKEN_OPERAND, token_operand, token_position};
        let opening = if tile == TOKEN_OPERAND { token_position(work.counts[0], position) } else {
            PublicOpening { tree: TreeKind::Trace, index: u64::from(position), tile: Some(tile) }
        };
        let operand = if tile == TOKEN_OPERAND {
            acquire(native, tip, claim, &work, directory, opening).and_then(|row| row.map(|(record, path)| {
                token_operand(&work.counts, &work.roots, &record, &path.concat()).map_err(invalid)
            }).transpose())
        } else { audit_history_tile(native, tip, claim, &work, position, tile, directory) };
        match operand {
            Ok(Some(data)) => Ok(data),
            Ok(None) => {
                missing = Some(opening);
                Err("public tile pending".to_owned())
            }
            Err(e) => { read_error = Some(e); Err("public tile lookup failed".to_owned()) }
        }
    };
    let result = history::prepare(&model, work.limit, work.eos, &work.frame, &q, &mut load)
        .and_then(|params| {
            use kaspa_consensus_core::palw_qf1::hex64_history::{local_filing, retained_filing};
            let filing = if work.local_cache_until.is_some() { local_filing(&params, &q, &mut load)? }
                else { retained_filing(&params, &q, &mut load)? };
            Ok(filing.map(|wire| (params, wire)))
        });
    if let Some(error) = read_error { return Err(error); }
    if let Some(opening) = missing {
        if let Some(replay) = cache.as_mut() { replay.pending_operand = Some(PendingOperand { tip, epoch, opening }); }
        return native.palw_qf1_public_opening_request(tip, claim, &[opening]);
    }
    match result.map_err(invalid)? {
        Some((_, filing)) if work.local_cache_until.is_some() => native.palw_qf1_history_filing_for(tip, claim, &filing, payer),
        Some((params, filing)) => native.palw_qf1_next_history_step(tip, claim, &params, &filing),
        None => Ok(None),
    }
}

#[cfg(test)]
mod pending_operand_tests {
    use super::*;

    #[test]
    fn only_the_same_import_and_selected_descendants_keep_the_wait() {
        let id = Hash64::from_u64_word;
        let wait = PendingOperand { tip: id(1), epoch: 4, opening: PublicOpening { tree: TreeKind::Input, index: 3, tile: None } };
        assert!(wait.applies(id(1), 4, |_, _| panic!("same tip")).unwrap());
        assert!(!wait.applies(id(1), 6, |_, _| panic!("new import")).unwrap());
        assert!(wait.applies(id(2), 4, |a, b| Ok((a, b) == (id(1), id(2)))).unwrap());
        assert!(!wait.applies(id(3), 4, |_, _| Ok(false)).unwrap());
        assert!(wait.applies(id(3), 4, |_, _| Err(io::ErrorKind::InvalidData.into())).is_err());
    }
}
