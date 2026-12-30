//! A material fee is carried in the block whose PALW journal records
//! the duty. Its transaction is spent when that block becomes the
//! security parent of the next selected block. Keep these clocks apart.
use super::super::super::bmr1_restore::material::Leg;
use super::{
    Hash64, HeaderStoreReader, MaterialAccount, MaterialCharge, Transaction, VirtualStateProcessor, invalid, io, reader_store_io_error,
};
use kaspa_consensus_core::{
    acceptance_data::AcceptanceData,
    palw_native_resource_v1::{NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1},
    palw_tb1::panel_material::MaterialPayment,
    tx::{TransactionOutpoint, UtxoEntry},
};
use kaspa_database::prelude::StoreError;
use std::collections::BTreeMap;

pub(super) fn leg(txs: &[Transaction], tx: &Transaction, id: Hash64, charge: &MaterialCharge) -> io::Result<Leg> {
    let index = txs.iter().position(|item| std::ptr::eq(item, tx)).ok_or_else(|| invalid("material receipt points outside body"))?;
    Leg::read(index, tx, MaterialPayment { transaction: id, input: charge.input, payer: charge.payer, fee: charge.amount })
}

// A normal change output can net out in its own acceptance. If a later
// Court debit spends it, that coin must have survived the producing edge.
#[derive(Clone, Copy)]
enum Change {
    Unclaimed,
    Required(Option<u64>),
    Seen,
}

struct Turn {
    daa: u64,
    main: Leg,
    reference: Option<Leg>,
    prior: [Option<Hash64>; 2],
    spent: [Option<u64>; 2],
    change: [Change; 2],
}

impl Turn {
    fn new(daa: u64, main: Leg, reference: Option<Leg>) -> io::Result<Self> {
        if reference.is_some_and(|r| r.id == main.id || r.input == main.input || r.ordinal == main.ordinal) {
            return Err(invalid("material transaction and reference overlap"));
        }
        Ok(Self { daa, main, reference, prior: [None; 2], spent: [None; 2], change: [Change::Unclaimed; 2] })
    }
    fn accepted(&self, parent: Hash64, groups: &AcceptanceData) -> io::Result<()> {
        // GC2 places the security parent first. An equal id in a
        // competing contributor or a later edge cannot discharge it.
        let group = groups
            .first()
            .filter(|g| g.block_hash == parent)
            .ok_or_else(|| invalid("material carrier is not first in its accepting edge"))?;
        for leg in std::iter::once(self.main).chain(self.reference) {
            let mut matches =
                group.accepted_transactions.iter().filter(|t| t.index_within_block == leg.ordinal || t.transaction_id == leg.id);
            if matches.next().map(|t| (t.transaction_id, t.index_within_block)) != Some((leg.id, leg.ordinal))
                || matches.next().is_some()
                || groups[1..].iter().any(|g| g.accepted_transactions.iter().any(|t| t.transaction_id == leg.id))
            {
                return Err(invalid("material payment has no unique accepted position"));
            }
        }
        Ok(())
    }

    fn leg(&self, id: Hash64) -> Option<(usize, Leg)> {
        if self.main.id == id { Some((0, self.main)) } else { self.reference.filter(|r| r.id == id).map(|r| (1, r)) }
    }

    fn observe(&mut self, accepted: u64, removed: bool, point: TransactionOutpoint, coin: UtxoEntry) -> Result<(), StoreError> {
        let (index, leg) = if self.main.input == point {
            (0, self.main)
        } else if let Some(other) = self.reference.filter(|r| r.input == point) {
            (1, other)
        } else {
            if let Some((index, leg)) = self.leg(point.transaction_id) {
                let stale = match self.change[index] {
                    Change::Unclaimed => false,
                    Change::Required(creation) => creation.is_some_and(|daa| daa != accepted),
                    Change::Seen => true,
                };
                if removed || point.index != 0 || stale || !leg.created(&coin, accepted) {
                    return Err(StoreError::DataInconsistency("material change differs from its accepted output".into()));
                }
                self.change[index] = Change::Seen;
            }
            return Ok(());
        };
        if !removed
            || self.spent[index].is_some()
            || self.prior[index].is_some() && coin.is_coinbase
            || leg.check(&coin, self.daa).is_err()
        {
            return Err(StoreError::DataInconsistency("material charge contradicts physical UTXO debit".into()));
        }
        self.spent[index] = Some(coin.block_daa_score);
        Ok(())
    }

    fn finish(self) -> io::Result<Self> {
        if self.spent.map(|v| v.is_some()) != [true, self.reference.is_some()] {
            return Err(invalid("material fee or its separately charged reference was not spent"));
        }
        if self.change.iter().any(|c| matches!(c, Change::Required(_))) {
            return Err(invalid("reused material change is missing from its accepting edge"));
        }
        Ok(self)
    }
}

type Slot = (Turn, Option<NativeDemandLeaseV1>);
#[derive(Default)]
pub(super) struct Trail(BTreeMap<Hash64, Slot>);

