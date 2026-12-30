//! One bounded selected-chain page. Start at the selected market obligation and
//! follow each immediate child until the first parent that pays this key.
use super::{ConsensusApi, Hash64, Params, bad, check_point, hash, import_epoch, other, payout, pending};
use kaspa_consensus_core::{
    block::Block,
    palw_native_resource_v1::NativeDecodeErrorV1,
    errors::consensus::ConsensusError,
    header::GC2_HEADER_VERSION,
    palw_autonomous_income::{checked_income_block, credit::{PaymentAcceptance, payment_acceptance}},
    tx::TransactionOutpoint,
    palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2,
    palw_state_v2::PalwPayoutV2,
};
use kaspa_rpc_core::market_action::refund::origin::{ExpiryPage, Origin};
use kaspa_rpc_core::market_action::refund::payment::{End, PAGE, Page, Position, ProceedsPage, ProceedsRequest, Request, Step};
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

fn body_error(error: NativeDecodeErrorV1<()>) -> io::Error {
    match error {
        NativeDecodeErrorV1::Resource(why) => io::Error::new(ErrorKind::WouldBlock, why),
        NativeDecodeErrorV1::Decode(()) => bad("invalid market source body"),
    }
}

pub(super) fn market_body(api: &dyn ConsensusApi, source: Hash64) -> io::Result<Block> {
    let body = api.get_block(source).map_err(history)?;
    kaspa_consensus_core::palw_tb1::verify_accepted_body(&body, source).map_err(body_error)?;
    Ok(body)
}

pub(super) fn observe(api: &dyn ConsensusApi, params: &Params, q: Request, epoch: u64) -> io::Result<Page> {
    checked(api, q.tip, q.start, epoch, |generation| {
        let (row, steps, end) = read(api, params, q.tip, q.start, Source::Refund(q.transaction))?;
        Ok(Page { request: q, epoch, generation, row, steps, end })
    })
}

// A market payout key is the native key itself. Feeding it through
// refund derivation would follow an unrelated obligation.
#[derive(Clone, Copy)]
enum Source {
    Refund(Hash64),
    Proceeds(Hash64),
}

pub(super) fn proceeds(api: &dyn ConsensusApi, params: &Params, q: ProceedsRequest, epoch: u64) -> io::Result<ProceedsPage> {
    q.validate()?;
    checked(api, q.tip, q.start, epoch, |generation| {
        let (row, steps, end) = read(api, params, q.tip, q.start, Source::Proceeds(q.key))?;
        Ok(ProceedsPage { request: q, epoch, generation, row, steps, end })
    })
}

