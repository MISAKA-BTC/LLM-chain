//! Ordinary V1/V2 chain reads must describe one selected prefix. Consensus
//! authenticates the complete merge order, including empty groups and EXEC.
use super::*;
use kaspa_consensus_core::{api::{ConsensusApi, VirtualChainStampV1}, hashing, merkle::chained_accepted_id_root};
use std::collections::HashSet;

pub(super) fn inconsistent() -> RpcError {
    use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1};
    ConsensusError::History(HistoryReadV1::InvalidData, "virtual chain acceptance differs from its committed prefix".into()).into()
}

// A valid script need not encode a standalone address. Preserve the
// accepted output and its script class even when no address is available.
pub(super) fn address(
    script: &kaspa_consensus_core::tx::ScriptPublicKey,
    prefix: kaspa_addresses::Prefix,
    requested: Option<bool>,
) -> Option<Address> {
    requested.filter(|&yes| yes).and_then(|_| extract_script_pub_key_address(script, prefix).ok())
}

pub(super) fn check_origin(
    entry: &kaspa_consensus_core::acceptance_data::AcceptedTxEntry,
    origin: BlockHash,
    tx: &Transaction,
    row: &RpcOptionalTransaction,
    verbosity: &RpcTransactionVerbosity,
) -> RpcResult<()> {
    if tx.id() != entry.transaction_id || tx.is_coinbase() != (entry.index_within_block == 0) {
        return Err(inconsistent());
    }
    if let Some(fields) = &verbosity.verbose_data_verbosity {
        let data = row.verbose_data.as_ref().ok_or_else(inconsistent)?;
        if data.transaction_id != fields.include_transaction_id.unwrap_or_default().then_some(entry.transaction_id)
            || data.block_hash != fields.include_block_hash.unwrap_or_default().then_some(origin)
            || data.hash != fields.include_hash.unwrap_or_default().then(|| hash(tx))
        {
            return Err(inconsistent());
        }
    }
    Ok(())
}

fn header(api: &dyn ConsensusApi, block: BlockHash) -> RpcResult<Arc<Header>> {
    let h = api.get_header(block)?;
    if h.hash != block || h.check_gc2_extension_shape().is_err() || hashing::header::hash(&h) != block {
        return Err(inconsistent());
    }
    Ok(h)
}

fn changed() -> RpcError {
    use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1};
    ConsensusError::History(HistoryReadV1::GenerationChanged, "selected history changed during acceptance read".into()).into()
}

fn snapshot(api: &dyn ConsensusApi) -> RpcResult<Option<VirtualChainStampV1>> {
    if api.is_consensus_in_transitional_ibd_state() {
        return Err(RpcError::ConsensusInTransitionalIbdState);
    }
    Ok(api.virtual_chain_stamp_v1()?)
}

fn path(api: &dyn ConsensusApi, start: BlockHash, limit: usize, confirmations: u64,
    stamp: Option<VirtualChainStampV1>) -> RpcResult<ChainPath> {
    // Keep an unknown caller-supplied start distinct from a missing row
    // on a path the node has already selected.
    let mut delta = api.get_virtual_chain_from_block(start, Some(limit))?;
    let required_header = |block| header(api, block).map_err(|e| PageOrigin { stamp, read_here: true }.required(e));
    if confirmations > 0 && !delta.added.is_empty() {
        // A bracketed path already proves membership up to its checked sink.
        // Do not start a second, potentially multi-slice ancestry walk.
        let sink = if let Some(view) = stamp {
            if snapshot(api)? != stamp { return Err(changed()); }
            view.sink
        } else {
            let sink = api.get_checked_sink_v1()?;
            if !api.is_chain_ancestor_of(*delta.added.last().ok_or_else(inconsistent)?, sink)? {
                return Err(changed());
            }
            sink
        };
        let score = required_header(sink)?.blue_score;
        while let Some(&block) = delta.added.last() {
            // Preserve the existing strict Blue-score cut. A DAA plateau
            // does not imply zero or additional confirmations.
            if score.saturating_sub(required_header(block)?.blue_score) > confirmations {
                break;
            }
            delta.added.pop();
        }
    }
    Ok(delta)
}

fn same_prefix(before: &ChainPath, after: &ChainPath) -> bool {
    before.removed == after.removed && after.added.starts_with(&before.added)
}

