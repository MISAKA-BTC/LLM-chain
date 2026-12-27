//! Joint Ready is a selected-chain receipt, but ordinary fees can also
//! arrive from a side block. Check both before spending another input.
use kaspa_consensus_core::{Hash64, api::ConsensusApi, palw_tb1::vss_public::joint_fee::history_unpaid};
use std::io;

/// Check the exact selected post-state before either fee lane reserves an input.
/// CandidateGuard spans this read and the signing journal, including same-tip merges.
pub(super) fn calendar_refusal(
    native: &dyn ConsensusApi,
    params: &kaspa_consensus_core::config::params::Params,
    tip: Hash64,
    parent_blue: u64,
    assignment: Hash64,
    (blue, daa): (u64, u64),
) -> io::Result<Option<io::Error>> {
    use kaspa_consensus_core::palw_tb1::{common_role::handover::generation::receipt, vss_public::successor_ready::CommonVssEpoch};
    if params.palw_tb1_generation.is_none_or(|rules| !rules.receipt_calendar) {
        return Ok(None);
    }
    let mut result = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if result.is_some() || state.last_point().is_none_or(|p| p.block != tip || p.blue_score != parent_blue) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        // A configured fence alone cannot change the initial or an earlier contract.
        if !receipt::active(params, state, assignment)? {
            result = Some(None);
            return Ok(());
        }
        let epoch = CommonVssEpoch::from_state(state)?.filter(|e| e.assignment == assignment).ok_or(io::ErrorKind::WouldBlock)?;
        if state.tb1_common_joint_ready(assignment)?.is_some() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        result = Some(receipt::check_fresh_paid(params, state, &epoch, blue, daa).err());
        Ok(())
    })?;
    result.ok_or_else(|| io::ErrorKind::WouldBlock.into())
}

pub(super) fn edge_unpaid(native: &dyn ConsensusApi, tip: Hash64, commitment: Hash64, ready: u64) -> io::Result<bool> {
    let stable = || {
        let parents = native.get_virtual_parents();
        parents.len() == 1 && parents.contains(&tip)
    };
    // A second virtual parent may still contribute an unrecorded payment.
    if !stable() {
        return Ok(false);
    }
    let clear = kaspa_consensus_core::palw_tb1::vss_public::joint_fee::edge_unpaid(
        tip,
        commitment,
        ready,
        |id| native.get_header_blue_score(id).map_err(io::Error::other),
        |id| native.get_selected_parent_hash(id).map_err(io::Error::other),
        |id| native.get_block_acceptance_data(id).map_err(io::Error::other),
        |id| native.get_block_body(id).map_err(io::Error::other),
    )?;
    Ok(clear && stable())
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
    let clear = history_unpaid(
        tip,
        assignment,
        ready,
        |id| native.get_header_blue_score(id).map_err(io::Error::other),
        |id| native.get_selected_parent_hash(id).map_err(io::Error::other),
        |id| native.get_block_acceptance_data(id).map_err(io::Error::other),
        |id| native.get_block_body(id).map_err(io::Error::other),
    )?;
    Ok(clear && stable())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        BlockHashSet,
        acceptance_data::{AcceptanceData, AcceptedTxEntry, MergesetBlockAcceptanceData},
        block::BlockTransactionsV3,
        errors::consensus::ConsensusResult,
        palw_tb1::vss_public::successor_ready::COMMON_JOINT_TAG,
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::Transaction,
    };
    use std::sync::Arc;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    #[test]
    fn joint_fee_calendar_requires_the_selected_post_state_only_on_configured_networks() {
        use kaspa_consensus_core::{
            config::params::DEVNET_PARAMS, palw_state_v2::PalwChainStateV2, palw_tb1::common_role::handover::generation::Rules,
        };
        struct MissingState(bool);
        impl ConsensusApi for MissingState {
            fn palw_tb1_read_schedule_state(
                &self,
                tip: Hash64,
                block: Hash64,
                read: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
            ) -> io::Result<()> {
                assert_eq!((tip, block), (h(630), h(630)));
                if self.0 {
                    read(&PalwChainStateV2::genesis())?;
                }
                Ok(())
            }
        }
        let mut params = DEVNET_PARAMS;
        let mut rules = Rules {
            prior_params: Default::default(),
            prior_schedule: Default::default(),
            genesis: params.genesis.hash,
            activation_daa: 1,
            blue_after_result: [[0; 6]; 3],
            daa_after_start: [[0; 2]; 3],
            max_shift: 0,
            candidate_intent: false,
            bounded_role_controls: false,
            protected_key_intake: false,
            shared_job_capacity: false,
            edge_commitments: None,
            follow_plan: None,
            receipt_calendar: false,
            restart: None,
        };
        params.palw_tb1_generation = Some(rules);
        assert!(calendar_refusal(&MissingState(true), &params, h(630), 630, h(9), (631, 310)).unwrap().is_none());
        rules.receipt_calendar = true;
        params.palw_tb1_generation = Some(rules);
        for stale in [false, true] {
            let refusal = calendar_refusal(&MissingState(stale), &params, h(630), 630, h(9), (631, 310)).unwrap_err();
            assert_eq!(refusal.kind(), io::ErrorKind::WouldBlock);
        }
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
        fn get_block_body(&self, id: Hash64) -> ConsensusResult<BlockTransactionsV3> {
            Ok(if self.at_tip || id == h(627) { vec![self.tx()] } else { vec![] }.into())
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
