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
        if answer.is_some() {
            return Err(bad("repeated payout acceptance data"));
        }
        answer = Some(included_in(groups, limits, tx, position)?);
        Ok(())
    })?;
    answer.ok_or_else(|| ErrorKind::WouldBlock.into())
}

/// Reuse the same exact position check when the caller already holds
/// the authenticated groups, including during cold and staged restore.
pub fn included_in(
    groups: &crate::acceptance_data::AcceptanceData,
    limits: HistoryLimits,
    tx: Hash64,
    position: Option<(Hash64, u32)>,
) -> io::Result<bool> {
    if groups.len() > limits.max_merge_groups as usize {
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
    Ok(found)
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
    // Resolve the immediate accepting child on this publication's branch.
    // Keep unavailable history distinct from a proven lack of a child.
    let Some(child) = native.palw_service_payment_child_v1(payment, tip)? else { return Ok(None) };
    if child == payment || !native.palw_gc2_checked_ancestor_v1(child, tip)? {
        return Ok(None);
    }
    let header = native.get_header(child).map_err(super::history_read)?;
    if header.hash != child || hash(&header) != child {
        return Err(bad("payment accepting header differs from selected child"));
    }
    // The selected-child query checks the GC2 accepted link and
    // StatusUTXOValid. Retain the separate status check for legacy headers.
    if header.version != crate::header::GC2_HEADER_VERSION
        && native.get_block_status_checked_v1(child).map_err(super::history_read)? != Some(BlockStatus::StatusUTXOValid) {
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
        status_error: Option<crate::errors::consensus::HistoryReadV1>,
    }

    impl ConsensusApi for History {
        fn palw_service_payment_child_v1(&self, parent: Hash64, tip: Hash64) -> io::Result<Option<Hash64>> {
            assert_eq!(parent, self.parent);
            assert!(tip == Hash64::from_u64_word(3) || tip == self.child.hash);
            Ok(Some(self.child.hash))
        }
        fn palw_gc2_checked_ancestor_v1(&self, low: Hash64, _: Hash64) -> io::Result<bool> {
            Ok(low == self.parent || (self.selected && low == self.child.hash))
        }
        fn get_header(&self, child: Hash64) -> ConsensusResult<Arc<Header>> {
            assert_eq!(child, self.child.hash);
            Ok(Arc::new(self.child.clone()))
        }
        fn get_block_status_checked_v1(&self, child: Hash64) -> ConsensusResult<Option<BlockStatus>> {
            if let Some(category) = self.status_error {
                return Err(crate::errors::consensus::ConsensusError::History(category, "status".into()));
            }
            Ok(self.get_block_status(child))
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
    fn selected_child_lookup_keeps_absence_retry_and_corruption_distinct() {
        struct Lookup(Result<Option<Hash64>, ErrorKind>);
        impl ConsensusApi for Lookup {
            fn palw_gc2_checked_ancestor_v1(&self, low: Hash64, high: Hash64) -> io::Result<bool> {
                assert_eq!(high, Hash64::from_u64_word(3));
                Ok(low == Hash64::from_u64_word(1))
            }
            fn palw_service_payment_child_v1(&self, parent: Hash64, tip: Hash64) -> io::Result<Option<Hash64>> {
                assert_eq!(parent, Hash64::from_u64_word(1));
                assert_eq!(tip, Hash64::from_u64_word(3));
                self.0.map_err(io::Error::from)
            }
        }
        let h = Hash64::from_u64_word;
        let limits = HistoryLimits { max_merge_groups: 2, max_accepted_transactions: 2, max_parent_reads: 2, max_parent_edges: 2 };
        let read = |result| payment_acceptance(&Lookup(result), h(3), h(1), h(2), limits);
        // No successor, self link, and a child outside the selected history
        // must all stop before the header or acceptance table is accessed.
        for child in [None, Some(h(1)), Some(h(4))] {
            assert_eq!(read(Ok(child)).unwrap(), None);
        }
        for kind in [ErrorKind::WouldBlock, ErrorKind::InvalidData, ErrorKind::Other] {
            assert_eq!(read(Err(kind)).unwrap_err().kind(), kind);
        }
        assert_eq!(payment_acceptance(&Lookup(Err(ErrorKind::InvalidData)), h(3), h(4), h(2), limits).unwrap(), None);
    }

    #[test]
    fn payment_status_refusal_and_corruption_never_signal_absent_income() {
        use crate::errors::consensus::HistoryReadV1;
        let h = Hash64::from_u64_word;
        let limits = HistoryLimits { max_merge_groups: 2, max_accepted_transactions: 2, max_parent_reads: 2, max_parent_edges: 2 };
        for (category, kind) in [(HistoryReadV1::Storage, ErrorKind::WouldBlock),
            (HistoryReadV1::Source, ErrorKind::WouldBlock), (HistoryReadV1::InvalidData, ErrorKind::InvalidData)] {
            let mut api = History { parent: h(1), child: Header::from(&GENESIS), selected: true,
                valid: false, status_error: Some(category), groups: vec![] };
            api.child.finalize();
            assert_eq!(payment_acceptance(&api, h(3), h(1), h(2), limits).unwrap_err().kind(), kind);
        }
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
            status_error: None,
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
            let expected = Some(PaymentAcceptance { block: history.child.hash, utxo_daa: daa });
            assert_eq!(read(&history).unwrap(), expected);
            assert_eq!(payment_acceptance(&history, history.child.hash, h(1), h(2), limits).unwrap(), expected);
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
        history.groups[0].accepted_transactions[0].transaction_id = h(8);
        assert_eq!(read(&history).unwrap_err().kind(), ErrorKind::InvalidData);
        history.groups[0].accepted_transactions[0].transaction_id = h(2);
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
