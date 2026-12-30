//! Read-only selection of an ordinary fee input. The signed transaction
//! remains subject to normal acceptance, including changes since this read.
use super::*;
use kaspa_consensus_core::{
    config::params::Params, dns_finality::StakeBondRecord, palw_positive_source_read_v2::PositiveSourceReadErrorV2 as E,
    palw_state_v2::PalwChainStateV2, tx::ScriptPublicKey,
};

pub(super) fn dns_locked(bond: &StakeBondRecord, now: u64) -> bool {
    effective_bond_status(bond, now) != BondStatus::Unbonding || bond_release_daa_score(bond).is_none_or(|release| now < release)
}

pub(super) fn reserved_script(params: &Params, now: u64) -> impl Fn(&ScriptPublicKey) -> bool {
    let profile = params.palw_tx_profile_at(now);
    let lock = profile.and_then(|p| p.external_lock).map(|p| p.escrow_script());
    let payout = profile.and_then(|p| p.external_payout).map(|p| p.escrow_script());
    move |spk| lock.as_ref() == Some(spk) || payout.as_ref() == Some(spk)
}

impl UtxoProcessingContext<'_> {
    fn ordinary_fee_free(&self, point: &TransactionOutpoint) -> Result<bool, E> {
        if self.palw_escrow_locks.assignment_invalid {
            return Err(E::Unavailable);
        }
        Ok(!self.palw_v2_locked_bonds.contains(point)
            && !self.gc2_declared_principal.contains(point)
            && !self.palw_v2_bond_burns.get(point).is_some_and(|n| *n > 0)
            && !self.palw_escrow_locks.reserved_for_settlement(point)
            && !self.moe3_reserve_debits.iter().any(|r| r.outpoint == *point)
            && !self.moe3_market_burn.as_ref().is_some_and(|r| r.outpoint == *point)
            && !self.moe3_service_debit.as_ref().is_some_and(|r| r.outpoint == *point))
    }
}

impl VirtualStateProcessor {
    pub(in crate::pipeline::virtual_processor) fn ordinary_source_fee_allowed(
        &self,
        ctx: &UtxoProcessingContext<'_>,
        state: &PalwChainStateV2,
        now: u64,
        point: TransactionOutpoint,
        coin: &UtxoEntry,
        dns: Option<&StakeBondRecord>,
        coinbase: Option<TransactionId>,
    ) -> Result<bool, E> {
        let params = &self.native_redemption_params_v33;
        if !ctx.ordinary_fee_free(&point)?
            || dns.is_some_and(|b| dns_locked(b, now))
            || crate::pipeline::virtual_processor::processor::deposit_lock_record(coin).is_some()
            || reserved_script(params, now)(&coin.script_public_key)
        {
            return Ok(false);
        }
        if coin.is_coinbase && params.palw_tx_profile_at(coin.block_daa_score).is_some() {
            let policy = params.palw_tx_profile_at(now).ok_or(E::Unavailable)?;
            let gate = market_exit::ExitGate::prepare(
                self,
                ctx.selected_parent(),
                Some(state),
                params.isolated_gc2_profile_at(now),
                policy.market.max_blocks,
            )
            .map_err(|_| E::Unavailable)?;
            gate.validated_bound(self).map_err(|_| E::Unavailable)?.ok_or(E::Unavailable)?;
            if gate.holds_coinbase(point.transaction_id, coinbase.ok_or(E::Unavailable)?) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_fee_never_borrows_reserved_principal_or_the_amount_owed_as_burn() {
        let raw = GhostdagData::new_with_selected_parent(BlockHash::from_u64_word(71), 1);
        let mut ctx = UtxoProcessingContext::new((&raw).into(), MuHash::new());
        let p = TransactionOutpoint::new(BlockHash::from_u64_word(42), 2);
        assert_eq!(ctx.ordinary_fee_free(&p), Ok(true));
        ctx.gc2_declared_principal.insert(p);
        assert_eq!(ctx.ordinary_fee_free(&p), Ok(false));
        ctx.gc2_declared_principal.clear();
        ctx.palw_v2_locked_bonds.insert(p);
        assert_eq!(ctx.ordinary_fee_free(&p), Ok(false));
        ctx.palw_v2_locked_bonds.clear();
        ctx.palw_v2_bond_burns.insert(p, 1);
        assert_eq!(ctx.ordinary_fee_free(&p), Ok(false));
        ctx.palw_v2_bond_burns.clear();
        ctx.palw_escrow_locks.protected_outpoints.insert(p);
        assert_eq!(ctx.ordinary_fee_free(&p), Ok(false));
        ctx.palw_escrow_locks.protected_outpoints.clear();
        ctx.palw_escrow_locks.assignment_invalid = true;
        assert_eq!(ctx.ordinary_fee_free(&p), Err(E::Unavailable));
    }
}
