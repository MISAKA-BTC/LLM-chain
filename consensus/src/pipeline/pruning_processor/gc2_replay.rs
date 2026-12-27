//! Local physical retention only. The pruning point, proof and block rules
//! remain independent of this node's ability to replay a GC2 publication.
use super::{BlockHash, HeaderStoreReader, PruningProcessor, ReachabilityService, StatusesStoreReader};
use crate::model::stores::block_transactions::BlockTransactionsStoreReader;
use kaspa_consensus_core::{blockstatus::BlockStatus::StatusUTXOValid, pruning::PruningImportSessionStateV1};

fn import_complete(session: &PruningImportSessionStateV1, stable: bool, synced: bool) -> bool {
    session.epoch != 0 && session.active.is_none() && !session.utxos_started && !session.utxos_imported && stable && synced
}

/// GC traverses the anti-future of a pruning sample. Keep the adoption
/// header's own pruning sample and its future, including merge inputs that
/// can precede the first SecurityParent. A score alone cannot identify it.
/// Never move a completed checkpoint backwards and claim the rows exist.
fn limit(
    completed: BlockHash,
    requested: BlockHash,
    origin: BlockHash,
    sample: BlockHash,
    mut ancestor: impl FnMut(BlockHash, BlockHash) -> Result<bool, String>,
) -> Result<BlockHash, String> {
    if !ancestor(sample, origin)? || !ancestor(completed, sample)? || !ancestor(completed, requested)? {
        return Err("GC2 replay floor is unavailable on the completed retention branch".into());
    }
    if ancestor(requested, sample)? {
        return Ok(requested);
    }
    if ancestor(sample, requested)? {
        return Ok(sample);
    }
    Err("GC2 replay floor and requested pruning sample are incomparable".into())
}

impl PruningProcessor {
    pub(super) fn gc2_retention_root(&self, completed: BlockHash, requested: BlockHash) -> Result<BlockHash, String> {
        let Some(profile) = self.config.params.isolated_gc2_profile() else { return Ok(requested) };
        let adoption = self.virtual_processor.gc2_verified_bootstrap_v1(profile).map_err(|e| format!("GC2 adoption: {e}"))?;
        let pin = adoption.commitments();
        let header = self.headers_store.get_header(pin.block).map_err(|e| format!("GC2 origin header: {e}"))?;
        if header.hash != pin.block
            || kaspa_consensus_core::hashing::header::hash(&header) != pin.block
            || header.daa_score != pin.daa_score
            || header.blue_score != pin.blue_score
            || header.utxo_commitment != pin.utxo_state
            || header.evm_commitment_root != pin.evm_state
        {
            return Err("GC2 replay origin differs from the adopted checkpoint".into());
        }
        let status = self
            .statuses_store
            .try_read()
            .ok_or("GC2 origin status busy")?
            .get(pin.block)
            .map_err(|e| format!("GC2 origin status: {e}"))?;
        if status != StatusUTXOValid || !self.block_transactions_store.has(pin.block).map_err(|e| format!("GC2 origin body: {e}"))? {
            return Err("GC2 replay origin is not locally executable".into());
        }
        // An exact adopted predecessor imported as the original pruning
        // point need not have its own previous sample locally. An import
        // installs the checkpoint before it has the bodies or stable UTXOs.
        let imported_at = if completed == pin.block && completed != self.config.genesis.hash {
            let meta = self.pruning_meta_stores.try_read().ok_or("GC2 import metadata busy")?;
            let session = meta.import_session().map_err(|e| format!("GC2 import session: {e}"))?;
            let stable = meta.try_pruning_utxoset_stable_flag().map_err(|e| format!("GC2 stable marker: {e}"))?;
            let synced = meta.try_is_anticone_fully_synced().map_err(|e| format!("GC2 origin anticone: {e}"))?;
            if !import_complete(&session, stable, synced) {
                return Err("GC2 bootstrap import not complete".into());
            }
            Some(meta.utxoset_position().map_err(|e| format!("GC2 UTXO position: {e}"))?)
        } else {
            None
        };
        let reachability = self.reachability_store.try_read().ok_or("GC2 replay reachability busy")?;
        let ancestor = |low, high| reachability.try_is_chain_ancestor_of(low, high).map_err(|e| format!("GC2 replay ancestry: {e:?}"));
        if let Some(position) = imported_at
            && !ancestor(pin.block, position)?
        {
            return Err("GC2 imported UTXOs no longer descend from the replay origin".into());
        }
        let sample = if imported_at.is_some() || pin.block == self.config.genesis.hash { pin.block } else { header.pruning_point };
        limit(completed, requested, pin.block, sample, ancestor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gc2_replay_limits_normal_and_interrupted_physical_collection() {
        let [genesis, earlier, sample, parent, origin, child, later] = [1, 2, 3, 4, 5, 6, 7].map(BlockHash::from_u64_word);
        let path = [genesis, earlier, sample, parent, origin, child, later];
        let choose = |completed, requested| {
            limit(completed, requested, origin, sample, |a, b| {
                let index = |h| path.iter().position(|x| *x == h).ok_or_else(|| "unknown sample".to_string());
                Ok(index(a)? <= index(b)?)
            })
        };
        assert_eq!(choose(genesis, earlier), Ok(earlier)); // longer local retention
        assert_eq!(choose(earlier, sample), Ok(sample));
        assert_eq!(choose(earlier, later), Ok(sample)); // old pending target after restart
        assert_eq!(choose(sample, later), Ok(sample)); // no further deletion on restart
        assert!(choose(parent, later).is_err()); // cannot restore an already lost prefix
        assert!(choose(earlier, genesis).is_err());
        assert!(choose(genesis, BlockHash::default()).is_err());
    }

    #[test]
    fn gc2_replay_cannot_use_an_import_marker_until_the_session_has_closed() {
        use kaspa_consensus_core::pruning::PruningImportSessionV1;

        let [origin, later] = [11, 12].map(BlockHash::from_u64_word);
        let mut session = PruningImportSessionStateV1::default();
        assert!(!import_complete(&session, true, true));
        session.epoch = 5;
        session.active = Some(PruningImportSessionV1 { point: origin, epoch: 5 });
        assert!(!import_complete(&session, true, true));
        session.active = None;
        session.utxos_started = true;
        assert!(!import_complete(&session, true, true));
        session.utxos_started = false;
        session.utxos_imported = true;
        assert!(!import_complete(&session, true, true));
        session.utxos_imported = false;
        assert!(!import_complete(&session, false, true));
        assert!(!import_complete(&session, true, false));
        assert!(import_complete(&session, true, true));
        assert_eq!(limit(origin, later, origin, origin, |low, high| Ok(low == origin || low == high)), Ok(origin));
    }

    #[test]
    fn gc2_replay_rejects_foreign_and_unreadable_ancestry_before_deletion() {
        let [completed, sample, origin, sibling] = [1, 2, 3, 4].map(BlockHash::from_u64_word);
        let foreign = limit(completed, sibling, origin, sample, |a, b| Ok((a, b) == (sample, origin) || a == completed));
        assert!(foreign.is_err());
        assert!(limit(completed, sample, origin, sample, |_, _| Ok(false)).is_err());
        let unavailable = limit(completed, origin, origin, sample, |_, _| Err("missing row".to_owned()));
        assert_eq!(unavailable, Err("missing row".to_owned()));
    }
}
