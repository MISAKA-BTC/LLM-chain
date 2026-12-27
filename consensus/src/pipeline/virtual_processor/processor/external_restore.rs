//! External escrow is a selected-state obligation. The installed virtual
//! table also includes the next acceptance, which can already contain PAY.
use super::{VirtualStateProcessor, bmr1_restore::selected_entry};
use crate::{
    consensus::reader_store_io_error,
    model::stores::{
        headers::HeaderStoreReader,
        utxo_set::{DbUtxoSetStore, UtxoSetStoreReader},
        virtual_state::VirtualState,
    },
};
use kaspa_consensus_core::{
    BlockHash,
    market_external_v2::{LockRow, PayoutPolicy},
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_native_resource_v1::reserve_native_requests_v1,
    palw_state_v2::PalwChainStateV2,
    tx::{ScriptPublicKey, Transaction, TransactionOutpoint as Point, UtxoEntry, ValidatedTransaction},
};
use kaspa_database::prelude::{CachePolicy, StoreResultExt};
use std::{io::{self, ErrorKind}, sync::atomic::Ordering};

#[path = "external_history.rs"]
mod history;

fn invalid(why: &'static str) -> io::Error { io::Error::new(ErrorKind::InvalidData, why) }
fn pending(why: impl ToString) -> io::Error { io::Error::new(ErrorKind::WouldBlock, why.to_string()) }
fn required(ok: bool, why: &'static str) -> io::Result<()> {
    if ok { Ok(()) } else { Err(invalid(why)) }
}

struct Cash<'a> {
    table: &'a DbUtxoSetStore,
    view: Option<&'a VirtualState>,
}

impl Cash<'_> {
    fn live(&self, point: &Point) -> io::Result<Option<UtxoEntry>> {
        UtxoSetStoreReader::get(self.table, point).optional().map_err(reader_store_io_error)
            .map(|row| row.map(|e| e.as_ref().clone()))
    }

    fn selected(&self, point: Point) -> io::Result<Option<UtxoEntry>> {
        selected_entry(&point, self.view.map(|v| &v.utxo_diff), |key| self.live(key))
    }

    fn retired(&self, point: Point) -> io::Result<()> {
        required(self.selected(point)?.is_none() && self.view.is_none_or(|v| !v.utxo_diff.add.contains_key(&point)),
            "spent external funding reappeared in the selected or virtual table")
    }

    /// A paid destination or change can legitimately have been spent. If
    /// still present it must be the authenticated output, not another credit.
    fn retained(&self, id: BlockHash, index: u32, daa: u64, script: &ScriptPublicKey, amount: Option<u64>) -> io::Result<()> {
        let point = Point::new(id, index);
        let retained = self.selected(point)?;
        required(self.view.is_none_or(|v| !v.utxo_diff.add.contains_key(&point))
            && retained.as_ref().is_none_or(|e| matches_cash(e, daa, script, amount)), "restored external output changed")
    }
}

fn matches_cash(entry: &UtxoEntry, daa: u64, script: &ScriptPublicKey, amount: Option<u64>) -> bool {
    !entry.is_coinbase && entry.amount > 0 && entry.block_daa_score == daa && entry.script_public_key == *script
        && amount.is_none_or(|expected| expected == entry.amount)
}

fn check_lock(
    selected: Option<&UtxoEntry>, daa: u64, script: &ScriptPublicKey, amount: u128, paid: bool,
) -> io::Result<()> {
    let amount = u64::try_from(amount).map_err(|_| invalid("external lock amount exceeds UTXO range"))?;
    required(match selected {
        None => paid,
        Some(entry) => !paid && matches_cash(entry, daa, script, Some(amount)),
    }, "external lock disagrees with the selected escrow UTXO")
}

