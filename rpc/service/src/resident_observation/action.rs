//! A bounded historical market read. The exact accepted location and the
//! adjacent states must all be available from this consensus publication.
use super::{ConsensusApi, Params, bad, hash, other, payout, pending};
use kaspa_consensus_core::{
    Hash64, merkle::chained_accepted_id_root, palw_gc2::{header::PinnedGc2Header, profile::Gc2Profile}, header::{Header, GC2_HEADER_VERSION}, palw_state_v2::moe3_order::Order,
};
use kaspa_rpc_core::market_action::{
    Accounts, Query, Snapshot, refund, sources::{self, Hint},
    effect::{AssetPoint, AssetRows, ForeignWriters, MAX_TRANSFERS},
    possible_payer,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, ErrorKind};

fn check_generation(expected: u64, observed: Option<u64>) -> io::Result<()> {
    if observed != Some(expected) {
        return Err(pending("POSITION virtual generation changed or unavailable"));
    }
    Ok(())
}

// Discovery only. A source list alone confers no execution order. Both
// readers must reopen the commitment with authenticated body locations.
pub(super) fn source_hint(api: &dyn ConsensusApi, params: &Params, tip: Hash64, accepting: Hash64, epoch: u64) -> io::Result<Hint> {
    at_publication(api, tip, epoch, |generation| read_hint(api, params, tip, accepting, epoch, generation))
}

fn read_hint(api: &dyn ConsensusApi, params: &Params, tip: Hash64, accepting: Hash64, epoch: u64, generation: u64) -> io::Result<Hint> {
    if !api.palw_gc2_checked_ancestor_v1(accepting, tip)? {
        return Err(pending("POSITION source branch changed"));
    }
    let header = api.get_header(accepting).map_err(other)?;
    let profile = params.isolated_gc2_profile_at(header.daa_score).ok_or(ErrorKind::Unsupported)?;
    if !params.palw_current_protocol_active_at(header.daa_score) || !params.palw_common_admission_active_at(header.daa_score) {
        return Err(bad("inactive POSITION action contract"));
    }
    let pinned = PinnedGc2Header::read(profile, &header, accepting).map_err(|_| bad("invalid POSITION order header"))?;
    let limits = profile.manifest().history;
    let mut blocks = None;
    api.palw_with_gc2_acceptance_v1(accepting, limits, &mut |groups| {
        if blocks.is_some() || groups.len() > limits.max_merge_groups as usize
            || groups.first().map(|g| g.block_hash) != Some(pinned.declared_security_parent())
        {
            return Err(bad("invalid POSITION acceptance sources"));
        }
        if groups.len() > sources::MAX_GROUPS { return Err(pending("POSITION source read exceeds budget")); }
        let ids: Vec<_> = groups.iter().map(|g| g.block_hash).collect();
        if ids.contains(&Hash64::default()) || ids.contains(&accepting) || ids.iter().collect::<BTreeSet<_>>().len() != ids.len() {
            return Err(bad("invalid or repeated POSITION source"));
        }
        blocks = Some(ids);
        Ok(())
    })?;
    Ok(Hint {
        kind:sources::VIEW.into(), tip, accepting, ordered_root:pinned.effective_order(),
        import_epoch:epoch.to_string(), virtual_generation:generation.to_string(),
        blocks:blocks.ok_or_else(|| pending("POSITION sources unavailable"))?,
    })
}

pub(super) fn observe(api: &dyn ConsensusApi, params: &Params, q: Query, epoch: u64, view: &str) -> io::Result<(Snapshot, Value)> {
    at_publication(api, q.tip, epoch, |generation| read(api, params, q, epoch, generation, view))
}

// A historical lookup can fail during a branch switch or an import. Only
// report the lookup result (including an error) for the publication we opened.
fn at_publication<T>(
    api: &dyn ConsensusApi, tip: Hash64, epoch: u64, read: impl FnOnce(u64) -> io::Result<T>,
) -> io::Result<T> {
    let publication @ (generation, selected, confirmed) = api.palw_order_publication_v1()?;
    check_generation(generation, api.palw_producer_read_generation_v1())?;
    if selected != tip {
        return Err(pending("selected POSITION publication changed"));
    }
    let result = api.palw_gc2_checked_ancestor_v1(confirmed, tip).and_then(|current| {
        if !current {
            return Err(pending("selected POSITION publication changed"));
        }
        read(generation)
    });
    super::check_point(tip, api.get_checked_sink_v1().map_err(other)?, epoch, super::import_epoch(api)?)?;
    if api.palw_order_publication_v1()? != publication {
        return Err(pending("market publication changed"));
    }
    check_generation(generation, api.palw_producer_read_generation_v1())?;
    result
}

