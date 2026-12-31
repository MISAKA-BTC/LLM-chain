//! Private accounting projection for a block owner's pre-authorized MOE3 issuance.
//! The source is the selected block, never an arbitrary per-model settlement ID.
//! This does not grant eligibility, assign public wire tags, or issue currency.
use super::{Allocation, MarketAmounts, MarketQuote, QuoteLimits, Refusal, allocate_coinbase};
use crate::{Hash64, palw_state_v2::PalwChainStateV2};
use borsh::{BorshDeserialize, BorshSerialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, BorshSerialize, BorshDeserialize)]
pub enum VerificationRole {
    Panel,
    /// Historical checkpoint role. New source reservations pay Panel assignments only.
    GateC,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReservationError {
    MissingSource,
    SourceAlreadyAllocated,
    SourceMismatch,
    VerificationPlanMismatch,
    UnknownModel,
    Accounting(Refusal),
}

/// A service reservation is not a payout. An absent plan keeps the full
/// verification pool reserved pending authenticated assignments.
#[derive(Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct SourceTerms {
    source: Hash64,
    state_root: Hash64,
    coinbase: u128,
    subsidy: u64,
    weights: Vec<(Hash64, u128)>,
    verification_plan: Option<BTreeMap<(VerificationRole, Hash64), u128>>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SourceReservation {
    terms: SourceTerms,
    allocation: Allocation,
}

impl SourceTerms {
    fn resolve(self) -> Result<SourceReservation, ReservationError> {
        let allocation = allocate_coinbase(self.coinbase, self.subsidy.into(), &self.weights).map_err(ReservationError::Accounting)?;
        if let Some(plan) = &self.verification_plan {
            let total = plan.values().try_fold(0u128, |sum, &amount| sum.checked_add(amount));
            if total != Some(allocation.verification) {
                return Err(ReservationError::VerificationPlanMismatch);
            }
        }
        Ok(SourceReservation { terms: self, allocation })
    }
}

impl SourceReservation {
    pub fn source_point(&self) -> (Hash64, Hash64) {
        (self.terms.source, self.terms.state_root)
    }
    pub fn coinbase(&self) -> u128 {
        self.terms.coinbase
    }
    pub fn allocation(&self) -> &Allocation {
        &self.allocation
    }
    pub fn verification_plan(&self) -> Option<&BTreeMap<(VerificationRole, Hash64), u128>> {
        self.terms.verification_plan.as_ref()
    }

    /// Repricing/refusing a reserved leg has no access to change either service pool.
    pub fn quote_market(
        &self,
        model: Hash64,
        market: &MarketAmounts,
        limits: QuoteLimits,
    ) -> Result<Option<MarketQuote>, ReservationError> {
        let budget = self.allocation.models.get(&model).ok_or(ReservationError::UnknownModel)?;
        market.quote(*budget, limits).map_err(ReservationError::Accounting)
    }

    pub fn checkpoint_len(&self) -> std::io::Result<usize> {
        borsh::object_length(&self.terms)
    }

    /// One row per source; a snapshot writer can persist only the changed row.
    /// The owner retains the digest with its authenticated branch checkpoint.
    pub fn checkpoint(&self) -> (Hash64, Vec<u8>) {
        let bytes = borsh::to_vec(&self.terms).expect("MOE3 reservation serializes");
        (row_digest(&bytes), bytes)
    }
}

fn row_digest(bytes: &[u8]) -> Hash64 {
    let digest = blake2b_simd::Params::new().hash_length(64).key(b"MISAKA/private/MOE3/reservation/v1").hash(bytes);
    Hash64::from_bytes(*digest.as_array())
}

#[derive(Default)]
pub struct ReservationBook {
    rows: BTreeMap<Hash64, SourceReservation>,
}

impl ReservationBook {
    pub fn get(&self, source: Hash64) -> Option<&SourceReservation> {
        self.rows.get(&source)
    }

    /// The owner supplies the portion of ordinary issuance already authenticated
    /// for this profile, the precommitted weights and optional verified service plan.
    pub fn reserve(
        &mut self,
        state: &PalwChainStateV2,
        coinbase: u128,
        weights: &[(Hash64, u128)],
        verification: Option<&[(VerificationRole, Hash64, u128)]>,
    ) -> Result<(), ReservationError> {
        let ceiling = state.last_point().ok_or(ReservationError::MissingSource)?.subsidy;
        self.reserve_with_limit(state, coinbase, ceiling, weights, verification)
    }

