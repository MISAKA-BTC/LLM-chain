use crate::mempool::{
    Mempool,
    errors::RuleResult,
    model::{pool::Pool, tx::{MempoolTransaction, TxRemovalReason}},
};
use kaspa_consensus_core::tx::TransactionId;
use kaspa_core::debug;
use kaspa_utils::iter::IterExtensions;

impl Mempool {
    pub(crate) fn remove_transaction(
        &mut self,
        transaction_id: &TransactionId,
        remove_redeemers: bool,
        reason: TxRemovalReason,
        extra_info: &str,
    ) -> RuleResult<()> {
        self.remove_transaction_recording(transaction_id, remove_redeemers, reason, extra_info, &mut |_, _| {})
    }

    /// Observe the actual removed rows while holding the existing writer.
    /// A conflicting spend can evict descendants even when the direct
    /// conflict itself is not a market order.
    pub(super) fn remove_transaction_recording(
        &mut self, transaction_id: &TransactionId, remove_redeemers: bool,
        reason: TxRemovalReason, extra_info: &str, remember: &mut impl FnMut(&MempoolTransaction, bool),
    ) -> RuleResult<()> {
        if self.orphan_pool.has(transaction_id) {
            for tx in self.orphan_pool.remove_orphan(transaction_id, true, reason, extra_info)? {
                remember(&tx, tx.id() != *transaction_id);
            }
            return Ok(());
        }

        if !self.transaction_pool.has(transaction_id) {
            return Ok(());
        }

        let mut removed_transactions = vec![*transaction_id];
        if remove_redeemers {
            // Add all descendent txs as pending removals
            removed_transactions.extend(self.transaction_pool.get_redeemer_ids_in_pool(transaction_id));
        }

        let mut removed_orphans: Vec<TransactionId> = vec![];
        for tx_id in removed_transactions.iter() {
            // Remove the tx from the transaction pool and the UTXO set (handled within the pool)
            let tx = self.transaction_pool.remove_transaction(tx_id)?;
            remember(&tx, tx_id != transaction_id);
            // Update/remove descendent orphan txs (depending on `remove_redeemers`)
            let txs = self.orphan_pool.update_orphans_after_transaction_removed(&tx, remove_redeemers)?;
            for orphan in txs {
                remember(&orphan, true);
                removed_orphans.push(orphan.id());
            }
        }
        removed_transactions.extend(removed_orphans);

        match reason {
            TxRemovalReason::Muted => {}
            TxRemovalReason::DoubleSpend => match removed_transactions.len() {
                0 => {}
                1 => debug!("Removed transaction ({}) {}{}", reason, removed_transactions[0], extra_info),
                n => debug!(
                    "Removed {} transactions ({}): {}{}",
                    n,
                    reason,
                    removed_transactions.iter().reusable_format(", "),
                    extra_info
                ),
            },
            _ => match removed_transactions.len() {
                0 => {}
                1 => debug!("Removed transaction ({}) {}{}", reason, removed_transactions[0], extra_info),
                n => debug!(
                    "Removed {} transactions ({}): {}{}",
                    n,
                    reason,
                    removed_transactions.iter().reusable_format(", "),
                    extra_info
                ),
            },
        }

        Ok(())
    }
}