fn read(api: &dyn ConsensusApi, params: &Params, q: Query, epoch: u64, generation: u64, view: &str) -> io::Result<(Snapshot, Value)> {
    use kaspa_rpc_core::market_action::{ORDER_STEPS_VIEW, REFUND_WRITERS_VIEW, TARGET_VIEW, WINDOW_WRITERS_VIEW};
    let a = api.get_header(q.accepting).map_err(other)?;
    let child = api.get_header(q.child).map_err(other)?;
    let daa = a.daa_score;
    let profile = params.isolated_gc2_profile_at(daa).ok_or(ErrorKind::Unsupported)?;
    if a.hash != q.accepting
        || hash(&a) != q.accepting
        || child.hash != q.child || hash(&child) != q.child
        || (a.version == kaspa_consensus_core::header::GC2_HEADER_VERSION && a.gc2_extension.security_parent != q.parent)
        || (child.version == kaspa_consensus_core::header::GC2_HEADER_VERSION && child.gc2_extension.security_parent != q.accepting)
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
    let (candidates, foreign) =
        candidates(api, q, params, &a, profile)?;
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
    let at = |block, post: Option<&AssetRows>| {
        // The selected-parent chain was checked above. Avoid an unbounded
        // history walk for a long-lived order.
        payout::read(api, block, block, |state| {
            state.check_gc2_configured_state(params)?;
            if state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
                return Err(bad("market history safety stop"));
            }
            if view == ORDER_STEPS_VIEW {
                use kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2;
                let expected = if block == q.accepting { child.palw_state_root } else { a.palw_state_root };
                if PalwCommittedOpeningV2::of(state, params).is_none_or(|opening| opening.committed_root() != expected) {
                    return Err(bad("uncommitted order step state"));
                }
            }
            let mut rows = match post {
                Some(post) => post.read_predecessor(state)?,
                None => AssetRows::read_with_writers(state, book, q.signer, order, &candidates, &foreign)?,
            };
            let refund = match view {
                REFUND_WRITERS_VIEW | WINDOW_WRITERS_VIEW | ORDER_STEPS_VIEW => rows.read_refunds(state, q.transaction)?,
                _ => {
                    // The original movement may reopen via a v1/v2 action.
                    // Its peer obligations stay private to the joint replay.
                    rows.read_shared_refunds(state)?;
                    match view {
                        TARGET_VIEW | refund::VIEW => refund::Rows::read(state, q.transaction, order)?,
                        _ => None,
                    }
                }
            };
            Ok((Accounts::selected(state, q.signer, order)?, rows, refund))
        })
    };
    let (after, last, post_refund) = at(q.accepting, None)?;
    let (before, first, prior_refund) = at(q.parent, Some(&last))?;
    let point = AssetPoint {
        transaction: q.transaction,
        signed_hash: q.signed_hash,
        source: q.source,
        source_index: q.index,
        accepting: q.accepting,
        committed_by: q.child,
        before_root: before.root,
        after_root: after.root,
        daa,
    };
    let comparison = match view {
        ORDER_STEPS_VIEW => first.compare_with_order_steps(last, point),
        WINDOW_WRITERS_VIEW => first.compare_with_windows(last, point),
        REFUND_WRITERS_VIEW | TARGET_VIEW => first.compare_target(last, point),
        _ => first.compare(last, point),
    };
    let mut report = comparison.ok_or_else(|| bad("inconsistent POSITION action states"))?;
    refund::Rows::attach(prior_refund, post_refund, point, q.signer, &mut report)?;
    let snapshot = Snapshot { epoch, generation, daa, accepted_root: a.accepted_id_merkle_root, before, after };
    Ok((snapshot, report))
}

