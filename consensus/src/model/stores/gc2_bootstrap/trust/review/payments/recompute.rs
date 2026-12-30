//! Replay the externally backed part of the paid inventory from the old
//! checkpoint. The reviewed release owns the final commitment format.
//! No record bytes or expected digest enter this computation.
use super::*;

// Positions are one-based indices into the direct payment edges. Events
// in the same block are separate sets in native primary-key order. The
// snapshot does not establish a transaction order within that block.
#[derive(Default)]
pub(super) struct Changes<'a> {
    pub(super) legacy: Vec<&'a v1::LockRow>,
    pub(super) reservations: Vec<Reservation<'a>>,
    pub(super) settlements: Vec<&'a v2::LockRow>,
}

#[derive(Clone, Copy)]
pub(super) struct Reservation<'a>(&'a v2::LockRow);

impl Reservation<'_> {
    // Use the actual reservation fields but do not expose a future receipt
    // on the block at which this request was first locked.
    pub(super) fn unpaid(self) -> v2::LockRow {
        v2::LockRow { paid: None, ..*self.0 }
    }
}

pub(super) struct History<'a> {
    pub(super) edges: &'a [Edge<'a>],
    pub(super) changes: BTreeMap<usize, Changes<'a>>,
}

#[derive(Default)]
struct Book<'a> {
    legacy: BTreeMap<Hash64, &'a v1::LockRow>,
    // A terminal row can already include a receipt. Its payment only
    // takes effect when the accepting edge is reached.
    reservations: BTreeMap<Hash64, (Reservation<'a>, Option<&'a v2::Payment>)>,
    transactions: BTreeSet<Hash64>,
    inputs: BTreeSet<(Hash64, u32)>,
}

impl<'a> Book<'a> {
    fn legacy(&mut self, row: &'a v1::LockRow) -> io::Result<()> {
        if self.legacy.insert(row.request.id()?, row).is_some() {
            return Err(invalid("replayed V1 reservation twice"));
        }
        Ok(())
    }

    fn reserve(&mut self, row: Reservation<'a>) -> io::Result<()> {
        if self.reservations.insert(row.0.request.id()?, (row, None)).is_some() {
            return Err(invalid("replayed V2 reservation twice"));
        }
        Ok(())
    }

    fn settle(&mut self, row: &'a v2::LockRow) -> io::Result<()> {
        let receipt = row.paid.as_ref().ok_or_else(|| invalid("missing replayed payment"))?;
        let (locked, paid) = self.reservations.get_mut(&row.request.id()?).ok_or_else(|| invalid("missing replayed reservation"))?;
        // The V2 payout spends escrow output zero of the intent and a
        // separate fee outpoint. Reusing either as either input would
        // spend the same output twice, even with distinct transaction IDs.
        if paid.is_some()
            || !preserved(locked.0, row)
            || [locked.0.intent_tx, receipt.tx, receipt.fee_tx].contains(&Hash64::default())
            || !self.transactions.insert(receipt.tx)
            || !self.inputs.insert((locked.0.intent_tx, 0))
            || !self.inputs.insert((receipt.fee_tx, receipt.fee_index))
        {
            return Err(invalid("replayed external payment changed its lock or reused an input or transaction"));
        }
        *paid = Some(receipt);
        Ok(())
    }

    fn compare(&self, expected: External<'_>) -> io::Result<()> {
        if self.legacy.len() != expected.locks.len() || self.reservations.len() != expected.payouts.len() {
            return Err(invalid("replayed external obligation count differs"));
        }
        for row in expected.locks {
            if self.legacy.get(&row.request.id()?).copied() != Some(row) {
                return Err(invalid("replayed V1 reservation differs"));
            }
        }
        for row in expected.payouts {
            let &(original, paid) = self.reservations.get(&row.request.id()?).ok_or_else(|| invalid("missing replayed payout"))?;
            if *row != (v2::LockRow { paid: paid.copied(), ..original.unpaid() }) {
                return Err(invalid("replayed external reservation or receipt differs"));
            }
        }
        Ok(())
    }
}

