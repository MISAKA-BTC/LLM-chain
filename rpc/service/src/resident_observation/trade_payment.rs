//! Resolve one selected block's owner distributions from the bounded
//! parent OPEN index and the current block's accepted IDs. Historical
//! FILL and HISTORY tables are never enumerated.
use super::{ConsensusApi, Hash64, PalwChainStateV2, Params, bad, hash, payout, pending, refund_payment};
use kaspa_consensus_core::{
    header::{GC2_HEADER_VERSION, Header},
    merkle::chained_accepted_id_root,
    palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2 as Opening,
    palw_gc2::profile::Gc2Profile,
    palw_state_v2::moe3_order::batch::Profile,
};
use kaspa_rpc_core::market_action::refund::{
    payment::Request,
    trade::{Distribution, Leg, Origin, release},
};
use kaspa_rpc_core::market_action::sources;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, ErrorKind},
};

fn id(value: &Value) -> io::Result<Hash64> {
    value
        .as_str()
        .and_then(|s| s.parse().ok())
        .filter(|x| *x != Hash64::default())
        .ok_or_else(|| bad("invalid market payment identity"))
}
fn amount(v: &Value) -> io::Result<u64> {
    v.as_u64().ok_or_else(|| bad("invalid payment amount"))
}

fn open_ids(state: &PalwChainStateV2, book: Profile) -> io::Result<BTreeSet<Hash64>> {
    const TABLE: u8 = 212;
    const OPEN: &[u8] = b"MOE3/batch/v1/open/";
    let db = state.kernel_route_state_v1().ok_or_else(|| pending("market index unavailable"))?;
    let mut orders = BTreeSet::new();
    for ((table, key), _) in db.aux.range((TABLE, OPEN.to_vec())..) {
        if *table != TABLE || !key.starts_with(OPEN) {
            break;
        }
        if key.len() != OPEN.len() + 64 || orders.len() >= book.max_orders as usize {
            return Err(bad("invalid open market index"));
        }
        orders.insert(Hash64::from_slice(&key[OPEN.len()..]));
    }
    Ok(orders)
}

fn sales(
    state: &PalwChainStateV2,
    book: Profile,
    q: Request,
    model: Hash64,
    owner: Hash64,
    active: &BTreeSet<Hash64>,
    accepted: &BTreeSet<Hash64>,
) -> io::Result<Vec<Distribution>> {
    let mut groups = BTreeMap::<u64, Distribution>::new();
    for &order in active.union(accepted) {
        let row = state.checked_auction_order(book, order).map_err(|_| bad("invalid seller history"))?;
        if row["model"] != json!(model) || row["owner"] != json!(owner) || row["buy"] != false || !row["fills"].is_array() {
            continue;
        }
        if row["fillsTruncated"] == true {
            return Err(pending("seller fill history incomplete"));
        }
        for fill in row["fills"].as_array().ok_or(ErrorKind::InvalidData)? {
            if id(&fill["block"])? != q.start {
                continue;
            }
            let seq = amount(&fill["tradeSequence"])?;
            let taker = id(&fill["taker"])?;
            if !accepted.contains(&taker) || (order == taker) == (id(&fill["maker"])? == order) {
                return Err(bad("unbound seller fill"));
            }
            let group = groups.entry(seq).or_insert_with(|| Distribution {
                event: taker,
                sequence: seq,
                ordinal: 0,
                amount: 0,
                orders: BTreeMap::new(),
            });
            if group.event != taker {
                return Err(bad("conflicting market priority"));
            }
            let net = amount(&fill["sellerNetSompi"])?;
            group.amount = group.amount.checked_add(net).ok_or(ErrorKind::InvalidData)?;
            let total = group.orders.entry(order).or_default();
            *total = total.checked_add(net).ok_or(ErrorKind::InvalidData)?;
        }
    }
    Ok(groups.into_values().collect())
}

