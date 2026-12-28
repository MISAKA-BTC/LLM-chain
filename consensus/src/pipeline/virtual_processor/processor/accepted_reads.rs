//! Fallible readers for RPC, UTXO inquiries and selected EXEC reconciliation.
//! Callers stage results and discard them on error. Never infer acceptance from
//! the presence of a transaction in a candidate body.
use super::gc2_history_checked_v1::check_history_header_v1;
use super::*;
use crate::{consensus::reader_store_io_error, processes::ghostdag::ordering::SortableBlock};
use kaspa_consensus_core::{
    acceptance_data::MergesetBlockAcceptanceData as Group,
    block::{Block, BlockTransactionsV3},
    palw_native_resource_v1::{NativeChainStateV1, NativeDecodeErrorV1},
    palw_tb1::verify_accepted_body,
};
use std::io::{self, Error, ErrorKind};

fn invalid(reason: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, reason)
}

fn same_group(a: &Group, b: &Group) -> bool {
    a.block_hash == b.block_hash
        && a.accepted_transactions
            .iter()
            .map(|tx| (tx.index_within_block, tx.transaction_id))
            .eq(b.accepted_transactions.iter().map(|tx| (tx.index_within_block, tx.transaction_id)))
}

fn validate_order(accepted: &[Group], expected: impl Iterator<Item = BlockHash>) -> io::Result<()> {
    if !accepted.iter().map(|g| g.block_hash).eq(expected) {
        return Err(invalid("acceptance groups differ from the merging block order"));
    }
    let mut hashes = HashSet::new();
    let mut ids = HashSet::new();
    for (i, g) in accepted.iter().enumerate() {
        if !hashes.insert(g.block_hash) || (i == 0 && g.accepted_transactions.first().is_none_or(|t| t.index_within_block != 0)) {
            return Err(invalid("duplicate merged block or missing parent coinbase"));
        }
        let mut prev = None;
        for tx in &g.accepted_transactions {
            if (i != 0 && tx.index_within_block == 0)
                || prev.is_some_and(|p| p >= tx.index_within_block)
                || !ids.insert(tx.transaction_id)
            {
                return Err(invalid("noncanonical accepted transaction order"));
            }
            prev = Some(tx.index_within_block);
        }
    }
    Ok(())
}

