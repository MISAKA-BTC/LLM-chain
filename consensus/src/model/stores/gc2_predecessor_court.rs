//! The public Court boundary precedes P2. A fresh pruned receiver has no
//! delta for that old parent. Check the original edge in each authenticated
//! predecessor DB, before granting the process-local bootstrap capability.
use super::{
    ghostdag::{DbGhostdagStore, GhostdagStoreReader},
    headers::{DbHeadersStore, HeaderStoreReader},
    palw_state_v2::DbPalwStateV2Store,
    selected_chain::{DbSelectedChainStore, SelectedChainStoreReader},
    statuses::{DbStatusesStore, StatusesStoreReader},
};
use kaspa_consensus_core::{
    blockstatus::BlockStatus, config::params::Params, header::GC2_HEADER_VERSION,
    palw_fork_choice_commitment_v1::PalwForkChoicePointV1, palw_fork_choice_rule_e_leaf_v3::palw_verify_committed_leaf_v2,
    palw_state_v2::PalwChainStateV2,
};
use kaspa_database::prelude::{CachePolicy::Empty, DB};
use std::{io, sync::Arc};

fn missing(why: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, why.to_string())
}

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

pub(super) fn audit(db: &Arc<DB>, legacy: &Params, state: &PalwChainStateV2) -> io::Result<()> {
    let Some(stage) = state.gc2_public_court()? else { return Ok(()) };
    let a = stage.adoption_anchor;
    let selected = DbSelectedChainStore::new(db.clone(), Empty);
    let (end, tip) = selected.get_tip().map_err(missing)?;
    let i = selected.get_by_hash(a.block).map_err(missing)?;
    if i >= end || Some(tip) != state.last_point().map(|p| p.block) || selected.get_by_index(i).map_err(missing)? != a.block {
        return Err(invalid("Court predecessor is not before the selected bootstrap tip"));
    }
    let next = selected.get_by_index(i + 1).map_err(missing)?;
    if selected.get_by_hash(next).map_err(missing)? != i + 1
        || DbGhostdagStore::new(db.clone(), 0, Empty, Empty).get_selected_parent(next).map_err(missing)? != a.block
    {
        return Err(invalid("Court activation lost its original selected parent"));
    }

    let headers = DbHeadersStore::new(db.clone(), Empty, Empty);
    let statuses = DbStatusesStore::new(db.clone(), Empty);
    let read = |id| {
        let h = headers.get_header(id).map_err(missing)?;
        if h.hash != id
            || kaspa_consensus_core::hashing::header::hash(&h) != id
            || h.version == GC2_HEADER_VERSION
            || h.check_gc2_extension_shape().is_err()
            || statuses.get(id).map_err(missing)? != BlockStatus::StatusUTXOValid
        {
            return Err(invalid("Court activation edge is not a retained accepted predecessor"));
        }
        Ok(h)
    };
    let parent = read(a.block)?;
    let child = read(next)?;
    stage.check_child_daa(child.daa_score)?;
    if (parent.daa_score, parent.blue_score) != (a.daa_score, a.blue_score)
        || child.blue_score <= a.blue_score
        || !child.direct_parents().contains(&a.block)
        || DbPalwStateV2Store::new(db.clone(), Empty).state_root_of(a.block).map_err(missing)? != a.palw_state
    {
        return Err(invalid("Court predecessor root or selected scores differ"));
    }
    palw_verify_committed_leaf_v2(
        legacy,
        &child.palw_state_root,
        &PalwForkChoicePointV1 { block: a.block, daa_score: a.daa_score, blue_score: a.blue_score },
        &[],
        &a.palw_state,
    )
    .map_err(|_| invalid("Court child does not commit the original parent state"))?;
    Ok(())
}
