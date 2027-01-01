//! Join selected Court transactions to their physical funding on the
//! accepting edge. No current UTXO or amount supplied by a reader can
//! stand in for an original debit. All state here is disposable.
use super::*;
use kaspa_consensus_core::{
    acceptance_data::AcceptanceData,
    palw_gc2::header::Gc2AcceptedLink,
    palw_native_resource_v1::{NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1},
    tx::{TransactionOutpoint, UtxoEntry},
};
use kaspa_database::prelude::StoreError;
use std::collections::BTreeMap;

type Key = (Hash64, u32);
type Position = (u32, u32);

fn key(point: TransactionOutpoint) -> Key {
    (point.transaction_id, point.index)
}

enum Row {
    // First output zero was created and removed on this same edge.
    Deposit,
    Input { spend: Position, creator: Option<(Hash64, u32)>, coin: Option<UtxoEntry> },
}

pub(super) struct Funding {
    rows: BTreeMap<Key, Row>,
    _lease: Option<NativeDemandLeaseV1>,
}

impl Funding {
    pub(super) fn new(count: usize) -> io::Result<Self> {
        // One or two inputs and at most one dedicated output per record.
        let bytes = count
            .checked_mul(3)
            .and_then(|n| n.checked_mul(btree_node_envelope_bytes_v1::<Key, Row>()))
            .and_then(|n| n.checked_add(2 * size_of::<UtxoEntry>()))
            .ok_or_else(|| invalid("Court funding index overflow"))?;
        let lease = reserve_native_pending_requests_v1(bytes as u64).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
        Ok(Self { rows: BTreeMap::new(), _lease: lease })
    }

    pub(super) fn remember(&mut self, record: &Carrier, tx: &Transaction) -> io::Result<()> {
        let at = record.position();
        if let Some((point, ..)) = record.deposit()
            && self.rows.insert(key(point), Row::Deposit).is_some()
        {
            return Err(invalid("Court deposit output already used"));
        }
        for i in &tx.inputs {
            let row = Row::Input { spend: (at.group, at.order), creator: None, coin: None };
            if self.rows.insert(key(i.previous_outpoint), row).is_some() {
                return Err(invalid("Court funding input used twice"));
            }
        }
        Ok(())
    }

