//! The selected GC2 header commits the complete, ordered acceptance, including
//! empty groups and the direct EXEC suffix. The source list is only a lookup
//! hint. Never publish a rank until the original commitment has been reopened.
use super::*;
use crate::{GetPalwFenceScheduleRequest, RpcResult, api::rpc::RpcApi, error::RpcError};
use kaspa_consensus_core::{
    acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData},
    header::Header,
    palw_exec_v2::PalwExecV2Envelope,
    palw_exec_v2_anchor::{PalwExecV2AnchorV1, PalwExecV2ClosureV1, PalwExecV2MemberKeyV1, PalwExecV2MemberV1},
    palw_gc2::{
        header::PinnedGc2Header,
        order::{OrderError, effective_acceptance_order},
        profile::Gc2Profile,
    },
    pow_layer0::POW_ALGO_ID_PALW_ROUND_V1,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

mod membership;
pub use membership::{read_verified_source_scope, read_verified_source_slot, read_verified_sources};

pub const VIEW: &str = "moe3-action-sources-v1";
pub const MAX_GROUPS: usize = 64;
pub const MAX_IDS: usize = 65_536;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Hint {
    pub kind: String,
    pub tip: Hash64,
    pub accepting: Hash64,
    pub ordered_root: Hash64,
    pub import_epoch: String,
    pub virtual_generation: String,
    pub blocks: Vec<Hash64>,
}

fn malformed() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "different POSITION ordered acceptance")
}

fn valid_blocks(parent: Hash64, accepting: Hash64, blocks: &[Hash64]) -> bool {
    blocks.len() <= MAX_GROUPS
        && blocks.first() == Some(&parent)
        && !blocks.contains(&Hash64::default())
        && !blocks.contains(&accepting)
        && blocks.iter().collect::<BTreeSet<_>>().len() == blocks.len()
}

impl Hint {
    fn checked(
        self,
        tip: Hash64,
        accepting: Hash64,
        parent: Hash64,
        root: Hash64,
        epoch: u64,
        generation: u64,
    ) -> RpcResult<Vec<Hash64>> {
        if self.kind != VIEW
            || self.accepting != accepting
            || self.tip != tip
            || self.ordered_root != root
            || self.import_epoch != epoch.to_string()
            || self.virtual_generation != generation.to_string()
            || !valid_blocks(parent, accepting, &self.blocks)
        {
            return Err(RpcError::General("POSITION source scope or publication changed".into()));
        }
        Ok(self.blocks)
    }
}

/// A legacy server can still serve the historical body walk. A contradictory
/// reply from a server supporting this view must not trigger a downgrade.
pub async fn read_hint(
    client: &(impl RpcApi + ?Sized),
    view: &crate::market_position::PositionPublication,
    params: &kaspa_consensus_core::config::params::Params,
    accepting: &Header,
) -> RpcResult<Option<Vec<Hash64>>> {
    let tip = view.selected_block();
    let at = accepting.daa_score;
    let invalid = || RpcError::General("invalid POSITION order contract or header".into());
    if !view.matches_params(params) || !params.palw_current_protocol_active_at(at) || !params.palw_common_admission_active_at(at)
    {
        return Err(invalid());
    }
    let profile = params.isolated_gc2_profile_at(at).ok_or_else(invalid)?;
    PinnedGc2Header::read(profile, accepting, accepting.hash).map_err(|_| invalid())?;
    let (Some(daa), Some(epoch), Some(generation)) = (view.selected_daa(), view.import_epoch(), view.virtual_generation()) else {
        return Ok(None);
    };
    if at > daa || accepting.pow_algo_id == POW_ALGO_ID_PALW_ROUND_V1 {
        return Err(invalid());
    }
    let query = GetPalwFenceScheduleRequest { view: VIEW.into(), key: format!("{tip}/{}", accepting.hash) };
    let reply = match client.get_palw_fence_schedule(query).await {
        Err(RpcError::General(msg) | RpcError::RpcSubsystem(msg))
            if msg.contains("unknown view 'moe3-action-sources-v1' (fence-schedule,") =>
        {
            return Ok(None);
        }
        other => other?,
    };
    if !reply.available || !reply.found || reply.now_daa != daa || reply.view_json.len() > 12288 {
        return Err(RpcError::General("POSITION source list unavailable or changed".into()));
    }
    let hint: Hint =
        serde_json::from_str(&reply.view_json).map_err(|_| RpcError::General("invalid POSITION source list".into()))?;
    let ext = accepting.gc2_extension;
    hint.checked(tip, accepting.hash, ext.security_parent, ext.ordered_acceptance_root, epoch, generation).map(Some)
}

