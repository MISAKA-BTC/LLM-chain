//! Private direct-acceptance funding. A valid signature, an address match
//! or an ordinary settlement exception alone cannot release an obligation.
use super::*;
pub(super) mod preflight;
use kaspa_consensus_core::{config::params::Params, pq_accounts::native::recovery_fee::transport_v2::Block as RecoveryBlock};
use std::collections::HashSet;

/// Private, non-serializable witness of the exact native input check.
/// A historical balance or a local journal cannot construct this object.
pub(crate) struct CheckedInputs {
    genesis: BlockHash,
    params_id: kaspa_consensus_core::Hash,
    parent: BlockHash,
    accepting: BlockHash,
    daa: u64,
    signed: BlockHash,
    index: usize,
    entries: Vec<UtxoEntry>,
}

pub(crate) struct RecoveryFunds<'a>(Source<'a>);

enum Source<'a> {
    Current(Live<'a>),
    Retained(&'a CheckedInputs),
}

impl CheckedInputs {
    pub(crate) fn reopen(&self, index: usize) -> std::io::Result<RecoveryFunds<'_>> {
        if self.index != index {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok(RecoveryFunds(Source::Retained(self)))
    }
}

impl<'a> RecoveryFunds<'a> {
    pub(in crate::pipeline::virtual_processor::utxo_validation) fn from_prefix(
        ctx: &'a UtxoProcessingContext<'_>,
        accepting: BlockHash,
        daa: u64,
        parent: &'a impl UtxoView,
        dns: &'a ActiveBondView,
        rewards: Option<&'a market_exit::ExitGate>,
    ) -> Self {
        Self(Source::Current(Live::from_prefix(ctx, accepting, daa, parent, dns, rewards)))
    }

    pub(crate) fn check(&self, params: &Params, block: &RecoveryBlock<'_>, tx: &Transaction, entries: &[UtxoEntry]) -> TxResult<()> {
        match &self.0 {
            Source::Current(live) => live.check(params, block, tx, entries),
            Source::Retained(row) => {
                if row.genesis != params.genesis.hash
                    || row.params_id != params.consensus_params_id()
                    || row.parent != block.selected.parent()
                    || row.accepting != block.block
                    || row.daa != block.accepting_daa
                    || row.daa != block.containing_daa
                    || row.entries.as_slice() != entries
                    || !tx.id_is_current()
                    || row.signed != kaspa_consensus_core::hashing::tx::hash(tx)
                {
                    return Err(TxRuleError::PqInputUnauthorized(0));
                }
                Ok(())
            }
        }
    }

    fn inputs(&self, params: &Params, tx: &Transaction, entries: Option<&[UtxoEntry]>) -> TxResult<()> {
        let Source::Current(live) = &self.0 else { return Err(TxRuleError::PqInputUnauthorized(0)) };
        live.inputs(params, tx, entries)
    }

    fn retain(&self, params: &Params, tx: &Transaction, index: usize) -> TxResult<CheckedInputs> {
        let Source::Current(live) = &self.0 else { return Err(TxRuleError::PqInputUnauthorized(0)) };
        if index == 0 || tx.inputs.len() > params.max_tx_inputs {
            return Err(TxRuleError::PqInputUnauthorized(0));
        }
        let entries = tx
            .inputs
            .iter()
            .map(|input| live.coins.get(&input.previous_outpoint).ok_or(TxRuleError::MissingTxOutpoints))
            .collect::<TxResult<Vec<_>>>()?;
        live.inputs(params, tx, Some(&entries))?;
        Ok(CheckedInputs {
            genesis: params.genesis.hash,
            params_id: params.consensus_params_id(),
            parent: live.parent,
            accepting: live.accepting,
            daa: live.filter.daa_score,
            signed: kaspa_consensus_core::hashing::tx::hash(tx),
            index,
            entries,
        })
    }
}

/// Borrow the same selected state through validation. The host supplies
/// the complete post-declaration DNS view and reward confirmation window.
/// Resolve bridge locks from actual coins, never from the virtual tip index.
struct Live<'a> {
    parent: BlockHash,
    accepting: BlockHash,
    coins: Box<dyn UtxoView + 'a>,
    filter: BondSpendFilter<'a>,
    principal: &'a HashSet<TransactionOutpoint>,
    funding_point: Option<(BlockHash, BlockHash, u64)>,
    reserves: &'a [kaspa_consensus_core::palw_state_v2::moe3_award::market_expiry::ReserveDebit],
    service: Option<TransactionOutpoint>,
    expiry: Option<TransactionOutpoint>,
    rewards: Option<&'a market_exit::ExitGate>,
    coinbase: Option<TransactionId>,
}