fn check_groups(groups: &AcceptanceData, parent: BlockHash, parent_root: BlockHash, expected_root: BlockHash) -> RpcResult<()> {
    let first = groups.first().ok_or_else(inconsistent)?;
    if first.block_hash != parent || first.accepted_transactions.first().map(|e| e.index_within_block) != Some(0) {
        return Err(inconsistent());
    }
    let mut blocks = HashSet::with_capacity(groups.len());
    let mut ids = HashSet::new();
    for (i, group) in groups.iter().enumerate() {
        if !blocks.insert(group.block_hash) {
            return Err(inconsistent());
        }
        let mut previous = None;
        for entry in &group.accepted_transactions {
            if (i != 0 && entry.index_within_block == 0)
                || previous.is_some_and(|p| p >= entry.index_within_block)
                || !ids.insert(entry.transaction_id)
            {
                return Err(inconsistent());
            }
            previous = Some(entry.index_within_block);
        }
    }
    // The chained root sorts IDs. It is a membership check only. Never
    // use its sorted leaves in the RPC or infer order from that root.
    if chained_accepted_id_root(parent_root, ids.into_iter().collect()) != expected_root {
        return Err(inconsistent());
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct PageOrigin {
    stamp: Option<VirtualChainStampV1>,
    read_here: bool,
}

impl PageOrigin {
    // A failed read is evidence about this publication only if the stamp
    // still matches. Do not start another bounded walk to classify a failure.
    fn failure(self, api: &dyn ConsensusApi, error: RpcError) -> RpcError {
        match snapshot(api) {
            Err(unavailable) => unavailable,
            Ok(now) if now != self.stamp => changed(),
            Ok(_) => error,
        }
    }

    fn required(self, error: RpcError) -> RpcError {
        use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1};
        use kaspa_consensus_core::utxo::utxo_inquirer::UtxoInquirerError as Inquiry;
        if self.stamp.is_some() && matches!(&error, RpcError::ConsensusError(ConsensusError::UtxoInquirerError(
            Inquiry::InvalidAcceptanceData(_) | Inquiry::MissingTransactionIndexOfBlock(_, _) | Inquiry::MissingUtxoEntryForOutpoint(_)
        ))) {
            return inconsistent();
        }
        if self.stamp.is_some() && matches!(&error, RpcError::ConsensusError(
            ConsensusError::MissingData(_) | ConsensusError::HeaderNotFound(_) | ConsensusError::BlockNotFound(_)
        )) {
            return ConsensusError::History(HistoryReadV1::Source, "required acceptance source unavailable".into()).into();
        }
        error
    }

    fn check_scope(&self, current: Option<VirtualChainStampV1>) -> RpcResult<()> {
        let scope = |v: VirtualChainStampV1| (v.history, v.retention_root);
        if self.stamp.map(scope) != current.map(scope) { return Err(changed()); }
        Ok(())
    }
}

pub(crate) struct AcceptancePage {
    origin: PageOrigin,
    start: BlockHash,
    confirmations: u64,
    pub(super) delta: ChainPath,
    pub(super) groups: Vec<Arc<AcceptanceData>>,
}

impl ConsensusConverter {
    pub(crate) async fn acceptance_page(
        &self,
        session: &ConsensusProxy,
        start: BlockHash,
        min_confirmation_count: Option<u64>,
        include_data: bool,
    ) -> RpcResult<AcceptancePage> {
        let limit = (self.config.mergeset_size_limit_history().upper_bound() * 10) as usize;
        let confirmations = min_confirmation_count.unwrap_or_default();
        session.clone().spawn_blocking(move |api| AcceptancePage::read(api, start, limit, confirmations, include_data)).await
    }
}

impl AcceptancePage {
    fn read(api: &dyn ConsensusApi, start: BlockHash, limit: usize, confirmations: u64, include_data: bool) -> RpcResult<Self> {
        let origin = PageOrigin { stamp: snapshot(api)?, read_here: true };
        let delta = path(api, start, limit, confirmations, origin.stamp).map_err(|e| origin.failure(api, e))?;
        if !include_data {
            return Ok(Self { origin, start, confirmations, delta, groups: Vec::new() });
        }
        Self::load(api, origin, start, confirmations, delta, Some(limit))
            .map_err(|e| origin.failure(api, origin.required(e)))
    }

    fn load(
        api: &dyn ConsensusApi,
        origin: PageOrigin,
        start: BlockHash,
        confirmations: u64,
        mut delta: ChainPath,
        limit: Option<usize>,
    ) -> RpcResult<Self> {
        let mut groups = Vec::new();
        if !delta.added.is_empty() {
            groups = api.get_blocks_acceptance_data(&delta.added, limit)?;
            // The consensus limit is in entire groups. A shorter page
            // may end only between two accepting chain blocks.
            // A caller-supplied budget can be smaller than the first
            // complete mergeset. Do not publish a detach-only result or
            // diagnose corruption solely from this bounded empty page.
            if groups.is_empty() && limit.is_some() && !origin.read_here {
                use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1};
                return Err(ConsensusError::History(
                    HistoryReadV1::Unavailable, "no complete acceptance group within supplied merge limit".into(),
                ).into());
            }
            if groups.is_empty() || groups.len() > delta.added.len() {
                return Err(inconsistent());
            }
            delta.added.truncate(groups.len());
            let join = match delta.removed.last() {
                Some(&last) => api.get_selected_parent_hash(last)?,
                None => start,
            };
            let mut parent = header(api, join)?;
            for (&block, group) in delta.added.iter().zip(&groups) {
                let accepting = header(api, block)?;
                check_groups(group, parent.hash, parent.accepted_id_merkle_root, accepting.accepted_id_merkle_root)?;
                parent = accepting;
            }
        }
        Ok(AcceptancePage { origin, start, confirmations, delta, groups })
    }

    // Retain the converter API for callers that already obtained a chain path.
    async fn from_path(session: &ConsensusProxy, chain: &ChainPath, limit: Option<usize>) -> RpcResult<Self> {
        let delta = ChainPath { added: chain.added.clone(), removed: chain.removed.clone() };
        session
            .clone()
            .spawn_blocking(move |api| {
                let origin = PageOrigin { stamp: snapshot(api)?, read_here: false };
                let load = || {
                    let start = match delta.removed.first() {
                        Some(&from) => from,
                        None => api.get_selected_parent_hash(*delta.added.first().ok_or_else(inconsistent)?)?,
                    };
                    Self::load(api, origin, start, 0, delta, limit)
                };
                load().map_err(|e| origin.failure(api, origin.required(e)))
            })
            .await
    }

    pub(crate) fn ids(&self) -> Vec<RpcAcceptedTransactionIds> {
        self.delta
            .added
            .iter()
            .zip(&self.groups)
            .map(|(&block, groups)| RpcAcceptedTransactionIds {
                accepting_block_hash: block,
                accepted_transaction_ids: groups
                    .iter()
                    .flat_map(|g| g.accepted_transactions.iter().map(|e| e.transaction_id))
                    .collect(),
            })
            .collect()
    }

    fn finish_read(self, api: &dyn ConsensusApi) -> RpcResult<ChainPath> {
        let Self { origin, start, confirmations, delta, .. } = self;
        let now = snapshot(api)?;
        origin.check_scope(now)?;
        // The bounded GC2 reader consumes its completed walk. Reading it a
        // second time on a stable publication can starve every subsequent
        // retry. Only a path fetched inside this bracket qualifies for reuse.
        if origin.read_here && now.is_some() && origin.stamp == now {
            return Ok(delta);
        }
        // Includes supplied paths, backends without a stamp, tip growth and
        // ABA. Accept an extension only with all detachments and the same prefix.
        let current = path(api, start, delta.added.len().max(1), confirmations, now)
            .map_err(|e| PageOrigin { stamp: now, read_here: true }.failure(api, e))?;
        if !same_prefix(&delta, &current) || snapshot(api)? != now {
            return Err(changed());
        }
        Ok(delta)
    }

    pub(super) async fn failed_body(&self, session: &ConsensusProxy, error: RpcError) -> RpcError {
        let origin = self.origin;
        session.clone().spawn_blocking(move |api| origin.failure(api, origin.required(error))).await
    }

    pub(crate) async fn finish(self, session: &ConsensusProxy) -> RpcResult<ChainPath> {
        session.clone().spawn_blocking(move |api| self.finish_read(api)).await
    }
}

