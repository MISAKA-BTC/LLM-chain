//! Resolve the current ordinary committee only through a bounded, selected
//! succession of the reviewed authority. The one-shot first EXEC reservation
//! never substitutes for an ordinary model allocation here.
use super::{CliError, Hash64, PalwChainStateV2, error};
use kaspa_consensus_core::{
    palw_bond_budget_v1::{PalwBondBudgetMirrorV1, PalwBondBudgetStateV1},
    palw_tb1::vss_public::successor_ready::CommonVssEpoch,
};
use std::collections::HashSet;

pub(super) fn validate(start: Hash64, accepted: Hash64, limit: u8) -> Result<(), CliError> {
    if start == Hash64::default() || accepted == Hash64::default() || !(1..=64).contains(&limit) {
        return Err(error("expected a predecessor, model approval and 1 to 64 selected handovers"));
    }
    Ok(())
}

// A missing edge on this branch suspends the job. Never look for a replacement
// authority by assignment, skip an edge, or accept a different terminal key.
fn walk(
    start: Hash64, limit: u8, target: (Hash64, Hash64),
    mut edge: impl FnMut(Hash64) -> Result<Option<[Hash64; 3]>, CliError>,
    mut owner: impl FnMut(Hash64) -> Result<Option<Hash64>, CliError>,
) -> Result<bool, CliError> {
    let mut parent = start;
    let mut authorities = HashSet::from([parent]);
    let mut assignments = HashSet::new();
    for _ in 0..limit {
        let Some([id, authority, inclusion]) = edge(parent)? else { return Ok(false) };
        if [id, authority, inclusion].contains(&Hash64::default())
            || !authorities.insert(authority) || !assignments.insert(id) || owner(id)? != Some(authority)
        {
            return Err(error("invalid selected handover or assignment authority"));
        }
        if id == target.0 || authority == target.1 {
            return Ok((id, authority) == target);
        }
        parent = authority;
    }
    Ok(false)
}

pub(super) fn retained(
    state: &PalwChainStateV2, start: Hash64, limit: u8, target: (Hash64, Hash64),
) -> Result<bool, CliError> {
    walk(start, limit, target,
         |parent| state.tb1_cohort_successor(parent).map_err(error),
         |id| state.tb1_cohort_authority(id).map_err(error))
}

// RFC-0012 §3.1. An initialized, empty snapshot has no per-model cap.
// An absent snapshot cannot authorize a new binding. The one-shot EXEC
// reservation is never counted as ordinary capacity.
fn model_room(budget: &PalwBondBudgetStateV1, model: &Hash64, reward: u64) -> bool {
    let Some(epoch) = budget.header.allocation else { return false };
    if reward == 0 || budget.has_unattributed_income_v1() { return false; }
    if budget.allocation_bootstrapping_v1() { return true; }
    let Some(row) = budget.models.get(model) else { return false };
    row.epoch == epoch.index && !PalwBondBudgetStateV1::is_allocation_aux_row_v1(row)
        && row.capital > 0 && row.weight != 0u64 && budget.model_available(model) >= reward
}

pub(in crate::paid_submission) fn ordinary_room(
    budget: &PalwBondBudgetStateV1, policy: &PalwBondBudgetMirrorV1, model: &Hash64, daa: u64, reward: u64,
) -> bool {
    let Some(allocation) = policy.allocation_at(daa) else { return false };
    policy.active_at(daa) && budget.header.policy_digest == policy.policy.digest()
        && budget.header.allocation.is_some_and(|e| Some(e.index) == policy.allocation_epoch_at(daa))
        && model_room(budget, model, reward)
        && (budget.allocation_bootstrapping_v1()
            || budget.model_block_room_v1(allocation, model, daa).is_some_and(|room| room > 0))
}

