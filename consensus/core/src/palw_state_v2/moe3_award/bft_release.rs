//! Local archive eligibility only. A missing service plan at the original
//! source leaves its leg in the native remainder. It creates no later claim.
use super::*;
use crate::{config::params::Params, palw_tb1::mad2_admission::service::PERIOD_DAA};

impl PalwChainStateV2 {
    pub(in crate::palw_state_v2) fn unassigned_bft_retained(
        &self,
        params: &Params,
        claim: Hash64,
        receipt: &AwardReceipt,
        funding: &IssuedFunding,
    ) -> Result<bool, PalwStateV2Error> {
        let bad = PalwStateV2Error::DeltaMismatch;
        if !params.restricted_model_authority_at(funding.source_daa)
            || funding.expiry_close_slot.is_none()
            || receipt.bft_paid
            || receipt.bft == 0
            || receipt.market_terminal.is_none()
            || receipt.gross_atoms == 0
            || receipt.unallocated_cash != 0
        {
            return Ok(false);
        }
        receipt.check_conservation().map_err(bad)?;
        let Some(route) = self.kernel_route.as_ref() else { return Ok(false) };
        let key = super::super::bmr1::qf1::award_service_key(claim.as_byte_slice());
        let binding = route
            .aux
            .get(&(TABLE, key))
            .map(|raw| borsh::from_slice::<(Hash64, u64)>(raw))
            .transpose()
            .map_err(|_| bad("invalid service period binding"))?;
        let policy = params.palw_bmr1_policy.filter(|p| funding.source_daa >= p.from_daa);
        let period = match policy {
            Some(p) => p.period(funding.source_daa).ok_or(bad("invalid award service period"))?,
            None => funding.source_daa / PERIOD_DAA,
        };
        if binding != policy.map(|p| (p.id(), period))
            || self.read_bmr1_service_plan(policy, period)?.is_some()
            || self.moe3_due_reserve_debits().map_err(bad)?.iter().any(|d| d.reference.claim == claim)
            || self.moe3_due_service_debit().map_err(bad)?.is_some_and(|d| d.reference.claim == claim)
        {
            return Ok(false);
        }
        if let Some(view) = self.moe3_deferred_custody_view(claim)? {
            return Ok(view.phase == DeferredCustodyPhase::MarketFilled
                && view.maturity.is_some()
                && view.market_reserve.is_some()
                && view.original_funding == funding.outpoint
                && view.source_daa == funding.source_daa
                && !view.bft_plan_present
                && view.retained.bft == receipt.bft
                && view.remainder.is_some_and(|(_, amount)| amount >= receipt.bft));
        }
        let service = market_expiry::ServiceDebit::from_native_award(route, claim, receipt, funding).map_err(bad)?;
        let reserve = market_expiry::ReserveDebit::from_award(service, receipt).map_err(bad)?;
        Ok(reserve.remainder_output().is_some_and(|(_, amount)| amount >= receipt.bft))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
        palw_tb1::{mad2_admission::service::Plan, mad2_profile::t12::Fence},
        tx::TransactionOutpoint,
    };

    #[test]
    fn autonomous_archive_only_accepts_a_filled_remainder_with_no_original_plan() {
        let id = Hash64::from_u64_word;
        let claim = id(1);
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(2), id(3)), None, Default::default()));
        let (mut params, enrollment) = crate::palw_tb1::mad2_first::fixture();
        params.install_mad2_first_activation(enrollment).unwrap();
        let at = enrollment.activation_daa + 100;
        params.palw_t12_model_authority = Some(Fence {
            genesis: params.genesis.hash,
            activation_daa: at,
            prior_params: params.consensus_params_id(),
            prior_schedule: params.consensus_schedule_id(),
        });
        params.validate_palw_v2().unwrap();
        let funding = IssuedFunding {
            outpoint: TransactionOutpoint::new(id(4), 1),
            output_value: 103,
            attempt: [4; 32],
            source_daa: at,
            expiry_close_slot: Some((id(8), 3)),
        };
        let receipt = AwardReceipt {
            source: id(2),
            block: id(3),
            work: id(4),
            model: id(5),
            reservation: id(6),
            miner: PalwBondKeyV2(TransactionOutpoint::new(id(7), 0)),
            coinbase: 100,
            purchase: 70,
            lp_cash: 20,
            panel: 5,
            bft: 5,
            bft_authority: id(10),
            bft_paid: false,
            deadline: at + 10,
            market_terminal: Some(id(11)),
            unallocated_cash: 0,
            gross_atoms: 700,
            lp_atoms: 200,
            miner_atoms: 500,
        };
        use crate::palw_state_v2::bmr1::qf1::{award_service_key, service_key};
        let policy = params.palw_bmr1_policy.unwrap();
        let period = policy.period(at).unwrap();
        let retained =
            |s: &PalwChainStateV2, a: &AwardReceipt, f: IssuedFunding| s.unassigned_bft_retained(&params, claim, a, &f).unwrap();
        assert!(!retained(&state, &receipt, funding));
        let binding = (TABLE, award_service_key(claim.as_byte_slice()));
        state.kernel_route.as_mut().unwrap().aux.insert(binding, borsh::to_vec(&(policy.id(), period)).unwrap());
        assert!(retained(&state, &receipt, funding));
        assert!(!retained(&state, &receipt, IssuedFunding { source_daa: at - 1, ..funding }));
        assert!(!retained(&state, &receipt, IssuedFunding { expiry_close_slot: None, ..funding }));
        assert!(!retained(&state, &AwardReceipt { market_terminal: None, ..receipt.clone() }, funding));
        let plan = Plan { parent: id(12), period, payees: vec![id(13)] };
        let key = (TABLE, service_key(policy.id(), period));
        state.kernel_route.as_mut().unwrap().aux.insert(key.clone(), borsh::to_vec(&(receipt.bft_authority, plan)).unwrap());
        assert!(!retained(&state, &receipt, funding));
        state.kernel_route.as_mut().unwrap().aux.remove(&key);
        assert!(retained(&state, &receipt, funding));
    }
}