// No expiry block is saved in HISTORY. Seek the resting -> expired
// edge with a bounded number of direct native state reads per page.
pub(super) fn expiry(api: &dyn ConsensusApi, params: &Params, q: Request, epoch: u64, placement: bool) -> io::Result<ExpiryPage> {
    checked(api, q.tip, q.start, epoch, |generation| {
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
        palw_state_v2::moe3_order::Order, subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    };
    use super::trade_payment::{ReadScope, acceptance};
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
    let (blocks, locations) = acceptance(api, header, &previous, profile, ReadScope::ListingPair)?;
    let mut headers = std::collections::BTreeMap::new();
    for &block in &blocks {
        let h = if block == parent { previous.clone() } else { api.get_header(block).map_err(history)? };
        if h.hash != block || hash(&h) != block {
            return Err(bad("invalid listing source header"));
        }
        headers.insert(block, h);
    }
    if !sources::listing_precedes(profile, header, parent, &blocks, &headers, &locations, q.transaction, event)? {
        return Err(bad("listing cancelled before placement"));
    }
    // Opening and cancellation can be in the same source. Reuse the
    // checked body within this read only. Release it before loading another.
    let mut retained: Option<Block> = None;
    let mut packet = |id| -> io::Result<(Hash64, Order)> {
        let &(source, index) = locations.get(&id).ok_or_else(|| bad("missing listing source"))?;
        if retained.as_ref().is_none_or(|body| body.hash() != source) {
            drop(retained.take());
            retained = Some(market_body(api, source)?);
        }
        let body = retained.as_ref().ok_or(ErrorKind::InvalidData)?;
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
        let payer = possible_payer(tx).ok_or_else(|| pending("listing payer unavailable"))?;
        if !order.deposit_matches(payer, &tx.outputs) {
            return Err(bad("listing cash output differs from the accepted order"));
        }
        Ok((payer, order))
    };
    Ok([packet(q.transaction)?, packet(event)?])
}

pub(super) fn origin(api: &dyn ConsensusApi, params: &Params, q: Request, epoch: u64) -> io::Result<Origin> {
    checked(api, q.tip, q.start, epoch, |generation| {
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
                let row = state.checked_auction_order(book, q.transaction).map_err(|_| bad("inconsistent retained refund order"))?;
                let opening = PalwCommittedOpeningV2::of(state, params).ok_or_else(|| bad("refund state opening unavailable"))?;
                let clock = if row["status"] == "expired" && block == q.start {
                    let model =
                        row["model"].as_str().and_then(|s| s.parse::<Hash64>().ok()).ok_or_else(|| bad("invalid expiry model"))?;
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
    tip: Hash64,
    start: Hash64,
    epoch: u64,
    action: impl FnOnce(u64) -> io::Result<T>,
) -> io::Result<T> {
    let publication @ (generation, selected, confirmed) = api.palw_order_publication_v1()?;
    if selected != tip
        || api.palw_producer_read_generation_v1() != Some(generation)
        || !api.palw_gc2_checked_ancestor_v1(confirmed, tip)?
        || !api.palw_gc2_checked_ancestor_v1(start, tip)?
    {
        return Err(pending("market history publication changed"));
    }
    let result = action(generation);
    check_point(tip, api.get_checked_sink_v1().map_err(other)?, epoch, import_epoch(api)?)?;
    if api.palw_order_publication_v1()? != publication || api.palw_producer_read_generation_v1() != Some(generation) {
        return Err(pending("market history publication changed"));
    }
    result
}

pub(super) fn child(api: &dyn ConsensusApi, block: Hash64, tip: Hash64) -> io::Result<Hash64> {
    let next = api.palw_service_payment_child_v1(block, tip)?.ok_or_else(|| pending("missing market payment successor"))?;
    if next == block
        || next == Hash64::default()
        || api.get_selected_parent_hash(next).map_err(history)? != block
        || !api.palw_gc2_checked_ancestor_v1(next, tip)?
    {
        return Err(pending("market payment branch changed"));
    }
    Ok(next)
}

// Older clients request the same exact native key with the three-hash envelope.
pub(super) fn trade(api: &dyn ConsensusApi, params: &Params, q: Request, epoch: u64) -> io::Result<Page> {
    let page = proceeds(api, params, ProceedsRequest { tip:q.tip, start:q.start, key:q.transaction }, epoch)?;
    Ok(Page { request:q, epoch, generation:page.generation, row:page.row, steps:page.steps, end:page.end })
}

fn read(
    api: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    start: Hash64,
    source: Source,
) -> io::Result<(PalwPayoutV2, Vec<Step>, End)> {
    let mut steps = Vec::new();
    let mut block = start;
    let mut row = None;
    let mut limit = PAGE;
    let mut prior = None;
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
            return Err(bad("market payment parent differs from selected header"));
        }
        if prior.is_some_and(|(block, root)| parent != block || header.palw_state_root != root) {
            return Err(bad("market payout queue differs from the selected parent commitment"));
        }
        let limits = profile.manifest().history;
        limit = limit.min(limits.max_parent_reads as usize).min(limits.max_parent_edges as usize);
        if steps.len() >= limit {
            return Err(pending("market history read bound changed"));
        }
        // The start and each immediate successor have already been checked
        // against the pinned tip. Do not walk the entire chain from it.
        let (opening, current, position) = payout::read(api, block, block, |state| {
            state.check_gc2_configured_state(params)?;
            if state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
                return Err(bad("market history safety stop"));
            }
            let (value, position) = match source {
                Source::Refund(transaction) => Position::read(state, transaction)?,
                Source::Proceeds(key) => Position::proceeds(state, key)?,
            }
            .ok_or_else(|| pending("missing selected market queue entry"))?;
            let opening = PalwCommittedOpeningV2::of(state, params).ok_or_else(|| pending("market queue opening unavailable"))?;
            Ok((opening, value, position))
        })?;
        if current.amount == 0 || row.replace(current).is_some_and(|old| old != current) {
            return Err(bad("market changed before the first payable edge"));
        }
        let committed = opening.committed_root();
        steps.push(Step { block, parent, root: opening.inner_root, position });
        if block == tip {
            break End::AtTip;
        }
        let next = child(api, block, tip)?;
        let pos = &steps.last().ok_or(ErrorKind::InvalidData)?.position;
        if matches!(pos, Position::Payable(_)) {
            let body = checked_income_block(api, next)?;
            if body.header.version != GC2_HEADER_VERSION
                || body.header.gc2_extension.security_parent != block
                || body.header.palw_state_root != committed
            {
                return Err(bad("market coinbase does not extend the paying queue"));
            }
            let limits = params.isolated_gc2_profile_at(body.header.daa_score).ok_or(ErrorKind::Unsupported)?.manifest().history;
            let coinbase = body.transactions.first().ok_or_else(|| bad("missing market coinbase"))?;
            let key = match source {
                Source::Refund(transaction) => kaspa_consensus_core::palw_state_v2::palw_model_refund_payout_key_v1(&transaction),
                Source::Proceeds(key) => key,
            };
            let found = pos.coinbase_output_index(key, current, coinbase)
                .map_err(|_| bad("market payment batch differs from the selected queue"))?;
            let Some(index) = found else {
                break End::Ambiguous(next);
            };
            let id = coinbase.id();
            drop(body);
            if next == tip {
                break End::Unaccepted(next);
            }
            let credit =
                payment_acceptance(api, tip, next, id, limits)?.ok_or_else(|| pending("market coinbase acceptance unavailable"))?;
            let accepted = api.get_header(credit.block).map_err(history)?;
            if accepted.version != GC2_HEADER_VERSION
                || accepted.gc2_extension.security_parent != next
                || accepted.hash != credit.block
                || hash(&accepted) != credit.block
                || accepted.daa_score != credit.utxo_daa
                || api.get_selected_parent_hash(credit.block).map_err(history)? != next
            {
                return Err(bad("market coinbase accepting parent mismatch"));
            }
            break credited(api, tip, next, credit, TransactionOutpoint::new(id, index), current)?;
        }
        if steps.len() == limit {
            // The next call starts a new page. Bind the outgoing edge
            // before losing the current parent's committed opening.
            let h = api.get_header(next).map_err(history)?;
            if h.hash != next
                || hash(&h) != next
                || h.version != GC2_HEADER_VERSION
                || h.gc2_extension.security_parent != block
                || h.palw_state_root != committed
            {
                return Err(bad("market payment continuation parent mismatch"));
            }
            break End::Continue(next);
        }
        prior = Some((block, committed));
        block = next;
    };
    Ok((row.ok_or(ErrorKind::InvalidData)?, steps, end))
}

// Keep an unavailable original addition retryable even if the selected
// coinbase id, amount and acceptance have already been verified.
fn credited(
    api: &dyn ConsensusApi,
    tip: Hash64,
    payment: Hash64,
    credit: PaymentAcceptance,
    point: TransactionOutpoint,
    row: PalwPayoutV2,
) -> io::Result<End> {
    api.palw_market_credit_v1(tip, payment, credit, point, row)?;
    Ok(End::Credited {
        payment, coinbase: point.transaction_id, index: point.index, accepting: credit.block, daa: credit.utxo_daa,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{errors::pruning::PruningImportResult, pruning::PruningImportSessionStateV1};
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Reader(AtomicU64);
    impl ConsensusApi for Reader {
        fn get_sink(&self) -> Hash64 {
            Hash64::from_u64_word(9)
        }
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            Some(self.0.load(Ordering::SeqCst))
        }
        fn palw_order_publication_v1(&self) -> io::Result<(u64, Hash64, Hash64)> {
            Ok((self.0.load(Ordering::SeqCst), self.get_sink(), self.get_sink()))
        }
        fn palw_gc2_checked_ancestor_v1(&self, low: Hash64, high: Hash64) -> io::Result<bool> {
            Ok(high == self.get_sink() && (low == high || low == Hash64::from_u64_word(7)))
        }
        fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
            Ok((Default::default(), true))
        }
        fn is_pruning_point_anticone_fully_synced(&self) -> bool {
            true
        }
    }

    #[test]
    fn market_refund_and_sale_wait_for_the_original_addition_after_a_reorg() {
        struct History(Option<ErrorKind>);
        impl ConsensusApi for History {
            fn palw_market_credit_v1(
                &self, tip: Hash64, payment: Hash64, credit: PaymentAcceptance,
                point: TransactionOutpoint, row: PalwPayoutV2,
            ) -> io::Result<()> {
                let h = Hash64::from_u64_word;
                assert_eq!((tip, payment, credit.block, credit.utxo_daa), (h(9), h(5), h(6), 17));
                assert_eq!(point, TransactionOutpoint::new(h(4), 3));
                assert_eq!((row.payload, row.amount), (h(2), 120));
                match self.0 {
                    None => Ok(()),
                    Some(kind) => Err(kind.into()),
                }
            }
        }
        let h = Hash64::from_u64_word;
        let read = |error| credited(
            &History(error), h(9), h(5), PaymentAcceptance { block: h(6), utxo_daa: 17 },
            TransactionOutpoint::new(h(4), 3), PalwPayoutV2 { payload: h(2), amount: 120 },
        );
        for kind in [ErrorKind::WouldBlock, ErrorKind::InvalidData, ErrorKind::Unsupported] {
            assert_eq!(read(Some(kind)).unwrap_err().kind(), kind);
        }
        assert_eq!(read(None).unwrap(), End::Credited {
            payment: h(5), coinbase: h(4), index: 3, accepting: h(6), daa: 17,
        });
    }

    #[test]
    fn payment_page_cannot_cross_an_import_or_same_tip_republication() {
        let reader = Reader(AtomicU64::new(5));
        let tip = reader.get_sink();
        let start = Hash64::from_u64_word(7);
        let epoch = import_epoch(&reader).unwrap();
        let read = |start, epoch| checked(&reader, tip, start, epoch, Ok);
        assert_eq!(read(start, epoch).unwrap(), 5);
        assert_eq!(read(start, epoch + 1).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(read(Hash64::from_u64_word(8), epoch).unwrap_err().kind(), ErrorKind::WouldBlock);
        for result in [Ok(()), Err(bad("stale payout"))] {
            let changed = checked(&reader, tip, start, epoch, |generation| {
                reader.0.store(generation + 1, Ordering::SeqCst);
                result
            });
            assert_eq!(changed.unwrap_err().kind(), ErrorKind::WouldBlock);
        }
    }
}

#[cfg(test)]
mod payment_history_tests {
    use super::*;
    use kaspa_consensus_core::errors::consensus::HistoryReadV1;
    #[test]
    fn verification_capacity_and_malformed_market_bodies_remain_distinct() {
        use kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1;
        assert_eq!(body_error(NativeDecodeErrorV1::Resource(NativeCoverageV1::zero())).kind(), ErrorKind::WouldBlock);
        assert_eq!(body_error(NativeDecodeErrorV1::Decode(())).kind(), ErrorKind::InvalidData);
    }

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