// Collect locations under the native history bound. Release the acceptance
// callback before fetching bodies. Only one authenticated body is live at a time.
fn candidates(
    api: &dyn ConsensusApi,
    q: Query,
    params: &Params,
    accepting: &Header,
    profile: Gc2Profile,
) -> io::Result<(BTreeMap<Hash64, Order>, ForeignWriters)> {
    let limits = profile.manifest().history;
    let root = accepting.accepted_id_merkle_root;
    let gc2 = accepting.version == GC2_HEADER_VERSION;
    let mut blocks = Vec::new();
    let genesis = params.genesis.hash;
    let mut ids = BTreeMap::new();
    let mut locations = BTreeSet::new();
    let mut called = false;
    api.palw_with_gc2_acceptance_v1(q.accepting, limits, &mut |groups| {
        if std::mem::replace(&mut called, true) || groups.len() > limits.max_merge_groups as usize {
            return Err(bad("invalid POSITION acceptance groups"));
        }
        if groups.len() > sources::MAX_GROUPS { return Err(pending("POSITION source read exceeds budget")); }
        for group in groups {
            blocks.push(group.block_hash);
            let mut last = None;
            for item in &group.accepted_transactions {
                if ids.len() >= sources::MAX_IDS || ids.len() >= limits.max_accepted_transactions as usize {
                    return Err(pending("POSITION acceptance exceeds reader budget"));
                }
                if gc2 && last.replace(item.index_within_block).is_some_and(|i| i >= item.index_within_block) {
                    return Err(bad("unordered POSITION acceptance indices"));
                }
                let key = (group.block_hash, item.index_within_block);
                if !locations.insert(key) || ids.insert(item.transaction_id, key).is_some()
                    || !matches_location(q, key, item.transaction_id)
                {
                    return Err(bad("POSITION acceptance differs from exact source or transaction"));
                }
            }
        }
        Ok(())
    })?;
    if !called || !ids.contains_key(&q.transaction) || !locations.contains(&(q.parent, 0)) {
        return Err(pending("original POSITION acceptance unavailable or over budget"));
    }
    let parent = api.get_header(q.parent).map_err(other)?;
    if parent.hash != q.parent
        || hash(&parent) != q.parent
        || chained_accepted_id_root(parent.accepted_id_merkle_root, ids.keys().copied().collect()) != root
    {
        return Err(bad("POSITION accepted-id root mismatch"));
    }
    // GC2 uses SecurityParent and the effective acceptance, including
    // empty groups and direct EXEC heads outside the GHOSTDAG merge set.
    let mut sources: BTreeSet<_> = if gc2 {
        if blocks.first() != Some(&q.parent) || blocks.contains(&Hash64::default()) || blocks.contains(&q.accepting)
            || blocks.iter().collect::<BTreeSet<_>>().len() != blocks.len()
        {
            return Err(bad("inconsistent POSITION order sources"));
        }
        blocks.iter().copied().collect()
    } else {
        let ghost = api.get_ghostdag_data(q.accepting).map_err(other)?;
        let old: BTreeSet<_> = ghost.mergeset_blues.into_iter().chain(ghost.mergeset_reds).chain([q.parent]).collect();
        if old.len() > sources::MAX_GROUPS || old.len() > limits.max_merge_groups as usize
            || old.len() as u64 > params.mergeset_size_limit_history().upper_bound()
        {
            return Err(pending("POSITION merge set exceeds reader budget"));
        }
        old
    };
    let mut headers = BTreeMap::new();
    if ids.values().any(|(source, _)| !sources.contains(source)) {
        return Err(bad("POSITION accepted source outside merge set"));
    }
    // Read the exact source first so every other occurrence can be compared
    // byte-for-byte without retaining a second body or a list of witnesses.
    sources.remove(&q.source);
    let mut original = None;
    let mut rows = BTreeMap::new();
    let mut keep = BTreeSet::new();
    let mut foreign = ForeignWriters::default();
    let mut matched = 0usize;
    for source in std::iter::once(q.source).chain(sources) {
        let body = super::refund_payment::market_body(api, source)?;
        if gc2 { headers.insert(source, body.header.clone()); }
        if source == q.parent && body.transactions.first().is_none_or(|tx| !tx.is_coinbase()) {
            return Err(bad("missing POSITION parent coinbase"));
        }
        if source == q.source {
            let tx = body.transactions.get(q.index as usize).ok_or_else(|| bad("missing POSITION source index"))?;
            let target = q.order(tx, genesis)?;
            rows.insert(q.transaction, target);
            keep.insert(q.transaction);
            original = Some((target, borsh::to_vec(tx)?));
        }
        let (target, bytes) = original.as_ref().ok_or_else(|| bad("missing POSITION original"))?;
        for (index, tx) in body.transactions.iter().enumerate() {
            if !tx.id_is_current() {
                return Err(bad("invalid POSITION merge transaction ID"));
            }
            let id = tx.id();
            let Some(&(expected, position)) = ids.get(&id) else { continue };
            let exact = source == expected && index == position as usize;
            if exact {
                matched += 1;
            }
            // The GC2 commitment below authenticates the precise occurrence.
            // Still compare every copy of the trusted original byte for byte.
            if gc2 && !exact {
                if id == q.transaction {
                    check_original(q, source, index, bytes, &borsh::to_vec(tx)?)?;
                }
                continue;
            }
            if id == q.transaction {
                foreign.record_position(id, *target, Some(q.signer), source, index);
                check_original(q, source, index, bytes, &borsh::to_vec(tx)?)?;
            } else if let Some(raw) = tx.payload.get(8..)
                && let Ok(candidate) = borsh::from_slice::<Order>(raw)
                && candidate.model == q.model
                && candidate.genesis == genesis
                && candidate.payload() == tx.payload
            {
                rows.insert(id, candidate);
                let key = possible_payer(tx);
                foreign.record_position(id, candidate, key, source, index);
                // Only exclude an ID if every occurrence had a canonical
                // foreign key. Foreign credits still inhibit attribution.
                if let Some(payer) = key.filter(|k| *k != q.signer) {
                    foreign.observe(*target, q.signer, id, candidate, payer);
                } else {
                    keep.insert(id);
                }
            }
            if rows.len() > MAX_TRANSFERS {
                return Err(pending("too many market actions for individual review"));
            }
        }
    }
    if matched != ids.len() {
        return Err(bad("POSITION accepted ID missing at its exact location"));
    }
    if gc2 {
        foreign.bind_execution_order(profile, accepting, q.parent, &blocks, &headers, &ids)?;
    }
    rows.retain(|id, _| keep.contains(id));
    Ok((rows, foreign))
}