impl VirtualStateProcessor {
    pub(super) fn check_external_settlement_v1(
        &self, state: &PalwChainStateV2, store: &DbUtxoSetStore, view: Option<&VirtualState>,
    ) -> io::Result<()> {
        let tip = state.last_point().ok_or_else(|| invalid("external settlement has no selected point"))?;
        let params = &self.native_redemption_params_v33;
        // The virtual caller already holds an uncached reader. Staging
        // writes its table before installation, so open that prefix cold.
        let staging = view.is_none().then(|| store.clone_with_new_cache(CachePolicy::Empty));
        let cash = Cash { table: staging.as_ref().unwrap_or(store), view };
        let mut history = history::Events::default();
        state.visit_external_locks_v1(|policy, row| {
            required(params.market_lock_policy_at(row.daa) == Some(*policy)
                && params.market_lock_policy_at(tip.daa_score) == Some(*policy), "external V1 lock policy changed")?;
            let point = Point::new(row.intent_tx, 0);
            check_lock(cash.selected(point)?.as_ref(), row.daa, &policy.escrow_script(), row.request.amount, false)?;
            required(view.is_none_or(|v| !v.utxo_diff.remove.contains_key(&point)), "legacy lock has no payout authority")?;
            cash.retained(row.intent_tx, 1, row.daa, &p2pkh_mldsa87_spk(&row.request.owner.as_bytes()), None)?;
            history.lock(self, &cash, *policy, row)
        })?;
        state.visit_external_payouts_v2(|policy, row| {
            required(params.market_external_payout_policy(row.daa) == Some(*policy)
                && params.market_external_payout_policy(tip.daa_score) == Some(*policy)
                && row.paid.is_none_or(|m| params.market_external_payout_policy(m.daa) == Some(*policy)),
                "external payout policy differs from the accepted contract")?;
            let escrow = Point::new(row.intent_tx, 0);
            let script = policy.escrow_script();
            let amount = row.request.amount;
            check_lock(cash.selected(escrow)?.as_ref(), row.daa, &script, amount, row.paid.is_some())?;
            cash.retired(Point::new(row.source_tx, row.source_index))?;
            cash.retired(Point::new(row.fee_tx, row.fee_index))?;
            cash.retained(row.intent_tx, 1, row.daa, &p2pkh_mldsa87_spk(&policy.owner.as_bytes()), None)?;
            if let Some(payment) = row.paid {
                cash.retired(escrow)?;
                cash.retired(Point::new(payment.fee_tx, payment.fee_index))?;
                let destination = p2pkh_mldsa87_spk(&policy.destination.as_bytes());
                cash.retained(payment.tx, 0, payment.daa, &destination, Some(amount as u64))?;
                cash.retained(payment.tx, 1, payment.daa, &script, None)?;
            } else if let Some(view) = view && view.utxo_diff.remove.contains_key(&escrow) {
                self.check_virtual_exit(state, &cash, view, *policy, row)?;
            }
            history.payout(self, &cash, *policy, row)
        })?;
        history.finish(self, tip.block)
    }

    fn check_virtual_exit(
        &self, state: &PalwChainStateV2, cash: &Cash<'_>, view: &VirtualState, p: PayoutPolicy, row: &LockRow,
    ) -> io::Result<()> {
        let escrow = Point::new(row.intent_tx, 0);
        let diff = &view.utxo_diff;
        required(!diff.add.contains_key(&escrow), "virtual payout replaced its own escrow")?;
        for &hash in view.mergeset_rewards.keys() {
            if self.is_consensus_exiting.load(Ordering::Acquire) { return Err(ErrorKind::Interrupted.into()); }
            let block = self.restored_body_v1(hash)?;
            for tx in block.transactions.iter().filter(|tx| tx.inputs.first().is_some_and(|i| i.previous_outpoint == escrow)) {
                if !view.accepted_tx_ids.contains(&tx.id()) { continue; }
                required(tx.inputs.len() == 2 && tx.id_is_current()
                    && view.accepted_tx_ids.iter().filter(|&&id| id == tx.id()).count() == 1, "invalid virtual payment acceptance")?;
                let fee = tx.inputs[1].previous_outpoint;
                required(cash.live(&fee)?.is_none() && !diff.add.contains_key(&fee), "virtual payout reused fee change")?;
                let signed = populate(tx, |key| diff.remove.get(&key).cloned().ok_or_else(|| invalid("missing virtual payout input")))?;
                // A transaction id can be relayed in more than one body.
                // Only the authenticated occurrence can open the debit.
                if let Err(error) = p.open_payout(&signed, row) {
                    if error.kind() == ErrorKind::PermissionDenied { continue; }
                    return Err(invalid("virtual payment differs from the selected request"));
                }
                self.check_virtual_market_payout_v2(p, &signed, state, view.daa_score)?;
                // Fee change is still escrow-owned, so the next signed PAY
                // cannot spend it until a later protected ancestor covers it.
                for (index, out) in tx.outputs.iter().enumerate() {
                    let point = Point::new(tx.id(), index as u32);
                    let expected = UtxoEntry::new(out.value, out.script_public_key.clone(), view.daa_score, false);
                    if index == 0 && !diff.add.contains_key(&point) {
                        required(cash.live(&point)?.is_none() && self.virtual_spender(view, point)?, "virtual payment output missing")?;
                    } else {
                        required(diff.add.get(&point) == Some(&expected) && cash.live(&point)?.as_ref() == Some(&expected),
                            "virtual payment destination or fee change differs")?;
                    }
                    required(!diff.remove.contains_key(&point), "virtual payment overwrote an existing output")?;
                }
                if tx.outputs.len() == 1 {
                    cash.retired(Point::new(tx.id(), 1))?;
                }
                return Ok(());
            }
        }
        Err(invalid("selected escrow disappeared without an accepted signed payout"))
    }

