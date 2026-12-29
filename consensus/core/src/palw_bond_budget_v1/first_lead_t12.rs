//! Prospective Testnet12 allocation migration. Keep the original allocation
//! origin for pricing and epoch numbers, even though FIRSTL starts much later.
use super::*;
use crate::config::params::PALW_T12_GENESIS_CLAIM_ESCROW_SOMPI;
use crate::palw_state_v2::PalwChainStateV2;

pub const FROM: u64 = 33_520;
const ORIGIN: u64 = 18_400;
const SPAN: u64 = 720;
const PRIVATE_ORIGIN: u64 = 12;
const PRIVATE_EXEC: u64 = 142;
const FIRST: u64 = (FROM - ORIGIN) / SPAN;
const PRICE: u64 = PALW_T12_GENESIS_CLAIM_ESCROW_SOMPI;
pub(crate) const EXEC_V4_MAX_PRICES: u64 = 7;
pub(crate) const EXEC_V4_LEADS: u64 = 1;
pub(crate) const EXEC_V4_EPOCHS: u64 = 2;

/// The audited prefix ends at this selected block. The gap to activation
/// must still be covered by the retained budget history.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, BorshSerialize)]
#[serde(deny_unknown_fields)]
pub struct ExecHistory {
    pub through_daa: u64,
    pub selected_block: Hash64,
    pub census: Hash64,
    pub unused_mask: u8,
}

/// No operator-supplied model list, price or deadline. Only the publication
/// fence varies. The existing allocation epoch origin never moves.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Testnet12Fence {
    pub prior_params: crate::Hash,
    pub prior_schedule: crate::Hash,
    pub genesis: Hash64,
    pub activation_daa: u64,
    /// Selected market-opening blocks in ascending Blue order, not model IDs.
    /// None terminates the list. Validate the census on all four peers before rollout.
    pub openings: [Option<(u64, Hash64)>; 7],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec_history: Option<ExecHistory>,
}

impl BorshSerialize for Testnet12Fence {
    fn serialize<W: std::io::Write>(&self, writer: &mut W) -> std::io::Result<()> {
        // V3 has no trailing Option discriminant. The activation selects
        // the version and V4 appends the complete fixed-size history pin.
        BorshSerialize::serialize(&(self.prior_params, self.prior_schedule, self.genesis, self.activation_daa, self.openings), writer)?;
        if let Some(history) = self.exec_history {
            BorshSerialize::serialize(&history, writer)?;
        }
        Ok(())
    }
}

impl Testnet12Fence {
    // Fresh paid devnet has no RC3 census and no legacy migration rights.
    // Require a pinned edge calendar and commit to the actual genesis as
    // the empty prefix. Replaying a bare legacy generation stays unchanged.
    #[cfg(feature = "private-integration-config")]
    pub(crate) fn isolated(prior: &Params) -> Option<Self> {
        let tb = prior.palw_tb1_generation?;
        if !prior.is_paid_devnet() || prior.genesis.hash == crate::config::genesis::PALW_T12_GENESIS.hash
            || prior.genesis.daa_score != 0 || prior.palw_mad2_first.is_some()
            || prior.palw_first_lead_t12.is_some() || prior.first_lead_genesis_policy().is_some()
            || tb.activation_daa != PRIVATE_EXEC - 1 || tb.genesis != prior.genesis.hash
            || tb.follow_plan.is_none() || tb.edge_commitments.is_none() || tb.restart.is_none()
        {
            return None;
        }
        let genesis = prior.genesis.hash;
        Some(Self {
            prior_params: prior.consensus_params_id(),
            prior_schedule: prior.consensus_schedule_id(),
            genesis,
            activation_daa: PRIVATE_EXEC,
            openings: [None; 7],
            exec_history: Some(ExecHistory {
                through_daa: 0,
                selected_block: genesis,
                census: first_exec::census_digest(genesis, 0, &[], 0),
                unused_mask: 0,
            }),
        })
    }