impl<'a> Live<'a> {
    pub(in crate::pipeline::virtual_processor::utxo_validation) fn from_prefix(
        ctx: &'a UtxoProcessingContext<'_>,
        accepting: BlockHash,
        daa: u64,
        parent: &'a impl UtxoView,
        dns: &'a ActiveBondView,
        rewards: Option<&'a market_exit::ExitGate>,
    ) -> Self {
        Self {
            parent: ctx.selected_parent(),
            accepting,
            coins: Box::new(parent.compose(&ctx.mergeset_diff)),
            filter: BondSpendFilter::rooted(
                Some(dns),
                daa,
                &ctx.palw_v2_locked_bonds,
                &ctx.palw_v2_bond_burns,
                &ctx.palw_escrow_locks,
            ),
            principal: &ctx.gc2_declared_principal,
            funding_point: ctx.recovery_funding_point,
            reserves: &ctx.moe3_reserve_debits,
            service: ctx.moe3_service_debit.map(|row| row.outpoint),
            expiry: ctx.moe3_market_burn.map(|row| row.outpoint),
            rewards,
            coinbase: ctx.accepted_tx_ids.first().copied(),
        }
    }

    pub(crate) fn check(&self, params: &Params, block: &RecoveryBlock<'_>, tx: &Transaction, entries: &[UtxoEntry]) -> TxResult<()> {
        if self.parent != block.selected.parent() || self.accepting != block.block || self.filter.daa_score != block.accepting_daa {
            return Err(TxRuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<Self>(
                "isolated recovery funds",
                "wrong accepting context",
            )));
        }
        self.inputs(params, tx, Some(entries))
    }

    fn inputs(&self, params: &Params, tx: &Transaction, entries: Option<&[UtxoEntry]>) -> TxResult<()> {
        let filter = self.filter;
        let unavailable = || {
            TxRuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<Self>(
                "isolated recovery funds",
                "incomplete native obligations",
            ))
        };
        let coinbase = self.coinbase.ok_or_else(unavailable)?;
        if self.funding_point != Some((self.parent, self.accepting, filter.daa_score))
            || filter.escrow.is_some_and(|locks| locks.assignment_invalid)
        {
            return Err(unavailable());
        }
        if tx.inputs.is_empty()
            || tx.inputs.len() > params.max_tx_inputs
            || tx.outputs.len() > params.max_tx_outputs
            || entries.is_some_and(|rows| rows.len() != tx.inputs.len())
        {
            return Err(TxRuleError::MissingTxOutpoints);
        }
        let profile = params.palw_tx_profile_at(filter.daa_score);
        let lock = profile.and_then(|p| p.external_lock).map(|p| p.escrow_script());
        let payout = profile.and_then(|p| p.external_payout).map(|p| p.escrow_script());
        let reserved_script =
            |spk: &kaspa_consensus_core::tx::ScriptPublicKey| lock.as_ref() == Some(spk) || payout.as_ref() == Some(spk);
        // Test the output keys against the very same prefix as the debit.
        // A missing change entry in the sponsor's local view is insufficient.
        if !tx.id_is_current()
            || tx.outputs.iter().enumerate().any(|(index, output)| {
                reserved_script(&output.script_public_key)
                    || u32::try_from(index)
                        .ok()
                        .is_none_or(|index| self.coins.get(&TransactionOutpoint::new(tx.id(), index)).is_some())
            })
        {
            return Err(TxRuleError::PqInputUnauthorized(0));
        }
        let mut seen = HashSet::new();
        for (index, input) in tx.inputs.iter().enumerate() {
            let point = &input.previous_outpoint;
            let coin = self.coins.get(point).ok_or(TxRuleError::MissingTxOutpoints)?;
            if !seen.insert(*point)
                || coin.block_daa_score > filter.daa_score
                || (coin.is_coinbase && filter.daa_score - coin.block_daa_score < params.coinbase_maturity())
                || entries.is_some_and(|rows| coin != rows[index])
            {
                return Err(TxRuleError::PqInputUnauthorized(index));
            }
            if filter.locks(point) {
                return Err(TxRuleError::SpendsNonReleasableBond(*point));
            }
            if filter.escrow.is_some_and(|locks| locks.reserved_for_settlement(point)) {
                return Err(TxRuleError::SpendsLockedPalwEscrow(*point));
            }
            if self.reserves.iter().any(|row| row.outpoint == *point)
                || self.service == Some(*point)
                || self.expiry == Some(*point)
                || crate::pipeline::virtual_processor::processor::deposit_lock_record(&coin).is_some()
                || self.principal.contains(point)
                || filter.palw_burns.get(point).is_some_and(|amount| *amount > 0)
                || reserved_script(&coin.script_public_key)
            {
                return Err(TxRuleError::PqInputUnauthorized(index));
            }
            if coin.is_coinbase
                && params.palw_tx_profile_at(coin.block_daa_score).is_some()
                && self.rewards.ok_or_else(unavailable)?.holds_coinbase(point.transaction_id, coinbase)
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
}