    fn virtual_spender(&self, view: &VirtualState, point: Point) -> io::Result<bool> {
        for &hash in view.mergeset_rewards.keys() {
            if self.is_consensus_exiting.load(Ordering::Acquire) { return Err(ErrorKind::Interrupted.into()); }
            let block = self.restored_body_v1(hash)?;
            if block.transactions.iter().any(|tx| tx.inputs.iter().any(|i| i.previous_outpoint == point)
                && tx.id_is_current() && view.accepted_tx_ids.contains(&tx.id())) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn populate(tx: &Transaction, mut load: impl FnMut(Point) -> io::Result<UtxoEntry>) -> io::Result<ValidatedTransaction<'_>> {
    required(tx.inputs.len() == 2 && tx.id_is_current(), "invalid external carrier or cached transaction id")?;
    let entries = vec![load(tx.inputs[0].previous_outpoint)?, load(tx.inputs[1].previous_outpoint)?];
    let calculated_fee = entries[1].amount.checked_sub(tx.outputs.get(1).map_or(0, |out| out.value))
        .ok_or_else(|| invalid("external fee spends the principal"))?;
    Ok(ValidatedTransaction { tx, entries, calculated_fee })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::stores::utxo_set::UtxoSetStore;
    use kaspa_consensus_core::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::{TransactionInput, TransactionOutput}};
    use kaspa_database::{create_temp_db, prelude::ConnBuilder};

    #[test]
    fn external_restore_live_pending_lock_matches_value_owner_birth_and_kind() {
        let script = p2pkh_mldsa87_spk(&[3; 64]);
        let entry = UtxoEntry::new(50, script.clone(), 10, false);
        check_lock(Some(&entry), 10, &script, 50, false).unwrap();
        check_lock(None, 10, &script, 50, true).unwrap();
        assert!(check_lock(None, 10, &script, 50, false).is_err());
        assert!(check_lock(Some(&entry), 10, &script, 50, true).is_err());
        assert!(check_lock(Some(&entry), 10, &script, 51, false).is_err());
        assert!(check_lock(Some(&entry), 11, &script, 50, false).is_err());
        assert!(check_lock(Some(&entry), 10, &p2pkh_mldsa87_spk(&[4; 64]), 50, false).is_err());
        assert!(check_lock(Some(&UtxoEntry { is_coinbase: true, ..entry }), 10, &script, 50, false).is_err());
    }

    #[test]
    fn external_restore_reverses_only_installed_virtual_debits_and_allows_spent_change() {
        let (_dir, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
        let mut table = DbUtxoSetStore::new(db, CachePolicy::Empty, vec![1]);
        let script = p2pkh_mldsa87_spk(&[3; 64]);
        let escrow = Point::new(BlockHash::from_u64_word(5), 0);
        let change = Point::new(BlockHash::from_u64_word(6), 1);
        let entry = UtxoEntry::new(50, script.clone(), 10, false);
        let mut view = VirtualState::default();
        view.utxo_diff.remove.insert(escrow, entry.clone());
        let cash = Cash { table: &table, view: Some(&view) };
        assert_eq!(cash.selected(escrow).unwrap(), Some(entry.clone()));
        cash.retained(change.transaction_id, 1, 10, &script, Some(2)).unwrap();
        table.write_many(&[(escrow, entry.clone()), (change, entry)]).unwrap();
        let cash = Cash { table: &table, view: Some(&view) };
        assert!(cash.selected(escrow).is_err());
        assert!(cash.retained(change.transaction_id, 1, 10, &script, Some(2)).is_err());
        assert!(cash.retired(change).is_err());
        let staged = Cash { table: &table, view: None };
        check_lock(staged.selected(escrow).unwrap().as_ref(), 10, &script, 50, false).unwrap();
    }

    #[test]
    fn external_restore_original_fee_input_pays_change_without_touching_principal() {
        let point = |n| Point::new(BlockHash::from_u64_word(n), 0);
        let script = p2pkh_mldsa87_spk(&[7; 64]);
        let tx = Transaction::new(0, vec![
            TransactionInput::new(point(1), vec![], 0, 1), TransactionInput::new(point(2), vec![], 0, 1),
        ], vec![TransactionOutput::new(80, script.clone()), TransactionOutput::new(3, script.clone())],
            0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, Vec::new());
        let read = |fee| populate(&tx, |key| Ok(UtxoEntry::new(if key == point(1) { 80 } else { fee }, script.clone(), 7, false)));
        assert_eq!(read(5).unwrap().calculated_fee, 2);
        assert!(read(2).is_err());
        assert!(matches!(populate(&tx, |_| Err(pending("unavailable"))), Err(e) if e.kind() == ErrorKind::WouldBlock));
    }
}
