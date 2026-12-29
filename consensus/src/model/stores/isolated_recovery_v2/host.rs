//! Direct, private V2 replay. The host supplies the authenticated historical
//! prefix under its writer guard, not an Effect decoded from the journal.
use super::*;
use crate::pipeline::virtual_processor::RecoveryFunds;
use crate::processes::transaction_validator::{TransactionValidator, errors::TxRuleError};
use kaspa_consensus_core::{
    config::params::Params,
    pq_accounts::native::recovery_fee::transport_v2::{
        Block, FrozenDecision, PaymentOrigin, Policy, estimate_retained_payment,
        owner::{Enrollment, Ledger, Receipt},
    },
    tx::PopulatedTransaction,
};

pub(crate) struct OriginalView<'a> {
    pub validator: &'a TransactionValidator,
    pub params: &'a Params,
    pub policy: &'a Policy<'a>,
    pub block: &'a Block<'a>,
    pub funding: &'a RecoveryFunds<'a>,
    pub past_median_time: u64,
}

/// There is deliberately no deserializer or unchecked constructor. In
/// particular an authenticated undo image alone is not signature replay.
pub(crate) struct Replayed<T>(Origin, T, Hash64);

impl<T> Replayed<T> {
    pub(super) fn at(self, origin: Origin) -> io::Result<T> {
        if self.0 != origin {
            return Err(invalid());
        }
        Ok(self.1)
    }
}

fn refusal(err: TxRuleError) -> io::Error {
    match err {
        TxRuleError::LocalNativeCapacityUnavailable(_) | TxRuleError::MissingTxOutpoints => {
            io::Error::new(io::ErrorKind::WouldBlock, "isolated historical funding or selection unavailable")
        }
        _ => invalid(),
    }
}

impl OriginalView<'_> {
    fn populate<'t>(&self, at: Origin, tx: &'t Transaction, coins: &UtxoCollection) -> io::Result<PopulatedTransaction<'t>> {
        if at.parent != self.block.selected.parent()
            || at.accepting != self.block.block
            || at.carrier != at.accepting
            || at.accepting == at.parent
            || at.accepting == Hash64::default()
            || self.block.containing_daa != self.block.accepting_daa
            || tx.inputs.is_empty()
            || tx.inputs.len() > self.params.max_tx_inputs
            || tx.outputs.len() > self.params.max_tx_outputs
            || !tx.id_is_current()
        {
            return Err(invalid());
        }
        let entries = tx
            .inputs
            .iter()
            .map(|input| coins.get(&input.previous_outpoint).cloned().ok_or_else(invalid))
            .collect::<io::Result<Vec<_>>>()?;
        Ok(PopulatedTransaction::new(tx, entries))
    }

    pub fn committee(
        &self,
        at: Origin,
        tx: &Transaction,
        state: &State,
        coins: &UtxoCollection,
        decision: &FrozenDecision<'_>,
    ) -> io::Result<Replayed<Effect>> {
        let populated = self.populate(at, tx, coins)?;
        let quote =
            estimate_retained_payment(self.params, self.policy, self.block, &populated, PaymentOrigin::Committee { state, decision })?;
        let effect = self
            .validator
            .accept_isolated_recovery_v2(
                self.params,
                state,
                self.policy,
                self.block,
                self.funding,
                decision,
                &populated,
                self.past_median_time,
                None,
            )
            .map_err(refusal)?;
        if effect.fee != quote.fee || effect.required != quote.required {
            return Err(invalid());
        }
        Ok(Replayed(at, effect, at.parent))
    }

    pub fn owner(
        &self,
        at: Origin,
        tx: &Transaction,
        prior: &Enrollment,
        ledger: &mut Ledger,
        coins: &mut UtxoCollection,
    ) -> io::Result<Replayed<Receipt>> {
        let populated = self.populate(at, tx, coins)?;
        // Resolve the request (including its original expiry) on the
        // historical owner ledger, before any attempt to apply the fee.
        estimate_retained_payment(
            self.params,
            self.policy,
            self.block,
            &populated,
            PaymentOrigin::Owner { ledger, enrollment: prior },
        )?;
        let receipt = self
            .validator
            .accept_isolated_owner_window(
                self.params,
                ledger,
                coins,
                self.policy,
                self.block,
                self.funding,
                at.ordinal,
                prior,
                &populated,
                self.past_median_time,
                None,
            )
            .map_err(refusal)?;
        Ok(Replayed(at, receipt, at.parent))
    }

    pub fn spend(
        &self,
        at: Origin,
        tx: &Transaction,
        prior: &Enrollment,
        ledger: &Ledger,
        coins: &UtxoCollection,
    ) -> io::Result<Replayed<Spent>> {
        let populated = self.populate(at, tx, coins)?;
        let spent = self
            .validator
            .accept_isolated_successor_spend(
                self.params,
                ledger,
                self.policy,
                self.block,
                self.funding,
                at.ordinal,
                prior,
                &populated,
                self.past_median_time,
                None,
            )
            .map_err(refusal)?;
        Ok(Replayed(at, spent, at.parent))
    }
}

impl Replayed<Spent> {
    pub(super) fn after(self, origin: Origin, previous: Hash64) -> io::Result<Spent> {
        if self.2 != previous {
            return Err(invalid());
        }
        self.at(origin)
    }
}

impl OriginalView<'_> {
    /// In a direct replay the immediate parent can be a quiet block. Bind
    /// the prior paid head only after authenticating its selected ancestry.
    pub(super) fn spend_after(
        &self,
        previous: Hash64,
        at: Origin,
        tx: &Transaction,
        prior: &Enrollment,
        ledger: &Ledger,
        coins: &UtxoCollection,
    ) -> io::Result<Replayed<Spent>> {
        if previous == at.accepting || !self.block.selected.contains(previous)? {
            return Err(invalid());
        }
        let mut result = self.spend(at, tx, prior, ledger, coins)?;
        result.2 = previous;
        Ok(result)
    }
}
