//! Only a freshly inserted payout in a specific selected market move can
//! start payment tracking. The same block hash can recur after a reorg.
use super::{ConsensusApi, Hash64, Params, bad, check_point, hash, import_epoch, other, payout, pending};
use kaspa_consensus_core::{header::GC2_HEADER_VERSION, palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2};
use kaspa_rpc_core::market_action::proceeds::{Origin, Request};
use std::io::{self, ErrorKind::Unsupported};

pub(super) fn observe(api: &dyn ConsensusApi, params: &Params, q: Request, epoch: u64) -> io::Result<Origin> {
    let publication @ (generation, tip, confirmed) = api.palw_order_publication_v1()?;
    if tip != q.tip
        || api.palw_producer_read_generation_v1() != Some(generation)
        || !api.palw_gc2_checked_ancestor_v1(confirmed, tip)?
        || !api.palw_gc2_checked_ancestor_v1(q.block, tip)?
    {
        return Err(pending("market proceeds branch changed"));
    }
    let result = read(api, params, q, epoch, generation);
    check_point(tip, api.get_checked_sink_v1().map_err(other)?, epoch, import_epoch(api)?)?;
    if api.palw_order_publication_v1()? != publication || api.palw_producer_read_generation_v1() != Some(generation) {
        return Err(pending("market proceeds publication changed"));
    }
    result
}

fn read(api: &dyn ConsensusApi, params: &Params, q: Request, epoch: u64, generation: u64) -> io::Result<Origin> {
    let header = |block: Hash64| {
        let h = api.get_header(block).map_err(other)?;
        if h.hash != block
            || hash(&h) != block
            || h.version != GC2_HEADER_VERSION
            || h.gc2_extension.security_parent != api.get_selected_parent_hash(block).map_err(other)?
        {
            return Err(bad("inconsistent market payment branch"));
        }
        let profile = params.isolated_gc2_profile_at(h.daa_score).ok_or(Unsupported)?;
        if profile.manifest().history.max_parent_reads < 2
            || !params.palw_current_protocol_active_at(h.daa_score)
            || !params.palw_common_admission_active_at(h.daa_score)
        {
            return Err(Unsupported.into());
        }
        Ok(h)
    };
    let h = header(q.block)?;
    let parent = h.gc2_extension.security_parent;
    let before_header = header(parent)?;
    let profile = params.isolated_gc2_profile_at(before_header.daa_score).ok_or(Unsupported)?;
    let book = params.palw_market_book_at(h.daa_score).ok_or(Unsupported)?;
    if parent == q.block || before_header.daa_score > h.daa_score || !api.palw_gc2_checked_ancestor_v1(parent, q.block)? {
        return Err(bad("invalid market payment predecessor"));
    }
    let (payment, after) = api.palw_market_payment_v1(q.tip, q.block, parent, q.order, q.leg)?;
    if payment.daa != h.daa_score {
        return Err(bad("market payment DAA differs from its block"));
    }
    let before = payout::read(api, parent, parent, |state| {
        state.check_gc2_configured_state(params)?;
        if state.gc2_consensus_fault_receipt(profile.id())?.is_some()
            || state.last_point().is_none_or(|p| p.daa_score != before_header.daa_score || p.blue_score != before_header.blue_score)
        {
            return Err(bad("invalid market payment predecessor state"));
        }
        state.check_market_payment_parent(book, &payment).map_err(|_| bad("market payment is not a new obligation"))?;
        PalwCommittedOpeningV2::of(state, params).ok_or_else(|| pending("unavailable prior market commitment"))
    })?;
    if h.palw_state_root != before.committed_root() {
        return Err(bad("uncommitted market payment parent"));
    }
    if q.block != q.tip {
        let next = api.palw_service_payment_child_v1(q.block, q.tip)?.ok_or_else(|| pending("missing market payment successor"))?;
        let child = header(next)?;
        if next == q.block
            || child.gc2_extension.security_parent != q.block
            || child.palw_state_root != after.committed_root()
            || !api.palw_gc2_checked_ancestor_v1(next, q.tip)?
        {
            return Err(bad("uncommitted market payment origin"));
        }
    }
    Origin::new(q, epoch, generation, parent, before, after, payment)
}