impl VirtualStateProcessor {
    pub(crate) fn accepted_body_for_read_v1(&self, block: BlockHash) -> io::Result<BlockTransactionsV3> {
        let header = self.headers_store.get_header(block).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, block)?;
        let body = self.block_transactions_store.get(block).map_err(reader_store_io_error)?;
        verify_accepted_body(&Block::from_arcs(header, body.clone()), block).map_err(|e| match e {
            NativeDecodeErrorV1::Resource(reason) => Error::new(ErrorKind::WouldBlock, reason),
            NativeDecodeErrorV1::Decode(_) => invalid("accepted body differs from header"),
        })?;
        if body.is_empty() || body.iter().enumerate().any(|(i, tx)| !tx.id_is_current() || tx.is_coinbase() != (i == 0)) {
            return Err(invalid("accepted body transaction identity differs"));
        }
        Ok(body)
    }

    pub(crate) fn accepted_data_for_read_v1(&self, block: BlockHash) -> io::Result<Arc<AcceptanceData>> {
        self.accepted_data_with_parent_v1(block, None)
    }

    // A historical fold already owns the authenticated parent. Asking for
    // the same detached history again while holding its slot can deadlock.
    pub(super) fn accepted_data_with_parent_v1(
        &self, block: BlockHash, fold_parent: Option<&NativeChainStateV1>,
    ) -> io::Result<Arc<AcceptanceData>> {
        let header = self.headers_store.get_header(block).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, block)?;
        if block == self.genesis.hash {
            let data = self.acceptance_data_store.get(block).map_err(reader_store_io_error)?;
            validate_order(&data, std::iter::empty())?;
            return Ok(data);
        }
        if self.native_redemption_params_v33.isolated_gc2_profile_at(header.daa_score).is_some() {
            return self.gc2_checked_history_read_v1(|| {
                self.with_accepted_link_inner_v1(block, |_, data| {
                    // Only copy results after the bounded decode and commitment check.
                    let mut out = Vec::new();
                    out.try_reserve_exact(data.len()).map_err(|_| ErrorKind::OutOfMemory)?;
                    for g in data {
                        let mut entries = Vec::new();
                        entries.try_reserve_exact(g.accepted_transactions.len()).map_err(|_| ErrorKind::OutOfMemory)?;
                        entries.extend_from_slice(&g.accepted_transactions);
                        out.push(Group { block_hash: g.block_hash, accepted_transactions: entries });
                    }
                    Ok(Arc::new(out))
                })
            });
        }
        let data = self.acceptance_data_store.get(block).map_err(reader_store_io_error)?;
        let mut gd = self.ghostdag_store.get_data(block).map_err(reader_store_io_error)?;
        if self.palw_exec_v2_active_at(header.daa_score) {
            let body = self.accepted_body_for_read_v1(block)?;
            if kaspa_consensus_core::palw_exec_v2_anchor::palw_exec_v2_anchor_split(&body[0].payload)
                .map_err(|_| invalid("malformed retained EXEC anchor"))?
                .1
                .is_some()
            {
                let detached;
                let parent = if let Some(parent) = fold_parent {
                    if parent.last_point().map_or(self.genesis.hash, |p| p.block) != gd.selected_parent {
                        return Err(invalid("EXEC history parent differs from folded state"));
                    }
                    parent
                } else {
                    detached = self.palw_historical_state_checked_v1(gd.selected_parent)?;
                    detached.state()
                };
                let (augmented, closure) = self
                    .palw_exec_v2_augment(block, &header, Some(parent), gd)
                    .map_err(|_| invalid("retained EXEC anchor cannot be verified"))?;
                if closure.is_none() {
                    return Err(ErrorKind::WouldBlock.into());
                }
                gd = augmented;
            }
        }
        // Reproduce the normal blue/red merge without panicking on missing work
        // or treating a missing header as a block with zero parents.
        let sorted = |hash: &BlockHash| {
            self.ghostdag_store.get_blue_work(*hash).map(|work| SortableBlock::new(*hash, work)).map_err(reader_store_io_error)
        };
        let blues = gd.mergeset_blues.iter().skip(1).map(sorted).collect::<io::Result<Vec<_>>>()?;
        let reds = gd.mergeset_reds.iter().map(sorted).collect::<io::Result<Vec<_>>>()?;
        let mut ordered = blues.into_iter().merge_by(reds, |a, b| a <= b).map(|b| b.hash).collect::<Vec<_>>();
        if self.palw_lane_accept_parents_first_at(header.daa_score) {
            let mut parents = HashMap::new();
            for &hash in &ordered {
                let h = self.headers_store.get_header(hash).map_err(reader_store_io_error)?;
                check_history_header_v1(&h, hash)?;
                parents.insert(hash, h.direct_parents().to_vec());
            }
            ordered = kaspa_consensus_core::topological_order::stable_topological_order(ordered, |h| *h, |h| parents[h].clone());
        }
        validate_order(&data, std::iter::once(gd.selected_parent).chain(ordered))?;
        Ok(data)
    }

    pub(crate) fn visit_accepted_read_v1(
        &self,
        accepting: BlockHash,
        supplied: Option<&Group>,
        mut visit: impl FnMut(&Transaction) -> io::Result<()>,
    ) -> io::Result<()> {
        let data = self.accepted_data_for_read_v1(accepting)?;
        let groups = if let Some(group) = supplied {
            let actual = data.iter().find(|g| same_group(g, group)).ok_or_else(|| invalid("group is not the archived acceptance"))?;
            std::slice::from_ref(actual)
        } else {
            data.as_slice()
        };
        self.visit_accepted_groups_v1(groups, &mut visit)
    }

    pub(super) fn visit_accepted_groups_v1(
        &self, groups: &[Group], mut visit: impl FnMut(&Transaction) -> io::Result<()>,
    ) -> io::Result<()> {
        for group in groups {
            if group.accepted_transactions.is_empty() {
                continue;
            }
            let body = self.accepted_body_for_read_v1(group.block_hash)?;
            for row in &group.accepted_transactions {
                let tx = body
                    .get(row.index_within_block as usize)
                    .filter(|tx| tx.id() == row.transaction_id)
                    .ok_or_else(|| invalid("accepted transaction differs from its source position"))?;
                visit(tx)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::acceptance_data::AcceptedTxEntry;
    fn group(n: u64, index: u32) -> Group {
        Group {
            block_hash: BlockHash::from_u64_word(n),
            accepted_transactions: vec![AcceptedTxEntry {
                transaction_id: BlockHash::from_u64_word(n + 10),
                index_within_block: index,
            }],
        }
    }

    #[test]
    fn group_identity_includes_index_id_and_completeness() {
        let original = group(1, 0);
        let mut other = original.clone();
        assert!(same_group(&original, &other));
        other.accepted_transactions[0].index_within_block = 1;
        assert!(!same_group(&original, &other));
        other = original.clone();
        other.accepted_transactions[0].transaction_id = other.block_hash;
        assert!(!same_group(&original, &other));
        other.accepted_transactions.clear();
        assert!(!same_group(&original, &other));
    }
    #[test]
    fn canonical_order_includes_empty_groups_and_only_one_parent_coinbase() {
        let mut groups = vec![group(1, 0), group(2, 1), group(3, 2)];
        let order = groups.iter().map(|g| g.block_hash).collect_vec();
        groups[1].accepted_transactions.clear();
        assert!(validate_order(&groups, order.iter().copied()).is_ok());
        assert!(validate_order(&groups, order.iter().rev().copied()).is_err());
        assert!(validate_order(&groups[..2], order.iter().copied()).is_err());
        groups[2] = group(3, 0);
        assert!(validate_order(&groups, order.iter().copied()).is_err());
        groups[2] = group(3, 1);
        groups[2].accepted_transactions[0].transaction_id = groups[0].accepted_transactions[0].transaction_id;
        assert!(validate_order(&groups, order.into_iter()).is_err());
    }
}
