//! Non-dispatching T12 review of one candidate at its selected parent.
//! No tip, mempool, wallet, wall clock or mutable RPC-derived UTXO source.
//! The caller must supply the same DAG parent, pre-spend UTXO view and
//! subsidy as the native block processor. This is not an admission token.
use super::super::{Cost, proposal};
use super::*;
use crate::{
    api::ConsensusApi,
    block::Block,
    palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2,
    palw_tb1::{
        rebootstrap::RecoveryPurpose,
        stage_capacity::{Resources, SelectedPositionBounds, SelectedRangeReader},
    },
    utxo::utxo_view::UtxoView,
};

fn carrier(block: &Block) -> io::Result<&Transaction> {
    let Some((coinbase, rest)) = block.transactions.split_first() else { return Err(invalid()) };
    if !coinbase.is_coinbase() || !coinbase.id_is_current() || rest.iter().any(|tx| tx.is_coinbase() || !tx.id_is_current()) {
        return Err(invalid());
    }
    let mut controls = rest.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE);
    let tx = controls.next().ok_or_else(invalid)?;
    if controls.next().is_some()
        || !(tx.payload.starts_with(PART) && tx.payload.len() == PART.len() + PACKET
            || tx.payload.starts_with(CLOSE) && tx.payload.len() == CLOSE.len() + DRAFT + 320)
    {
        return Err(invalid());
    }
    Ok(tx)
}

// The prior generation retains the entire booked envelope even when its
// holders did not publish. Do not loan back missing or disputed history.
fn available(params: &Params, state: &PalwChainStateV2, at: &PalwBlockContextV2) -> io::Result<Resources> {
    let mut room = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?.partition;
    if let Some(policy) = params.palw_winner_schedule_policy() {
        room = room.subtract(policy.schedule_partition).ok_or_else(invalid)?;
    }
    if let Some(shared) = params.palw_shared_winner_mass_at(at.daa_score) {
        if room.0[..2] != shared {
            return Err(invalid());
        }
        let cap = params.palw_winner_service_capacity_at(at.daa_score).ok_or_else(invalid)?;
        let remaining = state.tb1_unlent_mass(at.daa_score, cap, shared).map_err(io::Error::other)?;
        room.0[..2].copy_from_slice(&remaining);
    }
    let used = SelectedRangeReader::new(state)?.upper_at(SelectedPositionBounds {
        blue_min: at.blue_score,
        blue_max: at.blue_score,
        daa_min: at.daa_score,
        daa_max: at.daa_score,
    })?;
    room.subtract(Resources(used)).ok_or_else(invalid)
}

fn fits(room: Resources, cost: Cost) -> io::Result<()> {
    // Only physical carriage. Verifier, I/O and persistent stock require
    // their own adopted charges before any public enablement.
    if cost.compute > room.0[0] || cost.transient > room.0[1] || cost.payload > room.0[4] {
        return Err(invalid());
    }
    Ok(())
}

impl ReviewContract {
    pub fn review_block(
        &self,
        history: &dyn ConsensusApi,
        params: &Params,
        state: &PalwChainStateV2,
        selected_parent: Hash64,
        at: &PalwBlockContextV2,
        block: &Block,
        extras: &PalwTransitionExtrasV1,
        inputs: &impl UtxoView,
    ) -> io::Result<EnrollmentReview> {
        let parent = state.last_point().ok_or_else(invalid)?;
        let header = &block.header;
        if parent.block != selected_parent
            || !header.direct_parents().contains(&selected_parent)
            || header.blue_score != at.blue_score
            || header.daa_score != at.daa_score
            || header.palw_state_root != palw_committed_state_root_v2(state, params)
        {
            return Err(invalid());
        }
        crate::palw_tb1::verify_accepted_body(block, at.block).map_err(|e| match e {
            crate::palw_native_resource_v1::NativeDecodeErrorV1::Decode(()) => invalid(),
            crate::palw_native_resource_v1::NativeDecodeErrorV1::Resource(r) => io::Error::other(r.to_string()),
        })?;
        let tx = carrier(block)?;
        let source = Payment::from_tx(tx)?.input;
        // Reuse one bounded index for all candidate bonds. Never look up
        // each of the possible 3,246 candidates by rescanning the block.
        let count = block.transactions.iter().try_fold(0usize, |n, t| n.checked_add(t.inputs.len())).ok_or_else(invalid)?;
        let bytes = count.checked_mul(size_of::<TransactionOutpoint>()).ok_or_else(invalid)?;
        let _lease =
            crate::palw_native_resource_v1::reserve_native_requests_v1(bytes as u64).map_err(|r| io::Error::other(r.to_string()))?;
        let mut spent = Vec::new();
        spent.try_reserve_exact(count).map_err(io::Error::other)?;
        spent.extend(block.transactions.iter().flat_map(|t| t.inputs.iter()).map(|i| i.previous_outpoint));
        let order = |p: &TransactionOutpoint| (p.transaction_id, p.index);
        spent.sort_unstable_by_key(order);
        if spent.windows(2).any(|w| w[0] == w[1])
            || block.transactions.iter().any(|t| t.id() == source.transaction_id)
            || state.bond(&crate::palw_state_v2::PalwBondKeyV2(source)).is_some()
            || state.tb1_edge_locked_fee_outpoints()?.contains(&source)
            || state.fast_job_locked_fee_outpoints()?.contains(&source)
            || state.minimal_review_fee_locked_outpoints()?.contains(&source)
            || state.gc2_native_locked_fee_outpoints()?.contains(&source)
            || !history.palw_tb1_batch_parent_stable(selected_parent, selected_parent, proposal::anchor(), RecoveryPurpose::Role)?
        {
            return Err(invalid());
        }
        let entry = inputs.get(&source).ok_or_else(invalid)?;
        let cost = wire::measure(params, parent, tx, entry)?;
        fits(available(params, state, at)?, cost)?;
        let set = Enrollment::restore(state, Parts::open(params, state, self.rule, &self.draft, at)?)?;
        set.trial(params, state, at, extras, self.rule, tx, |out| {
            if spent.binary_search_by_key(&order(out), order).is_ok() { None } else { inputs.get(out).map(|u| u.amount) }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carrier_never_borrows_a_missing_compute_transient_or_payload_unit() {
        let cost = Cost { compute: 52165, transient: 165820, payload: 33964, storage: 0, fee: 652062 };
        let room = Resources([cost.compute, cost.transient, 0, 0, cost.payload, 0]);
        fits(room, cost).unwrap();
        for index in [0, 1, 4] {
            let mut busy = room;
            busy.0[index] -= 1;
            assert!(fits(busy, cost).is_err());
        }
    }
}
