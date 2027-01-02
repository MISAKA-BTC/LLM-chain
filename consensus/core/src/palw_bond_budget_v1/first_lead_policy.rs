//! Genesis allocation profile and versioned Testnet12 migration. No existing allocation epoch can
//! acquire this schedule from an RPC quote, a roster or an operator switch.
use super::*;
use crate::palw_state_v2::{PalwChainStateV2, PalwStateParamsV2};

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Policy {
    pub activation: u64,
    pub epoch_daa: u64,
    pub epoch_reward_limit: u64,
    pub dedicated_leads: u64,
    pub dedicated_reward: u64,
    pub lead_reward: u64,
    pub lifetime_daa: u64,
    pub budget_digest: Hash64,
}

impl Policy {
    const TAG: &'static [u8; 8] = b"FIRSTL01";
    const SIZE: usize = 7 * 8 + 64;

    pub fn genesis_trailer(&self) -> std::io::Result<Vec<u8>> {
        let mut bytes = borsh::to_vec(self)?;
        bytes.extend_from_slice(Self::TAG);
        Ok(bytes)
    }

    pub(crate) fn read(prefix: &[u8]) -> Option<Self> {
        let body = prefix.strip_suffix(Self::TAG)?;
        Self::try_from_slice(body.get(body.len().checked_sub(Self::SIZE)?..)?).ok()
    }

    pub(crate) fn validate(&self, mirror: &PalwBondBudgetMirrorV1) -> Result<(), &'static str> {
        let (start, allocation) = mirror.allocation.as_ref().ok_or("missing first Lead allocation")?;
        if *start != self.activation
            || self.activation < mirror.from_daa
            || self.budget_digest != mirror.policy.digest()
            || allocation.epoch_daa != self.epoch_daa
            || !allocation.reserves_blocks()
            || self.lifetime_daa == 0
            || self.lifetime_daa > self.epoch_daa
            || self.dedicated_leads == 0
            || self.dedicated_leads >= self.epoch_daa
            || self.lead_reward == 0
            || self.lead_reward > self.dedicated_reward
            || self.dedicated_reward >= self.epoch_reward_limit
            || self.epoch_reward_limit > crate::constants::MAX_SOMPI
            || self.epoch_daa.checked_mul(PALW_BUDGET_BLOCK_UNIT_V1).is_none()
            || self.activation.checked_add(self.epoch_daa).is_none()
        {
            return Err("invalid first Lead card or allocation boundary");
        }
        Ok(())
    }

    pub(super) fn plan(&self, model: Hash64, position: u64, epoch: u64) -> Result<Plan, &'static str> {
        let start =
            epoch.checked_mul(self.epoch_daa).and_then(|n| self.activation.checked_add(n)).ok_or("first Lead epoch overflow")?;
        Ok(Plan {
            model,
            market_position: position,
            first_id: keyed64(
                b"misaka-palw/bond-budget/first-lead-activation/v1",
                &[&enc(self), model.as_byte_slice(), &position.to_le_bytes(), &start.to_le_bytes()],
            ),
            owner_epoch: epoch,
            expires_exclusive: start.checked_add(self.lifetime_daa).ok_or("first Lead deadline overflow")?,
            reward_sompi: self.lead_reward,
        })
    }

    pub(super) fn derive(
        &self,
        mirror: &PalwBondBudgetMirrorV1,
        budget: &PalwBondBudgetStateV1,
        now: u64,
        mut opening: impl FnMut(Hash64) -> Option<u64>,
    ) -> Result<Rule, &'static str> {
        self.derive_scoped(mirror, budget, now, false, &mut opening)
    }

    fn derive_scoped(
        &self,
        mirror: &PalwBondBudgetMirrorV1,
        budget: &PalwBondBudgetStateV1,
        now: u64,
        skip_legacy: bool,
        mut opening: impl FnMut(Hash64) -> Option<u64>,
    ) -> Result<Rule, &'static str> {
        self.validate(mirror)?;
        let epoch = mirror.allocation_epoch_at(now).ok_or("inactive first Lead allocation")?;
        if budget.header.allocation.is_none_or(|e| e.index != epoch) {
            return Err("first Lead requires the rolled allocation");
        }
        let mut plans = Vec::new();
        // Active ordinary rows give the complete new candidate set. A model
        // removed at rollover may still own a hold, so also visit openings
        // for previous holds through the caller's authenticated index.
        for (&model, row) in &budget.models {
            if PalwBondBudgetStateV1::is_allocation_aux_row_v1(row) || row.epoch != epoch {
                continue;
            }
            let old = budget.models.get(&Plan::model_key(model));
            if old.is_some_and(|row| row.capital == ORDINARY && *row == bootstrap_ordinary(model, row.epoch)) {
                continue;
            }
            if first_exec::has_history(budget, model) {
                if old.is_some_and(|row| row.capital == HELD || row.capital == ASSIGNED) {
                    return Err("duplicate first Lead and first EXEC history");
                }
                continue;
            }
            if old.is_none() && (row.capital == 0 || row.weight.is_zero()) {
                continue;
            }
            let position = match opening(model) {
                Some(rank) => rank,
                None if skip_legacy && old.is_none() => continue,
                None => return Err("missing market opening for first Lead"),
            };
            plans.push(self.plan(model, position, old.map_or(epoch, |r| r.epoch))?);
        }
        Ok(Rule {
            epoch,
            plans,
            first_blocks: self.dedicated_leads * PALW_BUDGET_BLOCK_UNIT_V1,
            first_reward: self.dedicated_reward,
            total_reward: self.epoch_reward_limit,
            actual_carve: false,
        })
    }
}