/// The authenticated bodies supply these locations. Do not infer indices
/// from the order in which a transaction page happens to have been returned.
pub type Locations = BTreeMap<Hash64, (Hash64, u32)>;

/// Check the relative body positions of two listing operations. Continuous
/// cancellations have a separate priority phase and must never use this rule.
pub fn listing_precedes(
    profile: Gc2Profile,
    accepting: &Header,
    parent: Hash64,
    blocks: &[Hash64],
    headers: &BTreeMap<Hash64, Arc<Header>>,
    ids: &Locations,
    original: Hash64,
    cancellation: Hash64,
) -> io::Result<bool> {
    let order = CheckedOrder::reopen(profile, accepting, parent, blocks, headers, ids)?;
    order.earlier(ids, original, cancellation)
}

impl CheckedOrder {
    fn earlier(&self, ids: &Locations, original: Hash64, cancellation: Hash64) -> io::Result<bool> {
        let position = |id| {
            let &(block, index) = ids.get(&id).ok_or_else(malformed)?;
            // The ordered commitment includes the parent's coinbase.
            // It is never an opening or cancelling order.
            if index == 0 || id == Hash64::default() {
                return Err(malformed());
            }
            Ok::<_, io::Error>((*self.ranks.get(&block).ok_or_else(malformed)?, index))
        };
        Ok(position(original)? < position(cancellation)?)
    }
}

fn regroup(blocks: &[Hash64], ids: &Locations) -> io::Result<Vec<MergesetBlockAcceptanceData>> {
    if ids.is_empty() || ids.len() > MAX_IDS {
        return Err(malformed());
    }
    let mut groups = blocks
        .iter()
        .copied()
        .map(|block_hash| MergesetBlockAcceptanceData { block_hash, accepted_transactions: vec![] })
        .collect::<Vec<_>>();
    let rank: BTreeMap<_, _> = blocks.iter().copied().enumerate().map(|(i, b)| (b, i)).collect();
    for (&transaction_id, &(source, index_within_block)) in ids {
        let i = *rank.get(&source).ok_or_else(malformed)?;
        groups[i].accepted_transactions.push(AcceptedTxEntry { transaction_id, index_within_block });
    }
    for group in &mut groups {
        group.accepted_transactions.sort_unstable_by_key(|entry| entry.index_within_block);
    }
    Ok(groups)
}

fn order_error<E>(why: OrderError<E>) -> io::Error {
    match why {
        OrderError::NativeUnavailable => io::Error::new(io::ErrorKind::WouldBlock, "GC2 acceptance reader busy"),
        _ => malformed(),
    }
}

/// Only the ordinal projection escapes this verifier. No ancestry assertion,
/// execution plan, state transition or permission is exported to consensus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CheckedOrder {
    pub(super) accepting: Hash64,
    pub(super) parent: Hash64,
    pub(super) ranks: BTreeMap<Hash64, usize>,
}

