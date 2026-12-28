//! A bounded historical market read. The exact accepted location and the
//! adjacent states must all be available from this consensus publication.
use super::{ConsensusApi, Params, bad, hash, other, payout, pending};
use kaspa_consensus_core::palw_tb1::verify_accepted_body;
use kaspa_consensus_core::{
    Hash64, merkle::chained_accepted_id_root, palw_gc2::profile::HistoryLimits, palw_state_v2::moe3_order::Order,
};
use kaspa_rpc_core::market_action::{
    Accounts, Query, Snapshot,
    effect::{AssetPoint, AssetRows, MAX_TRANSFERS},
    possible_payer,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, ErrorKind};

pub(super) fn observe(api: &dyn ConsensusApi, params: &Params, q: Query, epoch: u64) -> io::Result<(Snapshot, Value)> {
    let publication @ (generation, selected, confirmed) = api.palw_order_publication_v1()?;
    if selected != q.tip || !api.palw_gc2_checked_ancestor_v1(confirmed, q.tip)? {
        return Err(pending("selected POSITION publication changed"));
    }
    let result = read(api, params, q, epoch, generation);
    super::check_point(q.tip, api.get_checked_sink_v1().map_err(other)?, epoch, super::import_epoch(api)?)?;
    if api.palw_order_publication_v1()? != publication {
        return Err(pending("market publication changed"));
    }
    result
}

fn read(api: &dyn ConsensusApi, params: &Params, q: Query, epoch: u64, generation: u64) -> io::Result<(Snapshot, Value)> {
    let a = api.get_header(q.accepting).map_err(other)?;
    let daa = a.daa_score;
    let profile = params.isolated_gc2_profile_at(daa).ok_or(ErrorKind::Unsupported)?;
    if a.hash != q.accepting
        || hash(&a) != q.accepting
        || !params.palw_current_protocol_active_at(daa)
        || !params.palw_common_admission_active_at(daa)
    {
        return Err(bad("invalid market acceptance header or inactive action contract"));
    }
    if !api.palw_gc2_checked_ancestor_v1(q.child, q.tip)?
        || api.get_selected_parent_hash(q.child).map_err(other)? != q.accepting
        || api.get_selected_parent_hash(q.accepting).map_err(other)? != q.parent
    {
        return Err(pending("selected POSITION branch changed"));
    }
    let (candidates, interference) =
        candidates(api, q, params.genesis.hash, a.accepted_id_merkle_root, profile.manifest().history)?;
    let order = *candidates.get(&q.transaction).ok_or_else(|| bad("original market order missing"))?;
    let book = params.palw_market_book_at(daa);
    if matches!(
        order.side,
        kaspa_consensus_core::palw_state_v2::moe3_order::Side::Limit { .. }
            | kaspa_consensus_core::palw_state_v2::moe3_order::Side::Cancel { .. }
            | kaspa_consensus_core::palw_state_v2::moe3_order::Side::Replace { .. }
    ) && book.is_none()
    {
        return Err(ErrorKind::Unsupported.into());
    }
    let at = |block| {
        // The selected-parent chain was checked above. Avoid an unbounded
        // history walk for a long-lived order.
        payout::read(api, block, block, |state| {
            state.check_gc2_configured_state(params)?;
            if state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
                return Err(bad("market history safety stop"));
            }
            Ok((Accounts::selected(state, q.signer, order)?, AssetRows::read(state, book, q.signer, order, &candidates)?))
        })
    };
    let (before, first) = at(q.parent)?;
    let (after, last) = at(q.accepting)?;
    let report = first
        .compare_writers(
            last,
            AssetPoint {
                transaction: q.transaction,
                signed_hash: q.signed_hash,
                source: q.source,
                source_index: q.index,
                accepting: q.accepting,
                committed_by: q.child,
                before_root: before.root,
                after_root: after.root,
                daa,
            },
            interference,
        )
        .ok_or_else(|| bad("inconsistent POSITION action states"))?;
    let snapshot = Snapshot { epoch, generation, daa, accepted_root: a.accepted_id_merkle_root, before, after };
    Ok((snapshot, report["assetEffect"].clone()))
}