impl ConsensusConverter {
    pub async fn get_virtual_chain_accepted_transaction_ids(
        &self,
        consensus: &ConsensusProxy,
        chain_path: &ChainPath,
        merged_blocks_limit: Option<usize>,
    ) -> RpcResult<Vec<RpcAcceptedTransactionIds>> {
        if chain_path.added.is_empty() {
            return Ok(Vec::new());
        }
        let page = AcceptancePage::from_path(consensus, chain_path, merged_blocks_limit).await?;
        let result = page.ids();
        page.finish(consensus).await?;
        Ok(result)
    }

    pub async fn get_chain_blocks_accepted_transactions(
        &self,
        consensus: &ConsensusProxy,
        verbosity: &RpcAcceptanceDataVerbosity,
        chain_path: &ChainPath,
        merged_blocks_limit: Option<usize>,
    ) -> RpcResult<Vec<RpcChainBlockAcceptedTransactions>> {
        if chain_path.added.is_empty()
            || (verbosity.accepting_chain_header_verbosity.is_none() && verbosity.mergeset_block_acceptance_data_verbosity.is_none())
        {
            return Ok(Vec::new());
        }
        let page = AcceptancePage::from_path(consensus, chain_path, merged_blocks_limit).await?;
        let result = self.accepted_transactions_for_page(consensus, verbosity, &page).await?;
        page.finish(consensus).await?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests;