pub(super) fn current(
    state: &PalwChainStateV2, params: &super::Params, start: Hash64, accepted: Hash64, limit: u8,
) -> Result<Option<(Hash64, Hash64)>, CliError> {
    validate(start, accepted, limit)?;
    let model = if let Some(initial) = params.isolated_model_by_reference(accepted) {
        let Some(point) = state.last_point() else { return Ok(None) };
        if state.paid_model_input_at(params, initial.model, point.daa_score).map_err(error)?
            != Some((accepted, initial.descriptor))
        {
            return Ok(None);
        }
        initial.model
    } else {
        let Some(decision) = state.common_admission_decision(accepted) else { return Ok(None) };
        if !decision.yes || params.isolated_genesis_model(decision.proposal.model).is_some() { return Ok(None); }
        decision.proposal.model
    };
    let Some(budget) = state.bond_budget() else { return Ok(None) };
    if !model_room(budget, &model, 1) { return Ok(None); }
    let Some(cohort) = CommonVssEpoch::from_state(state).map_err(error)? else { return Ok(None) };
    let Some(authority) = cohort.authority_id else { return Ok(None) };
    let target = (cohort.assignment, authority);
    if authority == start || !retained(state, start, limit, target)? { return Ok(None); }
    let Some(ready) = state.tb1_common_joint_ready(cohort.assignment).map_err(error)? else { return Ok(None) };
    if !ready.matches_common(&cohort) || state.tb1_common_preparation_assignment(ready.block) != Some(cohort.assignment) {
        return Err(error("selected paid cohort differs from Joint Ready"));
    }
    let point = state.last_point().ok_or_else(|| error("missing selected allocation point"))?;
    let pair = state.tb1_prepared_mining_pair(ready.block, point.block).map_err(error)?
        .ok_or_else(|| error("missing qualified pair at the selected allocation point"))?;
    if !misaka_cli::paid_registration::edge::registration_open(
        state, ready.block, &pair, point.blue_score, point.daa_score,
    ).map_err(error)? {
        return Ok(None);
    }
    Ok(Some(target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Hash64 as H;

    #[test]
    fn only_an_initialized_current_zero_sum_snapshot_waives_the_model_cap() {
        use kaspa_consensus_core::palw_bond_budget_v1::{
            PalwAllocationEpochV1, PalwAllocationWeightV1 as Weight, PalwBondBudgetPolicyV1,
            PalwModelAllocationPolicyV1, PalwModelBudgetRowV1,
        };
        let h = H::from_u64_word;
        let allocation = PalwModelAllocationPolicyV1::equal_weight_v4();
        let boundary = 12 + allocation.epoch_daa;
        let mut policy = PalwBondBudgetMirrorV1 {
            from_daa: 0, policy: PalwBondBudgetPolicyV1::unapproved_probe_v1(), allocation: Some((12, allocation)),
        };
        let mut book = PalwBondBudgetStateV1::new(0, &policy.policy);
        assert!(!ordinary_room(&book, &policy, &h(2), 12, 10));
        book.header.allocation = Some(PalwAllocationEpochV1 {
            index: 0, start_daa: 12, sum_a: Weight::ZERO, accrued_sompi: 1000,
        });
        assert!(!ordinary_room(&book, &policy, &h(2), 11, 10));
        assert!(!ordinary_room(&book, &policy, &h(2), 12, 0));
        assert!(ordinary_room(&book, &policy, &h(2), 12, 10));
        assert!(ordinary_room(&book, &policy, &h(2), boundary - 1, 10));
        assert!(!ordinary_room(&book, &policy, &h(2), boundary, 10));
        policy.from_daa = 13;
        assert!(!ordinary_room(&book, &policy, &h(2), 12, 10));
        policy.from_daa = 0;
        let digest = book.header.policy_digest;
        book.header.policy_digest = h(99);
        assert!(!ordinary_room(&book, &policy, &h(2), 12, 10));
        book.header.policy_digest = digest;
        let one = Weight::from_u64(1);
        book.header.allocation.as_mut().unwrap().sum_a = one;
        book.models.insert(h(3), PalwModelBudgetRowV1 { epoch: 0, capital: 1, weight: one, reserved_sompi: 990 });
        assert!(!ordinary_room(&book, &policy, &h(2), 12, 10));
        assert!(model_room(&book, &h(3), 10));
        assert!(!model_room(&book, &h(3), 11));
        book.models.get_mut(&h(3)).unwrap().epoch = 1;
        assert!(!model_room(&book, &h(3), 1));
    }

    #[test]
    fn audit_every_intervening_selected_edge_and_enforce_the_grant() {
        let h = H::from_u64_word;
        let chain = |limit, target, missing, wrong| walk(h(1), limit, target, |p| {
            Ok((1..=6).find(|i| h(*i)==p && *i!=missing).map(|i| [h(10+i),h(i+1),h(100+i)]))
        }, |id| Ok((1..=6).find(|i| h(10+*i)==id && *i!=wrong).map(|i| h(i+1))));
        let target = (h(14),h(5));
        assert!(chain(4,target,0,0).unwrap());
        assert!(chain(6,target,0,0).unwrap());
        assert!(!chain(3,target,0,0).unwrap());
        assert!(!chain(6,(h(14),h(7)),0,0).unwrap());
        for i in 1..=4 {
            assert!(!chain(6,target,i,0).unwrap());
            assert!(chain(6,target,0,i).is_err());
        }
        assert!(walk(h(1),6,target, |_| Ok(Some([h(11),h(1),h(100)])), |_| Ok(Some(h(1)))).is_err());
    }
}
