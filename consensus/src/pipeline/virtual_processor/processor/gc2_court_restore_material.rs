//! A material fee is carried in the block whose PALW journal records
//! the duty. Its transaction is spent when that block becomes the
//! security parent of the next selected block. Keep these clocks apart.
use super::super::super::bmr1_restore::material::Leg;
use super::{Hash64, HeaderStoreReader, MaterialCharge, Transaction, VirtualStateProcessor, invalid, io, reader_store_io_error};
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

struct Turn {
    daa: u64,
    main: Leg,
    reference: Option<Leg>,
    seen: [bool; 2],
}

impl Turn {
    fn new(daa: u64, main: Leg, reference: Option<Leg>) -> io::Result<Self> {
        if reference.is_some_and(|r| r.id == main.id || r.input == main.input || r.ordinal == main.ordinal) {
            return Err(invalid("material transaction and reference overlap"));
        }
        Ok(Self { daa, main, reference, seen: [false; 2] })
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

    fn observe(&mut self, removed: bool, point: TransactionOutpoint, coin: UtxoEntry) -> Result<(), StoreError> {
        let (index, leg) = if self.main.input == point {
            (0, self.main)
        } else if let Some(other) = self.reference.filter(|r| r.input == point) {
            (1, other)
        } else {
            return Ok(());
        };
        if !removed || self.seen[index] || leg.check(&coin, self.daa).is_err() {
            return Err(StoreError::DataInconsistency("material charge contradicts physical UTXO debit".into()));
        }
        self.seen[index] = true;
        Ok(())
    }

    fn finish(self) -> io::Result<()> {
        if self.seen != [true, self.reference.is_some()] {
            return Err(invalid("material fee or its separately charged reference was not spent"));
        }
        Ok(())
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
        vp.reopen_debits_v3(link, daa, None, turn, Turn::observe, Turn::finish)
    }

    pub(super) fn finish(mut self, no_child: Option<Hash64>) -> io::Result<()> {
        // The exact snapshot tip is still pre-spend. check_restored_custody_v1
        // opens its physical inputs. An operator query has a pinned child
        // and must reconcile even this last debit before returning amounts.
        if let Some(tip) = no_child {
            self.0.remove(&tip);
        }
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
        let p = TransactionOutpoint::new(h(42), n);
        let tx = Transaction::new(
            0,
            vec![TransactionInput::new(p, vec![], 0, 1)],
            vec![TransactionOutput::new(11, p2pkh_mldsa87_spk(&h(5).as_bytes()))],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![],
        );
        Leg::read(n as usize, &tx, MaterialPayment { transaction: tx.id(), input: p, payer: h(5), fee: 3 }).unwrap()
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
        one.observe(true, a.input, coin(12)).unwrap();
        assert!(one.finish().is_err());
        assert!(new().observe(true, b.input, coin(13)).is_err());
        let mut t = new();
        t.observe(true, b.input, coin(11)).unwrap();
        assert!(t.observe(true, b.input, coin(11)).is_err());
        assert!(t.observe(false, b.input, coin(11)).is_err());
        t.observe(true, a.input, coin(12)).unwrap();
        t.finish().unwrap();
        let mut single = Turn::new(12, a, None).unwrap();
        single.observe(true, a.input, coin(10)).unwrap();
        single.finish().unwrap();
    }

    #[test]
    fn only_the_uncommitted_snapshot_tip_may_retain_a_pre_spend_material_turn() {
        let trial = || {
            let mut t = Trail::default();
            t.remember(h(7), 10, fixture(1), None).unwrap();
            t
        };
        trial().finish(Some(h(7))).unwrap();
        assert!(trial().finish(Some(h(8))).is_err());
        assert!(trial().finish(None).is_err());
        assert!(trial().remember(h(7), 10, fixture(2), None).is_err());
    }
}