fn auction(state: &PalwChainStateV2, row: &Value, owner: Hash64, open: &BTreeSet<Hash64>) -> io::Result<Distribution> {
    let receipt = id(&row["clearing"]["receipt"])?;
    let ids: Vec<_> = open.iter().copied().collect();
    // Native ownerRoundSale is present only if both sides of the entire
    // round reconcile with its clearing volumes, including pool lots.
    let batch = state.auction_orders(&ids).map_err(|_| bad("invalid auction seller totals"))?;
    let mut orders = BTreeMap::new();
    let mut total = None;
    for order in ids {
        let item = &batch["orders"][order.to_string()];
        if item["buy"] != false
            || item["owner"] != json!(owner)
            || item["clearing"]["receipt"] != json!(receipt)
            || item["filledLots"] == 0
        {
            continue;
        }
        let sale = &item["ownerRoundSale"];
        if sale.is_null() {
            return Err(pending("incomplete owner round"));
        }
        let values = (amount(&sale["grossSompi"])?, amount(&sale["sellerNetSompi"])?);
        if total.replace(values).is_some_and(|old| old != values) {
            return Err(bad("conflicting auction seller totals"));
        }
        orders.insert(order, amount(&item["grossSompi"])?);
    }
    let (gross, net) = total.ok_or_else(|| pending("auction proceeds unavailable"))?;
    if orders.values().try_fold(0u64, |n, &v| n.checked_add(v)) != Some(gross) {
        return Err(bad("auction seller gross differs"));
    }
    Ok(Distribution { event: receipt, sequence: amount(&row["clearing"]["period"])?, ordinal: 0, amount: net, orders })
}

#[derive(Clone, Copy)]
pub(super) enum ReadScope {
    ListingPair,
    LegacySales,
}

impl ReadScope {
    fn id_limit(self, contract_limit: usize) -> usize {
        // The listing path reopens the ordered commitment but decodes
        // just two transactions. The legacy view scans every order.
        let local = match self {
            Self::ListingPair => sources::MAX_IDS,
            Self::LegacySales => 512,
        };
        local.min(contract_limit)
    }
}

pub(super) fn acceptance(
    api: &dyn ConsensusApi,
    h: &Header,
    prior: &Header,
    profile: Gc2Profile,
    scope: ReadScope,
) -> io::Result<(Vec<Hash64>, sources::Locations)> {
    let parent = prior.hash;
    let limits = profile.manifest().history;
    let mut accepted = sources::Locations::new();
    let mut blocks = Vec::new();
    let mut read = false;
    api.palw_with_gc2_acceptance_v1(h.hash, limits, &mut |groups| {
        if std::mem::replace(&mut read, true)
            || groups.len() > limits.max_merge_groups as usize
            || groups.first().map(|g| g.block_hash) != Some(parent)
        {
            return Err(bad("invalid trade acceptance groups"));
        }
        if groups.len() > sources::MAX_GROUPS {
            return Err(pending("trade source groups over budget"));
        }
        let mut sources = BTreeSet::new();
        for group in groups {
            if !sources.insert(group.block_hash) {
                return Err(bad("duplicate trade source block"));
            }
            blocks.push(group.block_hash);
            let mut last = None;
            for entry in &group.accepted_transactions {
                if accepted.len() >= scope.id_limit(limits.max_accepted_transactions as usize) {
                    return Err(pending("trade source read over budget"));
                }
                if last.replace(entry.index_within_block).is_some_and(|i| i >= entry.index_within_block)
                    || accepted.insert(entry.transaction_id, (group.block_hash, entry.index_within_block)).is_some()
                {
                    return Err(bad("unordered or duplicate trade source"));
                }
            }
        }
        if groups.first().and_then(|g| g.accepted_transactions.first()).map(|e| e.index_within_block) != Some(0) {
            return Err(pending("trade parent coinbase unavailable"));
        }
        Ok(())
    })?;
    if !read {
        return Err(pending("trade acceptance unavailable"));
    }
    if chained_accepted_id_root(prior.accepted_id_merkle_root, accepted.keys().copied().collect()) != h.accepted_id_merkle_root {
        return Err(bad("trade source set differs from acceptance"));
    }

    Ok((blocks, accepted))
}

