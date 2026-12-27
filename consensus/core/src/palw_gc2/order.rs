//! Deterministic execution order from the declared SecurityParent's DAG past.
//! Header-only blue work, arrival order, and legacy selected-parent choices are
//! deliberately absent. The owner executes UTXO, PALW and EVM over this one plan.
use super::profile::Gc2Profile;
use crate::{Hash64, acceptance_data::MergesetBlockAcceptanceData, header::Header};
use sha3::{Digest, Sha3_512};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Debug, Eq, PartialEq)]
pub enum OrderError<E> {
    Store(E),
    MissingHeader(Hash64),
    MissingAncestry(Hash64),
    WrongHeader(Hash64),
    WrongProfile(Hash64),
    Parents,
    Limit,
    Cycle,
    AcceptanceGroups,
    AcceptanceEntries,
    NativeUnavailable,
}

/// Constructed only by the strict bounded DAG walk. An arbitrary list of
/// header-declared groups cannot be used as an authenticated execution plan.
#[derive(Clone)]
pub struct EffectiveAcceptanceOrder {
    profile: Hash64,
    parent: Hash64,
    raw_parents: Arc<[Hash64]>,
    blocks: Arc<[Hash64]>,
    edges: u32,
    reads: u32,
    annex: Option<(u32, Hash64)>,
    _annex_owner: Option<Arc<crate::palw_native_resource_v1::NativeDemandLeaseV1>>,
    // Clones share both immutable arrays and their one allocation owner.
    _owner: Option<Arc<crate::palw_native_resource_v1::NativeDemandLeaseV1>>,
}
impl std::fmt::Debug for EffectiveAcceptanceOrder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EffectiveAcceptanceOrder")
            .field("profile", &self.profile)
            .field("parent", &self.parent)
            .field("raw_parents", &self.raw_parents)
            .field("blocks", &self.blocks)
            .finish()
    }
}
impl PartialEq for EffectiveAcceptanceOrder {
    fn eq(&self, other: &Self) -> bool {
        self.annex == other.annex && (self.profile, self.parent, &self.raw_parents, &self.blocks)
            == (other.profile, other.parent, &other.raw_parents, &other.blocks)
    }
}
impl Eq for EffectiveAcceptanceOrder {}
impl super::profile::HistoryLimits {
    /// One ordinary SecurityParent, no other DAG history and no path walk.
    /// This is a structural upper bound, never a grant of transaction space.
    pub fn direct_exec_limit(&self) -> u32 {
        self.max_merge_groups.saturating_sub(1)
            .min(self.max_parent_edges.saturating_sub(1) / 2)
            .min(self.max_parent_reads / 2)
    }
}

impl EffectiveAcceptanceOrder {
    pub fn profile(&self) -> Hash64 {
        self.profile
    }
    pub fn security_parent(&self) -> Hash64 {
        self.parent
    }
    pub fn raw_parents(&self) -> &[Hash64] {
        &self.raw_parents
    }
    pub fn blocks(&self) -> &[Hash64] {
        &self.blocks
    }

    pub fn exec_blocks(&self) -> &[Hash64] {
        let n = self.annex.map_or(0, |(n, _)| n as usize);
        &self.blocks[self.blocks.len() - n..]
    }

    /// Remaining security-chain steps after charging both direct references
    /// and the EXEC-to-anchor edges, in addition to all raw DAG work.
    pub fn annex_path_budget(&self, profile: Gc2Profile, count: u32) -> Option<u32> {
        let bounds = profile.manifest().history;
        let direct = count.checked_mul(2)?;
        let edges = bounds.max_parent_edges.checked_sub(self.edges)?.checked_sub(direct)?;
        let reads = bounds.max_parent_reads.checked_sub(self.reads)?.checked_sub(direct)?;
        Some(edges.min(reads))
    }

