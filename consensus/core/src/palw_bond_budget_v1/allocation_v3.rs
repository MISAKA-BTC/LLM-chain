//! **ADR-0177 / RFC-0015 §8.5.5 — the model allocation as the user decided it (2026-10-14; DORMANT, no height).**
//!
//! ```text
//! S_m(k)  = C_miner_claim(m, k) + C_verifier_claim(m, k)        deduplicated per bond (the same funds counted once), Active bonds
//! S̄_m(d)  = (1 / n) · Σ_{k = e−n+1}^{e} S_m(k)                  n = 7 day-equivalents (2026-10-16; 30 before) / epoch length, e the current epoch
//! P_m     = S̄_m^1.5 / Σ_j S̄_j^1.5                               (0 for every model when the denominator is 0)
//! block opportunity   a model's reward-bearing block units this epoch ≤ ⌊accrued_blocks · A_m / Σ A⌋ (accrued: one block per DAA)
//! coinbase            R_m = ⌊R_PALW · A_m / Σ A⌋ (the existing reward share; applied ONCE — never multiplied per block again)
//! ```
//!
//! *Verifier capital* is the capital a bond has actually locked as a Panel seat behind a live claim of the model (its seat duty on that
//! claim, `PalwPanelDutyRowV1::seat_exposure`) — never a waiting bond, a registration fee, an AMM / Position or an unpaid reward. It is
//! added to `S_m` only, never to the miner's own Q/B/R/F caps. A bond's miner assignment and its verifier locks are clipped together
//! to its capital (`palw_assignment_pro_rata_v1` over their per-model sums), so no funds are counted twice.
//!
//! *Storage.* The epoch snapshots and the per-epoch block reservations ride the budget's `models` table (table 5) as rows under
//! domain-separated synthetic keys, distinguished by a marker in `reserved_sompi` (`u64::MAX` history, `u64::MAX − 1` blocks; a live
//! model row's reservation is at most one epoch's carve, far below either) and carrying the model id in `weight` — so they are rooted,
//! carried, reverted and replayed exactly as every other row, and no table id, encoding or version changes.
//!
//! **Every number is POLICY; `α = 1.5`, the 7-day average (2026-10-16) and the per-model block opportunity are the user's decision,
//! the epoch length and seasoning are not, and the fence stays refused.** Required before activation (user): new models are not
//! starved under `α = 1.5`; verifier participation, liability, hold and reward rules (including bond-without-checking) are defined.

use super::*;

/// The allocation policy version that carries [`PalwAllocationAverageV1`] (the 2026-10-14 decision).
pub const PALW_MODEL_ALLOCATION_POLICY_VERSION_V3: u16 = 3;
/// **User decision (2026-10-14): `α = 1.5`** in half steps (RFC-0015 §8.5.5).
pub const PALW_ALLOCATION_ALPHA_HALVES_DECIDED_V1: u8 = 3;
/// **User decision (2026-10-16, replacing 2026-10-14's 30 days): the averaging period, in day-equivalents** (7-day-equivalent DAA).
pub const PALW_ALLOCATION_AVERAGE_DAYS_V1: u32 = 7;
/// The most epochs one average may span (bounds the history rows a model keeps).
pub const PALW_ALLOCATION_AVERAGE_EPOCHS_MAX_V1: u64 = 1_440;
/// Marker of an epoch-snapshot history row in the `models` table.
pub const PALW_ALLOCATION_HISTORY_MARKER_V1: u64 = u64::MAX;
/// Marker of a per-epoch model block-reservation row in the `models` table.
pub const PALW_ALLOCATION_BLOCKS_MARKER_V1: u64 = u64::MAX - 1;

const PALW_ALLOCATION_HISTORY_DOMAIN_V1: &[u8] = b"misaka-palw/bond-budget/model-capital-history/v1";
const PALW_ALLOCATION_BLOCKS_DOMAIN_V1: &[u8] = b"misaka-palw/bond-budget/model-block-opportunity/v1";

/// **The 2026-10-14 averaging and application terms** of a V3 allocation policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PalwAllocationAverageV1 {
    /// Historical V3 span in day-equivalents.
    pub average_days: u32,
    /// DAA per day-equivalent ([`PALW_BOND_HOLD_DAA_PER_DAY_V1`]).
    pub daa_per_day: u64,
    /// Count claim-bound verifier capital in `S_m` (user decision: miner + verifier).
    pub verifier_capital: bool,
    /// Apply `P_m` to each model's reward-bearing block opportunity (user decision).
    pub block_opportunity: bool,
}