impl CheckedOrder {
    pub fn reopen(
        profile: Gc2Profile,
        accepting: &Header,
        parent: Hash64,
        blocks: &[Hash64],
        headers: &BTreeMap<Hash64, Arc<Header>>,
        ids: &Locations,
    ) -> io::Result<Self> {
        let limits = profile.manifest().history;
        let pinned = PinnedGc2Header::read(profile, accepting, accepting.hash).map_err(|_| malformed())?;
        if parent != pinned.declared_security_parent()
            || !valid_blocks(parent, accepting.hash, blocks)
            || blocks.len() > limits.max_merge_groups as usize
            || ids.len() > limits.max_accepted_transactions as usize
            || headers.len() != blocks.len()
            || blocks.iter().any(|id| headers.get(id).is_none_or(|h| h.hash != *id))
            || accepting.pow_algo_id == POW_ALGO_ID_PALW_ROUND_V1
        {
            return Err(malformed());
        }
        // For the sole purpose of recomputing a candidate commitment, the
        // supplied complete membership proposes a cut of the raw parent DAG.
        // Every edge outside the proposed set is a boundary claim. A false
        // cut (even an omitted empty group) fails the selected header below.
        let raw = effective_acceptance_order(
            profile,
            parent,
            accepting.direct_parents(),
            |id| Ok::<_, ()>(headers.get(&id).cloned()),
            |id, _| Ok(Some(!headers.contains_key(&id))),
        )
        .map_err(order_error)?;
        if !blocks.starts_with(raw.blocks()) {
            return Err(malformed());
        }
        let suffix = &blocks[raw.blocks().len()..];
        let daa = accepting.daa_score;
        let plan = if suffix.is_empty() {
            raw
        } else {
            if !profile.exec_annex_at(daa) {
                return Err(malformed());
            }
            let mut members = Vec::with_capacity(suffix.len());
            for &hash in suffix {
                let h = &headers[&hash];
                PinnedGc2Header::read(profile, h, hash).map_err(|_| malformed())?;
                if h.pow_algo_id != POW_ALGO_ID_PALW_ROUND_V1 {
                    return Err(malformed());
                }
                let permit =
                    PalwExecV2Envelope::decode(&h.palw_commitment).map_err(|_| malformed())?.tx_permit.ok_or_else(malformed)?;
                members.push(PalwExecV2MemberV1 {
                    hash,
                    key: PalwExecV2MemberKeyV1::Tx { round: permit.round, permit_index: permit.permit_index },
                });
            }
            let closure = PalwExecV2ClosureV1 { members, dropped: Default::default() };
            let anchor = PalwExecV2AnchorV1::of_closure(suffix, &closure).map_err(|_| malformed())?;
            raw.with_exec_annex(profile, daa, &anchor, &closure).map_err(order_error)?
        };
        let groups = regroup(blocks, ids)?;
        if plan.blocks() != blocks || plan.commitment(profile, daa, &groups).map_err(order_error)? != pinned.effective_order() {
            return Err(malformed());
        }
        Ok(Self { accepting: accepting.hash, parent, ranks: blocks.iter().copied().enumerate().map(|(i, b)| (b, i)).collect() })
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod listing_tests {
    use super::*;
    #[test]
    fn listing_pair_uses_verified_body_rank_then_transaction_index() {
        let h = Hash64::from_u64_word;
        let plan = CheckedOrder { accepting: h(10), parent: h(9), ranks: BTreeMap::from([(h(9), 0), (h(1), 1)]) };
        let ids = Locations::from([
            (h(5), (h(9), 8)),
            (h(6), (h(1), 2)),
            (h(7), (h(1), 1)),
            (h(8), (h(4), 3)),
            (h(12), (h(9), 0)),
            (Hash64::default(), (h(9), 1)),
        ]);
        assert!(plan.earlier(&ids, h(5), h(7)).unwrap());
        assert!(plan.earlier(&ids, h(7), h(6)).unwrap());
        assert!(!plan.earlier(&ids, h(6), h(5)).unwrap());
        assert!(!plan.earlier(&ids, h(5), h(5)).unwrap());
        for unknown in [h(8), h(11), h(12), Hash64::default()] {
            assert!(plan.earlier(&ids, h(5), unknown).is_err());
            assert!(plan.earlier(&ids, unknown, h(5)).is_err());
        }
    }
}