    /// Append only an independently resolved, direct TX closure. Never use
    /// this order as GHOSTDAG input, or expand any raw group's own trailer.
    pub fn with_exec_annex(
        mut self, profile: Gc2Profile, daa: u64,
        anchor: &crate::palw_exec_v2_anchor::PalwExecV2AnchorV1,
        closure: &crate::palw_exec_v2_anchor::PalwExecV2ClosureV1,
    ) -> Result<Self, OrderError<std::convert::Infallible>> {
        use crate::palw_exec_v2_anchor::{PalwExecV2MemberKeyV1, palw_exec_v2_anchor_verify};
        if !profile.exec_annex_at(daa) || self.profile != profile.id() || self.annex.is_some()
            || anchor.validate_shape().is_err() || anchor.count as usize != anchor.heads.len()
            || closure.members.len() != anchor.heads.len() || !closure.dropped.is_empty()
            || closure.members.windows(2).any(|w| w[0] >= w[1])
            || closure.members.iter().any(|m| !matches!(m.key, PalwExecV2MemberKeyV1::Tx { .. })
                || self.blocks.contains(&m.hash) || anchor.heads.binary_search(&m.hash).is_err())
            || closure.members.iter().map(|m| m.hash).collect::<BTreeSet<_>>().len() != anchor.heads.len()
            || palw_exec_v2_anchor_verify(anchor, closure).is_err()
        {
            return Err(OrderError::AcceptanceGroups);
        }
        let bounds = profile.manifest().history;
        let size = self.blocks.len().checked_add(anchor.heads.len()).ok_or(OrderError::Limit)?;
        if size > bounds.max_merge_groups as usize
            || self.annex_path_budget(profile, anchor.count).is_none() {
            return Err(OrderError::Limit);
        }
        let lease = crate::palw_native_resource_v1::reserve_native_pending_requests_v1(4096 + size as u64 * 128)
            .map_err(|_| OrderError::NativeUnavailable)?;
        self.blocks = self.blocks.iter().copied().chain(closure.members.iter().map(|m| m.hash)).collect();
        self.annex = Some((anchor.count, anchor.root));
        self._annex_owner = lease.map(Arc::new);
        if let Some(owner) = &self._annex_owner { owner.materialized_v1(); }
        Ok(self)
    }