    fn private_exec(&self) -> bool {
        cfg!(feature = "private-integration-config") && self.activation_daa == PRIVATE_EXEC
            && self.genesis != crate::config::genesis::PALW_T12_GENESIS.hash && self.exec_history.is_some()
    }

    fn origin(&self) -> u64 {
        if self.private_exec() { PRIVATE_ORIGIN } else { ORIGIN }
    }

    /// V3 always required activation strictly before the first allocation.
    pub(crate) fn exec_v4(&self) -> bool {
        self.activation_daa >= FROM || self.private_exec()
    }

    /// The first active block journals the pool even when no market qualifies.
    /// Accepting a later snapshot without it would run the census again.
    pub fn exec_checkpoint_matches(&self, daa: u64, book: Option<&PalwBondBudgetStateV1>) -> bool {
        if !self.exec_v4() {
            return true;
        }
        if daa < self.activation_daa {
            return book.is_none_or(first_exec::needs_census);
        }
        let Some(book) = book else { return false };
        let Some(epoch) = book.header.allocation else { return false };
        daa.checked_sub(self.origin()).map(|d| d / SPAN) == Some(epoch.index)
            && first_exec::pool_at_epoch(book, epoch.index)
            && first_exec::plans_match(book, epoch.index, daa)
            && first_exec::deduction(book, epoch.index) <= epoch.accrued_sompi
    }

    pub fn id(&self) -> Hash64 {
        if self.private_exec() {
            return keyed64(
                b"MISAKA/paid-devnet/first-exec/v4",
                &[&enc(self), &enc(&(PRIVATE_ORIGIN, SPAN, PRIVATE_EXEC, EXEC_V4_LEADS, EXEC_V4_EPOCHS, EXEC_V4_MAX_PRICES))],
            );
        }
        if self.exec_v4() {
            // The predecessor parameters already commit to the effective
            // post-Final policy. Do not commit the legacy escrow as its price.
            return keyed64(
                b"MISAKA/Testnet12/first-lead/v4/mad2-plans/v3",
                &[&enc(self), &enc(&(ORIGIN, SPAN, FROM, EXEC_V4_LEADS, EXEC_V4_EPOCHS, EXEC_V4_MAX_PRICES)), b"post-final/max_reward_sompi"],
            );
        }
        keyed64(b"MISAKA/Testnet12/first-lead/v3", &[&enc(self), &enc(&(ORIGIN, SPAN, FROM, PRICE, 1u64, SPAN))])
    }

    // T12 keeps its original allocation. The isolated first EXEC card also
    // serves fresh weekly genesis, whose allocation is pinned in the prior
    // params ID. Match the complete card and origin, never the version alone.
    fn matches_allocation(&self, params: &Params, mirror: &PalwBondBudgetMirrorV1) -> bool {
        let Some((from, allocation)) = &mirror.allocation else { return false };
        if *from != self.origin() { return false; }
        if !self.private_exec() {
            return allocation == &palw_model_bond_allocation_estimate_v1();
        }
        params.palw_model_bond_allocation_v1.as_ref().is_some_and(|configured| {
            configured.activation.daa_score() == *from
                && &configured.policy == allocation
                && (allocation == &palw_model_bond_allocation_estimate_v1()
                    || allocation == &PalwModelAllocationPolicyV1::equal_weight_v4())
        })
    }

    fn valid_activation(&self) -> bool {
        if !self.exec_v4() {
            return (FROM - SPAN..FROM).contains(&self.activation_daa);
        }
        // The acquisition epoch and its successor must both have an end.
        let start = self.activation_daa - (self.activation_daa - self.origin()) % SPAN;
        start.checked_add(SPAN * EXEC_V4_EPOCHS).is_some()
    }

