//! One bounded selected-chain page. Start at the accepted refund and
//! follow each immediate child until the first parent that pays this key.
use super::{ConsensusApi, Hash64, Params, bad, check_point, hash, import_epoch, other, payout, pending};
use kaspa_consensus_core::{
    errors::consensus::ConsensusError,
    header::GC2_HEADER_VERSION,
    palw_autonomous_income::{checked_income_block, credit::payment_acceptance},
    palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2,
};
use kaspa_rpc_core::market_action::refund::origin::{ExpiryPage, Origin};
use kaspa_rpc_core::market_action::refund::payment::{End, PAGE, Page, Position, Request, Step};
use std::io::{self, ErrorKind};

pub(super) fn history(error: ConsensusError) -> io::Error {
    match error {
        ConsensusError::HeaderNotFound(_) | ConsensusError::BlockNotFound(_) | ConsensusError::MissingData(_) => {
            io::Error::new(ErrorKind::WouldBlock, error)
        }
        ConsensusError::InvalidBlock(_) => io::Error::new(ErrorKind::InvalidData, error),
        _ => error.into_history_io_v1(),
    }
}

pub(super) fn observe(api: &dyn ConsensusApi, params: &Params, q: Request, epoch: u64) -> io::Result<Page> {
    checked(api, q, epoch, |generation| read(api, params, q, epoch, generation, false))
}

// No expiry block is saved in HISTORY. Seek the resting -> expired
// edge with a bounded number of direct native state reads per page.
pub(super) fn expiry(api: &dyn ConsensusApi, params: &Params, q: Request, epoch: u64, placement: bool) -> io::Result<ExpiryPage> {
    checked(api, q, epoch, |generation| {
        let mut limit = PAGE;
        let mut block = q.start;
        let mut candidate = None;
        for i in 0..PAGE {
            let h = api.get_header(block).map_err(history)?;
            let profile = params.isolated_gc2_profile_at(h.daa_score).ok_or(ErrorKind::Unsupported)?;
            let book = params.palw_market_book_at(h.daa_score).ok_or(ErrorKind::Unsupported)?;
            let limits = profile.manifest().history;
            limit = limit.min(limits.max_parent_reads as usize).min(limits.max_parent_edges as usize);
            if h.version != GC2_HEADER_VERSION
                || !params.palw_current_protocol_active_at(h.daa_score)
                || !params.palw_common_admission_active_at(h.daa_score)
                || limit < 2
            {
                return Err(ErrorKind::Unsupported.into());
            }
            let parent = h.gc2_extension.security_parent;
            if i >= limit
                || h.hash != block
                || hash(&h) != block
                || parent == block
                || api.get_selected_parent_hash(block).map_err(history)? != parent
            {
                return Err(pending("expiry history parent or read budget changed"));
            }
            let row = payout::read(api, block, block, |state| {
                state.check_gc2_configured_state(params)?;
                if state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
                    return Err(bad("expiry safety stop"));
                }
                state.checked_auction_order(book, q.transaction).map_err(|_| bad("invalid expiry order"))
            })?;
            let boundary = match (placement, row["status"].as_str()) {
                (true, Some("not-found")) => true,
                (true, _) if row["buy"] == true && row["fills"].is_array() => false,
                (false, Some("expired")) if row["buy"] == true => false,
                (false, Some("partial" | "resting")) if row["buy"] == true => true,
                _ => return Err(pending("missing order transition predecessor")),
            };
            if boundary {
                let edge = candidate.ok_or_else(|| pending("order transition unavailable"))?;
                return Ok(ExpiryPage { request: q, epoch, generation, block: edge, found: true });
            }
            candidate = Some(block);
            if i + 1 == limit {
                // Include the boundary state on both pages.
                return Ok(ExpiryPage { request: q, epoch, generation, block, found: false });
            }
            block = parent;
        }
        Err(pending("expiry not found in retained history"))
    })
}