    /// New minimal Jobs already authenticated C from their original CCU and
    /// fee contract. The legacy block-schedule metadata is not that issuance
    /// ceiling. This remains an accounting projection, never a mint permit.
    pub(crate) fn reserve_minimal_review(
        &mut self,
        state: &PalwChainStateV2,
        quote: &crate::palw_state_v2::minimal_review_fee::MinimalReviewRewardQuoteV1,
        model: Hash64,
    ) -> Result<(), ReservationError> {
        let original = state
            .minimal_review_original_offer(quote.claim)
            .map_err(|_| ReservationError::SourceMismatch)?
            .ok_or(ReservationError::SourceMismatch)?;
        if original.id() != quote.offer
            || original.offer.job.quote.model != model
            || state.minimal_review_reward_quote(quote.claim, quote.nominal_sompi).map_err(|_| ReservationError::SourceMismatch)?
                != Some(*quote)
        {
            return Err(ReservationError::SourceMismatch);
        }
        self.reserve_with_limit(state, u128::from(quote.nominal_sompi), quote.nominal_sompi, &[(model, 1)], None)
    }

    fn reserve_with_limit(
        &mut self,
        state: &PalwChainStateV2,
        coinbase: u128,
        ceiling: u64,
        weights: &[(Hash64, u128)],
        verification: Option<&[(VerificationRole, Hash64, u128)]>,
    ) -> Result<(), ReservationError> {
        let point = state.last_point().ok_or(ReservationError::MissingSource)?;
        if self.rows.contains_key(&point.block) {
            return Err(ReservationError::SourceAlreadyAllocated);
        }
        let mut weights = weights.to_vec();
        weights.sort_unstable_by_key(|&(id, _)| id);
        let verification_plan = if let Some(assignments) = verification {
            let mut plan = BTreeMap::new();
            for &(role, recipient, amount) in assignments {
                if role != VerificationRole::Panel || plan.insert((role, recipient), amount).is_some() {
                    return Err(ReservationError::VerificationPlanMismatch);
                }
            }
            Some(plan)
        } else {
            None
        };
        let row = SourceTerms {
            source: point.block,
            state_root: state.state_root(),
            // The byte layout is unchanged. For explicitly versioned minimal
            // contracts the authenticated ceiling is original nominal C.
            subsidy: ceiling,
            coinbase,
            weights,
            verification_plan,
        }
        .resolve()?;
        if coinbase > 0 {
            self.rows.insert(point.block, row);
        }
        Ok(())
    }

    /// The checkpoint supplies the original source and native root, even after
    /// its full block body has been pruned.
    pub fn restore_source(
        &mut self,
        source: Hash64,
        source_root: Hash64,
        expected_digest: Hash64,
        bytes: &[u8],
    ) -> Result<(), ReservationError> {
        if self.rows.contains_key(&source) {
            return Err(ReservationError::SourceAlreadyAllocated);
        }
        if row_digest(bytes) != expected_digest {
            return Err(ReservationError::SourceMismatch);
        }
        let terms: SourceTerms = borsh::from_slice(bytes).map_err(|_| ReservationError::SourceMismatch)?;
        if terms.source != source
            || terms.state_root != source_root
            || terms.coinbase == 0
            || !terms.weights.windows(2).all(|pair| pair[0].0 < pair[1].0)
        {
            return Err(ReservationError::SourceMismatch);
        }
        self.rows.insert(source, terms.resolve()?);
        Ok(())
    }