    fn creators(&mut self, accepted: &AcceptanceData) -> io::Result<()> {
        // One ordered scan of the authenticated acceptance. An in-prefix
        // creation and spend cancel in the net delta. The creator must be
        // unique and earlier, even if both headers have the same DAA.
        for (i, group) in accepted.iter().enumerate() {
            let group_no = u32::try_from(i).map_err(|_| invalid("Court funding group overflow"))?;
            for e in &group.accepted_transactions {
                let id = e.transaction_id;
                for row in self.rows.range_mut((id, 0)..=(id, u32::MAX)).map(|(_, row)| row) {
                    if let Row::Input { spend, creator, .. } = row {
                        let order = e.index_within_block;
                        if (group_no, order) >= *spend || creator.replace((group.block_hash, order)).is_some() {
                            return Err(invalid("Court funding creator missing its unique earlier position"));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn observe(&mut self, removed: bool, point: TransactionOutpoint, entry: UtxoEntry) -> Result<(), StoreError> {
        let Some(row) = self.rows.get_mut(&key(point)) else { return Ok(()) };
        if let Row::Input { creator: None, coin, .. } = row
            && removed
            && coin.is_none()
        {
            *coin = Some(entry);
            return Ok(());
        }
        Err(StoreError::DataInconsistency("Court input or dedicated output conflicts with physical UTXO delta".into()))
    }

    fn take(&mut self, point: TransactionOutpoint) -> io::Result<(Key, Option<(Hash64, u32)>, Option<UtxoEntry>)> {
        let k = key(point);
        match self.rows.remove(&k) {
            Some(Row::Input { creator, coin, .. }) if creator.is_some() != coin.is_some() => Ok((k, creator, coin)),
            _ => Err(invalid("Court funding lacks an exact debit or earlier creator")),
        }
    }

    fn check_inputs(
        &mut self,
        read: &impl Fn(Hash64) -> io::Result<Block>,
        tx: &Transaction,
        record: &Carrier,
        daa: u64,
    ) -> io::Result<u64> {
        if !(1..=2).contains(&tx.inputs.len()) {
            return Err(invalid("Court funding input count differs"));
        }
        let mut scripts = [None, None];
        let mut inputs = Vec::with_capacity(tx.inputs.len());
        for (input, lease) in tx.inputs.iter().zip(&mut scripts) {
            let ((id, index), creator, coin) = self.take(input.previous_outpoint)?;
            if let Some(coin) = coin {
                inputs.push(coin);
                continue;
            }
            let (source, order) = creator.ok_or_else(|| invalid("missing Court creator"))?;
            let body = read(source)?;
            let prior = body
                .transactions
                .get(order as usize)
                .filter(|p| p.id_is_current() && p.id() == id)
                .ok_or_else(|| invalid("Court funding creator differs from accepted transaction"))?;
            let output = prior.outputs.get(index as usize).ok_or_else(|| invalid("Court funding output missing"))?;
            *lease = reserve_native_pending_requests_v1(output.script_public_key.script().len() as u64)
                .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
            inputs.push(UtxoEntry::new(output.value, output.script_public_key.clone(), daa, prior.is_coinbase()));
            if let Some(l) = lease {
                l.materialized_v1();
            }
        }
        record.check_retained_inputs(tx, inputs, daa)
    }

    pub(super) fn check(
        mut self,
        vp: &VirtualStateProcessor,
        link: Gc2AcceptedLink,
        accepted: &AcceptanceData,
        records: &[Carrier],
        meter: &mut OrdinaryMeter<'_>,
        daa: u64,
        read: impl Fn(Hash64) -> io::Result<Block>,
    ) -> io::Result<()> {
        self.creators(accepted)?;
        vp.reopen_debits_v3(link, daa, None, self, Funding::observe, |mut funding| {
            for group in records.chunk_by(|a, b| a.position().group == b.position().group) {
                let source = group[0].accepted_source(link.profile(), link.block(), accepted)?;
                let body = read(source)?;
                for record in group {
                    let tx = body
                        .transactions
                        .get(record.position().order as usize)
                        .ok_or_else(|| invalid("Court funding transaction missing"))?;
                    meter.observe(record, funding.check_inputs(&read, tx, record, daa)?)?;
                }
            }
            if funding.rows.values().any(|r| !matches!(r, Row::Deposit)) {
                return Err(invalid("Court funding left an unconsumed input"));
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData},
        mldsa87_primitives::p2pkh_mldsa87_spk,
    };
    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }
    fn coin() -> UtxoEntry {
        UtxoEntry::new(7, p2pkh_mldsa87_spk(&h(11).as_bytes()), 12, false)
    }
    fn request() -> Funding {
        let mut f = Funding::new(1).unwrap();
        f.rows.insert((h(1), 1), Row::Input { spend: (1, 3), creator: None, coin: None });
        f.rows.insert((h(2), 0), Row::Deposit);
        f
    }
    #[test]
    fn court_originals_distinguish_same_prefix_change_from_a_parent_debit() {
        let p = TransactionOutpoint::new(h(1), 1);
        let creator = |index| AcceptedTxEntry { transaction_id: h(1), index_within_block: index };
        let group = |id, entries| MergesetBlockAcceptanceData { block_hash: h(id), accepted_transactions: entries };
        let mut f = request();
        f.creators(&vec![group(5, vec![creator(7)])]).unwrap();
        assert!(f.observe(true, p, coin()).is_err());
        assert_eq!(f.take(p).unwrap().1, Some((h(5), 7)));
        assert!(f.take(p).is_err());
        for bad in [
            vec![group(5, vec![creator(2), creator(3)])],
            vec![group(5, vec![]), group(6, vec![creator(3)])],
            vec![group(5, vec![]), group(6, vec![creator(4)])],
        ] {
            assert!(request().creators(&bad).is_err());
        }
        let mut f = request();
        f.observe(true, p, coin()).unwrap();
        assert!(f.observe(true, p, coin()).is_err());
        assert_eq!(f.take(p).unwrap().2, Some(coin()));
        assert!(request().take(p).is_err());
    }

    #[test]
    fn court_escrow_output_cannot_survive_or_reappear_in_the_net_diff() {
        for side in [true, false] {
            assert!(request().observe(side, TransactionOutpoint::new(h(2), 0), coin()).is_err());
            request().observe(side, TransactionOutpoint::new(h(2), 1), coin()).unwrap();
        }
        assert!(request().observe(false, TransactionOutpoint::new(h(1), 1), coin()).is_err());
    }
}