impl PalwAllocationAverageV1 {
    pub const fn decided_v1() -> Self {
        Self {
            average_days: PALW_ALLOCATION_AVERAGE_DAYS_V1,
            daa_per_day: PALW_BOND_HOLD_DAA_PER_DAY_V1,
            verifier_capital: true,
            block_opportunity: true,
        }
    }

    /// The averaging span in DAA.
    pub fn span_daa(&self) -> u64 {
        (self.average_days as u64).saturating_mul(self.daa_per_day)
    }
}

impl PalwModelAllocationPolicyV1 {
    /// **NOT A PROPOSAL**: the decided `α`, average and application with a 1-day epoch and one epoch of seasoning (both POLICY).
    pub fn decided_unapproved_v3() -> Self {
        Self {
            version: PALW_MODEL_ALLOCATION_POLICY_VERSION_V3,
            epoch_daa: PALW_BOND_HOLD_DAA_PER_DAY_V1,
            seasoning_epochs: 1,
            curve: PalwAllocationCurveV1 { alpha_halves: PALW_ALLOCATION_ALPHA_HALVES_DECIDED_V1 },
            max_models_per_bond: 16,
            average: Some(PalwAllocationAverageV1::decided_v1()),
        }
    }

    /// `n`, the epochs one average spans (`None` for a V2 policy).
    pub fn average_epochs(&self) -> Option<u64> {
        let average = self.average.as_ref()?;
        Some((average.span_daa() / self.epoch_daa.max(1)).max(1))
    }

    /// The V3 form's refusals (called by `validate`).
    pub(super) fn validate_v3(&self) -> Result<(), &'static str> {
        let Some(average) = self.average.as_ref() else { return Err("a V3 allocation policy carries its averaging terms") };
        if self.curve.alpha_halves != PALW_ALLOCATION_ALPHA_HALVES_DECIDED_V1 {
            return Err("the allocation curve is alpha = 1.5 (user decision 2026-10-14)");
        }
        if average.average_days != PALW_ALLOCATION_AVERAGE_DAYS_V1 || average.daa_per_day != PALW_BOND_HOLD_DAA_PER_DAY_V1 {
            return Err("the allocation averages over 7 day-equivalents of DAA (user decision 2026-10-16)");
        }
        // `block_opportunity` is checked against V+ by `Params::validate_palw_model_bond_allocation_v1` (it is false exactly where
        // RFC-0016 V+ applies P_m to blocks instead; pin 2026-10-22 ADJUST 1), not here: the policy alone cannot see the fence.
        if !average.verifier_capital {
            return Err("S_m counts miner + claim-bound verifier capital (2026-10-14)");
        }
        // A zero epoch is refused here, before the remainder below (`validate`'s own zero check runs after this one).
        if self.epoch_daa == 0 {
            return Err("the allocation epoch must be positive");
        }
        if average.span_daa() % self.epoch_daa != 0 {
            return Err("the allocation epoch must divide the averaging span");
        }
        if average.span_daa() / self.epoch_daa > PALW_ALLOCATION_AVERAGE_EPOCHS_MAX_V1 {
            return Err("the averaging span holds too many epochs");
        }
        Ok(())
    }
}

/// The history row key of `(model, epoch)`.
pub fn palw_allocation_history_key_v1(model: &Hash64, epoch: u64) -> Hash64 {
    keyed64(PALW_ALLOCATION_HISTORY_DOMAIN_V1, &[model.as_byte_slice(), &epoch.to_le_bytes()])
}

/// The block-reservation row key of `(model, epoch)`.
pub fn palw_allocation_blocks_key_v1(model: &Hash64, epoch: u64) -> Hash64 {
    keyed64(PALW_ALLOCATION_BLOCKS_DOMAIN_V1, &[model.as_byte_slice(), &epoch.to_le_bytes()])
}

fn model_as_weight(model: &Hash64) -> PalwAllocationWeightV1 {
    let mut bytes = [0u8; 64];
    bytes.copy_from_slice(model.as_byte_slice());
    PalwAllocationWeightV1::from_le_bytes(bytes)
}