    /// The owning fold disconnects later effects before their source reservation.
    pub fn disconnect_source(&mut self, state: &PalwChainStateV2, expected_digest: Hash64) -> Result<(), ReservationError> {
        let point = state.last_point().ok_or(ReservationError::MissingSource)?;
        let row = self.rows.get(&point.block).ok_or(ReservationError::MissingSource)?;
        if row.terms.state_root != state.state_root() || row.checkpoint().0 != expected_digest {
            return Err(ReservationError::SourceMismatch);
        }
        self.rows.remove(&point.block);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_structurally_valid_minimal_quote_cannot_replace_native_ccu_authority() {
        use crate::palw_state_v2::minimal_review_fee::MinimalReviewRewardQuoteV1;
        let h = Hash64::from_u64_word;
        let q = MinimalReviewRewardQuoteV1 {
            version: 2,
            offer: h(1),
            claim: h(2),
            payer: h(3),
            fee_finalization: h(4),
            nominal_sompi: 100,
            panel_budget_sompi: 5,
            paid_service_sompi: 2,
            reimbursement_sompi: 2,
            unissued_sompi: 3,
            issued_sompi: 97,
        };
        q.validate().unwrap();
        assert_eq!(
            ReservationBook::default().reserve_minimal_review(&PalwChainStateV2::genesis(), &q, h(5)),
            Err(ReservationError::SourceMismatch)
        );
        let legacy = SourceTerms {
            source: h(1),
            state_root: h(2),
            coinbase: 101,
            subsidy: 100,
            weights: vec![(h(3), 1)],
            verification_plan: None,
        };
        assert_eq!(legacy.resolve(), Err(ReservationError::Accounting(Refusal::OutsideQuote)));
    }

    #[test]
    fn moe3_restores_authenticated_gate_c_plan_from_an_old_source() {
        let id = Hash64::from_u64_word;
        let terms = SourceTerms {
            source: id(1),
            state_root: id(2),
            coinbase: 100,
            subsidy: 100,
            weights: vec![(id(3), 1)],
            verification_plan: Some(BTreeMap::from([((VerificationRole::GateC, id(4)), 5)])),
        };
        let bytes = borsh::to_vec(&terms).unwrap();
        let mut book = ReservationBook::default();
        book.restore_source(terms.source, terms.state_root, row_digest(&bytes), &bytes).unwrap();
        assert_eq!(book.get(terms.source).unwrap().verification_plan(), terms.verification_plan.as_ref());
    }
}

impl SourceReservation {
    /// Check the signed pre-draw ceilings and price impact at execution. The
    /// slippage reference is the same purchase budget against the signed anchor.
    pub fn quote_signed(
        &self,
        offer: &crate::palw_model_market_v1::moe2::settlement::Moe2PreDrawQuote,
        anchor: &MarketAmounts,
        live: &MarketAmounts,
    ) -> Result<MarketQuote, ReservationError> {
        use crate::palw_model_market_v1::moe2::Moe2WorkerPlan;
        use kaspa_math::Uint512;
        let outside = ReservationError::Accounting(Refusal::OutsideQuote);
        let limits = offer.limits;
        if offer.plan != Moe2WorkerPlan::Moe3Atoms
            || self.coinbase() > u128::from(limits.max_reward)
            || offer.price_limits.max_output_slippage_bps > 10_000
            || anchor.virtual_cash != live.virtual_cash
            || anchor.issued != live.issued
        {
            return Err(outside);
        }
        let bounds = QuoteLimits {
            max_purchase: limits.max_purchase_sompi.into(),
            max_lp_cash: limits.max_lp_sompi.into(),
            min_miner_atoms: limits.min_out.into(),
            max_gross_atoms: limits.max_purchase_units.into(),
            max_lp_atoms: limits.max_lp_units.into(),
            expected_gross_atoms: None,
        };
        let budget = *self.allocation.models.get(&offer.model).ok_or(ReservationError::UnknownModel)?;
        let reference = anchor
            .quote(budget, QuoteLimits { min_miner_atoms: 0, max_gross_atoms: u128::MAX, max_lp_atoms: u128::MAX, ..bounds })
            .map_err(ReservationError::Accounting)?
            .ok_or(ReservationError::Accounting(Refusal::LiquidityDust))?;
        let trade = self.quote_market(offer.model, live, bounds)?.ok_or(ReservationError::Accounting(Refusal::LiquidityDust))?;
        let wide = Uint512::from_u128;
        let bps = wide(10_000);
        let slippage = wide(10_000 - u128::from(offer.price_limits.max_output_slippage_bps));
        let premium = wide(10_000 + u128::from(offer.price_limits.max_purchase_impact_bps));
        let x = live.effective_reserve().map_err(ReservationError::Accounting)?;
        if wide(trade.gross_atoms) * bps < wide(reference.gross_atoms) * slippage
            || wide(budget.purchase()) * wide(live.inventory) * bps > wide(trade.gross_atoms) * wide(x) * premium
        {
            return Err(outside);
        }
        Ok(trade)
    }
}