impl Trail {
    pub(super) fn remember(&mut self, block: Hash64, daa: u64, main: Leg, reference: Option<Leg>) -> io::Result<()> {
        let turn = Turn::new(daa, main, reference)?;
        if self.0.contains_key(&block) {
            return Err(invalid("two material payments in the same selected block"));
        }
        let held = reserve_native_pending_requests_v1(btree_node_envelope_bytes_v1::<Hash64, Slot>() as u64)
            .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
        let slot = self.0.entry(block).or_insert((turn, held));
        if let Some(held) = &slot.1 {
            held.materialized_v1();
        }
        Ok(())
    }

    // Resolve outpoints only after both legs of all retained turns are
    // registered. IDs rather than DAA or map iteration determine lineage.
    pub(super) fn connect(&mut self, account: &MaterialAccount) -> io::Result<()> {
        for (&id, charge) in &account.charges {
            let Some(origin) = account.charges.get(&charge.input.transaction_id) else { continue };
            if !self.0.contains_key(&origin.block) {
                continue; // outside the physical suffix
            }
            let (next, _) = self.0.get_mut(&charge.block).ok_or_else(|| invalid("material change spent before its source"))?;
            let (index, debit) = next.leg(id).ok_or_else(|| invalid("material change has no receiving debit"))?;
            if charge.input != debit.input || charge.block == origin.block || next.prior[index].replace(origin.block).is_some() {
                return Err(invalid("material change has a conflicting receiving debit"));
            }
        }
        Ok(())
    }

    // The walk is newest first. Pass the observed creation DAA back to
    // the producer only after the complete spending edge authenticated.
    fn require_changes(&mut self, turn: Turn) -> io::Result<()> {
        for (i, debit) in std::iter::once(turn.main).chain(turn.reference).enumerate() {
            let Some(block) = turn.prior[i] else { continue };
            let (prior, _) = self.0.get_mut(&block).ok_or_else(|| invalid("material change source is not earlier"))?;
            let (index, producer) = prior.leg(debit.input.transaction_id).ok_or_else(|| invalid("material change source differs"))?;
            if !producer.funds(debit) || !matches!(prior.change[index], Change::Unclaimed) {
                return Err(invalid("material change reused twice or with a different amount or owner"));
            }
            prior.change[index] = Change::Required(turn.spent[i]);
        }
        Ok(())
    }

    // Tip custody verifies the physical unspent input separately. Its
    // producer still has to create the signed gross in the selected past.
    pub(super) fn unspent_tip(&mut self, tip: Hash64) -> io::Result<()> {
        if let Some((turn, _lease)) = self.0.remove(&tip) {
            self.require_changes(turn)?;
        }
        Ok(())
    }

    pub(super) fn edge(&mut self, vp: &VirtualStateProcessor, child: Hash64, parent: Hash64) -> io::Result<()> {
        let Some((turn, _lease)) = self.0.remove(&parent) else { return Ok(()) };
        let link = vp.with_accepted_link_inner_v1(child, |link, accepted| {
            if link.parent() != parent || link.block() != child || parent == child {
                return Err(invalid("wrong material settlement edge"));
            }
            turn.accepted(parent, accepted)?;
            Ok(link)
        })?;
        let daa = vp.headers_store.get_daa_score(child).map_err(reader_store_io_error)?;
        let checked =
            vp.reopen_debits_v3(link, daa, None, turn, |t, removed, point, coin| t.observe(daa, removed, point, coin), Turn::finish)?;
        self.require_changes(checked)
    }

