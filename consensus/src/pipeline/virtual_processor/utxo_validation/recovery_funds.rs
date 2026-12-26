//! Private direct-acceptance funding. A valid signature, an address match
//! or an ordinary settlement exception alone cannot release an obligation.
use super::*;
use kaspa_consensus_core::{config::params::Params, pq_accounts::native::recovery_fee::transport_v2::Block as RecoveryBlock};
use std::collections::HashSet;

/// Borrow the same selected state through validation. The host supplies
/// the complete post-declaration DNS view, bridge reservations and current
/// reward id. An unavailable reward prefix never releases market coinbase.
pub(crate) struct RecoveryFunds<'a> {
    parent: BlockHash,
    accepting: BlockHash,
    coins: Box<dyn UtxoView + 'a>,
    filter: BondSpendFilter<'a>,
    principal: &'a HashSet<TransactionOutpoint>,
    reserves: &'a HashSet<TransactionOutpoint>,
    rewards: Option<&'a market_exit::ExitGate>,
    coinbase: TransactionId,
}

impl<'a> RecoveryFunds<'a> {
    pub(in crate::pipeline::virtual_processor::utxo_validation) fn from_prefix(
        ctx: &'a UtxoProcessingContext<'_>,
        header: &Header,
        parent: &'a impl UtxoView,
        dns: &'a ActiveBondView,
        reserves: &'a HashSet<TransactionOutpoint>,
        rewards: Option<&'a market_exit::ExitGate>,
        coinbase: TransactionId,
    ) -> Self {
        Self {
            parent: ctx.selected_parent(),
            accepting: header.hash,
            coins: Box::new(parent.compose(&ctx.mergeset_diff)),
            filter: BondSpendFilter::rooted(
                Some(dns),
                header.daa_score,
                &ctx.palw_v2_locked_bonds,
                &ctx.palw_v2_bond_burns,
                &ctx.palw_escrow_locks,
            ),
            principal: &ctx.gc2_declared_principal,
            reserves,
            rewards,
            coinbase,
        }
    }

    pub(crate) fn check(&self, params: &Params, block: &RecoveryBlock<'_>, tx: &Transaction, entries: &[UtxoEntry]) -> TxResult<()> {
        let filter = self.filter;
        let unavailable = || {
            TxRuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<Self>(
                "isolated recovery funds",
                "wrong accepting context or incomplete native obligations",
            ))
        };
        if self.parent != block.selected.parent()
            || self.accepting != block.block
            || filter.daa_score != block.accepting_daa
            || filter.escrow.is_some_and(|locks| locks.assignment_invalid)
        {
            return Err(unavailable());
        }
        if entries.len() != tx.inputs.len() {
            return Err(TxRuleError::MissingTxOutpoints);
        }
        let profile = params.palw_tx_profile_at(block.accepting_daa);
        let lock = profile.and_then(|p| p.external_lock).map(|p| p.escrow_script());
        let payout = profile.and_then(|p| p.external_payout).map(|p| p.escrow_script());
        let reserved_script =
            |spk: &kaspa_consensus_core::tx::ScriptPublicKey| lock.as_ref() == Some(spk) || payout.as_ref() == Some(spk);
        if tx.outputs.iter().any(|output| reserved_script(&output.script_public_key)) {
            return Err(TxRuleError::PqInputUnauthorized(0));
        }
        for (index, (input, entry)) in tx.inputs.iter().zip(entries).enumerate() {
            let point = &input.previous_outpoint;
            let coin = self.coins.get(point).ok_or(TxRuleError::MissingTxOutpoints)?;
            if coin != *entry {
                return Err(TxRuleError::PqInputUnauthorized(index));
            }
            if filter.locks(point) {
                return Err(TxRuleError::SpendsNonReleasableBond(*point));
            }
            if filter.escrow.is_some_and(|locks| locks.reserved_for_settlement(point)) {
                return Err(TxRuleError::SpendsLockedPalwEscrow(*point));
            }
            if self.reserves.contains(point)
                || self.principal.contains(point)
                || filter.palw_burns.get(point).is_some_and(|amount| *amount > 0)
                || reserved_script(&coin.script_public_key)
            {
                return Err(TxRuleError::PqInputUnauthorized(index));
            }
            if coin.is_coinbase
                && params.palw_tx_profile_at(coin.block_daa_score).is_some()
                && self.rewards.ok_or_else(unavailable)?.holds_coinbase(point.transaction_id, self.coinbase)
            {
                return Err(TxRuleError::PqInputUnauthorized(index));
            }
        }
        Ok(())
    }
}

