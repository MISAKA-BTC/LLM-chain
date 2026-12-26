//! Selected-parent checks for a complete, ordered set of future Consistent
//! fees. No transaction, cut, signature or grant is synthesized here.
use super::super::Projection;
use super::{consistency::Duty, invalid};
use crate::{
    Hash64,
    palw_tb1::rebootstrap::RecoveryPurpose,
    tx::{TransactionOutpoint, UtxoEntry},
};
use std::{collections::BTreeSet, io};

#[derive(Clone, Copy)]
pub struct ConsistencyFee {
    pub purpose: RecoveryPurpose,
    pub dealer: u8,
    pub sender: u8,
    pub point: TransactionOutpoint,
    pub payer: Hash64,
    pub fee: u64,
    pub change: u64,
    pub mass: u64,
    pub cap: u64,
}

impl ConsistencyFee {
    // The canonical refund uses the original script. Neither a fabricated
    // phase cut nor an unsigned future broadcast is needed to price storage.
    pub fn storage_mass(&self, entry: &UtxoEntry, parameter: u64) -> io::Result<u64> {
        let output = crate::tx::TransactionOutput::new(self.change, entry.script_public_key.clone());
        crate::mass::calc_storage_mass(false, std::iter::once(entry.into()), std::iter::once((&output).into()), parameter)
            .ok_or_else(invalid)
    }
}

struct Batch<'a> {
    remaining: u64,
    fees: &'a [ConsistencyFee],
    duties: BTreeSet<(Hash64, u8, u8)>,
    points: BTreeSet<(Hash64, u32)>,
}

impl Batch<'_> {
    fn consume(
        &mut self,
        round: Hash64,
        point: TransactionOutpoint,
        entry: &UtxoEntry,
        daa: u64,
        maturity: u64,
    ) -> io::Result<Hash64> {
        let (q, rest) = self.fees.split_first().ok_or_else(invalid)?;
        let duty = Duty::new(round, q.dealer.into(), q.sender.into()).ok_or_else(invalid)?;
        let digest = duty.commitment(point, q.payer, q.change, q.mass).ok_or_else(invalid)?;
        let remaining = self.remaining.checked_sub(q.fee).ok_or_else(invalid)?;
        if q.point != point
            || self.duties.contains(&(round, q.dealer, q.sender))
            || self.points.contains(&(point.transaction_id, point.index))
        {
            return Err(invalid());
        }
        super::check_coin(point, entry, daa, maturity, q.payer, q.fee, q.change, q.cap)?;
        self.duties.insert((round, q.dealer, q.sender));
        self.points.insert((point.transaction_id, point.index));
        self.remaining = remaining;
        self.fees = rest;
        Ok(digest)
    }
}

impl Projection {
    /// Compute in canonical book order on the conflict-filtered UTXO view.
    /// This is preflight only and cannot be used as an EBL03 approval.
    pub fn consistency_fee_preflight(
        &self,
        params: &crate::config::params::Params,
        fees: &[ConsistencyFee],
        total_cap: u64,
        daa: u64,
        mut available: impl FnMut(TransactionOutpoint) -> io::Result<UtxoEntry>,
    ) -> io::Result<Vec<Hash64>> {
        let selected = self.receipt.selected;
        if daa < selected.state_daa || fees.is_empty() || fees.len() > super::super::super::book::MAX_COINS {
            return Err(invalid());
        }
        let mut batch = Batch { remaining: total_cap, fees, duties: BTreeSet::new(), points: BTreeSet::new() };
        let mut digests = Vec::with_capacity(fees.len());
        self.book.check_new_inputs(
            selected.assignment.as_bytes(),
            self.before.prefix().base_edge,
            self.stored_terms()?,
            |owner, id, index| {
                let purpose = batch.fees.first().ok_or_else(invalid)?.purpose;
                let p = purpose.ordinal() as usize;
                let (expected, cuts) = if purpose == RecoveryPurpose::Role {
                    (selected.assignment.as_bytes(), &self.progress.role)
                } else {
                    let Ok(Some(pair)) = &self.progress.paid else { return Err(invalid()) };
                    (self.paid_owner.ok_or_else(invalid)?, &pair[p])
                };
                let lane = self.terms[p].ok_or_else(invalid)?.lane;
                if expected != owner || !cuts.exchange_open(daa, lane.release_daa) {
                    return Err(invalid());
                }
                let point = TransactionOutpoint::new(Hash64::from_bytes(id), index);
                let entry = available(point)?;
                let quote = batch.fees.first().ok_or_else(invalid)?;
                if quote.storage_mass(&entry, params.storage_mass_parameter)? != quote.mass {
                    return Err(invalid());
                }
                digests.push(batch.consume(self.round(purpose)?, point, &entry, daa, self.coinbase_maturity)?);
                Ok(())
            },
        )?;
        if !batch.fees.is_empty() {
            return Err(invalid());
        }
        Ok(digests)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mldsa87_primitives::p2pkh_mldsa87_spk;
    #[test]
    fn failure_cannot_consume_a_later_slot_or_change_remaining_budget() {
        let id = |i| Hash64::from_bytes([i; 64]);
        let point = |i| TransactionOutpoint::new(id(1), i);
        let entry = UtxoEntry::new(100, p2pkh_mldsa87_spk(&id(2).as_bytes()), 5, false);
        let fee = ConsistencyFee {
            purpose: RecoveryPurpose::Role,
            dealer: 1,
            sender: 2,
            point: point(0),
            payer: id(2),
            fee: 3,
            change: 97,
            mass: 9,
            cap: 3,
        };
        let fees = [fee, ConsistencyFee { point: point(1), ..fee }, fee];
        let mut b = Batch { fees: &fees, remaining: 9, duties: BTreeSet::new(), points: BTreeSet::new() };
        assert!(b.consume(id(3), point(0), &entry, 4, 100).is_err());
        assert!(b.consume(id(3), point(1), &entry, 5, 100).is_err());
        assert_eq!((b.remaining, b.fees.len()), (9, 3));
        b.consume(id(3), point(0), &entry, 5, 100).unwrap();
        assert!(b.consume(id(3), point(1), &entry, 5, 100).is_err());
        assert_eq!((b.remaining, b.fees.len()), (6, 2));
        b.remaining = 2;
        assert!(b.consume(id(4), point(1), &entry, 5, 100).is_err());
        b.remaining = 6;
        b.consume(id(4), point(1), &entry, 5, 100).unwrap();
        assert!(b.consume(id(5), point(0), &entry, 5, 100).is_err());
        assert_eq!((b.remaining, b.fees.len()), (3, 1));
    }
}