pub(crate) fn approved_rule(
    params: &PalwStateParamsV2,
    state: &PalwChainStateV2,
    budget: &PalwBondBudgetStateV1,
    now: u64,
    pending: Option<&BTreeMap<Hash64, u64>>,
) -> Result<Option<Rule>, &'static str> {
    if params.first_lead_testnet12.is_some_and(|f| f.exec_v4()) {
        return Ok(None);
    }
    let Some(card) = params.first_lead_policy.filter(|p| now >= p.activation) else { return Ok(None) };
    if params.first_lead_testnet12.is_some() && now < t12::FROM {
        return Ok(None);
    }
    let mirror = params.bond_budget().ok_or("first Lead without budget")?;
    let position = |model| {
        if params.first_lead_testnet12.is_some() {
            t12::position(state, budget, model, pending.and_then(|m| m.get(&model).copied()), card)
        } else {
            state.first_lead_market_position(model)
        }
    };
    let mut rule = if params.first_lead_testnet12.is_some() {
        let mut t12_rule = card.derive_scoped(mirror, budget, now, true, position)?;
        t12_rule.actual_carve = true;
        t12_rule
    } else {
        card.derive(mirror, budget, now, position)?
    };
    if budget.models.values().any(|r| is_record(r) && r.capital == HELD && r.epoch < rule.epoch) {
        // Only an epoch change may remove a held model's live allocation
        // row. Its history must still be released, including after a DAA gap.
        for model in state.class_ids() {
            if budget.models.get(&model).is_some_and(|r| r.epoch == rule.epoch) {
                continue;
            }
            if let Some(old) = budget.models.get(&Plan::model_key(model)).filter(|r| is_record(r) && r.capital == HELD) {
                let pos = position(model).ok_or("missing old first Lead opening")?;
                rule.plans.push(card.plan(model, pos, old.epoch)?);
            }
        }
    }
    Ok(Some(rule))
}

/// A regular Lead may spend its first opportunity while the denominator
/// is still zero. Journal the identity only on successful admission. Never
/// return this plan to a producer as a grant or change a migration census.
pub(crate) fn ordinary_bootstrap(
    card: Option<Policy>,
    migration: Option<Testnet12Fence>,
    budget: &PalwBondBudgetStateV1,
    now: u64,
    model: Hash64,
    opening: impl FnOnce(Hash64) -> Option<u64>,
) -> Result<Option<Plan>, &'static str> {
    let Some(card) = card.filter(|c| migration.is_none() && now >= c.activation) else { return Ok(None) };
    let Some(epoch) = budget.header.allocation.filter(|e| e.sum_a.is_zero()) else { return Ok(None) };
    if budget.models.contains_key(&Plan::model_key(model)) || first_exec::has_history(budget, model) {
        return Ok(None);
    }
    let rank = opening(model).ok_or("missing market opening for ordinary first Lead")?;
    card.plan(model, rank, epoch.index).map(Some)
}

/// A producer or debit uses the already selected record only. Never
/// speculate about a not-yet-folded epoch or recreate a missing grant.
pub(crate) fn selected_plan(
    params: &PalwStateParamsV2,
    state: &PalwChainStateV2,
    budget: &PalwBondBudgetStateV1,
    now: u64,
    model: Hash64,
) -> Result<Option<Plan>, &'static str> {
    if params.first_lead_testnet12.is_some_and(|f| f.exec_v4()) {
        return Ok(None);
    }
    let Some(card) = params.first_lead_policy.filter(|p| now >= p.activation) else { return Ok(None) };
    let Some(old) = budget.models.get(&Plan::model_key(model)) else { return Ok(None) };
    if first_exec::has_history(budget, model) || (old.capital == ORDINARY && *old == bootstrap_ordinary(model, old.epoch)) {
        return Ok(None);
    }
    if params.first_lead_testnet12.is_some() && now < t12::FROM {
        return Ok(None);
    }
    let pos = if params.first_lead_testnet12.is_some() {
        t12::position(state, budget, model, None, card)
    } else {
        state.first_lead_market_position(model)
    }
    .ok_or("missing first Lead opening")?;
    let plan = card.plan(model, pos, old.epoch)?;
    if !is_record(old) || old.capital == SPLIT || plan.row(old.capital) != *old {
        return Err("invalid first Lead history");
    }
    Ok(Some(plan))
}