impl PalwEscrowSpendLocksV1 {
    fn reserved_for_settlement(&self, point: &TransactionOutpoint) -> bool {
        self.provisional.contains(point)
            || self.protected_outpoints.contains(point)
            || self.rows.contains_key(point)
            || self.assignment.contains_key(point)
            || self.assignment_prover.contains_key(point)
            || self.positive_case.contains_key(point)
    }
}

#[cfg(test)]
pub(crate) struct FundingFixture {
    ctx: UtxoProcessingContext<'static>,
    header: Header,
    dns: ActiveBondView,
    reserves: HashSet<TransactionOutpoint>,
}

#[cfg(test)]
impl FundingFixture {
    pub(crate) fn new(block: &RecoveryBlock<'_>) -> Self {
        let parent = block.selected.parent();
        let data = GhostdagData::new_with_selected_parent(parent, 1);
        let ctx = UtxoProcessingContext::new(std::sync::Arc::new(data).into(), MuHash::new());
        let mut header = Header::from_precomputed_hash(block.block, vec![parent]);
        header.daa_score = block.accepting_daa;
        Self { ctx, header, dns: ActiveBondView::new(), reserves: HashSet::new() }
    }

    pub(crate) fn at<'a>(&'a self, parent: &'a impl UtxoView) -> RecoveryFunds<'a> {
        RecoveryFunds::from_prefix(&self.ctx, &self.header, parent, &self.dns, &self.reserves, None, TransactionId::default())
    }
    pub(crate) fn lock(&mut self, point: TransactionOutpoint) {
        self.ctx.palw_v2_locked_bonds.insert(point);
    }
    pub(crate) fn protect(&mut self, point: TransactionOutpoint) {
        self.ctx.palw_escrow_locks.protected_outpoints.insert(point);
    }
    // Starting with two spendable inputs, alter only the second one's
    // obligations. The selected account view continues to say it is free.
    pub(crate) fn check_second_input(
        &mut self,
        params: &Params,
        block: &RecoveryBlock<'_>,
        coins: &impl UtxoView,
        tx: &PopulatedTransaction<'_>,
    ) {
        let point = tx.tx.inputs[1].previous_outpoint;
        let check = |f: &Self| f.at(coins).check(params, block, tx.tx, &tx.entries);
        assert!(check(self).is_ok());
        self.reserves.insert(point);
        assert!(matches!(check(self), Err(TxRuleError::PqInputUnauthorized(1))));
        self.reserves.clear();
        self.ctx.palw_v2_bond_burns.insert(point, 1);
        assert!(matches!(check(self), Err(TxRuleError::PqInputUnauthorized(1))));
        self.ctx.palw_v2_bond_burns.clear();
        self.ctx.gc2_declared_principal.insert(point);
        assert!(matches!(check(self), Err(TxRuleError::PqInputUnauthorized(1))));
        self.ctx.gc2_declared_principal.clear();
        self.ctx.palw_escrow_locks.provisional.insert(point);
        assert!(matches!(check(self),Err(TxRuleError::SpendsLockedPalwEscrow(id)) if id==point));
        self.ctx.palw_escrow_locks.provisional.clear();
        self.ctx.palw_escrow_locks.assignment_invalid = true;
        assert!(matches!(check(self), Err(TxRuleError::LocalNativeCapacityUnavailable(_))));
        self.ctx.palw_escrow_locks.assignment_invalid = false;
        self.ctx.mergeset_diff.remove.insert(point, tx.entries[1].clone());
        assert!(matches!(check(self), Err(TxRuleError::MissingTxOutpoints)));
        self.ctx.mergeset_diff.remove.clear();
        self.header.daa_score += 1;
        assert!(matches!(check(self), Err(TxRuleError::LocalNativeCapacityUnavailable(_))));
        self.header.daa_score -= 1;
        assert!(check(self).is_ok());
    }
}