    fn valid_history(&self, window_daa: u64) -> bool {
        match (self.exec_v4(), self.exec_history) {
            (false, None) => true,
            (true, Some(history)) => {
                history.through_daa < self.activation_daa
                    && self.activation_daa - history.through_daa < window_daa
                    && history.selected_block != Hash64::default()
                    && history.census != Hash64::default()
                    && history.unused_mask & 0x80 == 0
            }
            _ => false,
        }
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
        let profile = if self.private_exec() {
            #[cfg(feature = "private-integration-config")]
            { Self::isolated(prior).as_ref() == Some(self) }
            #[cfg(not(feature = "private-integration-config"))]
            { false }
        } else {
            prior.palw_mad2_first.is_some_and(|f| f.activation_daa < self.activation_daa) && self.canonical()
        };
        profile && prior.genesis.hash == self.genesis
            && prior.palw_first_lead_t12.is_none()
            && prior.palw_tb1_generation.is_none_or(|r| r.activation_daa < self.activation_daa)
            && self.valid_activation()
            && self.valid_history(mirror.policy.window_daa)
            && !prior.fence_schedule_v1().contains(&self.activation_daa)
            && !prior.palw_annual_catalog_activations_v1().contains(&self.activation_daa)
            && self.prior_params == prior.consensus_params_id()
            && self.prior_schedule == prior.consensus_schedule_id()
            // A later ROLE release cannot identify the writer immediately
            // before V4. A simultaneous generation was already stripped.
            && (!self.exec_v4() || self.prior_params == prior.consensus_params_id_at_role_cut(self.activation_daa - 1))
            && bundle.state.first_lead_testnet12.as_ref() == Some(self)
            && bundle.state.first_lead_policy == Some(card)
            && card.validate(mirror).is_ok()
    }
}