#[cfg(test)]
impl FundingFixture {
    pub(crate) fn new(block: &RecoveryBlock<'_>) -> Self {
        let parent = block.selected.parent();
        let data = GhostdagData::new_with_selected_parent(parent, 1);
        let mut ctx = UtxoProcessingContext::new(std::sync::Arc::new(data).into(), MuHash::new());
        let mut header = Header::from_precomputed_hash(block.block, vec![parent]);
        header.daa_score = block.accepting_daa;
        ctx.recovery_funding_point = Some((parent, header.hash, header.daa_score));
        ctx.accepted_tx_ids.push(BlockHash::from_u64_word(9000));
        Self { ctx, header, dns: ActiveBondView::new() }
    }

    pub(crate) fn at<'a>(&'a self, parent: &'a impl UtxoView) -> RecoveryFunds<'a> {
        RecoveryFunds::from_prefix(&self.ctx, self.header.hash, self.header.daa_score, parent, &self.dns, None)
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
        let retained = preflight::check_retained(params, tx.tx, &self.at(coins));
        assert!(retained.reopen(2).is_err());
        let reopened = retained.reopen(1).unwrap();
        reopened.check(params, block, tx.tx, &tx.entries).unwrap();
        let other = RecoveryBlock { accepting_daa: block.accepting_daa ^ 1, ..*block };
        assert!(reopened.check(params, &other, tx.tx, &tx.entries).is_err());
        let mut changed = tx.tx.clone();
        changed.inputs[1].signature_script.push(0);
        changed.finalize();
        assert!(reopened.check(params, block, &changed, &tx.entries).is_err());
        let mut duplicate = tx.tx.clone();
        duplicate.inputs[1].previous_outpoint = duplicate.inputs[0].previous_outpoint;
        duplicate.finalize();
        let mut entries = tx.entries.clone();
        entries[1] = entries[0].clone();
        assert!(matches!(self.at(coins).check(params, block, &duplicate, &entries), Err(TxRuleError::PqInputUnauthorized(1))));
        let project = |f: &Self, expected| preflight::check_projection(params, tx.tx, &f.at(coins), expected);
        project(self, Some(true));
        let saved = self.ctx.recovery_funding_point.take();
        project(self, None);
        assert!(matches!(check(self), Err(TxRuleError::LocalNativeCapacityUnavailable(_))));
        self.ctx.recovery_funding_point = saved;
        let ids = std::mem::take(&mut self.ctx.accepted_tx_ids);
        assert!(matches!(check(self), Err(TxRuleError::LocalNativeCapacityUnavailable(_))));
        self.ctx.accepted_tx_ids = ids;
        let h = BlockHash::from_u64_word;
        let reference = kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference {
            claim: h(1),
            attempt: [3; 32],
            close: h(2),
            slot: 1,
            reservation: h(3),
        };
        use kaspa_consensus_core::palw_state_v2::moe3_award::market_expiry::{MarketBurn, ReserveDebit, ServiceDebit};
        self.ctx.moe3_reserve_debits.push(ReserveDebit {
            reference,
            outpoint: point,
            input_sompi: 100,
            source_daa: 3,
            reserve_sompi: 10,
        });
        assert!(matches!(check(self), Err(TxRuleError::PqInputUnauthorized(1))));
        self.ctx.moe3_reserve_debits.clear();
        self.ctx.moe3_service_debit =
            Some(ServiceDebit { reference, outpoint: point, input_sompi: 100, source_daa: 3, service_sompi: 10 });
        assert!(matches!(check(self), Err(TxRuleError::PqInputUnauthorized(1))));
        self.ctx.moe3_service_debit = None;
        self.ctx.moe3_market_burn = Some(MarketBurn {
            reference,
            claim: h(1),
            outpoint: point,
            input_sompi: 100,
            source_daa: 3,
            burned_sompi: 10,
            deadline: 4,
        });
        assert!(matches!(check(self), Err(TxRuleError::PqInputUnauthorized(1))));
        self.ctx.moe3_market_burn = None;
        let mut deposit = tx.entries.clone();
        deposit[1].script_public_key =
            kaspa_txscript::script_class::evm_deposit_lock_script([4; 20], 1000, 1, tx.entries[1].script_public_key.script());
        self.ctx.mergeset_diff.add.insert(point, deposit[1].clone());
        assert!(matches!(self.at(coins).check(params, block, tx.tx, &deposit), Err(TxRuleError::PqInputUnauthorized(1))));
        self.ctx.mergeset_diff.add.clear();
        self.ctx.palw_v2_bond_burns.insert(point, 1);
        assert!(matches!(check(self), Err(TxRuleError::PqInputUnauthorized(1))));
        self.ctx.palw_v2_bond_burns.clear();
        self.ctx.gc2_declared_principal.insert(point);
        project(self, Some(false));
        assert!(matches!(check(self), Err(TxRuleError::PqInputUnauthorized(1))));
        self.ctx.gc2_declared_principal.clear();
        self.ctx.palw_escrow_locks.provisional.insert(point);
        project(self, Some(false));
        assert!(matches!(check(self),Err(TxRuleError::SpendsLockedPalwEscrow(id)) if id==point));
        self.ctx.palw_escrow_locks.provisional.clear();
        self.ctx.palw_escrow_locks.assignment_invalid = true;
        assert!(matches!(check(self), Err(TxRuleError::LocalNativeCapacityUnavailable(_))));
        self.ctx.palw_escrow_locks.assignment_invalid = false;
        self.ctx.mergeset_diff.remove.insert(point, tx.entries[1].clone());
        project(self, Some(false));
        assert!(matches!(check(self), Err(TxRuleError::MissingTxOutpoints)));
        self.ctx.mergeset_diff.remove.clear();
        self.header.daa_score += 1;
        assert!(matches!(check(self), Err(TxRuleError::LocalNativeCapacityUnavailable(_))));
        self.header.daa_score -= 1;
        assert!(check(self).is_ok());
    }
}
