//! RFC-0012 §13. Arithmetic for one authenticated source in its own
//! currency. No stored balance, entitlement, issuance or spend authority.
//! Callers resolve the selected original, cursor and eligible services.
use crate::tx::{Transaction, TransactionOutpoint, UtxoEntry};
use misaka_palw_positive_contract::rows::AcceptedOrigin;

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
/// The creator of a continuation is the preceding accepted spend, not
/// the original funding event or the earlier registration of its relay.
pub(crate) fn locked_coin(
    entry: &UtxoEntry,
    current: TransactionOutpoint,
    created: AcceptedOrigin,
    amount: u64,
    owner: &[u8; 64],
) -> bool {
    amount > 0
        && current.transaction_id.as_bytes() == created.carrier_transaction.0
        && entry.block_daa_score == created.accepted_daa
        && !entry.is_coinbase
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
    created: AcceptedOrigin,
    amount: u64,
    owner: &[u8; 64],
) -> bool {
    tx.inputs.len() == entries.len()
        && tx.inputs.first().is_some_and(|i| i.previous_outpoint == current)
        && !tx.inputs.iter().skip(1).any(|i| i.previous_outpoint == current)
        && entries.first().is_some_and(|e| locked_coin(e, current, created, amount, owner))
}

/// One pass over the authorized prefix. The caller supplies each payee
/// from the original contract, in order, never from the observed script.
pub(crate) struct Spend<'a> {
    tx: &'a Transaction,
    next: usize,
    paid: u64,
}

pub(crate) struct Settlement {
    pub continuation: Option<u32>,
    pub continued: u64,
    pub external_fee: u64,
    pub gross_fee: u64,
}

#[derive(Debug)]
pub(crate) enum SpendError {
    Output,
    Conservation,
}

impl<'a> Spend<'a> {
    pub(crate) fn new(tx: &'a Transaction) -> Self {
        Self { tx, next: 0, paid: 0 }
    }

    fn output(&mut self, recipient: &[u8; 64], amount: u64) -> Result<(), SpendError> {
        let out = self.tx.outputs.get(self.next).ok_or(SpendError::Output)?;
        if amount == 0
            || out.value != amount
            || !crate::mldsa87_primitives::p2pkh_mldsa87_payload(&out.script_public_key).is_some_and(|p| p.as_bytes() == *recipient)
        {
            return Err(SpendError::Output);
        }
        self.next += 1;
        Ok(())
    }

    pub(crate) fn pay(&mut self, recipient: &[u8; 64], amount: u64) -> Result<(), SpendError> {
        let total = self.paid.checked_add(amount).ok_or(SpendError::Conservation)?;
        self.output(recipient, amount)?;
        self.paid = total;
        Ok(())
    }

    pub(crate) fn paid(&self) -> u64 {
        self.paid
    }

    /// Input zero alone funds the payments, refund, burn and continuation.
    /// Only the suffix may draw on ordinary inputs. The historical native
    /// boundary records the gross difference, including any contract burn.
    pub(crate) fn finish(
        mut self,
        mut inputs: impl ExactSizeIterator<Item = u64>,
        owner: &[u8; 64],
        returned: u64,
        burned: u64,
    ) -> Result<Settlement, SpendError> {
        use SpendError::Conservation;
        if inputs.len() != self.tx.inputs.len() {
            return Err(Conservation);
        }
        let locked = inputs.next().ok_or(Conservation)?;
        let continued = remaining(locked, self.paid, returned, burned).ok_or(Conservation)?;
        if continued == locked {
            return Err(Conservation);
        }
        if returned != 0 {
            self.output(owner, returned)?;
        }
        let continuation = if continued == 0 {
            None
        } else {
            let index = u32::try_from(self.next).map_err(|_| SpendError::Output)?;
            self.output(owner, continued)?;
            Some(index)
        };
        let total = inputs.try_fold(locked, u64::checked_add).ok_or(Conservation)?;
        let mut external_fee = total.checked_sub(locked).ok_or(Conservation)?;
        for out in &self.tx.outputs[self.next..] {
            if out.value == 0 {
                return Err(SpendError::Output);
            }
            external_fee = external_fee.checked_sub(out.value).ok_or(Conservation)?;
        }
        Ok(Settlement { continuation, continued, external_fee, gross_fee: external_fee.checked_add(burned).ok_or(Conservation)? })
    }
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
