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

struct Lane {
    position: u32,
    layer: u16,
    node: u16,
    lane: u32,
}

pub fn audit_live_original(native: &dyn ConsensusApi, tip: Hash64, claim: Hash64, model: &Path, directory: Option<&Path>, cache: &mut Option<Replay>)
    -> io::Result<Option<[Vec<u8>; 2]>> {
    let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
    let result = next_pair(native, tip, epoch, claim, model, directory, cache)?;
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

fn next_pair(native: &dyn ConsensusApi, tip: Hash64, epoch: u64, claim: Hash64, model: &Path, directory: Option<&Path>, cache: &mut Option<Replay>)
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
            && native.palw_qf1_public_opening(tip, claim, wait.opening)?.is_none() {
            // Re-quote on each view: a nested coordinate may first need its
            // parent, and available funding, stock and service windows can move.
            replay.pending_operand = Some(PendingOperand { tip, ..wait });
            return native.palw_qf1_public_opening_request(tip, claim, &[wait.opening]);
        }
    }
    let lane = match discovery::discover(native, tip, claim, model, &work, directory, cache)? {
        discovery::Finding::Filing(wire) => return native.palw_qf1_checked_history_filing(tip, claim, &wire),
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
            native.palw_qf1_public_opening(tip, claim, opening).and_then(|row| row.map(|(record, path)| {
                token_operand(&work.counts, &work.roots, &record, &path.concat()).map_err(invalid)
            }).transpose())
        } else { audit_history_tile(native, tip, claim, &work, position, tile) };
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
            let filing = kaspa_consensus_core::palw_qf1::hex64_history::retained_filing(&params, &q, &mut load)?;
            Ok(filing.map(|wire| (params, wire)))
        });
    if let Some(error) = read_error { return Err(error); }
    if let Some(opening) = missing {
        if let Some(replay) = cache.as_mut() { replay.pending_operand = Some(PendingOperand { tip, epoch, opening }); }
        return native.palw_qf1_public_opening_request(tip, claim, &[opening]);
    }
    match result.map_err(invalid)? {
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