fn check_original(q: Query, source: Hash64, index: usize, original: &[u8], occurrence: &[u8]) -> io::Result<()> {
    if original != occurrence || (source == q.source && index != q.index as usize) {
        return Err(bad("conflicting POSITION original or duplicate in its source block"));
    }
    Ok(())
}

fn matches_location(q: Query, key: (Hash64, u32), id: Hash64) -> bool {
    (key == (q.source, q.index)) == (id == q.transaction)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{errors::pruning::PruningImportResult, pruning::PruningImportSessionStateV1};
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Reader(AtomicU64);

    impl ConsensusApi for Reader {
        fn get_sink(&self) -> Hash64 { Hash64::from_u64_word(1) }
        fn palw_order_publication_v1(&self) -> io::Result<(u64, Hash64, Hash64)> {
            Ok((self.0.load(Ordering::SeqCst), self.get_sink(), self.get_sink()))
        }
        fn palw_producer_read_generation_v1(&self) -> Option<u64> { Some(self.0.load(Ordering::SeqCst)) }
        fn palw_gc2_checked_ancestor_v1(&self, low: Hash64, high: Hash64) -> io::Result<bool> { Ok(low == high) }
        fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
            Ok((Default::default(), true))
        }
        fn is_pruning_point_anticone_fully_synced(&self) -> bool { true }
    }

    #[test]
    fn publication_change_invalidates_both_source_results_and_stale_history_errors() {
        let reader = Reader(AtomicU64::new(10));
        let tip = reader.get_sink();
        let epoch = super::super::import_epoch(&reader).unwrap();
        for result in [Ok(()), Err(bad("missing group"))] {
            let read = at_publication(&reader, tip, epoch, |generation| {
                reader.0.store(generation + 1, Ordering::SeqCst);
                result
            });
            assert_eq!(read.unwrap_err().kind(), ErrorKind::WouldBlock);
        }
        let stable = at_publication::<()>(&reader, tip, epoch, |_| Err(bad("missing group")));
        assert_eq!(stable.unwrap_err().kind(), bad("missing group").kind());
        assert!(at_publication(&reader, tip, epoch, |_| Ok(())).is_ok());
    }

    fn query() -> Query {
        let h = Hash64::from_u64_word;
        Query {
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
        }
    }

    #[test]
    fn stable_action_tip_still_needs_the_same_live_virtual_generation() {
        assert!(check_generation(u64::MAX, Some(u64::MAX)).is_ok());
        assert!(check_generation(u64::MAX, Some(u64::MAX - 1)).is_err());
        assert!(check_generation(0, None).is_err());
    }

    #[test]
    fn merged_copies_require_original_bytes_and_a_unique_source_slot() {
        let q = query();
        let other = Hash64::from_u64_word(33);
        assert!(check_original(q, q.source, 7, b"packet", b"packet").is_ok());
        assert!(check_original(q, other, 8, b"packet", b"packet").is_ok());
        assert!(check_original(q, q.source, 8, b"packet", b"packet").is_err());
        assert!(check_original(q, other, 8, b"packet", b"other").is_err());
        assert!(check_original(q, q.source, 7, b"packet", b"other").is_err());
    }

    #[test]
    fn accepted_action_requires_exact_source_index_and_id() {
        let q = query();
        let h = Hash64::from_u64_word;
        assert!(matches_location(q, (q.source, 7), q.transaction));
        assert!(!matches_location(q, (q.source, 6), q.transaction));
        assert!(!matches_location(q, (h(10), 7), q.transaction));
        assert!(!matches_location(q, (q.source, 7), h(11)));
        assert!(matches_location(q, (q.source, 8), h(11)));
    }
}
