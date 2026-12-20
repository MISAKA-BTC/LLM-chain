//! Joint Ready is a selected-chain receipt, but ordinary fees can also
//! arrive from a side block. Check both before spending another input.
use kaspa_consensus_core::{
    Hash64, api::ConsensusApi, palw_tb1::vss_public::successor_ready::COMMON_JOINT_TAG, subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use std::io;

fn matches(tx: &Transaction, assignment: Hash64) -> bool {
    tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.strip_prefix(COMMON_JOINT_TAG) == Some(assignment.as_byte_slice())
}

pub(super) fn unpaid(native: &dyn ConsensusApi, tip: Hash64, assignment: Hash64, ready: u64) -> io::Result<bool> {
    let stable = || {
        let parents = native.get_virtual_parents();
        parents.len() == 1 && parents.contains(&tip)
    };
    // A second virtual parent may still contribute an unrecorded payment.
    if !stable() {
        return Ok(false);
    }
    let mut cursor = tip;
    let mut blue = native.get_header_blue_score(cursor).map_err(io::Error::other)?;
    // The tip itself is not in its own acceptance data.
    if blue > ready && native.get_block_transactions(tip, None).map_err(io::Error::other)?.iter().any(|t| matches(t, assignment)) {
        return Ok(false);
    }
    // Walk only the open joint interval, already checked against the signed
    // freeze Blue and release DAA by authorized_packet. Never infer a receipt.
    while blue > ready {
        let data = native.get_block_acceptance_data(cursor).map_err(io::Error::other)?;
        for block in data.iter().filter(|b| !b.accepted_transactions.is_empty()) {
            let body = native.get_block_transactions(block.block_hash, None).map_err(io::Error::other)?;
            for entry in &block.accepted_transactions {
                let tx = body
                    .get(entry.index_within_block as usize)
                    .filter(|tx| tx.id() == entry.transaction_id)
                    .ok_or_else(|| io::Error::other("inconsistent joint fee acceptance history"))?;
                if matches(tx, assignment) {
                    return Ok(false);
                }
            }
        }
        cursor = native.get_selected_parent_hash(cursor).map_err(io::Error::other)?;
        let prior = native.get_header_blue_score(cursor).map_err(io::Error::other)?;
        if prior >= blue {
            return Err(io::Error::other("inconsistent joint fee ancestry"));
        }
        blue = prior;
    }
    Ok(blue == ready && stable())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        BlockHashSet,
        acceptance_data::{AcceptanceData, AcceptedTxEntry, MergesetBlockAcceptanceData},
        errors::consensus::ConsensusResult,
    };
    use std::sync::Arc;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    struct History {
        fork: bool,
        indexed: bool,
        at_tip: bool,
        corrupt: bool,
    }
    impl History {
        fn tx(&self) -> Transaction {
            let payload = [COMMON_JOINT_TAG.as_slice(), h(9).as_byte_slice()].concat();
            Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
        }
    }
    impl ConsensusApi for History {
        fn get_virtual_parents(&self) -> BlockHashSet {
            let mut parents = BlockHashSet::default();
            parents.insert(h(630));
            if self.fork {
                parents.insert(h(627));
            }
            parents
        }
        fn get_header_blue_score(&self, id: Hash64) -> ConsensusResult<u64> {
            Ok(if id == h(630) { 630 } else { 626 })
        }
        fn get_selected_parent_hash(&self, _: Hash64) -> ConsensusResult<Hash64> {
            Ok(h(626))
        }
        fn get_block_transactions(&self, id: Hash64, _: Option<Vec<u32>>) -> ConsensusResult<Vec<Transaction>> {
            Ok(if self.at_tip || id == h(627) { vec![self.tx()] } else { vec![] })
        }
        fn get_block_acceptance_data(&self, _: Hash64) -> ConsensusResult<Arc<AcceptanceData>> {
            let mut rows = vec![];
            if self.indexed {
                rows.push(MergesetBlockAcceptanceData {
                    block_hash: h(627),
                    accepted_transactions: vec![AcceptedTxEntry {
                        transaction_id: self.tx().id(),
                        index_within_block: u32::from(self.corrupt),
                    }],
                });
            }
            Ok(Arc::new(rows))
        }
    }
    #[test]
    fn removed_joint_stays_blocked_on_virtual_then_accepted_side_payment() {
        let mut history = History { fork: true, indexed: false, at_tip: false, corrupt: false };
        assert!(!unpaid(&history, h(630), h(9), 626).unwrap());
        history.fork = false;
        history.indexed = true;
        assert!(!unpaid(&history, h(630), h(9), 626).unwrap());
        assert!(unpaid(&history, h(630), h(8), 626).unwrap());
        history.corrupt = true;
        assert!(unpaid(&history, h(630), h(9), 626).is_err());
    }
    #[test]
    fn tip_body_and_skipped_cut_cannot_be_mistaken_for_unpaid_history() {
        let mut history = History { fork: false, indexed: false, at_tip: true, corrupt: false };
        assert!(!unpaid(&history, h(630), h(9), 626).unwrap());
        history.at_tip = false;
        assert!(!unpaid(&history, h(630), h(9), 627).unwrap());
        assert!(unpaid(&history, h(630), h(9), 626).unwrap());
    }
}
