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
        (self.profile, self.parent, &self.raw_parents, &self.blocks)
            == (other.profile, other.parent, &other.raw_parents, &other.blocks)
    }
}
impl Eq for EffectiveAcceptanceOrder {}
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
        let mut hasher = Sha3_512::new()
            .chain_update(b"MISAKA/PALW/GC2/effective-acceptance-order/v1")
            .chain_update(self.profile.as_byte_slice())
            .chain_update(self.parent.as_byte_slice())
            .chain_update(count.to_le_bytes());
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
        let mut total = 0u32;
        let memory = u64::from(profile.manifest().history.max_accepted_transactions)
            .checked_mul(256)
            .and_then(|n| n.checked_add(4096))
            .ok_or(OrderError::Limit)?;
        let _ids_owner =
            crate::palw_native_resource_v1::reserve_native_pending_requests_v1(memory).map_err(|_| OrderError::NativeUnavailable)?;
        let mut ids = BTreeSet::new();
        for (group_index, group) in accepted.iter().enumerate() {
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
