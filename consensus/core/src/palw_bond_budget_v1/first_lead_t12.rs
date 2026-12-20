//! Prospective Testnet12 allocation migration. Keep the original allocation
//! origin for pricing and epoch numbers, even though FIRSTL starts much later.
use super::*;
use crate::config::params::PALW_T12_GENESIS_CLAIM_ESCROW_SOMPI;
use crate::palw_state_v2::PalwChainStateV2;

pub const FROM: u64 = 33_520;
const ORIGIN: u64 = 18_400;
const SPAN: u64 = 720;
const FIRST: u64 = (FROM - ORIGIN) / SPAN;
const PRICE: u64 = PALW_T12_GENESIS_CLAIM_ESCROW_SOMPI;

/// No operator-supplied model list, price or deadline. Only the publication
/// fence varies. The effective allocation boundary is fixed by the old epoch.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, BorshSerialize)]
#[serde(deny_unknown_fields)]
pub struct Testnet12Fence {
    pub prior_params: crate::Hash,
    pub prior_schedule: crate::Hash,
    pub genesis: Hash64,
    pub activation_daa: u64,
    /// Selected market-opening blocks in ascending Blue order, not model IDs.
    /// None terminates the list. Validate the census on all four peers before rollout.
    pub openings: [Option<(u64, Hash64)>; 7],
}

impl Testnet12Fence {
    pub fn id(&self) -> Hash64 {
        keyed64(b"MISAKA/Testnet12/first-lead/v3", &[&enc(self), &enc(&(ORIGIN, SPAN, FROM, PRICE, 1u64, SPAN))])
    }

    fn canonical(&self) -> bool {
        let mut last = 0;
        let mut seen = BTreeSet::new();
        for entry in self.openings {
            let Some((blue, block)) = entry else {
                last = u64::MAX;
                continue;
            };
            if blue <= last || block == Hash64::default() || !seen.insert(block) {
                return false;
            }
            last = blue;
        }
        !seen.is_empty()
    }

    pub(crate) fn valid(&self, current: &Params, prior: &Params) -> bool {
        let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &current.palw_consensus_mode else { return false };
        let Some(mirror) = bundle.state.bond_budget() else { return false };
        let Some(card) = policy(current, mirror) else { return false };
        prior.genesis.hash == self.genesis
            && prior.palw_first_lead_t12.is_none()
            && prior.palw_mad2_first.is_some_and(|f| f.activation_daa < self.activation_daa)
            && prior.palw_tb1_generation.is_none_or(|r| r.activation_daa < self.activation_daa)
            && (FROM - SPAN..FROM).contains(&self.activation_daa)
            && !prior.fence_schedule_v1().contains(&self.activation_daa)
            && !prior.palw_annual_catalog_activations_v1().contains(&self.activation_daa)
            && self.prior_params == prior.consensus_params_id()
            && self.prior_schedule == prior.consensus_schedule_id()
            && self.canonical()
            && bundle.state.first_lead_testnet12.as_ref() == Some(self)
            && bundle.state.first_lead_policy == Some(card)
            && card.validate(mirror).is_ok()
    }
}

/// One ordinary Lead's escrow, inside the existing epoch allowance. This
/// cannot change the subsidy, emission clock, per-bond limits or payout.
pub(crate) fn policy(params: &Params, mirror: &PalwBondBudgetMirrorV1) -> Option<Policy> {
    if params.palw_first_lead_t12.is_none()
        || !params.is_palw_testnet12_genesis()
        || mirror.from_daa != ORIGIN
        || mirror.allocation.as_ref() != Some(&(ORIGIN, palw_model_bond_allocation_estimate_v1()))
        || mirror.policy.digest() != crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1().digest()
    {
        return None;
    }
    Some(Policy {
        activation: ORIGIN,
        epoch_daa: SPAN,
        epoch_reward_limit: SPAN * PRICE,
        dedicated_leads: 1,
        dedicated_reward: PRICE,
        lead_reward: PRICE,
        lifetime_daa: SPAN,
        budget_digest: mirror.policy.digest(),
    })
}

