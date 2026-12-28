//! One bounded selected-chain page. Start at the accepted refund and
//! follow each immediate child until the first parent that pays this key.
use super::{ConsensusApi, Hash64, Params, bad, check_point, hash, import_epoch, other, payout, pending};
use kaspa_consensus_core::{
    header::GC2_HEADER_VERSION,
    palw_autonomous_income::{checked_income_block, credit::payment_acceptance},
};
use kaspa_rpc_core::market_action::refund::payment::{End, PAGE, Page, Position, Request, Step};
use std::io::{self, ErrorKind};

pub(super) fn observe(api: &dyn ConsensusApi, params: &Params, q: Request, epoch: u64) -> io::Result<Page> {
    let publication @ (generation, selected, confirmed) = api.palw_order_publication_v1()?;
    if selected != q.tip
        || api.palw_producer_read_generation_v1() != Some(generation)
        || !api.palw_gc2_checked_ancestor_v1(confirmed, q.tip)?
        || !api.palw_gc2_checked_ancestor_v1(q.start, q.tip)?
    {
        return Err(pending("refund history publication changed"));
    }
    let result = read(api, params, q, epoch, generation);
    check_point(q.tip, api.get_checked_sink_v1().map_err(other)?, epoch, import_epoch(api)?)?;
    if api.palw_order_publication_v1()? != publication || api.palw_producer_read_generation_v1() != Some(generation) {
        return Err(pending("refund history publication changed"));
    }
    result
}

fn child(api: &dyn ConsensusApi, block: Hash64, tip: Hash64) -> io::Result<Hash64> {
    let next = api.palw_service_payment_child_v1(block, tip)?.ok_or_else(|| pending("missing refund payment successor"))?;
    if next == block
        || next == Hash64::default()
        || api.get_selected_parent_hash(next).map_err(other)? != block
        || !api.palw_gc2_checked_ancestor_v1(next, tip)?
    {
        return Err(pending("refund payment branch changed"));
    }
    Ok(next)
}

fn read(api: &dyn ConsensusApi, params: &Params, q: Request, epoch: u64, generation: u64) -> io::Result<Page> {
    let mut steps = Vec::new();
    let mut block = q.start;
    let mut row = None;
    let mut limit = PAGE;
    let end = loop {
        let header = api.get_header(block).map_err(other)?;
        let profile = params.isolated_gc2_profile_at(header.daa_score).ok_or(ErrorKind::Unsupported)?;
        if header.version != GC2_HEADER_VERSION
            || params.palw_market_book_at(header.daa_score).is_none()
            || !params.palw_current_protocol_active_at(header.daa_score)
            || !params.palw_common_admission_active_at(header.daa_score)
        {
            return Err(ErrorKind::Unsupported.into());
        }
        let parent = header.gc2_extension.security_parent;
        if header.hash != block || hash(&header) != block || parent != api.get_selected_parent_hash(block).map_err(other)? {
            return Err(bad("refund payment parent differs from selected header"));
        }
        limit = limit.min(profile.manifest().history.max_parent_reads as usize);
        if steps.len() >= limit {
            return Err(pending("refund history read bound changed"));
        }
        // The start and each immediate successor have already been checked
        // against the pinned tip. Do not walk the entire chain from it.
        let (root, current, position) = payout::read(api, block, block, |state| {
            state.check_gc2_configured_state(params)?;
            if state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
                return Err(bad("refund history safety stop"));
            }
            let (value, position) =
                Position::read(state, q.transaction)?.ok_or_else(|| pending("missing selected refund queue entry"))?;
            Ok((state.state_root(), value, position))
        })?;
        if current.amount == 0 || row.replace(current).is_some_and(|old| old != current) {
            return Err(bad("refund changed before the first payable edge"));
        }
        steps.push(Step { block, parent, root, position });
        if block == q.tip {
            break End::AtTip;
        }
        let next = child(api, block, q.tip)?;
        let pos = &steps.last().ok_or(ErrorKind::InvalidData)?.position;
        if matches!(pos, Position::Payable(_)) {
            let body = checked_income_block(api, next)?;
            if body.header.version != GC2_HEADER_VERSION || body.header.gc2_extension.security_parent != block {
                return Err(bad("refund coinbase does not extend the paying queue"));
            }
            let limits = params.isolated_gc2_profile_at(body.header.daa_score).ok_or(ErrorKind::Unsupported)?.manifest().history;
            let coinbase = body.transactions.first().ok_or_else(|| bad("missing refund coinbase"))?;
            let Some(index) = pos
                .output_index(q.transaction, current, &coinbase.outputs)
                .map_err(|_| bad("refund payment batch differs from the selected queue"))?
            else {
                break End::Ambiguous(next);
            };
            let id = coinbase.id();
            drop(body);
            if next == q.tip {
                break End::Unaccepted(next);
            }
            let credit = payment_acceptance(api, q.tip, next, id, limits)?
                .ok_or_else(|| pending("refund coinbase acceptance unavailable"))?;
            break End::Credited { payment: next, coinbase: id, index, accepting: credit.block, daa: credit.utxo_daa };
        }
        if steps.len() == limit {
            break End::Continue(next);
        }
        block = next;
    };
    Ok(Page { request: q, epoch, generation, row: row.ok_or(ErrorKind::InvalidData)?, steps, end })
}