// Historical listing cancellation retains only the order ID, cancelling
// ID and block. Reopen both exact bodies after releasing the native state
// callbacks. Never infer the old terms from the refund amount.
fn listing_pair(
    api: &dyn ConsensusApi,
    params: &Params,
    q: Request,
    header: &kaspa_consensus_core::header::Header,
    event: Hash64,
) -> io::Result<[(Hash64, kaspa_consensus_core::palw_state_v2::moe3_order::Order); 2]> {
    use kaspa_consensus_core::{
        palw_state_v2::moe3_order::Order, palw_tb1::verify_accepted_body, subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    };
    use kaspa_rpc_core::market_action::{possible_payer, sources};
    let profile = params.isolated_gc2_profile_at(header.daa_score).ok_or(ErrorKind::Unsupported)?;
    let book = params.palw_market_book_at(header.daa_score).ok_or(ErrorKind::Unsupported)?;
    let parent = header.gc2_extension.security_parent;
    let previous = api.get_header(parent).map_err(history)?;
    if previous.hash != parent || hash(&previous) != parent || previous.version != GC2_HEADER_VERSION {
        return Err(bad("invalid original listing parent"));
    }
    if book.listing.is_none()
        || params.palw_market_book_at(previous.daa_score) != Some(book)
        || params.isolated_gc2_profile_at(previous.daa_score).map(|p| p.id()) != Some(profile.id())
    {
        return Err(ErrorKind::Unsupported.into());
    }
    let (blocks, locations) = super::trade_payment::acceptance(api, header, &previous, profile)?;
    let mut headers = std::collections::BTreeMap::new();
    for &block in &blocks {
        let h = api.get_header(block).map_err(history)?;
        if h.hash != block || hash(&h) != block {
            return Err(bad("invalid listing source header"));
        }
        headers.insert(block, h);
    }
    if !sources::listing_precedes(profile, header, parent, &blocks, &headers, &locations, q.transaction, event)? {
        return Err(bad("listing cancelled before placement"));
    }
    let packet = |id| -> io::Result<(Hash64, Order)> {
        let &(source, index) = locations.get(&id).ok_or_else(|| bad("missing listing source"))?;
        let body = api.get_block(source).map_err(history)?;
        verify_accepted_body(&body, source).map_err(|_| bad("invalid listing source body"))?;
        let tx = body.transactions.get(index as usize).ok_or_else(|| bad("missing listing transaction"))?;
        let order: Order = borsh::from_slice(tx.payload.get(8..).ok_or(ErrorKind::InvalidData)?)?;
        if index == 0
            || tx.id() != id
            || !tx.id_is_current()
            || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || tx.inputs.iter().any(|input| input.signature_script.is_empty())
            || order.payload() != tx.payload
            || order.genesis != params.genesis.hash
            || order.deadline < header.daa_score
        {
            return Err(bad("inconsistent listing packet"));
        }
        // This key is a filter. Confirmation also requires the native
        // CANCEL row, authenticated occurrence and exact queue recipient.
        Ok((possible_payer(tx).ok_or_else(|| pending("listing payer unavailable"))?, order))
    };
    Ok([packet(q.transaction)?, packet(event)?])
}

pub(super) fn origin(api: &dyn ConsensusApi, params: &Params, q: Request, epoch: u64) -> io::Result<Origin> {
    checked(api, q, epoch, |generation| {
        let header = api.get_header(q.start).map_err(history)?;
        let parent = api.get_selected_parent_hash(q.start).map_err(history)?;
        if header.hash != q.start
            || hash(&header) != q.start
            || header.version != GC2_HEADER_VERSION
            || header.gc2_extension.security_parent != parent
            || !api.palw_gc2_checked_ancestor_v1(parent, q.start)?
        {
            return Err(bad("refund origin parent mismatch"));
        }
        let load = |block| {
            let h = api.get_header(block).map_err(history)?;
            let profile = params.isolated_gc2_profile_at(h.daa_score).ok_or(ErrorKind::Unsupported)?;
            let book = params.palw_market_book_at(h.daa_score).ok_or(ErrorKind::Unsupported)?;
            if h.hash != block
                || hash(&h) != block
                || h.version != GC2_HEADER_VERSION
                || profile.manifest().history.max_parent_reads < 2
                || !params.palw_current_protocol_active_at(h.daa_score)
                || !params.palw_common_admission_active_at(h.daa_score)
            {
                return Err(ErrorKind::Unsupported.into());
            }
            payout::read(api, block, block, |state| {
                state.check_gc2_configured_state(params)?;
                if state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
                    return Err(bad("refund origin safety stop"));
                }
                let row =
                    state.checked_auction_order(book, q.transaction).map_err(|_| bad("inconsistent retained refund order"))?;
                let opening = PalwCommittedOpeningV2::of(state, params).ok_or_else(|| bad("refund state opening unavailable"))?;
                let clock = if row["status"] == "expired" && block == q.start {
                    let model = row["model"]
                        .as_str()
                        .and_then(|s| s.parse::<Hash64>().ok())
                        .ok_or_else(|| bad("invalid expiry model"))?;
                    let market = state.listing_status(model).map_err(|_| bad("expiry clock unavailable"))?;
                    Some((h.daa_score, market["elapsedMs"].as_u64().ok_or_else(|| pending("expiry clock missing"))?))
                } else {
                    None
                };
                Ok((opening, row, Position::read(state, q.transaction)?, clock))
            })
        };
        let (before, old, prior, _) = load(parent)?;
        if prior.is_some() {
            return Err(bad("refund already present before closing order"));
        }
        let (after, row, queued, clock) = load(q.start)?;
        if header.palw_state_root != before.committed_root() {
            return Err(bad("refund parent does not match closing header"));
        }
        if q.start != q.tip {
            let next = child(api, q.start, q.tip)?;
            let h = api.get_header(next).map_err(history)?;
            if h.hash != next
                || hash(&h) != next
                || h.version != GC2_HEADER_VERSION
                || h.gc2_extension.security_parent != q.start
                || h.palw_state_root != after.committed_root()
            {
                return Err(bad("refund post-state does not match selected child"));
            }
        }
        if old["status"] == "not-found" && row["status"] == "cancelled" && row["releasedSompi"].is_null() {
            let event = row["cancelTransaction"]
                .as_str()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| bad("invalid cancellation event"))?;
            let [opening, closing] = listing_pair(api, params, q, &header, event)?;
            return Origin::from_listing_pair(
                q,
                epoch,
                generation,
                parent,
                before,
                after,
                &row,
                queued,
                header.blue_score,
                opening,
                closing,
            );
        }
        Origin::new(q, epoch, generation, parent, before, after, &old, &row, queued, header.blue_score, clock)
    })
}