/// Input to the transition BEFORE roll_epoch_v3 consumes the pending vector.
/// Legacy average rows omit zero snapshots. Absence is meaningful only if
/// the whole eligible lifetime lies inside the retained interval.
fn first_pending(
    book: &PalwBondBudgetStateV1,
    allocation: &PalwModelAllocationPolicyV1,
    bound: impl Fn(Hash64) -> Option<(u64, u64)>,
) -> Result<BTreeMap<Hash64, u64>, &'static str> {
    let epoch = book.header.allocation.ok_or("missing migration predecessor")?;
    if epoch.index != FIRST - 1 || epoch.start_daa != FROM - SPAN {
        return Err("wrong migration predecessor");
    }
    let span = allocation.average_epochs().ok_or("missing allocation history")?;
    let oldest = FIRST.checked_sub(span).ok_or("invalid first Lead history span")?;
    let mut candidates = BTreeMap::new();
    for row in book.assignments.values() {
        if row.sequence != 1 || !row.effective.is_empty() || allocation.assignment_promotion_epoch(row.pending_since_epoch) != FIRST {
            continue;
        }
        for &(model, amount) in row.pending.iter().flatten() {
            if amount == 0 || book.models.contains_key(&Plan::model_key(model)) || book.models.contains_key(&model) {
                continue;
            }
            let Some((at, rank)) = bound(model) else { continue };
            if at < ORIGIN + oldest * SPAN
                || at >= ORIGIN + (row.pending_since_epoch + 1) * SPAN
                || (oldest..FIRST).any(|i| book.models.contains_key(&palw_allocation_history_key_v1(&model, i)))
            {
                continue;
            }
            // More than one paying bond cannot create two first claims.
            candidates.insert(model, rank);
        }
    }
    Ok(candidates)
}

pub(crate) fn migration(
    state: &PalwChainStateV2,
    book: &PalwBondBudgetStateV1,
    mirror: &PalwBondBudgetMirrorV1,
    epoch: u64,
    fence: Testnet12Fence,
) -> Result<BTreeMap<Hash64, u64>, &'static str> {
    if epoch != FIRST {
        return Ok(BTreeMap::new());
    }
    let allocation = mirror.allocation_at(FROM).ok_or("missing Testnet12 allocation")?;
    first_pending(book, allocation, |model| {
        let (block, vote) = state.effective_admission_receipt_at_cut(model, FROM, None)?;
        if !vote.yes
            || vote.proposal.model != model
            || vote.proposal.generation != 1
            || state.moe3_market(model).is_none()
            || state.moe3_legacy_market_pending(model)
            || state.first_lead_market_position(model).is_some()
        {
            return None;
        }
        let rank = fence.openings.iter().position(|v| v.is_some_and(|(_, id)| id == block))?;
        Some((crate::palw_tir_container_v1::palw_tir_bound_container_v1(state, model)?.bound_daa, rank as u64))
    })
}