    pub(super) fn finish(self) -> io::Result<()> {
        if !self.0.is_empty() {
            return Err(invalid("material settlement left the selected history"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData},
        mldsa87_primitives::p2pkh_mldsa87_spk,
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{TransactionInput, TransactionOutput},
    };
    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }
    fn fixture(n: u32) -> Leg {
        paid(n, TransactionOutpoint::new(h(42), n), 11, h(5))
    }
    fn paid(n: u32, p: TransactionOutpoint, change: u64, payer: Hash64) -> Leg {
        let tx = Transaction::new(
            0,
            vec![TransactionInput::new(p, vec![], 0, 1)],
            vec![TransactionOutput::new(change, p2pkh_mldsa87_spk(&payer.as_bytes()))],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![],
        );
        Leg::read(n as usize, &tx, MaterialPayment { transaction: tx.id(), input: p, payer, fee: 3 }).unwrap()
    }
    fn coin(daa: u64) -> UtxoEntry {
        UtxoEntry::new(14, p2pkh_mldsa87_spk(&h(5).as_bytes()), daa, false)
    }

    #[test]
    fn material_acceptance_requires_both_original_indices_in_the_security_parent() {
        let (a, b) = (fixture(2), fixture(4));
        let row = |l: Leg| AcceptedTxEntry { transaction_id: l.id, index_within_block: l.ordinal };
        let group = |i, legs: Vec<Leg>| MergesetBlockAcceptanceData {
            block_hash: h(i),
            accepted_transactions: legs.into_iter().map(row).collect(),
        };
        let t = Turn::new(12, a, Some(b)).unwrap();
        t.accepted(h(1), &vec![group(1, vec![a, b])]).unwrap();
        let mut shifted = b;
        shifted.ordinal = 3;
        for groups in [
            vec![group(1, vec![a]), group(2, vec![b])],
            vec![group(1, vec![a, b]), group(2, vec![b])],
            vec![group(2, vec![a, b])],
            vec![group(1, vec![a, shifted])],
        ] {
            assert!(t.accepted(h(1), &groups).is_err());
        }
    }

    #[test]
    fn physical_material_pair_cannot_use_the_following_clock_or_recreate_a_spent_input() {
        let (a, b) = (fixture(2), fixture(4));
        let new = || Turn::new(12, a, Some(b)).unwrap();
        let mut duplicate = b;
        duplicate.input = a.input;
        assert!(Turn::new(12, a, Some(duplicate)).is_err());
        let mut one = new();
        one.observe(13, true, a.input, coin(12)).unwrap();
        assert!(one.finish().is_err());
        assert!(new().observe(13, true, b.input, coin(13)).is_err());
        let mut t = new();
        t.observe(13, true, b.input, coin(11)).unwrap();
        assert!(t.observe(13, true, b.input, coin(11)).is_err());
        assert!(t.observe(13, false, b.input, coin(11)).is_err());
        t.observe(13, true, a.input, coin(12)).unwrap();
        t.finish().unwrap();
        let mut single = Turn::new(12, a, None).unwrap();
        single.observe(13, true, a.input, coin(10)).unwrap();
        single.finish().unwrap();
    }

    fn linked(next: Leg) -> Trail {
        let (a, b) = (fixture(2), fixture(4));
        let mut account = MaterialAccount::default();
        for (leg, block, reference) in [(a, h(7), false), (b, h(7), true), (next, h(8), false)] {
            account.charges.insert(
                leg.id,
                MaterialCharge { block, daa: 12, ms: 50, response: true, reference, input: leg.input, payer: h(5), amount: 3 },
            );
        }
        let mut trail = Trail::default();
        trail.remember(h(8), 12, next, None).unwrap();
        trail.remember(h(7), 12, a, Some(b)).unwrap();
        trail.connect(&account).unwrap();
        trail
    }

    #[test]
    fn reused_reference_change_requires_its_exact_creation_and_later_physical_debit() {
        let (a, b) = (fixture(2), fixture(4));
        let change = TransactionOutpoint::new(b.id, 0);
        let next = paid(1, change, 8, h(5));
        let value = |amount, owner: Hash64, daa, reward| UtxoEntry::new(amount, p2pkh_mldsa87_spk(&owner.as_bytes()), daa, reward);
        let earlier = |created| {
            let mut trail = linked(next);
            let (mut later, _lease) = trail.0.remove(&h(8)).unwrap();
            later.observe(13, true, change, value(11, h(5), created, false)).unwrap();
            trail.require_changes(later.finish().unwrap()).unwrap();
            let (mut prior, _lease) = trail.0.remove(&h(7)).unwrap();
            prior.observe(12, true, a.input, coin(11)).unwrap();
            prior.observe(12, true, b.input, coin(11)).unwrap();
            prior
        };
        // Both carrier clocks can tie. The main change may have netted
        // out, but the reference was spent on the following edge.
        assert!(earlier(12).finish().is_err());
        let mut ok = earlier(12);
        ok.observe(12, false, change, value(11, h(5), 12, false)).unwrap();
        ok.finish().unwrap();
        for wrong in [value(10, h(5), 12, false), value(11, h(6), 12, false), value(11, h(5), 11, false), value(11, h(5), 12, true)] {
            assert!(earlier(12).observe(12, false, change, wrong).is_err());
        }
        assert!(earlier(11).observe(12, false, change, value(11, h(5), 12, false)).is_err());
        let mut reversed = linked(next);
        let _ = reversed.0.remove(&h(7)).unwrap();
        assert!(reversed.unspent_tip(h(8)).is_err());
    }

    #[test]
    fn material_tip_reuse_keeps_the_prior_gross_required_without_claiming_a_tip_spend() {
        let change = TransactionOutpoint::new(fixture(4).id, 0);
        let mut trail = linked(paid(1, change, 8, h(5)));
        trail.unspent_tip(h(8)).unwrap();
        let (prior, _lease) = trail.0.remove(&h(7)).unwrap();
        assert!(matches!(prior.change[1], Change::Required(None)));
        for bad in
            [paid(1, change, 9, h(5)), paid(1, change, 8, h(6)), paid(1, TransactionOutpoint::new(change.transaction_id, 1), 8, h(5))]
        {
            assert!(linked(bad).unspent_tip(h(8)).is_err());
        }
    }

    #[test]
    fn only_the_uncommitted_snapshot_tip_may_retain_a_pre_spend_material_turn() {
        let trial = || {
            let mut t = Trail::default();
            t.remember(h(7), 10, fixture(1), None).unwrap();
            t
        };
        let mut tip = trial();
        tip.unspent_tip(h(7)).unwrap();
        tip.finish().unwrap();
        let mut different = trial();
        different.unspent_tip(h(8)).unwrap();
        assert!(different.finish().is_err());
        assert!(trial().finish().is_err());
        assert!(trial().remember(h(7), 10, fixture(2), None).is_err());
    }
}
