//! Ordinary one-input holder carriers only. The caller supplies the exact
//! unsigned output of prepare_holder_carrier_with_quote and the authorized
//! payer and limits. This comparison neither authenticates the fee mandate
//! nor prices a future payload, Job escrow, or a locked Original.
pub mod consistency;
pub mod preflight;
use crate::{
    Hash64,
    constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    dns_finality::coinbase_spend_settled,
    mldsa87_primitives::p2pkh_mldsa87_payload,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use std::io;

pub struct HolderQuote<'a> {
    pub reservation: Hash64,
    pub payer_address: Hash64,
    /// Exact packet requested by the duty, independently of the priced transaction.
    pub packet: &'a [u8],
    pub unsigned: &'a Transaction,
    pub fee: u64,
    pub change: u64,
    pub cap: u64,
}

pub struct HolderBudget<'a> {
    /// ROLE first, then the accepted paid batch. Within each, committed input order.
    pub quotes: &'a [HolderQuote<'a>],
    pub total_cap: u64,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "TB1 ordinary fee reservation differs from selected input or quote")
}

fn check_coin(
    point: TransactionOutpoint,
    entry: &UtxoEntry,
    daa: u64,
    maturity: u64,
    payer_address: Hash64,
    fee: u64,
    change: u64,
    cap: u64,
) -> io::Result<()> {
    if crate::config::drill::palw_t12_public_genesis_txid_v1(&point.transaction_id)
        || entry.block_daa_score > daa
        || (entry.is_coinbase && !coinbase_spend_settled(entry.block_daa_score, daa, maturity, None))
        || p2pkh_mldsa87_payload(&entry.script_public_key) != Some(payer_address)
        || change == 0
        || fee == 0
        || fee > cap
        || change.checked_add(fee) != Some(entry.amount)
    {
        return Err(invalid());
    }
    Ok(())
}

impl HolderQuote<'_> {
    /// One ordinary holder action. Aggregate and continuation limits remain
    /// the responsibility of the resident policy or the full booking.
    pub fn check_action(
        self,
        owner: Hash64,
        point: TransactionOutpoint,
        entry: &UtxoEntry,
        daa: u64,
        maturity: u64,
    ) -> io::Result<()> {
        let mut budget = HolderBudget { total_cap: self.cap, quotes: std::slice::from_ref(&self) };
        budget.consume(owner, point, entry, daa, maturity)?;
        budget.finish()
    }
}

impl HolderBudget<'_> {
    pub(super) fn consume(
        &mut self,
        owner: Hash64,
        point: TransactionOutpoint,
        entry: &UtxoEntry,
        daa: u64,
        maturity: u64,
    ) -> io::Result<()> {
        let (quote, rest) = self.quotes.split_first().ok_or_else(invalid)?;
        let tx = quote.unsigned;
        let ([input], [output]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else { return Err(invalid()) };
        if quote.reservation != owner
            || input.previous_outpoint != point
            || tx.version != TX_VERSION
            || input.sequence != MAX_TX_IN_SEQUENCE_NUM
            || input.sig_op_count != 1
            || !input.signature_script.is_empty()
            || tx.payload.as_slice() != quote.packet
            || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || tx.payload.is_empty()
            || tx.gas != 0
            || tx.lock_time != 0
            || output.script_public_key != entry.script_public_key
            || output.value != quote.change
        {
            return Err(invalid());
        }
        check_coin(point, entry, daa, maturity, quote.payer_address, quote.fee, quote.change, quote.cap)?;
        self.total_cap = self.total_cap.checked_sub(quote.fee).ok_or_else(invalid)?;
        self.quotes = rest;
        Ok(())
    }

    pub(super) fn finish(self) -> io::Result<()> {
        if self.quotes.is_empty() { Ok(()) } else { Err(invalid()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        mldsa87_primitives::p2pkh_mldsa87_spk,
        tx::{TransactionInput, TransactionOutput},
    };

    #[test]
    fn selected_fee_requires_exact_payer_amount_order_and_maturity() {
        let id = |n| Hash64::from_bytes([n; 64]);
        let point = TransactionOutpoint::new(id(1), 4);
        let coin = UtxoEntry::new(100, p2pkh_mldsa87_spk(&[2; 64]), 10, true);
        let tx = Transaction::new(
            0,
            vec![TransactionInput::new(point, vec![], u64::MAX, 1)],
            vec![TransactionOutput::new(92, coin.script_public_key.clone())],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
            0,
            vec![1],
        );
        let quote =
            || HolderQuote { reservation: id(3), payer_address: id(2), packet: &[1], unsigned: &tx, fee: 8, change: 92, cap: 8 };
        let quotes = [quote(), quote()];
        let mut b = HolderBudget { quotes: &quotes, total_cap: 15 };
        assert!(b.consume(id(3), point, &coin, 29, 20).is_err());
        assert!(b.consume(id(4), point, &coin, 30, 20).is_err());
        assert!(b.consume(id(3), TransactionOutpoint::new(id(1), 5), &coin, 30, 20).is_err());
        assert!(b.consume(id(3), point, &UtxoEntry { amount: 99, ..coin.clone() }, 30, 20).is_err());
        b.consume(id(3), point, &coin, 30, 20).unwrap();
        assert!(b.consume(id(3), point, &coin, 30, 20).is_err());
        assert_eq!(b.total_cap, 7);
        assert!(b.finish().is_err());
        let mut wrong = tx.clone();
        wrong.outputs[0].script_public_key = p2pkh_mldsa87_spk(&[4; 64]);
        let mut wrong_sequence = tx.clone();
        wrong_sequence.inputs[0].sequence = 1;
        let mut wrong_ops = tx.clone();
        wrong_ops.inputs[0].sig_op_count = 0;
        for bad in [
            HolderQuote { packet: &[2], ..quote() },
            HolderQuote { unsigned: &wrong_sequence, ..quote() },
            HolderQuote { unsigned: &wrong_ops, ..quote() },
            HolderQuote { payer_address: id(3), ..quote() },
            HolderQuote { cap: 7, ..quote() },
            HolderQuote { unsigned: &wrong, ..quote() },
            HolderQuote { fee: u64::MAX, cap: u64::MAX, ..quote() },
        ] {
            assert!(HolderBudget { quotes: &[bad], total_cap: u64::MAX }.consume(id(3), point, &coin, 30, 20).is_err());
        }
        let mut single = HolderBudget { quotes: &quotes[..1], total_cap: 8 };
        single.consume(id(3), point, &coin, 30, 20).unwrap();
        single.finish().unwrap();
    }
}
