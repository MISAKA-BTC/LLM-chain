//! Local template policy only. A sibling contributes eligible transactions,
//! never a second selected parent or a shortcut to a native marker.
use super::*;
use kaspa_consensus_core::{blockstatus::BlockStatus, pow_layer0::*};

fn fits(groups: usize, txs: usize, extra: usize, group_limit: usize, tx_limit: usize) -> bool {
    groups < group_limit && extra > 0 && txs.checked_add(extra).is_some_and(|n| n <= tx_limit)
}

fn plain_transfer_body(algo: u8, txs: &[kaspa_consensus_core::tx::Transaction]) -> bool {
    matches!(algo, POW_ALGO_ID_KHEAVYHASH | POW_ALGO_ID_ARGON2ID | POW_ALGO_ID_BLAKE2B_SHA3)
        && txs.len() > 1
        && txs[0].is_coinbase()
        && txs[1..].iter().all(|tx| tx.subnetwork_id.is_native() && tx.payload.is_empty())
}

impl VirtualStateProcessor {
    pub(super) fn gc2_parallel_parents(
        &self,
        profile: Gc2Profile,
        native: &PalwHistoricalStateV1,
        candidates: impl Iterator<Item = BlockHash>,
    ) -> Result<(Vec<BlockHash>, GhostdagData), PalwLocalTransitionFaultV1> {
        let tip = native.block();
        let one = || (vec![tip], self.ghostdag_manager.ghostdag(&[tip]));
        let head = self.headers_store.get_header(tip).map_err(local)?;
        if !profile.active_at(head.daa_score) || head.direct_parents().len() != 1 {
            return Ok(one());
        }
        let common = head.gc2_extension.security_parent;
        let limits = profile.manifest().history;
        // Each additional direct sibling consumes exactly one node read,
        // one raw parent edge and one edge back to the common predecessor.
        let cap = (self.max_block_parents.get(head.daa_score) as usize)
            .min(self.mergeset_size_limit.get(head.daa_score) as usize)
            .min(limits.max_merge_groups as usize)
            .min((limits.max_parent_edges as usize).div_ceil(2));
        let mut parents = vec![tip];
        let mut count = None;
        for other in candidates.filter(|h| *h != tip).take(self.max_virtual_parent_candidates(cap)) {
            self.check_shutdown_boundary()?;
            if parents.len() >= cap {
                break;
            }
            if self.statuses_store.read().get(other).map_err(local)? != BlockStatus::StatusUTXOValid {
                continue;
            }
            let header = self.headers_store.get_header(other).map_err(local)?;
            if header.direct_parents() != [common]
                || header.gc2_extension.security_parent != common
                || header.gc2_extension.contract_id != profile.id()
            {
                continue;
            }
            let body = self.block_transactions_store.get(other).map_err(local)?;
            if !plain_transfer_body(header.pow_algo_id, &body) {
                continue;
            }
            // A wider merge can skip a required Blue score. Do not widen
            // during an active preparation or an outstanding early job.
            if count.is_none() {
                if !native.state().fast_vss_active().map_err(local)?.is_empty()
                    || !native.state().fast_cycle_pending_jobs().map_err(local)?.is_empty()
                {
                    return Ok(one());
                }
                count = Some(self.block_transactions_store.get(tip).map_err(local)?.len());
            }
            let used = count.unwrap();
            if !fits(parents.len(), used, body.len() - 1, cap, limits.max_accepted_transactions as usize) {
                continue;
            }
            if self.ghostdag_manager.find_selected_parent([tip, other]) != tip {
                continue;
            }
            let link = self.gc2_accepted_link_inner_checked_v1(other).map_err(local)?;
            if link.profile() != profile.id() || link.parent() != common {
                return Err(local("GC2 sibling link changed"));
            }
            parents.push(other);
            count = Some(used + body.len() - 1);
        }
        if parents.len() == 1 {
            return Ok(one());
        }
        let point = self.pruning_point_store.read().pruning_point().map_err(local)?;
        let _guard = self.pruning_lock.blocking_read();
        let (parents, raw) = self.remove_bounded_merge_breaking_parents(parents, point);
        if raw.selected_parent != tip || parents.first() != Some(&tip) {
            return Err(local("GC2 merge would replace the chosen ledger parent"));
        }
        Ok((parents, raw))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dag_parallel_planning_counts_selected_group_and_never_overflows() {
        assert!(fits(31, 126, 2, 32, 128));
        assert!(!fits(32, 1, 1, 32, 128));
        assert!(!fits(1, 128, 1, 32, 128));
        assert!(!fits(1, 1, 0, 32, 128));
        assert!(!fits(1, usize::MAX, 1, 32, usize::MAX));
    }
}