    pub fn commitment(
        &self,
        profile: Gc2Profile,
        candidate_daa: u64,
        accepted: &[MergesetBlockAcceptanceData],
    ) -> Result<Hash64, OrderError<std::convert::Infallible>> {
        if profile.id() != self.profile
            || accepted.len() != self.blocks.len()
            || accepted.len() > profile.manifest().history.max_merge_groups as usize
            || accepted.iter().zip(self.blocks.iter()).any(|(group, expected)| group.block_hash != *expected)
        {
            return Err(OrderError::AcceptanceGroups);
        }
        let count = u32::try_from(accepted.len()).map_err(|_| OrderError::Limit)?;
        let raw = count.checked_sub(self.annex.map_or(0, |(n, _)| n)).ok_or(OrderError::Limit)?;
        let domain: &[u8] = if self.annex.is_some() {
            if !profile.exec_annex_at(candidate_daa) { return Err(OrderError::AcceptanceGroups); }
            if profile.public_activation_id().is_some() {
                b"MISAKA/mainnet/GC2/exec-annex/v1"
            } else {
                b"MISAKA/PALW/GC2/isolated-exec-annex/v1"
            }
        } else { b"MISAKA/PALW/GC2/effective-acceptance-order/v1" };
        let mut hasher = Sha3_512::new()
            .chain_update(domain)
            .chain_update(self.profile.as_byte_slice())
            .chain_update(self.parent.as_byte_slice())
            .chain_update(raw.to_le_bytes());
        // The base public P2 identity precedes the Minimal contract. Bind
        // its exact subsequent adoption in both the lane's own order and
        // the importing order, including blocks with no transactions.
        if profile.public_activation_id().is_some() && profile.exec_annex_at(candidate_daa) {
            let minimal = profile.public_minimal_activation().ok_or(OrderError::AcceptanceGroups)?;
            hasher.update(b"MISAKA/mainnet/GC2/market-order/v1");
            hasher.update(minimal.id().map_err(|_| OrderError::AcceptanceGroups)?.as_byte_slice());
        }
        if self.annex.is_none() {
            // The pinned successor applies only to this isolated population. Empty
            // blocks also commit the new schedule; pre-fence bytes remain identical.
            if super::court_schedule::active(profile, candidate_daa) {
                hasher.update(super::court_schedule::id_for_profile(profile).as_byte_slice());
            }
            if super::shared_court_schedule::active(profile, candidate_daa) {
                hasher.update(super::shared_court_schedule::id_for_profile(profile).as_byte_slice());
            }
            if crate::palw_tb1::split_contract::active_profile(profile, candidate_daa) {
                hasher.update(crate::palw_tb1::split_contract::family_for_profile(profile).as_byte_slice());
            }
            if let Some(capacity) = profile.capacity_at(candidate_daa) {
                hasher.update(b"MISAKA/PALW/GC2/prospective-capacity-order/v1");
                hasher.update(capacity.id().map_err(|_| OrderError::Limit)?.as_byte_slice());
            }
            use crate::palw_state_v2::gc2_dealer_lifecycle::{plan2, selected_history};
            // The event-based successor is committed by its authenticated TB1 epoch.
            if let Some((from, checkpoint)) = selected_history::activation(profile, candidate_daa, plan2::SELECTED_VERSION) {
                hasher.update(b"MISAKA/isolated/GC2/selected-calendar/v4");
                hasher.update(from.to_le_bytes());
                hasher.update(checkpoint.as_byte_slice());
            }
        }
        let mut total = 0u32;
        let memory = u64::from(profile.manifest().history.max_accepted_transactions)
            .checked_mul(256)
            .and_then(|n| n.checked_add(4096))
            .ok_or(OrderError::Limit)?;
        let _ids_owner =
            crate::palw_native_resource_v1::reserve_native_pending_requests_v1(memory).map_err(|_| OrderError::NativeUnavailable)?;
        let mut ids = BTreeSet::new();
        for (group_index, group) in accepted.iter().enumerate() {
            if let Some((n, root)) = self.annex && group_index == raw as usize {
                hasher.update(n.to_le_bytes());
                hasher.update(root.as_byte_slice());
            }
            let count = u32::try_from(group.accepted_transactions.len()).map_err(|_| OrderError::Limit)?;
            total = total
                .checked_add(count)
                .filter(|n| *n <= profile.manifest().history.max_accepted_transactions)
                .ok_or(OrderError::Limit)?;
            // The execution parent contributes its coinbase at index zero.
            // Every other group's coinbase is excluded; empty groups remain.
            if group_index == 0 && group.accepted_transactions.first().map(|tx| tx.index_within_block) != Some(0) {
                return Err(OrderError::AcceptanceEntries);
            }
            hasher.update(group.block_hash.as_byte_slice());
            hasher.update(count.to_le_bytes());
            let mut previous = None;
            for tx in &group.accepted_transactions {
                if (group_index != 0 && tx.index_within_block == 0)
                    || previous.is_some_and(|index| index >= tx.index_within_block)
                    || !ids.insert(tx.transaction_id)
                {
                    return Err(OrderError::AcceptanceEntries);
                }
                previous = Some(tx.index_within_block);
                hasher.update(tx.index_within_block.to_le_bytes());
                hasher.update(tx.transaction_id.as_byte_slice());
            }
        }
        Ok(Hash64::from_bytes(hasher.finalize().into()))
    }
}