// Collect locations under the native history bound. Release the acceptance
// callback before fetching bodies. Only one authenticated body is live at a time.
fn candidates(
    api: &dyn ConsensusApi,
    q: Query,
    genesis: Hash64,
    root: Hash64,
    limits: HistoryLimits,
) -> io::Result<(BTreeMap<Hash64, Order>, bool)> {
    let mut ids = BTreeSet::new();
    let mut locations = BTreeSet::new();
    let mut by_source = BTreeMap::<Hash64, Vec<(u32, Hash64)>>::new();
    let mut called = false;
    api.palw_with_gc2_acceptance_v1(q.accepting, limits, &mut |groups| {
        if std::mem::replace(&mut called, true) || groups.len() > limits.max_merge_groups as usize {
            return Err(bad("invalid POSITION acceptance groups"));
        }
        for group in groups {
            for item in &group.accepted_transactions {
                if ids.len() >= 65_536 || ids.len() >= limits.max_accepted_transactions as usize {
                    return Err(pending("POSITION acceptance exceeds reader budget"));
                }
                let key = (group.block_hash, item.index_within_block);
                if !locations.insert(key) || !ids.insert(item.transaction_id) || !matches_location(q, key, item.transaction_id) {
                    return Err(bad("POSITION acceptance differs from exact source or transaction"));
                }
                by_source.entry(group.block_hash).or_default().push((key.1, item.transaction_id));
            }
        }
        Ok(())
    })?;
    if !called || !ids.contains(&q.transaction) || by_source.len() > 64 {
        return Err(pending("original POSITION acceptance unavailable or over budget"));
    }
    let parent = api.get_header(q.parent).map_err(other)?;
    if parent.hash != q.parent
        || hash(&parent) != q.parent
        || chained_accepted_id_root(parent.accepted_id_merkle_root, ids.into_iter().collect()) != root
    {
        return Err(bad("POSITION accepted-id root mismatch"));
    }
    let mut rows = BTreeMap::new();
    let mut payers = BTreeMap::new();
    for (source, accepted) in by_source {
        let body = api.get_block(source).map_err(other)?;
        verify_accepted_body(&body, source).map_err(|_| bad("POSITION source body mismatch"))?;
        for (index, id) in accepted {
            let tx = body.transactions.get(index as usize).ok_or_else(|| bad("missing POSITION source index"))?;
            if !tx.id_is_current() || tx.id() != id {
                return Err(bad("wrong POSITION transaction at accepted index"));
            }
            if id == q.transaction {
                rows.insert(id, q.order(tx, genesis)?);
            } else if let Some(raw) = tx.payload.get(8..)
                && let Ok(candidate) = borsh::from_slice::<Order>(raw)
                && candidate.model == q.model
                && candidate.genesis == genesis
                && candidate.payload() == tx.payload
            {
                payers.insert(id, possible_payer(tx));
                rows.insert(id, candidate);
            }
            if rows.len() > MAX_TRANSFERS {
                return Err(pending("too many market actions for individual review"));
            }
        }
    }
    let target = *rows.get(&q.transaction).ok_or_else(|| bad("original POSITION action missing"))?;
    let mut interference = false;
    rows.retain(|id, order| {
        let Some(Some(payer)) = payers.get(id) else { return true };
        if *payer == q.signer {
            return true;
        }
        interference |= AssetRows::possible_writer(target, q.signer, *order, Some(*payer));
        false
    });
    Ok((rows, interference))
}

fn matches_location(q: Query, key: (Hash64, u32), id: Hash64) -> bool {
    (key == (q.source, q.index)) == (id == q.transaction)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepted_action_requires_exact_source_index_and_id() {
        let h = Hash64::from_u64_word;
        let q = Query {
            tip: h(1),
            parent: h(2),
            accepting: h(3),
            child: h(4),
            source: h(5),
            index: 7,
            transaction: h(6),
            signed_hash: h(7),
            model: h(8),
            signer: h(9),
        };
        assert!(matches_location(q, (q.source, 7), q.transaction));
        assert!(!matches_location(q, (q.source, 6), q.transaction));
        assert!(!matches_location(q, (h(10), 7), q.transaction));
        assert!(!matches_location(q, (q.source, 7), h(11)));
        assert!(matches_location(q, (q.source, 8), h(11)));
    }
}