fn weight_as_model(weight: &PalwAllocationWeightV1) -> Hash64 {
    Hash64::from_bytes(weight.to_le_bytes())
}

/// **One epoch's deduplicated snapshot** `S_m(k)`: per Active bond, its seasoned miner amounts and its claim-bound verifier locks,
/// summed per model and clipped together to the bond's capital (pro-rata), then summed over bonds.
pub fn palw_allocation_snapshot_v3(
    miner: &BTreeMap<PalwBondKeyV2, Vec<(Hash64, u64)>>,
    verifier: &BTreeMap<PalwBondKeyV2, BTreeMap<Hash64, u64>>,
    capital_of: impl Fn(&PalwBondKeyV2) -> (u64, bool),
) -> BTreeMap<Hash64, u128> {
    let bonds: BTreeSet<PalwBondKeyV2> = miner.keys().chain(verifier.keys()).copied().collect();
    let mut s: BTreeMap<Hash64, u128> = BTreeMap::new();
    for bond in bonds {
        let (capital, active) = capital_of(&bond);
        if !active || capital == 0 {
            continue;
        }
        let mut per_model: BTreeMap<Hash64, u64> = BTreeMap::new();
        for (m, a) in miner.get(&bond).into_iter().flatten() {
            let e = per_model.entry(*m).or_default();
            *e = e.saturating_add(*a);
        }
        for (m, a) in verifier.get(&bond).into_iter().flatten() {
            let e = per_model.entry(*m).or_default();
            *e = e.saturating_add(*a);
        }
        let amounts: Vec<(Hash64, u64)> = per_model.into_iter().collect();
        for (m, a) in palw_assignment_pro_rata_v1(&amounts, capital) {
            *s.entry(m).or_default() += a as u128;
        }
    }
    s
}

impl PalwBondBudgetStateV1 {
    /// Whether a `models` row is history, a block reservation or a first Lead record (never a live model row).
    pub fn is_allocation_aux_row_v1(row: &PalwModelBudgetRowV1) -> bool {
        matches!(row.reserved_sompi, PALW_ALLOCATION_HISTORY_MARKER_V1 | PALW_ALLOCATION_BLOCKS_MARKER_V1)
            || first_lead::is_record(row)
            || first_exec::is_record(row)
    }

    fn seasoned_snapshot(
        &mut self,
        policy: &PalwModelAllocationPolicyV1,
        index: u64,
        capital_of: impl Fn(&PalwBondKeyV2) -> (u64, bool),
        verifier: &BTreeMap<PalwBondKeyV2, BTreeMap<Hash64, u64>>,
        j: &mut Vec<PalwBudgetWriteV1>,
    ) -> BTreeMap<Hash64, u128> {
        // 1. Seasoning, as the V2 roll.
        let mut miner: BTreeMap<PalwBondKeyV2, Vec<(Hash64, u64)>> = BTreeMap::new();
        let bonds: Vec<PalwBondKeyV2> = self.assignments.keys().copied().collect();
        for bond in bonds {
            let mut row = self.assignments.get(&bond).cloned().expect("listed above");
            if row.pending.is_some() && index >= policy.assignment_promotion_epoch(row.pending_since_epoch) {
                row.effective = row.pending.take().expect("checked");
            }
            let amounts: Vec<(Hash64, u64)> = match &row.pending {
                None => row.effective.clone(),
                Some(pending) => {
                    let pending: BTreeMap<Hash64, u64> = pending.iter().copied().collect();
                    row.effective.iter().map(|(m, a)| (*m, (*a).min(pending.get(m).copied().unwrap_or(0)))).collect()
                }
            };
            miner.insert(bond, amounts);
            put(&mut self.assignments, PALW_BUDGET_TABLE_ASSIGNMENTS_V1, &bond, Some(row), j);
        }
        palw_allocation_snapshot_v3(&miner, verifier, capital_of)
    }