/// Set = {SecurityParent} union (Past(raw parents) minus PastInclusive(SecurityParent)).
/// The named parent is executed first, then the remainder in original-parent
/// topological order, with ascending canonical hash bytes among ready vertices.
/// A missing reachability/header read is pending, never an empty-parent fallback.
pub fn effective_acceptance_order<E>(
    profile: Gc2Profile,
    security_parent: Hash64,
    raw_parents: &[Hash64],
    mut read_header: impl FnMut(Hash64) -> Result<Option<Arc<Header>>, E>,
    mut is_dag_ancestor: impl FnMut(Hash64, Hash64) -> Result<Option<bool>, E>,
) -> Result<EffectiveAcceptanceOrder, OrderError<E>> {
    let bounds = profile.manifest().history;
    // Every frontier/tree/edge allocation is bounded by raw manifest terms.
    // Retained arrays keep their own split lease after scratch has been dropped.
    let memory = u64::from(bounds.max_parent_edges)
        .checked_mul(1024)
        .and_then(|n| n.checked_add(u64::from(bounds.max_parent_reads).checked_mul(1024)?))
        .and_then(|n| n.checked_add(u64::from(bounds.max_merge_groups).checked_mul(2048)?))
        .and_then(|n| n.checked_add(4096))
        .ok_or(OrderError::Limit)?;
    let mut owner =
        crate::palw_native_resource_v1::reserve_native_pending_requests_v1(memory).map_err(|_| OrderError::NativeUnavailable)?;
    if raw_parents.len() > bounds.max_parent_edges as usize {
        return Err(OrderError::Limit);
    }
    if security_parent == Hash64::default()
        || !raw_parents.contains(&security_parent)
        || raw_parents.iter().collect::<BTreeSet<_>>().len() != raw_parents.len()
    {
        return Err(OrderError::Parents);
    }
    let mut edges = u32::try_from(raw_parents.len()).map_err(|_| OrderError::Limit)?;
    if edges > bounds.max_parent_edges {
        return Err(OrderError::Limit);
    }
    let mut pending = raw_parents.iter().map(|hash| hash.as_bytes()).collect::<BTreeSet<_>>();
    let mut visited = BTreeSet::new();
    let mut nodes = BTreeMap::<Hash64, Vec<Hash64>>::new();
    let mut reads = 0u32;
    while let Some(bytes) = pending.pop_first() {
        let block = Hash64::from_bytes(bytes);
        if block == security_parent || !visited.insert(block) {
            continue;
        }
        let in_past = is_dag_ancestor(block, security_parent).map_err(OrderError::Store)?.ok_or(OrderError::MissingAncestry(block))?;
        if in_past {
            continue;
        }
        reads = reads.checked_add(1).filter(|n| *n <= bounds.max_parent_reads).ok_or(OrderError::Limit)?;
        if nodes.len().checked_add(2).is_none_or(|n| n > bounds.max_merge_groups as usize) {
            return Err(OrderError::Limit);
        }
        let header = read_header(block).map_err(OrderError::Store)?.ok_or(OrderError::MissingHeader(block))?;
        if header.hash != block || crate::hashing::header::hash(&header) != block || header.check_gc2_extension_shape().is_err() {
            return Err(OrderError::WrongHeader(block));
        }
        if header.version == crate::header::GC2_HEADER_VERSION {
            if !profile.active_at(header.daa_score) || header.gc2_extension.contract_id != profile.id() {
                return Err(OrderError::WrongProfile(block));
            }
        } else if profile.active_at(header.daa_score) {
            return Err(OrderError::WrongProfile(block));
        }
        let parents = header.direct_parents();
        if parents.is_empty() || parents.iter().collect::<BTreeSet<_>>().len() != parents.len() {
            return Err(OrderError::Parents);
        }
        edges = edges
            .checked_add(u32::try_from(parents.len()).map_err(|_| OrderError::Limit)?)
            .filter(|n| *n <= bounds.max_parent_edges)
            .ok_or(OrderError::Limit)?;
        pending.extend(parents.iter().map(|hash| hash.as_bytes()));
        nodes.insert(block, parents.to_vec());
    }
    let mut degrees = BTreeMap::new();
    let mut children = BTreeMap::<Hash64, Vec<Hash64>>::new();
    let mut ready = BTreeSet::new();
    for (&block, parents) in &nodes {
        let mut degree = 0u32;
        for parent in parents.iter().filter(|parent| nodes.contains_key(*parent)) {
            degree = degree.checked_add(1).ok_or(OrderError::Limit)?;
            children.entry(*parent).or_default().push(block);
        }
        degrees.insert(block, degree);
        if degree == 0 {
            ready.insert(block.as_bytes());
        }
    }
    let mut blocks = Vec::with_capacity(nodes.len() + 1);
    blocks.push(security_parent);
    while let Some(bytes) = ready.pop_first() {
        let block = Hash64::from_bytes(bytes);
        blocks.push(block);
        for child in children.get(&block).into_iter().flatten() {
            let degree = degrees.get_mut(child).ok_or(OrderError::Cycle)?;
            *degree = degree.checked_sub(1).ok_or(OrderError::Cycle)?;
            if *degree == 0 {
                ready.insert(child.as_bytes());
            }
        }
    }
    if blocks.len() != nodes.len() + 1 {
        return Err(OrderError::Cycle);
    }
    let retained = raw_parents
        .len()
        .checked_add(blocks.len())
        .and_then(|n| n.checked_mul(size_of::<Hash64>()))
        .and_then(|n| n.checked_add(size_of::<EffectiveAcceptanceOrder>() + 256))
        .ok_or(OrderError::Limit)?;
    let retained_owner =
        owner.as_mut().map(|lease| lease.split_memory_v1(retained as u64)).transpose().map_err(|_| OrderError::NativeUnavailable)?;
    let plan = EffectiveAcceptanceOrder {
        profile: profile.id(),
        parent: security_parent,
        raw_parents: Arc::from(raw_parents),
        blocks: Arc::from(blocks),
        edges,
        reads,
        annex: None,
        _annex_owner: None,
        _owner: retained_owner.map(Arc::new),
    };
    if let Some(lease) = &plan._owner {
        lease.materialized_v1();
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{acceptance_data::AcceptedTxEntry, palw_gc2::profile::fixture_profile};

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn header(parents: Vec<Hash64>, daa: u64) -> Arc<Header> {
        Arc::new(
            Header::new_finalized(
                1,
                vec![parents].try_into().unwrap(),
                h(10),
                h(11),
                h(12),
                daa,
                0x207fffff,
                daa,
                crate::palw_heartbeat_v1::PALW_HEARTBEAT_ALGO_ID,
                daa,
                0u64.into(),
                daa,
                h(1),
            )
            .with_palw_state_root(h(13)),
        )
    }

    #[test]
    fn dag_parallel_fan_in_is_order_independent_and_never_truncates_a_declared_merge() {
        let parent = header(vec![h(1)], 10);
        let profile = fixture_profile(parent.hash);
        for size in [2u64, 4, 8, 16, 32] {
            let nodes: BTreeMap<_, _> = (0..size).map(|i| {
                let mut side = header(vec![h(1)], 11);
                let inner = Arc::make_mut(&mut side);
                inner.nonce = 100 + i;
                inner.finalize();
                (side.hash, side)
            }).collect();
            let plan = |raw: &[Hash64]| effective_acceptance_order(
                profile, parent.hash, raw, |b| Ok::<_, ()>(nodes.get(&b).cloned()),
                |b, _| Ok(Some(b == h(1))),
            );
            let mut raw = vec![parent.hash];
            raw.extend(nodes.keys().copied());
            if size == 32 {
                // The fixture admits 32 groups inclusive of the SecurityParent.
                assert!(matches!(plan(&raw), Err(OrderError::Limit)));
                raw.pop();
            }
            let a = plan(&raw).unwrap();
            raw.reverse();
            let b = plan(&raw).unwrap();
            assert_eq!(a.blocks(), b.blocks());
            assert_eq!(a.blocks().len(), raw.len());
            assert_eq!(a.blocks()[0], parent.hash);
            assert!(a.blocks()[1..].windows(2).all(|p| p[0].as_bytes() < p[1].as_bytes()));
        }
    }

    #[test]
    fn gc2_effective_order_uses_original_parents_and_byte_order() {
        let parent = header(vec![h(1)], 10);
        let a = header(vec![parent.hash], 11);
        let b = header(vec![parent.hash], 12);
        let c = header(vec![a.hash, b.hash], 13);
        let profile = fixture_profile(parent.hash);
        let nodes = BTreeMap::from([(a.hash, a.clone()), (b.hash, b.clone()), (c.hash, c.clone())]);
        let make = |raw: &[Hash64]| {
            effective_acceptance_order(
                profile,
                parent.hash,
                raw,
                |block| Ok::<_, ()>(nodes.get(&block).cloned()),
                |block, target| {
                    assert_eq!(target, parent.hash);
                    Ok(Some(block == h(1)))
                },
            )
            .unwrap()
        };
        let left = make(&[parent.hash, c.hash]);
        let right = make(&[c.hash, parent.hash]);
        let mut siblings = [a.hash, b.hash];
        siblings.sort_unstable_by(|a, b| a.as_byte_slice().cmp(b.as_byte_slice()));
        assert_eq!(left.blocks(), &[parent.hash, siblings[0], siblings[1], c.hash]);
        assert_eq!(left.blocks(), right.blocks());

        let groups: Vec<_> = left
            .blocks()
            .iter()
            .enumerate()
            .map(|(i, block)| MergesetBlockAcceptanceData {
                block_hash: *block,
                accepted_transactions: if i == 0 {
                    vec![AcceptedTxEntry { transaction_id: h(100), index_within_block: 0 }]
                } else if i == 1 {
                    vec![AcceptedTxEntry { transaction_id: h(101), index_within_block: 1 }]
                } else {
                    vec![]
                },
            })
            .collect();
        assert_eq!(left.commitment(profile, profile.manifest().activation_daa, &groups), right.commitment(profile, profile.manifest().activation_daa, &groups));
        let mut reversed = groups.clone();
        reversed.swap(1, 2);
        assert_eq!(left.commitment(profile, profile.manifest().activation_daa, &reversed), Err(OrderError::AcceptanceGroups));
        let mut missing_empty = groups.clone();
        missing_empty.pop();
        assert_eq!(left.commitment(profile, profile.manifest().activation_daa, &missing_empty), Err(OrderError::AcceptanceGroups));
        let mut duplicated = groups.clone();
        duplicated[1].accepted_transactions[0].transaction_id = h(100);
        assert_eq!(left.commitment(profile, profile.manifest().activation_daa, &duplicated), Err(OrderError::AcceptanceEntries));
        let mut changed = groups.clone();
        changed[1].accepted_transactions[0].index_within_block = 2;
        assert_ne!(left.commitment(profile, profile.manifest().activation_daa, &groups).unwrap(), left.commitment(profile, profile.manifest().activation_daa, &changed).unwrap());
    }

    #[test]
    fn direct_exec_limit_charges_the_raw_parent_and_both_direct_lookups() {
        use crate::palw_gc2::profile::HistoryLimits;
        let tight = HistoryLimits { max_merge_groups: 2, max_parent_reads: 2, max_parent_edges: 3, max_accepted_transactions: 8 };
        assert_eq!(tight.direct_exec_limit(), 1);
        for short in [
            HistoryLimits { max_merge_groups: 1, ..tight },
            HistoryLimits { max_parent_reads: 1, ..tight },
            HistoryLimits { max_parent_edges: 2, ..tight },
        ] {
            assert_eq!(short.direct_exec_limit(), 0);
        }
    }

    #[test]
    fn gc2_exec_annex_commits_direct_tx_order_and_retains_empty_groups() {
        check_tx_order(crate::palw_gc2::profile::fixture_exec_annex_profile());
        check_tx_order(crate::palw_gc2::mainnet_contract_tests::market_exec_profile());
    }

    fn check_tx_order(profile: Gc2Profile) {
        use crate::palw_exec_v2_anchor::*;
        let daa = profile.exec_annex_activation_daa().unwrap();
        let parent = h(42);
        let raw = effective_acceptance_order(profile, parent, &[parent], |_| Ok::<_, ()>(None), |_, _| Ok(Some(false))).unwrap();
        let tx = |round, hash| PalwExecV2MemberV1 { hash, key: PalwExecV2MemberKeyV1::Tx { round, permit_index: 0 } };
        let closure = PalwExecV2ClosureV1 { members: vec![tx(1, h(9)), tx(2, h(8))], dropped: Default::default() };
        let anchor = PalwExecV2AnchorV1::of_closure(&[h(9), h(8)], &closure).unwrap();
        let attach = |daa, a: &PalwExecV2AnchorV1, c: &PalwExecV2ClosureV1| raw.clone().with_exec_annex(profile, daa, a, c);
        assert!(attach(daa-1, &anchor, &closure).is_err());
        let plan = attach(daa, &anchor, &closure).unwrap();
        assert_eq!(plan.blocks(), &[parent, h(9), h(8)]);
        assert_eq!(plan.raw_parents(), &[parent]);
        assert_eq!(plan.exec_blocks(), &[h(9), h(8)]);
        let mut groups: Vec<_> = plan.blocks().iter().map(|&block_hash| MergesetBlockAcceptanceData {
            block_hash, accepted_transactions: Vec::new(),
        }).collect();
        groups[0].accepted_transactions.push(AcceptedTxEntry { transaction_id: h(17), index_within_block: 0 });
        let mut expected = Sha3_512::new();
        if profile.public_activation_id().is_some() {
            let base = profile.without_public_minimal_activation();
            assert!(plan.commitment(base, daa, &groups).is_err());
            assert_eq!(raw.commitment(base, daa-1, &groups[..1]), raw.commitment(profile, daa-1, &groups[..1]));
            assert_ne!(raw.commitment(base, daa, &groups[..1]).unwrap(), raw.commitment(profile, daa, &groups[..1]).unwrap());
            expected.update(b"MISAKA/mainnet/GC2/exec-annex/v1");
        } else {
            expected.update(b"MISAKA/PALW/GC2/isolated-exec-annex/v1");
        }
        expected.update(profile.id().as_byte_slice());
        expected.update(parent.as_byte_slice());
        expected.update(1u32.to_le_bytes());
        if let Some(minimal) = profile.public_minimal_activation() {
            expected.update(b"MISAKA/mainnet/GC2/market-order/v1");
            expected.update(minimal.id().unwrap().as_byte_slice());
        }
        let expected = expected.chain_update(parent.as_byte_slice()).chain_update(1u32.to_le_bytes()).chain_update(0u32.to_le_bytes())
            .chain_update(h(17).as_byte_slice()).chain_update(2u32.to_le_bytes()).chain_update(anchor.root.as_byte_slice())
            .chain_update(h(9).as_byte_slice()).chain_update(0u32.to_le_bytes())
            .chain_update(h(8).as_byte_slice()).chain_update(0u32.to_le_bytes()).finalize();
        assert_eq!(plan.commitment(profile, daa, &groups).unwrap(), Hash64::from_bytes(expected.into()));
        assert!(plan.commitment(profile, daa, &groups[..2]).is_err());
        assert!(plan.commitment(profile, daa-1, &groups).is_err());
        groups[2].accepted_transactions.push(AcceptedTxEntry { transaction_id: h(17), index_within_block: 1 });
        assert!(plan.commitment(profile, daa, &groups).is_err());
        let mut changed = closure.clone();
        changed.members.reverse();
        assert!(attach(daa, &anchor, &changed).is_err());
        changed.members = vec![tx(1, h(9)), tx(2, h(9))];
        assert!(attach(daa, &anchor, &changed).is_err());
        changed.members = vec![tx(1, h(9)), tx(2, parent)];
        let overlap = PalwExecV2AnchorV1::of_closure(&[h(9), parent], &changed).unwrap();
        assert!(attach(daa, &overlap, &changed).is_err());
    }

    #[test]
    fn gc2_effective_order_missing_history_does_not_become_empty_parents() {
        let parent = h(42);
        let missing = h(43);
        let profile = fixture_profile(parent);
        assert_eq!(
            effective_acceptance_order(profile, parent, &[parent, missing], |_| Ok::<_, ()>(None), |_, _| Ok(Some(false))),
            Err(OrderError::MissingHeader(missing))
        );
        assert_eq!(
            effective_acceptance_order(profile, parent, &[parent, missing], |_| Ok::<_, ()>(None), |_, _| Ok(None)),
            Err(OrderError::MissingAncestry(missing))
        );
        assert_eq!(
            effective_acceptance_order(profile, parent, &[missing], |_| Ok::<_, ()>(None), |_, _| Ok(Some(false))),
            Err(OrderError::Parents)
        );
        assert_eq!(
            effective_acceptance_order(profile, parent, &[parent, parent], |_| Ok::<_, ()>(None), |_, _| Ok(Some(false))),
            Err(OrderError::Parents)
        );
        let oversized = vec![missing; profile.manifest().history.max_parent_edges as usize + 1];
        assert!(effective_acceptance_order(profile, parent, &oversized, |_| Ok::<_, ()>(None), |_, _| Ok(Some(false))).is_err());
    }
}