/// Preserve the original allowance. V4 uses the existing card for opening
/// order and the EXEC quote, with expiry handled by its own allocation rule.
pub(crate) fn policy(params: &Params, mirror: &PalwBondBudgetMirrorV1) -> Option<Policy> {
    let fence = params.palw_first_lead_t12?;
    let origin = fence.origin();
    let network = if fence.private_exec() { params.is_paid_devnet() } else { params.is_palw_testnet12_genesis() };
    if !network || mirror.from_daa != origin
        || !fence.matches_allocation(params, mirror)
        || mirror.policy.digest() != crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1().digest()
    {
        return None;
    }
    let (leads, reward) = if fence.exec_v4() {
        let post = params.palw_post_final_policy_at(fence.activation_daa)?;
        let rate = u128::from(palw_bond_budget_export_cap_v1(&mirror.policy, 1_000));
        // Invert ceil(reward * 1000 / rate) >= miner_liability_sompi.
        let minimum = u128::from(post.miner_liability_sompi.checked_sub(1)?) * rate / 1_000 + 1;
        if rate == 0 || minimum != u128::from(post.max_reward_sompi) {
            return None;
        }
        (EXEC_V4_LEADS, post.max_reward_sompi)
    } else {
        (1, PRICE)
    };
    Some(Policy {
        activation: origin,
        epoch_daa: SPAN,
        epoch_reward_limit: SPAN * PRICE,
        dedicated_leads: leads,
        dedicated_reward: reward,
        lead_reward: reward,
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
    if fence.exec_v4() || epoch != FIRST {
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
            exec_history: None,
        }
    }

    fn exec_fence(prior: &Params, activation_daa: u64) -> Testnet12Fence {
        let history = ExecHistory { through_daa: activation_daa - 1, selected_block: h(11), census: h(12), unused_mask: 0x7f };
        Testnet12Fence { activation_daa, exec_history: Some(history), ..fence(prior) }
    }

    #[test]
    fn first_lead_t12_census_never_inherits_a_genesis_bootstrap_debit() {
        let p = palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle) = &p.palw_consensus_mode else { panic!() };
        let mirror = bundle.state.bond_budget().unwrap();
        let mut book = PalwBondBudgetStateV1::new(ORIGIN, &mirror.policy);
        book.roll_epoch_v3(mirror.allocation_at(FROM).unwrap(), FIRST, FROM, |_| (0, false), &BTreeMap::new(), |_, a| a, &mut vec![]);
        let card = Policy {
            activation: ORIGIN, epoch_daa: SPAN, epoch_reward_limit: 100, dedicated_leads: 1,
            dedicated_reward: 5, lead_reward: 5, lifetime_daa: SPAN, budget_digest: mirror.policy.digest(),
        };
        for migration in [fence(&p), exec_fence(&p, FROM)] {
            assert!(ordinary_bootstrap(Some(card), Some(migration), &book, FROM, h(1), |_| None).unwrap().is_none());
        }
        assert!(ordinary_bootstrap(Some(card), None, &book, FROM, h(1), |_| Some(1)).unwrap().is_some());
    }

    #[test]
    fn first_lead_t12_v4_preserves_v3_wire_and_binds_the_entire_history() {
        let p = palw_t12_shipped_params();
        let old = Testnet12Fence { activation_daa: FROM - 1, ..fence(&p) };
        let legacy = |f: Testnet12Fence| enc(&(f.prior_params, f.prior_schedule, f.genesis, f.activation_daa, f.openings));
        assert!(!old.exec_v4() && old.valid_activation() && old.valid_history(100));
        assert_eq!(enc(&old), legacy(old));
        assert_eq!(old.id(), keyed64(b"MISAKA/Testnet12/first-lead/v3", &[&legacy(old), &enc(&(ORIGIN, SPAN, FROM, PRICE, 1u64, SPAN))]));
        let json = serde_json::to_value(old).unwrap();
        assert!(json.get("exec_history").is_none());
        assert_eq!(serde_json::from_value::<Testnet12Fence>(json).unwrap(), old);
        let f = exec_fence(&p, FROM);
        let pin = f.exec_history.unwrap();
        // Neither earlier draft preserved the order of ordinary partial
        // reservations against transferred proposal funds across a roll.
        let candidate = |domain: &[u8]| keyed64(
            domain,
            &[&enc(&f), &enc(&(ORIGIN, SPAN, FROM, EXEC_V4_LEADS, EXEC_V4_EPOCHS, EXEC_V4_MAX_PRICES)), b"post-final/max_reward_sompi"],
        );
        assert_eq!(f.id(), candidate(b"MISAKA/Testnet12/first-lead/v4/mad2-plans/v3"));
        assert_ne!(f.id(), candidate(b"MISAKA/Testnet12/first-lead/v4/mad2-plans/v2"));
        assert_ne!(f.id(), candidate(b"MISAKA/Testnet12/first-lead/v4/mad2-plans/v1"));
        assert!(f.exec_v4() && f.valid_activation() && f.valid_history(100));
        assert_eq!(enc(&f), [legacy(f), enc(&pin)].concat());
        assert_eq!(enc(&f).len(), enc(&old).len() + 137);
        assert_ne!(f.id(), keyed64(b"MISAKA/Testnet12/first-lead/v3", &[&enc(&f), &enc(&(ORIGIN, SPAN, FROM, PRICE, 1u64, SPAN))]));
        assert!(!Testnet12Fence { exec_history: None, ..f }.valid_history(100));
        assert!(!Testnet12Fence { exec_history: Some(pin), ..old }.valid_history(100));
        assert!(!Testnet12Fence { activation_daa: FROM - SPAN - 1, ..old }.valid_activation());
        assert!(!exec_fence(&p, u64::MAX).valid_activation());
        for bad in [
            ExecHistory { through_daa: FROM, ..pin },
            ExecHistory { through_daa: FROM + 1, ..pin },
            ExecHistory { through_daa: FROM - 100, ..pin },
            ExecHistory { selected_block: Hash64::default(), ..pin },
            ExecHistory { census: Hash64::default(), ..pin },
            ExecHistory { unused_mask: 0x80, ..pin },
        ] {
            let other = Testnet12Fence { exec_history: Some(bad), ..f };
            assert!(!other.valid_history(100));
            assert_ne!(other.id(), f.id());
        }
    }

    #[test]
    fn first_lead_t12_v4_uses_effective_exec_price_and_never_migrates_pending_v3() {
        use crate::palw_tb1::exec_registration::PostFinalPolicy;
        let mut p = palw_t12_shipped_params();
        let f = exec_fence(&p, FROM + 100);
        p.palw_first_lead_t12 = Some(f);
        let price = 444_562_014_000;
        let post = PostFinalPolicy {
            from_daa: f.activation_daa,
            notice_width_daa: 1,
            miner_liability_sompi: price * 4,
            panel_liability_sompi: 1,
            max_reward_sompi: price,
            deferred_award: None,
        };
        p.palw_post_final_policy = Some(post);
        p.sync_palw_bond_budget_v1();
        let PalwConsensusMode::ConsensusV2(bundle) = &p.palw_consensus_mode else { panic!() };
        let mirror = bundle.state.bond_budget().unwrap();
        let card = bundle.state.first_lead_policy.unwrap();
        card.validate(mirror).unwrap();
        assert_eq!((card.dedicated_leads, card.lead_reward, card.dedicated_reward), (1, price, price));
        let book = PalwBondBudgetStateV1::new(ORIGIN, &mirror.policy);
        let state = PalwChainStateV2::genesis();
        assert!(migration(&state, &book, mirror, FIRST, f).unwrap().is_empty());
        assert!(migration(&state, &book, mirror, FIRST, fence(&p)).is_err());
        for bad in [
            None,
            Some(PostFinalPolicy { from_daa: f.activation_daa + 1, ..post }),
            Some(PostFinalPolicy { miner_liability_sompi: 0, ..post }),
            Some(PostFinalPolicy { max_reward_sompi: price - 1, ..post }),
            Some(PostFinalPolicy { max_reward_sompi: price + 1, ..post }),
        ] {
            let mut wrong = p.clone();
            wrong.palw_post_final_policy = bad;
            assert!(policy(&wrong, mirror).is_none());
        }
    }

    #[cfg(feature = "private-integration-config")]
    #[test]
    fn first_exec_requires_the_complete_genesis_allocation_and_original_boundary() {
        let mut params = palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!() };
        let mut mirror = bundle.state.bond_budget().unwrap().clone();
        let public = exec_fence(&params, FROM);
        let isolated = Testnet12Fence { genesis: h(33), ..exec_fence(&params, PRIVATE_EXEC) };
        let legacy = palw_model_bond_allocation_estimate_v1();
        let weekly = PalwModelAllocationPolicyV1::equal_weight_v4();
        mirror.allocation = Some((ORIGIN, legacy.clone()));
        assert!(public.matches_allocation(&params, &mirror));
        mirror.allocation = Some((ORIGIN, weekly.clone()));
        assert!(!public.matches_allocation(&params, &mirror));
        for policy in [legacy.clone(), weekly.clone()] {
            params.palw_model_bond_allocation_v1 = Some(PalwModelBondAllocationFenceV1 {
                activation: ForkActivation::new(PRIVATE_ORIGIN),
                policy: policy.clone(),
            });
            mirror.allocation = Some((PRIVATE_ORIGIN, policy.clone()));
            assert!(isolated.matches_allocation(&params, &mirror));
            mirror.allocation = Some((PRIVATE_ORIGIN + 1, policy.clone()));
            assert!(!isolated.matches_allocation(&params, &mirror));
            mirror.allocation = Some((PRIVATE_ORIGIN, if policy == legacy { weekly.clone() } else { legacy.clone() }));
            assert!(!isolated.matches_allocation(&params, &mirror));
        }
        let configured = params.palw_model_bond_allocation_v1.as_mut().unwrap();
        configured.policy.max_models_per_bond += 1;
        mirror.allocation = Some((PRIVATE_ORIGIN, configured.policy.clone()));
        assert!(!isolated.matches_allocation(&params, &mirror));
        mirror.allocation = None;
        assert!(!isolated.matches_allocation(&params, &mirror));
    }

    #[cfg(feature = "private-integration-config")]
    #[test]
    fn private_exec_starts_at_the_real_epoch_and_cannot_relabel_t12() {
        let p = palw_t12_shipped_params();
        let public = exec_fence(&p, PRIVATE_EXEC);
        assert!(!public.valid_activation());
        assert!(Testnet12Fence::isolated(&p).is_none());
        let f = Testnet12Fence { genesis: h(33), openings: [None; 7], ..public };
        assert!(f.exec_v4());
        let PalwConsensusMode::ConsensusV2(bundle) = &p.palw_consensus_mode else { panic!() };
        let mut mirror = bundle.state.bond_budget().unwrap().clone();
        mirror.from_daa = PRIVATE_ORIGIN;
        mirror.allocation.as_mut().unwrap().0 = PRIVATE_ORIGIN;
        let mut book = PalwBondBudgetStateV1::new(PRIVATE_ORIGIN, &mirror.policy);
        book.roll_epoch_v3(mirror.allocation_at(PRIVATE_ORIGIN).unwrap(), 0, PRIVATE_ORIGIN,
            |_| (0, false), &BTreeMap::new(), |_, amount| amount, &mut vec![]);
        assert!(f.exec_checkpoint_matches(141, Some(&book)));
        assert!(!f.exec_checkpoint_matches(142, Some(&book)));
        book.accrue(1, &mut vec![]);
        first_exec::tick(&mut book, &PalwChainStateV2::genesis(), &mirror, f, 1, 142, None, 1, &mut vec![]).unwrap();
        assert!(!f.exec_checkpoint_matches(141, Some(&book)));
        assert!(f.exec_checkpoint_matches(142, Some(&book)));
        assert!(f.exec_checkpoint_matches(731, Some(&book)));
        assert!(!f.exec_checkpoint_matches(732, Some(&book)));
    }

    #[test]
    fn first_lead_t12_v4_checkpoint_uses_snapshot_epoch_and_never_restarts_migration() {
        let p = palw_t12_shipped_params();
        let f = exec_fence(&p, FROM + 100);
        let PalwConsensusMode::ConsensusV2(bundle) = &p.palw_consensus_mode else { panic!() };
        let mirror = bundle.state.bond_budget().unwrap();
        let mut book = PalwBondBudgetStateV1::new(ORIGIN, &mirror.policy);
        let allocation = mirror.allocation_at(FROM).unwrap();
        book.roll_epoch_v3(allocation, FIRST, FROM, |_| (0, false), &BTreeMap::new(), |_, amount| amount, &mut vec![]);
        let at = f.activation_daa;
        assert!(f.exec_checkpoint_matches(at - 1, Some(&book)));
        assert!(f.exec_checkpoint_matches(0, None));
        assert!(!f.exec_checkpoint_matches(at, None));
        assert!(!f.exec_checkpoint_matches(at, Some(&book)));
        assert!(fence(&p).exec_checkpoint_matches(at, Some(&book)));
        let state = PalwChainStateV2::genesis();
        book.accrue(1, &mut vec![]);
        first_exec::tick(&mut book, &state, mirror, f, 1, at, None, 1, &mut vec![]).unwrap();
        assert!(!f.exec_checkpoint_matches(at - 1, Some(&book)));
        assert!(f.exec_checkpoint_matches(at, Some(&book)));
        assert!(f.exec_checkpoint_matches(FROM + SPAN - 1, Some(&book)));
        assert!(!f.exec_checkpoint_matches(FROM + SPAN, Some(&book)));
        let mut wrong = book.clone();
        wrong.header.allocation.as_mut().unwrap().accrued_sompi = 0;
        assert!(!f.exec_checkpoint_matches(at, Some(&wrong)));
        book.header.allocation.as_mut().unwrap().index += 1;
        assert!(!f.exec_checkpoint_matches(FROM + SPAN, Some(&book)));
    }

    #[test]
    fn first_lead_t12_v4_and_tb1_share_only_same_height_predecessors() {
        use crate::config::params::{CommonRoleReleaseV2, OverrideParams};
        use crate::palw_tb1::{common_role::handover::generation::Rules, mad2_first::FirstEnrollmentV1};
        let (mut prior, enrollment) = crate::palw_tb1::mad2_first::fixture();
        // The test Court pays one sompi. A four-sompi liability is covered
        // by that quote at the fixture's 250-permille export rate.
        prior.palw_post_final_policy.as_mut().unwrap().miner_liability_sompi = 4;
        let stage = FirstEnrollmentV1::new(&prior, enrollment.activation_daa, enrollment.adoption_anchor).unwrap();
        prior.install_mad2_first_activation(stage).unwrap();
        let at = stage.activation_daa + 100;
        let f = exec_fence(&prior, at);
        let mut next = prior.clone();
        next.palw_first_lead_t12 = Some(f);
        next.sync_palw_bond_budget_v1();
        next.validate_palw_v2().unwrap();
        assert_eq!(next.consensus_params_id_at_role_cut(at - 1), prior.consensus_params_id());
        assert_eq!(next.consensus_identity_id(), prior.consensus_identity_id());
        let mut future = prior.clone();
        future.palw_common_role_release_v2 = Some(CommonRoleReleaseV2 {
            genesis: prior.genesis.hash,
            prior_params_id: prior.consensus_params_id(),
            prior_schedule_id: prior.consensus_schedule_id(),
            activation_daa: at + 1,
        });
        let early = exec_fence(&future, at);
        let mut reversed = future.clone();
        reversed.palw_first_lead_t12 = Some(early);
        reversed.sync_palw_bond_budget_v1();
        assert!(!early.valid(&reversed, &future));
        for (delay, base, wrong) in [(0, &prior, &next), (100, &next, &prior)] {
            let rules = Rules {
                prior_params: base.consensus_params_id(),
                prior_schedule: base.consensus_schedule_id(),
                genesis: base.genesis.hash,
                activation_daa: at + delay,
                candidate_intent: false,
                bounded_role_controls: false,
                protected_key_intake: false,
                shared_job_capacity: false,
                edge_commitments: None,
                follow_plan: None,
                receipt_calendar: false,
                restart: None,
                blue_after_result: [[240, 304, 328, 352, 376, 400], [64, 128, 152, 176, 200, 418], [460, 524, 548, 572, 596, 620]],
                daa_after_start: [[100, 110], [112, 120], [160, 185]],
                max_shift: 3,
            };
            let mut combined = next.clone();
            combined.palw_tb1_generation = Some(rules);
            combined.validate_palw_v2().unwrap();
            assert_eq!(combined.consensus_params_id_at_role_cut(at - 1), prior.consensus_params_id());
            assert_eq!(combined.consensus_params_id_at_role_cut(at + delay - 1), rules.prior_params);
            let json = serde_json::to_vec(&OverrideParams::from(combined.clone())).unwrap();
            let loaded = palw_t12_shipped_params().override_params(serde_json::from_slice(&json).unwrap()).unwrap();
            assert_eq!(loaded.consensus_params_id(), combined.consensus_params_id());
            assert_eq!(loaded.consensus_schedule_id(), combined.consensus_schedule_id());
            combined.palw_tb1_generation = Some(Rules { prior_schedule: wrong.consensus_schedule_id(), ..rules });
            assert!(combined.validate_palw_v2().is_err());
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
                candidate_intent: false,
                bounded_role_controls: false,
                protected_key_intake: false,
                shared_job_capacity: false,
                edge_commitments: None,
                follow_plan: None,
                receipt_calendar: false,
                restart: None,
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
        bad.activation_daa = if f.exec_v4() { FROM - 1 } else { FROM };
        assert!(!bad.valid(&next, &prior));
    }
}