    /// Shared by the selected fold and the prospective assignment view.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn roll_common_epoch(
        &mut self,
        policy: &PalwModelAllocationPolicyV1,
        index: u64,
        start_daa: u64,
        capital_of: impl Fn(&PalwBondKeyV2) -> (u64, bool),
        verifier: &BTreeMap<PalwBondKeyV2, BTreeMap<Hash64, u64>>,
        eligible_capital: impl Fn(&Hash64, u128) -> u128,
        j: &mut Vec<PalwBudgetWriteV1>,
    ) {
        if !policy.equal_weights() {
            return self.roll_epoch_v3(policy, index, start_daa, capital_of, verifier, eligible_capital, j);
        }
        let mut live = self.seasoned_snapshot(policy, index, capital_of, verifier, j);
        live.retain(|model, amount| {
            *amount = eligible_capital(model, *amount);
            *amount > 0
        });
        // No sample rows. Keep independent first Lead and first EXEC controls intact.
        let stale: Vec<_> = self.models.iter().filter(|(id, row)| match row.reserved_sompi {
            PALW_ALLOCATION_HISTORY_MARKER_V1 => true,
            PALW_ALLOCATION_BLOCKS_MARKER_V1 => row.epoch < index,
            _ => !Self::is_allocation_aux_row_v1(row) && !live.contains_key(*id),
        }).map(|(id, _)| *id).collect();
        for id in stale {
            put(&mut self.models, PALW_BUDGET_TABLE_MODELS_V1, &id, None, j);
        }
        let sum_a = PalwAllocationWeightV1::from_u64(live.len() as u64);
        for (model, capital) in live {
            let row = PalwModelBudgetRowV1 {
                epoch: index, capital, weight: PalwAllocationWeightV1::from_u64(1), reserved_sompi: 0,
            };
            put(&mut self.models, PALW_BUDGET_TABLE_MODELS_V1, &model, Some(row), j);
        }
        let mut header = self.header.clone();
        header.allocation = Some(PalwAllocationEpochV1 { index, start_daa, sum_a, accrued_sompi: 0 });
        self.put_header(header, j);
    }

    /// **Open allocation epoch `index` under a V3 policy** (the 2026-10-14 decision): promote seasoned assignments, take the
    /// deduplicated miner + verifier snapshot `S_m(index)`, record it, drop history older than the averaging span and last epochs'
    /// block reservations, then write every model's live row from the average `S̄_m` and `A_m = ⌊S̄_m^α⌋`.
    ///
    /// `eligible_capital(model, capital)` is RFC-0017's hook (GAP-E1, `palw_eligibility_allocation_capital_v1`): the capital a model's
    /// eligibility stage admits — 0 for a Registered / Lapsed model past `palw_model_eligibility_v1`, the capital unchanged below it.
    /// It is applied to each epoch's snapshot (parked capital is never recorded) and to the average (a model that lapsed now leaves
    /// the denominator now), so such a model has no live row: no coinbase share, no block opportunity, and no dilution of others.
    #[allow(clippy::too_many_arguments)]
    pub fn roll_epoch_v3(
        &mut self,
        policy: &PalwModelAllocationPolicyV1,
        index: u64,
        start_daa: u64,
        capital_of: impl Fn(&PalwBondKeyV2) -> (u64, bool),
        verifier: &BTreeMap<PalwBondKeyV2, BTreeMap<Hash64, u64>>,
        eligible_capital: impl Fn(&Hash64, u128) -> u128,
        j: &mut Vec<PalwBudgetWriteV1>,
    ) {
        self.roll_epoch_v3_tiered(
            policy,
            index,
            start_daa,
            capital_of,
            verifier,
            eligible_capital,
            |_| (false, crate::palw_model_tier_v1::PALW_MODEL_TIER_APPROVED_PERMILLE_V1),
            None,
            j,
        )
    }

    /// **[`Self::roll_epoch_v3`] with ADR-0179's model tiers** (user decision 2026-10-15, round 4; `palw_model_tier_v1`, dormant):
    /// `tier(model) = (registered, c_permille)`. Each live row's weight is `A_m = c_m · S̄_m^α` — the ONE place the tier is applied;
    /// the resulting `P_m = A_m / ΣA` feeds RFC-0016 V+ block rights and the coinbase allocation alike, and no accepted block's
    /// reward is multiplied by the tier again. With `registered_cap_permille = Some(ρ)` the registered (0.3) models' weights are
    /// scaled so they total at most `ρ` of `ΣA`, and `ΣA` is the sum of the SAME scaled weights (user correction 2026-10-22: the header
    /// once kept the unscaled `ΣA`, which let registered capital dilute the approved tier whatever `ρ` was). N registrations never
    /// multiply the tier's share; the approved tier keeps at least `1 − ρ` of the allocation.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn roll_epoch_v3_tiered(
        &mut self,
        policy: &PalwModelAllocationPolicyV1,
        index: u64,
        start_daa: u64,
        capital_of: impl Fn(&PalwBondKeyV2) -> (u64, bool),
        verifier: &BTreeMap<PalwBondKeyV2, BTreeMap<Hash64, u64>>,
        eligible_capital: impl Fn(&Hash64, u128) -> u128,
        tier: impl Fn(&Hash64) -> (bool, u32),
        registered_cap_permille: Option<u32>,
        j: &mut Vec<PalwBudgetWriteV1>,
    ) {
        let n = policy.average_epochs().unwrap_or(1);
        let snapshot = self.seasoned_snapshot(policy, index, capital_of, verifier, j);
        for (model, capital) in &snapshot {
            let capital = eligible_capital(model, *capital);
            if capital == 0 {
                continue;
            }
            let row = PalwModelBudgetRowV1 {
                epoch: index,
                capital,
                weight: model_as_weight(model),
                reserved_sompi: PALW_ALLOCATION_HISTORY_MARKER_V1,
            };
            put(&mut self.models, PALW_BUDGET_TABLE_MODELS_V1, &palw_allocation_history_key_v1(model, index), Some(row), j);
        }
        // 3. Drop history outside the span and every earlier epoch's block reservations.
        let stale_aux: Vec<Hash64> = self
            .models
            .iter()
            .filter(|(_, row)| match row.reserved_sompi {
                PALW_ALLOCATION_HISTORY_MARKER_V1 => row.epoch.saturating_add(n) <= index,
                PALW_ALLOCATION_BLOCKS_MARKER_V1 => row.epoch < index,
                _ => false,
            })
            .map(|(k, _)| *k)
            .collect();
        for key in stale_aux {
            put(&mut self.models, PALW_BUDGET_TABLE_MODELS_V1, &key, None, j);
        }
        // 4. The averages over the span (a model absent from an epoch counted 0 there).
        let mut sums: BTreeMap<Hash64, u128> = BTreeMap::new();
        for row in self.models.values().filter(|row| row.reserved_sompi == PALW_ALLOCATION_HISTORY_MARKER_V1) {
            *sums.entry(weight_as_model(&row.weight)).or_default() += row.capital;
        }
        let averages: BTreeMap<Hash64, u128> = sums
            .into_iter()
            .map(|(m, total)| {
                let average = eligible_capital(&m, total / n as u128);
                (m, average)
            })
            .filter(|(_, avg)| *avg > 0)
            .collect();
        // 5. Live rows: drop the models that left, write the rest.
        let stale: Vec<Hash64> = self
            .models
            .iter()
            .filter(|(k, row)| !Self::is_allocation_aux_row_v1(row) && !averages.contains_key(*k))
            .map(|(k, _)| *k)
            .collect();
        for model in stale {
            put(&mut self.models, PALW_BUDGET_TABLE_MODELS_V1, &model, None, j);
        }
        // ADR-0179: `A_m = c_m · S̄_m^α`, once; then the registered tier's aggregate cap.
        let mut sum_a = PalwAllocationWeightV1::ZERO;
        let mut registered_sum = PalwAllocationWeightV1::ZERO;
        let mut rows: Vec<(Hash64, u128, PalwAllocationWeightV1, bool)> = Vec::with_capacity(averages.len());
        for (model, average) in averages {
            let (registered, c_permille) = tier(&model);
            let weight = crate::palw_model_tier_v1::palw_model_tier_weight_v1(policy.curve.weight(average), c_permille);
            sum_a = sum_a.saturating_add(weight);
            if registered {
                registered_sum = registered_sum.saturating_add(weight);
            }
            rows.push((model, average, weight, registered));
        }
        let canonical_sum = sum_a.saturating_sub(registered_sum);
        let factor = registered_cap_permille
            .map(|cap| crate::palw_model_tier_v1::palw_model_tier_cap_factor_ppm_v1(canonical_sum, registered_sum, cap))
            .unwrap_or(1_000_000);
        // ADR-0179 (user correction 2026-10-22): `ΣA` is the sum of the same scaled `A_m` the rows carry. Identical to the sum above
        // whenever the cap does not bind (factor 1,000,000: every weight unchanged), so the untiered roll is byte for byte the old one.
        if factor < 1_000_000 {
            sum_a = PalwAllocationWeightV1::ZERO;
        }
        for (model, average, weight, registered) in rows {
            let weight = if registered { crate::palw_model_tier_v1::palw_model_tier_scale_v1(weight, factor) } else { weight };
            if factor < 1_000_000 {
                sum_a = sum_a.saturating_add(weight);
            }
            put(
                &mut self.models,
                PALW_BUDGET_TABLE_MODELS_V1,
                &model,
                Some(PalwModelBudgetRowV1 { epoch: index, capital: average, weight, reserved_sompi: 0 }),
                j,
            );
        }
        let mut header = self.header.clone();
        header.allocation = Some(PalwAllocationEpochV1 { index, start_daa, sum_a, accrued_sompi: 0 });
        self.put_header(header, j);
    }

    /// **A model's remaining reward-bearing block opportunity at `now`** (block units): `⌊accrued · A_m / Σ A⌋ − reserved_m`, the
    /// accrued opportunity being one block per DAA of the epoch so far. 0 without an allocation, a live row or a denominator.
    pub fn model_blocks_available_v1(&self, model: &Hash64, now: u64) -> u64 {
        let Some(epoch) = self.header.allocation else { return 0 };
        let Some(row) = self.models.get(model).filter(|row| row.epoch == epoch.index && !Self::is_allocation_aux_row_v1(row)) else {
            return 0;
        };
        let accrued = now.saturating_sub(epoch.start_daa).saturating_add(1).saturating_mul(PALW_BUDGET_BLOCK_UNIT_V1);
        let reserved = self
            .models
            .get(&palw_allocation_blocks_key_v1(model, epoch.index))
            .map_or(0, |row| u64::try_from(row.capital).unwrap_or(u64::MAX));
        palw_model_available_v1(first_lead::ordinary(self, epoch.index, accrued, true), &row.weight, &epoch.sum_a, reserved)
    }

    /// The block-unit limit used for a priced lead or free-prompt claim. An empty allocation
    /// bootstraps without this limit. A funded epoch may have zero room for a particular model.
    pub fn model_block_room_v1(&self, policy: &PalwModelAllocationPolicyV1, model: &Hash64, daa: u64) -> Option<u64> {
        (policy.reserves_blocks() && !self.allocation_bootstrapping_v1())
            .then(|| self.model_blocks_available_v1(model, daa))
    }

    /// Check a free-prompt price on the captured parent. A pending epoch roll uses a new
    /// allocation, so its admission remains the accepting fold's decision.
    pub fn check_fp_block_room_v1(
        &self,
        mirror: &PalwBondBudgetMirrorV1,
        model: &Hash64,
        daa: u64,
        quanta: u32,
    ) -> Result<(), PalwBudgetRefusalV1> {
        self.check_model_block_room_v1(mirror, model, daa, u64::from(quanta) * PALW_BUDGET_BLOCK_UNIT_V1)
    }

    /// Parent-local preflight for the model units a lead or free-prompt job would reserve.
    /// Across an unrolled allocation boundary the accepting fold computes the new room.
    pub fn check_model_block_room_v1(
        &self,
        mirror: &PalwBondBudgetMirrorV1,
        model: &Hash64,
        daa: u64,
        requested_units: u64,
    ) -> Result<(), PalwBudgetRefusalV1> {
        if mirror.active_at(daa)
            && let Some(policy) = mirror.allocation_at(daa)
            && self.header.allocation.map(|e| e.index) == mirror.allocation_epoch_at(daa)
            && let Some(room) = self.model_block_room_v1(policy, model, daa)
            && requested_units > room
        {
            return Err(PalwBudgetRefusalV1::ModelBlockOpportunity);
        }
        Ok(())
    }

    /// **Reserve `units` of a model's block opportunity this epoch** (the claim's acceptance; never returned early).
    pub fn reserve_model_blocks_v1(&mut self, model: &Hash64, units: u64, j: &mut Vec<PalwBudgetWriteV1>) {
        let Some(epoch) = self.header.allocation else { return };
        if units == 0 {
            return;
        }
        let key = palw_allocation_blocks_key_v1(model, epoch.index);
        let prior = self.models.get(&key).map_or(0, |row| row.capital);
        let row = PalwModelBudgetRowV1 {
            epoch: epoch.index,
            capital: prior.saturating_add(units as u128),
            weight: model_as_weight(model),
            reserved_sompi: PALW_ALLOCATION_BLOCKS_MARKER_V1,
        };
        put(&mut self.models, PALW_BUDGET_TABLE_MODELS_V1, &key, Some(row), j);
    }
}