pub(super) fn observe(api: &dyn ConsensusApi, params: &Params, q: Request, epoch: u64) -> io::Result<Origin> {
    refund_payment::checked(api, q.tip, q.start, epoch, |generation| {
        let h = api.get_header(q.start).map_err(refund_payment::history)?;
        let parent = api.get_selected_parent_hash(q.start).map_err(refund_payment::history)?;
        let prior = api.get_header(parent).map_err(refund_payment::history)?;
        if h.version != GC2_HEADER_VERSION
            || prior.version != GC2_HEADER_VERSION
            || h.hash != q.start
            || hash(&h) != q.start
            || h.gc2_extension.security_parent != parent
            || prior.hash != parent
            || hash(&prior) != parent
            || !api.palw_gc2_checked_ancestor_v1(parent, q.start)?
        {
            return Err(bad("invalid trade origin header"));
        }
        let book = params.palw_market_book_at(h.daa_score).ok_or(ErrorKind::Unsupported)?;
        let profile = params.isolated_gc2_profile_at(h.daa_score).ok_or(ErrorKind::Unsupported)?;
        // The legacy envelope can only express ordinal keys.
        if profile.public_activation().is_some() {
            return Err(ErrorKind::Unsupported.into());
        }
        let limits = profile.manifest().history;
        if limits.max_parent_reads < 2
            || book.listing.is_none()
            || params.palw_market_book_at(prior.daa_score) != Some(book)
            || params.isolated_gc2_profile_at(prior.daa_score).map(|p| p.id()) != Some(profile.id())
            || [prior.daa_score, h.daa_score]
                .iter()
                .any(|&at| !params.palw_current_protocol_active_at(at) || !params.palw_common_admission_active_at(at))
        {
            return Err(ErrorKind::Unsupported.into());
        }
        let opening = |state: &PalwChainStateV2| -> io::Result<Opening> {
            state.check_gc2_configured_state(params)?;
            if state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
                return Err(bad("trade origin safety stop"));
            }
            Opening::of(state, params).ok_or_else(|| bad("missing trade state opening"))
        };
        let (before, open, old, previous) = payout::read(api, parent, parent, |state| {
            let old = state.checked_auction_order(book, q.transaction).map_err(|_| bad("invalid prior order"))?;
            Ok((
                opening(state)?,
                open_ids(state, book)?,
                old,
                state.pending_payouts_iter().map(|(&k, _)| k).collect::<BTreeSet<_>>(),
            ))
        })?;
        if before.committed_root() != h.palw_state_root {
            return Err(bad("trade parent commitment differs"));
        }
        // Auction clearing is independent of accepted order packets at this height.
        let accepted =
            if old["status"] != "open" { acceptance(api, &h, &prior, profile, ReadScope::LegacySales)?.1.into_keys().collect() } else { BTreeSet::new() };
        let result = payout::read(api, q.start, q.start, |state| {
            let after = opening(state)?;
            let row = state.checked_auction_order(book, q.transaction).map_err(|_| bad("invalid trade order"))?;
            if row["status"] == "not-found" {
                return Err(pending("trade order missing"));
            }
            let model = id(&row["model"])?;
            let owner = id(&row["owner"])?;
            let (leg, rows) =
                if old["status"] == "open" && row["status"] == "closed" && row["buy"] == false && open.contains(&q.transaction) {
                    (Leg::Auction, vec![auction(state, &row, owner, &open)?])
                } else if old["status"] == "not-found" && accepted.contains(&q.transaction) && row["buy"] == true {
                    let (saving, rest) = release(&row).ok_or_else(|| pending("no immediate bid release"))?;
                    let cash = saving.checked_add(rest).ok_or(ErrorKind::InvalidData)?;
                    (
                        Leg::Improvement,
                        vec![Distribution {
                            event: q.transaction,
                            sequence: amount(&row["priority"])?,
                            ordinal: 0,
                            amount: cash,
                            orders: BTreeMap::from([(q.transaction, cash)]),
                        }],
                    )
                } else if row["buy"] == false
                    && row["fills"].is_array()
                    && (open.contains(&q.transaction) || accepted.contains(&q.transaction))
                {
                    (Leg::Sale, sales(state, book, q, model, owner, &open, &accepted)?)
                } else {
                    return Err(pending("no matching selected market move"));
                };
            let origin = Origin::new(
                q,
                epoch,
                generation,
                h.daa_score,
                parent,
                before.clone(),
                after,
                model,
                owner,
                leg,
                rows,
                &previous,
                state,
            )?;
            if !origin.matches(&row) {
                return Err(bad("order contradicts trade distribution"));
            }
            Ok(origin)
        })?;
        if q.start != q.tip {
            let next = refund_payment::child(api, q.start, q.tip)?;
            let child = api.get_header(next).map_err(refund_payment::history)?;
            if child.hash != next
                || hash(&child) != next
                || child.version != GC2_HEADER_VERSION
                || child.gc2_extension.security_parent != q.start
                || child.palw_state_root != result.commitments().1
            {
                return Err(bad("trade child commitment differs"));
            }
        }
        Ok(result)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_packets_can_use_the_full_bounded_order_index_without_enlarging_a_legacy_scan() {
        for scope in [ReadScope::ListingPair, ReadScope::LegacySales] {
            assert_eq!(scope.id_limit(127), 127);
        }
        assert_eq!(ReadScope::LegacySales.id_limit(513), 512);
        assert_eq!(ReadScope::ListingPair.id_limit(513), 513);
        assert_eq!(ReadScope::ListingPair.id_limit(usize::MAX), sources::MAX_IDS);
    }
}
