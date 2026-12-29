//! RFC-0012 §13. Arithmetic for one authenticated source in its own
//! currency. No stored balance, entitlement, issuance or spend authority.
//! Callers resolve the selected original, cursor and eligible services.
use crate::tx::{Transaction, TransactionOutpoint, UtxoEntry};

/// Applies to cumulative receipts and individual debits. Outstanding
/// credits remain inside this amount until the selected payout.
pub(crate) fn remaining(input: u64, paid: u64, refunded: u64, burned: u64) -> Option<u64> {
    input.checked_sub(paid)?.checked_sub(refunded)?.checked_sub(burned)
}

/// Exclude outstanding dedicated credits from further distribution.
/// Paying a credit replaces the reservation without a second deduction.
pub(crate) fn available(input: u64, paid: u64, burned: u64, credited: u64) -> Option<u64> {
    remaining(input, paid, 0, burned)?.checked_sub(credited)
}

/// The same coin must back the selected cursor on restore and at input 0.
/// Neither this predicate nor a matching current balance proves past payment.
pub(crate) fn locked_coin(entry: &UtxoEntry, amount: u64, owner: &[u8; 64]) -> bool {
    !entry.is_coinbase
        && entry.amount == amount
        && crate::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key).is_some_and(|p| p.as_bytes() == *owner)
}

/// Full signature, operation permission and exclusion of other locks
/// stay with the original native validator. Use populated inputs from
/// this exact selected position, including when reopening a prior debit.
pub(crate) fn locked_input(
    tx: &Transaction,
    entries: &[UtxoEntry],
    current: TransactionOutpoint,
    amount: u64,
    owner: &[u8; 64],
) -> bool {
    tx.inputs.len() == entries.len()
        && tx.inputs.first().is_some_and(|i| i.previous_outpoint == current)
        && !tx.inputs.iter().skip(1).any(|i| i.previous_outpoint == current)
        && entries.first().is_some_and(|e| locked_coin(e, amount, owner))
}

/// The caller advances the index once per authorized output.
pub(crate) fn output(tx: &Transaction, index: usize, recipient: &[u8; 64], amount: u64) -> bool {
    amount > 0
        && tx.outputs.get(index).is_some_and(|o| {
            o.value == amount
                && crate::mldsa87_primitives::p2pkh_mldsa87_payload(&o.script_public_key).is_some_and(|p| p.as_bytes() == *recipient)
        })
}

/// Only the change suffix may draw on ordinary inputs. Exclude any
/// burn from the locked input from the ordinary fee.
pub(crate) fn external_fee(tx: &Transaction, mut foreign: impl Iterator<Item = u64>, first_change: usize) -> Option<u64> {
    let external = foreign.try_fold(0u64, u64::checked_add)?;
    let change = tx.outputs.get(first_change..)?.iter().map(|o| o.value).try_fold(0u64, u64::checked_add)?;
    external.checked_sub(change)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_debit_and_final_refund_use_only_the_remaining_source() {
        let continued = remaining(100, 40, 0, 0).unwrap();
        assert_eq!(continued, 60);
        assert_eq!(remaining(continued, 12, 45, 3), Some(0));
        assert_eq!(remaining(100, 52, 45, 3), Some(0));
        assert_eq!(remaining(100, 12, 85, 3), Some(0));
        assert_eq!(remaining(20, 2, 18, 0), Some(0));
        assert_eq!(remaining(continued, 12, 85, 3), None);
        assert_eq!(remaining(u64::MAX, u64::MAX, 1, 0), None);
        assert_eq!(remaining(u64::MAX, 0, 0, u64::MAX), Some(0));
    }
    #[test]
    fn paid_credit_replaces_its_reservation_without_releasing_storage() {
        assert_eq!(available(30, 5, 10, 0), Some(15));
        assert_eq!(available(30, 0, 10, 5), Some(15));
        assert_eq!(remaining(30, 0, 0, 10), Some(20));
        assert_eq!(available(30, 5, 10, 5), Some(10));
        assert_eq!(available(30, 5, 10, 16), None);
    }
}