pub(super) fn position(
    state: &PalwChainStateV2,
    book: &PalwBondBudgetStateV1,
    model: Hash64,
    pending: Option<u64>,
    card: Policy,
) -> Option<u64> {
    // Opening order is not re-derived from the current vote after a change
    // of authority. Match the immutable terms hash, including its old rank.
    if let Some(row) = book.models.get(&Plan::model_key(model)).filter(|r| r.epoch == FIRST) {
        if let Some(rank) = (0..7).find(|&r| card.plan(model, r, FIRST).is_ok_and(|p| p.row(row.capital) == *row)) {
            return Some(rank);
        }
    }
    pending.or_else(|| state.first_lead_market_position(model)?.checked_add(7))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::params::palw_t12_shipped_params, palw_mode_v2::PalwConsensusMode, tx::TransactionOutpoint};

    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }

    fn fence(prior: &Params) -> Testnet12Fence {
        let mut openings = [None; 7];
        openings[0] = Some((131798, h(9)));
        Testnet12Fence {
            genesis: prior.genesis.hash,
            prior_params: prior.consensus_params_id(),
            prior_schedule: prior.consensus_schedule_id(),
            activation_daa: 33_200,
            openings,
        }
    }

    #[test]
    fn first_lead_t12_rule_requires_an_ordered_census_and_preserves_old_id() {
        let mut p = palw_t12_shipped_params();
        let prior = p.clone();
        let mut f = fence(&p);
        assert!(f.canonical());
        f.openings[2] = Some((131799, h(8)));
        assert!(!f.canonical());
        f.openings[1] = Some((131798, h(7)));
        assert!(!f.canonical());
        f.openings[1] = Some((131799, h(7)));
        f.openings[2] = Some((131800, h(7)));
        assert!(!f.canonical());
        f.openings[2] = None;
        assert!(f.canonical());
        assert_ne!(f.id(), fence(&p).id());
        p.palw_first_lead_t12 = Some(f);
        p.sync_palw_bond_budget_v1();
        assert_eq!(p.consensus_params_id_at_role_cut(f.activation_daa - 1), prior.consensus_params_id());
        assert_eq!(p.consensus_identity_id(), prior.consensus_identity_id());
        assert_ne!(p.consensus_params_id(), prior.consensus_params_id());
        assert_ne!(p.consensus_schedule_id(), prior.consensus_schedule_id());
        assert!(!f.valid(&p, &prior), "a launch profile lacks MAD2 enrollment");
    }

    #[test]
    fn first_lead_t12_pending_roll_competition_and_replay() {
        let mut p = palw_t12_shipped_params();
        p.palw_first_lead_t12 = Some(fence(&p));
        p.sync_palw_bond_budget_v1();
        let PalwConsensusMode::ConsensusV2(bundle) = &p.palw_consensus_mode else { panic!() };
        let params = &bundle.state;
        let state = PalwChainStateV2::genesis();
        let mirror = params.bond_budget().unwrap();
        let card = params.first_lead_policy.unwrap();
        card.validate(mirror).unwrap();
        assert_eq!(card.lead_reward, 320_084_650_080);
        let ap = mirror.allocation_at(FROM).unwrap();
        let mut book = PalwBondBudgetStateV1::new(ORIGIN, &mirror.policy);
        let bond = PalwBondKeyV2(TransactionOutpoint::new(h(90), 0));
        let amount = 20_165_333_013;
        let mut ids = [h(1), h(2)];
        ids.sort();
        let [late, early] = ids;
        book.assign(ap, bond, &[(late, amount), (early, amount)], 1, amount * 2, 19, |_| true, &mut vec![]).unwrap();
        book.roll_epoch_v3(ap, 20, FROM - SPAN, |_| (amount * 2, true), &BTreeMap::new(), |_, a| a, &mut vec![]);
        assert!(approved_rule(params, &state, &book, FROM - 1, None).unwrap().is_none());
        let eligible = |model| Some((31891, u64::from(model == late)));
        let pending = first_pending(&book, ap, eligible).unwrap();
        assert_eq!(pending.len(), 2);
        assert!(first_pending(&book, ap, |_| None).unwrap().is_empty());
        assert!(first_pending(&book, ap, |_| Some((ORIGIN, 0))).unwrap().is_empty());
        let mut prior_use = book.clone();
        prior_use.models.insert(palw_allocation_history_key_v1(&early, 18), card.plan(early, 0, 18).unwrap().row(ORDINARY));
        assert_eq!(first_pending(&prior_use, ap, eligible).unwrap().len(), 1);
        prior_use.assignments.get_mut(&bond).unwrap().sequence = 2;
        assert!(first_pending(&prior_use, ap, eligible).unwrap().is_empty());
        book.roll_epoch_v3(ap, FIRST, FROM, |_| (amount * 2, true), &BTreeMap::new(), |_, a| a, &mut vec![]);
        let before = book.clone();
        let rule = approved_rule(params, &state, &book, FROM, Some(&pending)).unwrap().unwrap();
        let mut writes = vec![];
        rule.apply(&mut book, mirror, FROM, |_| true, &mut writes).unwrap();
        let selected = |b: &PalwBondBudgetStateV1, model| selected_plan(params, &state, b, FROM, model).unwrap().unwrap();
        let lead = selected(&book, early);
        assert_eq!(lead.market_position, 0);
        assert!(lead.held(&book, FROM));
        assert!(!lead.held(&book, FROM + SPAN));
        assert_eq!(selected(&book, late).decision(&book), Some("blocksAndReward"));
        for gross in [0, PRICE - 1, PRICE, PRICE + 1, PRICE * SPAN, 274_952_714_418_720, u64::MAX] {
            let mut funded = book.clone();
            funded.accrue(gross, &mut vec![]);
            assert_eq!(lead.usable(&funded, FROM), gross >= PRICE);
            let normal = ordinary(&book, FIRST, gross, false);
            assert_eq!(normal, gross.saturating_sub(PRICE));
            assert_eq!(required_gross(&book, FIRST, normal, false), Some(if normal == 0 { 0 } else { gross }));
        }
        assert_eq!(required_gross(&book, FIRST, u64::MAX, false), None);
        assert_eq!(ordinary(&book, FIRST, PALW_BUDGET_BLOCK_UNIT_V1 * SPAN, true), PALW_BUDGET_BLOCK_UNIT_V1 * (SPAN - 1));
        assert_eq!(book.models[&early].reserved_sompi, 0);
        assert_eq!(book.header.allocation.unwrap().accrued_sompi, 0);
        let mut again = vec![];
        approved_rule(params, &state, &book, FROM + 1, None)
            .unwrap()
            .unwrap()
            .apply(&mut book, mirror, FROM + 1, |_| true, &mut again)
            .unwrap();
        assert!(again.is_empty());
        let after = book.clone();
        for undo in [true, false] {
            for i in 0..writes.len() {
                let PalwBudgetWriteV1::Row { table, key, old, new } = &writes[if undo { writes.len() - 1 - i } else { i }] else {
                    panic!()
                };
                book.apply_row(*table, key, old, new, undo).unwrap();
            }
            assert_eq!(&book, if undo { &before } else { &after });
        }
    }

    #[test]
    #[ignore = "requires the four-peer public profile capture"]
    fn first_lead_t12_actual_profile_roundtrip() {
        use crate::config::params::OverrideParams;
        let load = |key| {
            let bytes = std::fs::read(std::env::var(key).unwrap()).unwrap();
            palw_t12_shipped_params().override_params(serde_json::from_slice::<OverrideParams>(&bytes).unwrap()).unwrap()
        };
        let prior = load("T12_PRIOR_PROFILE");
        let next = load("T12_FIRST_PROFILE");
        let f = next.palw_first_lead_t12.unwrap();
        assert!(f.valid(&next, &prior));
        assert_eq!(prior.consensus_params_id(), f.prior_params);
        assert_eq!(next.consensus_params_id_at_role_cut(f.activation_daa - 1), f.prior_params);
        assert_eq!(next.consensus_identity_id(), prior.consensus_identity_id());
        assert_ne!(next.consensus_params_id(), prior.consensus_params_id());
        assert_ne!(next.consensus_schedule_id(), prior.consensus_schedule_id());
        use crate::fork_id_v1::{evaluate_fork_id_v1, fork_id_v1};
        for daa in [f.activation_daa - 1, f.activation_daa, FROM - 1, FROM] {
            let old_id = fork_id_v1(&prior, daa);
            let new_id = fork_id_v1(&next, daa);
            let crossed = daa >= f.activation_daa;
            assert_eq!(old_id.fired != new_id.fired, crossed);
            assert_eq!(evaluate_fork_id_v1(&next, daa, &old_id.fired.as_bytes(), old_id.next).refuses(), crossed);
            assert_eq!(evaluate_fork_id_v1(&prior, daa, &new_id.fired.as_bytes(), new_id.next).refuses(), crossed);
        }
        use crate::palw_tb1::common_role::handover::generation::Rules;
        for (delay, base) in [(0, &prior), (100, &next)] {
            let rules = Rules {
                genesis: base.genesis.hash,
                prior_params: base.consensus_params_id(),
                prior_schedule: base.consensus_schedule_id(),
                activation_daa: f.activation_daa + delay,
                blue_after_result: [[321, 385, 409, 433, 457, 474], [161, 225, 249, 273, 297, 491], [573, 637, 661, 685, 709, 733]],
                daa_after_start: [[180, 187], [188, 196], [312, 344]],
                max_shift: 15,
            };
            let with_generation = |r| {
                let bytes = std::fs::read(std::env::var("T12_FIRST_PROFILE").unwrap()).unwrap();
                let mut config = serde_json::from_slice::<OverrideParams>(&bytes).unwrap();
                config.palw_tb1_generation = Some(r);
                palw_t12_shipped_params().override_params(config)
            };
            let combined = with_generation(rules).unwrap();
            assert_eq!(combined.consensus_params_id_at_role_cut(f.activation_daa - 1), f.prior_params);
            assert_eq!(combined.consensus_params_id_at_role_cut(rules.activation_daa - 1), rules.prior_params);
            assert_eq!(combined.consensus_params_id_at_role_cut(rules.activation_daa), combined.consensus_params_id());
            let other = if delay == 0 { &next } else { &prior };
            assert!(with_generation(Rules { prior_schedule: other.consensus_schedule_id(), ..rules }).is_err());
        }
        let mut bad = f;
        bad.activation_daa = FROM;
        assert!(!bad.valid(&next, &prior));
    }
}