pub(super) fn checked<T>(
    api: &dyn ConsensusApi,
    q: Request,
    epoch: u64,
    action: impl FnOnce(u64) -> io::Result<T>,
) -> io::Result<T> {
    let publication @ (generation, selected, confirmed) = api.palw_order_publication_v1()?;
    if selected != q.tip
        || api.palw_producer_read_generation_v1() != Some(generation)
        || !api.palw_gc2_checked_ancestor_v1(confirmed, q.tip)?
        || !api.palw_gc2_checked_ancestor_v1(q.start, q.tip)?
    {
        return Err(pending("refund history publication changed"));
    }
    let result = action(generation);
    check_point(q.tip, api.get_checked_sink_v1().map_err(other)?, epoch, import_epoch(api)?)?;
    if api.palw_order_publication_v1()? != publication || api.palw_producer_read_generation_v1() != Some(generation) {
        return Err(pending("refund history publication changed"));
    }
    result
}

pub(super) fn child(api: &dyn ConsensusApi, block: Hash64, tip: Hash64) -> io::Result<Hash64> {
    let next = api.palw_service_payment_child_v1(block, tip)?.ok_or_else(|| pending("missing refund payment successor"))?;
    if next == block
        || next == Hash64::default()
        || api.get_selected_parent_hash(next).map_err(history)? != block
        || !api.palw_gc2_checked_ancestor_v1(next, tip)?
    {
        return Err(pending("refund payment branch changed"));
    }
    Ok(next)
}

pub(super) fn trade(api: &dyn ConsensusApi, params: &Params, q: Request, epoch: u64) -> io::Result<Page> {
    checked(api, q, epoch, |generation| read(api, params, q, epoch, generation, true))
}

fn read(api: &dyn ConsensusApi, params: &Params, q: Request, epoch: u64, generation: u64, trade: bool) -> io::Result<Page> {
    let mut steps = Vec::new();
    let mut block = q.start;
    let mut row = None;
    let mut limit = PAGE;
    let end = loop {
        let header = api.get_header(block).map_err(history)?;
        let profile = params.isolated_gc2_profile_at(header.daa_score).ok_or(ErrorKind::Unsupported)?;
        if header.version != GC2_HEADER_VERSION
            || params.palw_market_book_at(header.daa_score).is_none()
            || !params.palw_current_protocol_active_at(header.daa_score)
            || !params.palw_common_admission_active_at(header.daa_score)
        {
            return Err(ErrorKind::Unsupported.into());
        }
        let parent = header.gc2_extension.security_parent;
        if header.hash != block || hash(&header) != block || parent != api.get_selected_parent_hash(block).map_err(history)? {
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
                (if trade { Position::read_key(state, q.transaction) } else { Position::read(state, q.transaction)? })
                    .ok_or_else(|| pending("missing selected payment queue entry"))?;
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
                .index_for_key(
                    if trade {
                        q.transaction
                    } else {
                        kaspa_consensus_core::palw_state_v2::palw_model_refund_payout_key_v1(&q.transaction)
                    },
                    current,
                    &coinbase.outputs,
                )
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

#[cfg(test)]
mod payment_history_tests {
    use super::*;
    use kaspa_consensus_core::errors::consensus::HistoryReadV1;
    #[test]
    fn missing_listing_bodies_leave_payment_unknown_but_conflicts_are_not_downgraded() {
        let block = Hash64::from_u64_word(8);
        for error in [
            ConsensusError::BlockNotFound(block),
            ConsensusError::HeaderNotFound(block),
            ConsensusError::MissingData(block),
            ConsensusError::History(HistoryReadV1::Unavailable, "pending".into()),
        ] {
            let result = history(error);
            assert_eq!(result.kind(), ErrorKind::WouldBlock);
            assert!(result.get_ref().unwrap().is::<ConsensusError>());
        }
        assert_eq!(history(ConsensusError::InvalidBlock(block)).kind(), ErrorKind::InvalidData);
        assert_eq!(
            history(ConsensusError::History(HistoryReadV1::InvalidData, "conflict".into())).kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(history(ConsensusError::History(HistoryReadV1::Interrupted, "stopped".into())).kind(), ErrorKind::Interrupted);
    }
}