impl<'a> History<'a> {
    pub(super) fn reconstruct(
        edges: &'a [Edge<'a>],
        path: &BTreeMap<Hash64, usize>,
        anchor: Hash64,
        prior: External<'a>,
        corrected: External<'a>,
        installed: External<'a>,
    ) -> io::Result<Self> {
        let mut book = Book::default();
        // These payments are already recorded at the prior origin. Consume
        // their inputs once, but never add them to a later block's flow.
        for row in prior.locks {
            book.legacy(row)?;
        }
        for row in prior.payouts {
            book.reserve(Reservation(row))?;
            if row.paid.is_some() {
                book.settle(row)?;
            }
        }
        let mut changes = BTreeMap::<usize, Changes<'a>>::new();
        let position = |block| path.get(&block).copied().filter(|&p| p != 0);
        for row in installed.locks {
            if let Some(at) = position(row.block) {
                changes.entry(at).or_default().legacy.push(row);
            }
        }
        for row in installed.payouts {
            if let Some(at) = position(row.block) {
                changes.entry(at).or_default().reservations.push(Reservation(row));
            }
            if let Some(at) = row.paid.and_then(|r| position(r.block)) {
                changes.entry(at).or_default().settlements.push(row);
            }
        }
        let history = Self { edges, changes };
        let boundary = *path.get(&anchor).ok_or_else(|| invalid("missing recovery anchor in direct payment history"))?;
        if boundary == 0 {
            book.compare(corrected)?;
        }
        for at in 1..=history.edges.len() {
            if let Some(batch) = history.changes.get(&at) {
                for &row in &batch.legacy {
                    book.legacy(row)?;
                }
                for &row in &batch.reservations {
                    book.reserve(row)?;
                }
                for &row in &batch.settlements {
                    book.settle(row)?;
                }
            }
            if at == boundary {
                book.compare(corrected)?;
            }
        }
        book.compare(installed)?;
        Ok(history)
    }
}

#[cfg(test)]
#[test]
fn recompute_carries_prior_payments_once_and_replays_each_later_settlement_before_the_release_function() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let old = local(dir.path()).manifest;
    let h = Hash64::from_u64_word;
    let target = ManifestV1 { generation: 2, previous: old.digest().unwrap(), block: h(20), ..old };
    let cut = PaymentCut::at(target.block, h(22));
    let (lock, prior) = payout_fixture();
    let previous = v2::LockRow { paid: Some(prior), ..lock };
    let pending = v2::LockRow {
        request: v2::Request { nonce: 2, source: h(28), ..lock.request },
        source_tx: h(29),
        fee_tx: h(30),
        intent_tx: h(31),
        block: target.block,
        ..lock
    };
    let receipt = v2::Payment { tx: h(25), fee_index: 1, block: cut.block, prefix: v2::Prefix { block: h(21), root: h(23) }, ..prior };
    let edges = [
        Edge { parent: old.block, block: target.block, coinbase: h(41), drain: &[] },
        Edge { parent: target.block, block: receipt.prefix.block, coinbase: h(42), drain: &[] },
        Edge { parent: receipt.prefix.block, block: cut.block, coinbase: h(43), drain: &[] },
    ];
    let legacy = [v1::LockRow { block: cut.block, ..legacy_fixture(lock) }];
    let run = |intent_tx, payment| {
        let mut middle = [previous, v2::LockRow { intent_tx, ..pending }];
        middle.sort_by_key(|row| row.request.id().unwrap().as_bytes());
        let mut end = middle;
        end.iter_mut().find(|r| r.request.nonce == 2).unwrap().paid = Some(payment);
        let opening = Opening {
            key: Binding {
                old: old.digest().unwrap(),
                corrected: target.digest().unwrap(),
                record_sha256: "review",
                generation_sha256: "export",
                commitment: h(50),
            },
            payments: &edges,
            prior_external: External { locks: &[], payouts: &[previous] },
            corrected_external: External { locks: &[], payouts: &middle },
            exported_external: Some((cut.block, External { locks: &legacy, payouts: &end })),
            verifier: Some(|_, _, _, history, _, _, _| {
                assert_eq!(history.edges.len(), 3);
                assert_eq!(history.changes.len(), 2);
                let locks = &history.changes[&1].reservations;
                assert_eq!(locks.len(), 1);
                assert_eq!(locks[0].unpaid().paid, None);
                assert!(history.changes[&1].settlements.is_empty());
                assert_eq!(history.changes[&3].legacy.len(), 1);
                assert_eq!(history.changes[&3].settlements.len(), 1);
                assert_eq!(history.changes[&3].settlements[0].request.nonce, 2);
                Ok(Hash64::from_u64_word(50))
            }),
        };
        opening.recompute(old, target, cut)
    };
    // The two payouts spend distinct outputs of one fee transaction.
    assert_eq!(run(pending.intent_tx, receipt).unwrap(), 3);
    assert!(run(pending.intent_tx, v2::Payment { tx: prior.tx, ..receipt }).is_err());
    assert!(run(pending.intent_tx, v2::Payment { fee_index: prior.fee_index, ..receipt }).is_err());
    assert!(run(lock.intent_tx, receipt).is_err());
    assert!(run(prior.fee_tx, receipt).is_err());
    assert!(run(pending.intent_tx, v2::Payment { fee_tx: lock.intent_tx, fee_index: 0, ..receipt }).is_err());
}