#[cfg(test)]
mod equal_allocation_tests {
    use super::*;
    use crate::tx::TransactionOutpoint;

    #[test]
    fn v4_is_distinct_and_cannot_reintroduce_averaging() {
        let mut p = PalwModelAllocationPolicyV1::equal_weight_v4();
        p.validate().unwrap();
        assert!(p.includes_verifier() && p.reserves_blocks());
        assert_eq!(p.average_epochs(), None);
        let raw = borsh::to_vec(&p).unwrap();
        assert_eq!(PalwModelAllocationPolicyV1::try_from_slice(&raw).unwrap(), p);
        let old = palw_model_bond_allocation_estimate_v1();
        old.validate().unwrap();
        assert_ne!(raw, borsh::to_vec(&old).unwrap());
        p.average = old.average;
        assert!(p.validate().is_err());
    }

    #[test]
    fn v4_current_funded_models_share_equally_without_carry_or_warmup() {
        let p = PalwModelAllocationPolicyV1::equal_weight_v4();
        let mut book = PalwBondBudgetStateV1::new(0, &PalwBondBudgetPolicyV1::unapproved_probe_v1());
        let h = Hash64::from_u64_word;
        let bond = PalwBondKeyV2(TransactionOutpoint::new(h(50), 0));
        let other = PalwBondKeyV2(TransactionOutpoint::new(h(51), 1));
        let verifier = BTreeMap::from([(other, BTreeMap::from([(h(1), 1), (h(3), 7), (h(4), 5)]))]);
        book.assignments.insert(bond, PalwCapitalAssignmentRowV1 {
            sequence: 1, effective: vec![], pending: Some(vec![(h(1), 999), (h(2), 1)]), pending_since_epoch: 0,
        });
        let allowed = |m: &Hash64, c| if *m == h(4) { 0 } else { c };
        book.roll_common_epoch(&p, 1, 720, |_| (1000, true), &verifier, allowed, &mut vec![]);
        assert!(!book.models.contains_key(&h(2)));
        let original = book.clone();
        let mut journal = vec![];
        book.roll_common_epoch(&p, 2, 1440, |_| (1000, true), &verifier, allowed, &mut journal);
        assert_eq!(book.models.len(), 3);
        assert_eq!(book.models[&h(1)].capital, 1000);
        assert_eq!(book.models[&h(2)].capital, 1);
        assert_eq!(book.models[&h(3)].capital, 7);
        assert_eq!(book.header.allocation.unwrap().sum_a, PalwAllocationWeightV1::from_u64(3));
        for m in [1, 2, 3] {
            assert_eq!(book.models[&h(m)].weight, PalwAllocationWeightV1::from_u64(1));
            assert_eq!(book.model_block_room_v1(&p, &h(m), 1442), Some(PALW_BUDGET_BLOCK_UNIT_V1));
        }
        let rolled = book.clone();
        for revert in [true, false] {
            for i in 0..journal.len() {
                match &journal[if revert { journal.len() - 1 - i } else { i }] {
                    PalwBudgetWriteV1::Header { old, new } => book.header = (if revert { old } else { new }).clone().unwrap(),
                    PalwBudgetWriteV1::Row { table, key, old, new } => book.apply_row(*table, key, old, new, revert).unwrap(),
                }
            }
            assert_eq!(&book, if revert { &original } else { &rolled });
        }
        book.roll_common_epoch(&p, 3, 2160, |key| (1000, *key == other), &verifier, allowed, &mut vec![]);
        assert!(!book.models.contains_key(&h(2)));
        assert_eq!(book.models[&h(1)].capital, 1);
        book.roll_common_epoch(&p, 4, 2880, |_| (0, false), &verifier, allowed, &mut vec![]);
        assert!(book.models.is_empty() && book.allocation_bootstrapping_v1());
    }
}
