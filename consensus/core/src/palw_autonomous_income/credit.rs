//! Native payment attribution. All reads here belong inside the caller's
//! checked publication (selected tip, import epoch and generation).
use super::{ConsensusApi, Hash64, bad, io};
use crate::{blockstatus::BlockStatus, hashing::header::hash, palw_gc2::profile::HistoryLimits};
use io::ErrorKind;

/// Check the bounded acceptance record. For an exact location both the
/// position and id must be unique and identify the same transaction.
pub fn included_at(
    api: &(impl ConsensusApi + ?Sized),
    limits: HistoryLimits,
    block: Hash64,
    tx: Hash64,
    position: Option<(Hash64, u32)>,
) -> io::Result<bool> {
    let mut answer = None;
    api.palw_with_gc2_acceptance_v1(block, limits, &mut |groups| {
        if answer.is_some() || groups.len() > limits.max_merge_groups as usize {
            return Err(bad("payout acceptance group bound"));
        }
        let mut n = 0usize;
        let mut found = false;
        let coinbase_source = position.and_then(|(source, index)| (index == 0).then_some(source));
        for (group_index, group) in groups.iter().enumerate() {
            // GC2 executes the selected parent's coinbase first. No other
            // group may credit a coinbase, even if its id is different.
            if let Some(parent) = coinbase_source {
                if (group.block_hash == parent) != (group_index == 0)
                    || group_index == 0 && group.accepted_transactions.first().map(|item| item.index_within_block) != Some(0) {
                    return Err(bad("income coinbase is not first in the selected parent group"));
                }
            }
            n = n.checked_add(group.accepted_transactions.len()).ok_or(ErrorKind::InvalidData)?;
            if n > limits.max_accepted_transactions as usize {
                return Err(bad("payout acceptance transaction bound"));
            }
            let mut previous = None;
            for item in &group.accepted_transactions {
                if coinbase_source.is_some() && ((group_index != 0 && item.index_within_block == 0)
                    || previous.is_some_and(|prior| prior >= item.index_within_block)) {
                    return Err(bad("invalid order in coinbase acceptance"));
                }
                previous = Some(item.index_within_block);
                if let Some(expected) = position {
                    let located = (group.block_hash, item.index_within_block) == expected;
                    if located != (item.transaction_id == tx) {
                        return Err(bad("accepted transaction differs from exact source block or position"));
                    }
                }
                if item.transaction_id == tx && std::mem::replace(&mut found, true) {
                    return Err(bad("duplicate accepted payout transaction"));
                }
            }
        }
        answer = Some(found);
        Ok(())
    })?;
    answer.ok_or_else(|| ErrorKind::WouldBlock.into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaymentAcceptance {
    pub block: Hash64,
    pub utxo_daa: u64,
}

/// A payment carried in P is inserted into the UTXO set with the POV DAA
/// of the selected child A processing P's coinbase. The virtual POV can
/// change before A exists. Never journal it, even with zero maturity.
pub fn payment_acceptance(
    native: &(impl ConsensusApi + ?Sized),
    tip: Hash64,
    payment: Hash64,
    coinbase: Hash64,
    limits: HistoryLimits,
) -> io::Result<Option<PaymentAcceptance>> {
    if payment == tip || !native.palw_gc2_checked_ancestor_v1(payment, tip)? {
        return Ok(None);
    }
    let path = native.get_virtual_chain_from_block(payment, Some(1)).map_err(super::history_read)?;
    if path.removed.is_empty() && path.added.is_empty() {
        return Err(ErrorKind::WouldBlock.into());
    }
    let [child] = path.added.as_slice() else { return Ok(None) };
    let child = *child;
    if !path.removed.is_empty()
        || child == payment
        || native.get_selected_parent_hash(child).map_err(super::history_read)? != payment
        || !native.palw_gc2_checked_ancestor_v1(child, tip)?
    {
        return Ok(None);
    }
    let header = native.get_header(child).map_err(super::history_read)?;
    if header.hash != child || hash(&header) != child {
        return Err(bad("payment accepting header differs from selected child"));
    }
    // Resolving a GC2 security parent already checks StatusUTXOValid and
    // the sealed link via with_accepted_link_inner_v1. Only legacy parent
    // resolution needs a separate status lookup.
    if header.version != crate::header::GC2_HEADER_VERSION
        && native.get_block_status(child) != Some(BlockStatus::StatusUTXOValid) {
        return Ok(None);
    }
    if !included_at(native, limits, child, coinbase, Some((payment, 0)))? {
        return Ok(None);
    }
    Ok(Some(PaymentAcceptance { block: child, utxo_daa: header.daa_score }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ChainPath,
        acceptance_data::{AcceptanceData, AcceptedTxEntry, MergesetBlockAcceptanceData},
        config::genesis::GENESIS,
        errors::consensus::ConsensusResult,
        header::Header,
    };
    use std::sync::Arc;

    struct History {
        parent: Hash64,
        child: Header,
        groups: AcceptanceData,
        selected: bool,
        valid: bool,
    }

    impl ConsensusApi for History {
        fn get_virtual_chain_from_block(&self, low: Hash64, limit: Option<usize>) -> ConsensusResult<ChainPath> {
            assert_eq!(limit, Some(1));
            assert_eq!(low, self.parent);
            Ok(ChainPath { removed: vec![], added: vec![self.child.hash] })
        }
        fn get_selected_parent_hash(&self, child: Hash64) -> ConsensusResult<Hash64> {
            assert_eq!(child, self.child.hash);
            Ok(self.parent)
        }
        fn palw_gc2_checked_ancestor_v1(&self, low: Hash64, _: Hash64) -> io::Result<bool> {
            Ok(low == self.parent || (self.selected && low == self.child.hash))
        }
        fn get_header(&self, child: Hash64) -> ConsensusResult<Arc<Header>> {
            assert_eq!(child, self.child.hash);
            Ok(Arc::new(self.child.clone()))
        }
        fn get_block_status(&self, child: Hash64) -> Option<BlockStatus> {
            assert_eq!(child, self.child.hash);
            self.valid.then_some(BlockStatus::StatusUTXOValid)
        }
        fn palw_with_gc2_acceptance_v1(
            &self,
            child: Hash64,
            _: HistoryLimits,
            visit: &mut dyn FnMut(&AcceptanceData) -> io::Result<()>,
        ) -> io::Result<()> {
            assert_eq!(child, self.child.hash);
            visit(&self.groups)
        }
    }

    #[test]
    fn temporary_income_history_exhaustion_remains_retryable() {
        struct Busy;
        impl ConsensusApi for Busy {
            fn palw_gc2_checked_ancestor_v1(&self, _: Hash64, _: Hash64) -> io::Result<bool> {
                Err(io::ErrorKind::WouldBlock.into())
            }
        }
        let h=Hash64::from_u64_word;
        let limits=HistoryLimits { max_merge_groups: 2, max_accepted_transactions: 2, max_parent_reads: 2, max_parent_edges: 2 };
        assert_eq!(payment_acceptance(&Busy,h(3),h(1),h(2),limits).unwrap_err().kind(),io::ErrorKind::WouldBlock);
    }

    #[test]
    fn only_the_selected_child_can_supply_a_payment_height() {
        let h = Hash64::from_u64_word;
        let limits = HistoryLimits { max_merge_groups: 2, max_accepted_transactions: 2, max_parent_reads: 2, max_parent_edges: 2 };
        let mut history = History {
            parent: h(1),
            child: Header::from(&GENESIS),
            selected: true,
            valid: true,
            groups: vec![MergesetBlockAcceptanceData {
                block_hash: h(1),
                accepted_transactions: vec![AcceptedTxEntry { transaction_id: h(2), index_within_block: 0 }],
            }],
        };
        let read = |api: &History| payment_acceptance(api, h(3), h(1), h(2), limits);
        assert_eq!(payment_acceptance(&history, h(1), h(1), h(2), limits).unwrap(), None);
        for daa in [20, 36] {
            history.child.daa_score = daa;
            history.child.finalize();
            assert_eq!(read(&history).unwrap(), Some(PaymentAcceptance { block: history.child.hash, utxo_daa: daa }));
        }
        history.selected = false;
        assert_eq!(read(&history).unwrap(), None);
        history.selected = true;
        history.valid = false;
        assert_eq!(read(&history).unwrap(), None);
        history.valid = true;
        history.child.daa_score += 1;
        assert!(read(&history).is_err());
        history.child.finalize();
        history.groups[0].accepted_transactions[0].index_within_block = 1;
        assert!(read(&history).is_err());
        history.groups[0].accepted_transactions[0].index_within_block = 0;
        history.groups.push(history.groups[0].clone());
        assert!(read(&history).is_err());
        history.groups[1] = MergesetBlockAcceptanceData {
            block_hash: h(9), accepted_transactions: vec![AcceptedTxEntry { transaction_id: h(10), index_within_block: 0 }],
        };
        assert!(read(&history).is_err());
        history.groups[1].accepted_transactions.clear();
        assert!(read(&history).unwrap().is_some());
        history.groups.swap(0, 1);
        assert!(read(&history).is_err());
        history.groups.clear();
        assert_eq!(read(&history).unwrap(), None);
    }
}
