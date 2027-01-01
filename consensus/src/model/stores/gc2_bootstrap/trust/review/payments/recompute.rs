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

impl<'a> Changes<'a> {
    // Use the same event projection in the per-release replay and across
    // overlapping archives. The source inventories are in native key order.
    pub(super) fn at_blocks<K: Ord>(installed: External<'a>, position: impl Fn(Hash64) -> Option<K>) -> BTreeMap<K, Self> {
        let mut changes = BTreeMap::<K, Self>::new();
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
        changes
    }

    pub(super) fn agrees(&self, other: &Self) -> bool {
        self.legacy == other.legacy
            && self.settlements == other.settlements
            && self.reservations.iter().copied().map(Reservation::unpaid).eq(other
                .reservations
                .iter()
                .copied()
                .map(Reservation::unpaid))
    }
}

pub(super) struct Projection<'a> {
    pub(super) changes: BTreeMap<usize, Changes<'a>>,
    pub(super) peak_pending: u32,
    // Old, corrected and exported external obligations. Coinbase drains
    // remain independent and ordered in the direct edges.
    pub(super) balances: [Balances; 3],
}

pub(super) struct History<'a> {
    // From the old native state, not the manifest's wrapped commitment.
    pub(super) prior: v2::Prefix,
    pub(super) edges: &'a [Edge<'a>],
    pub(super) changes: BTreeMap<usize, Changes<'a>>,
    pub(super) balances: [Balances; 3],
}

#[derive(Default)]
struct Book<'a> {
    legacy: BTreeMap<Hash64, &'a v1::LockRow>,
    // A terminal row can already include a receipt. Its payment only
    // takes effect when the accepting edge is reached.
    reservations: BTreeMap<Hash64, (Reservation<'a>, Option<&'a v2::Payment>)>,
    spent: Spent,
    totals: Balances,
}

// One set per selected review, never a global cache. The accepting edge
// can change on a reorg. A V2 payment consumes output zero of its intent
// and a separate fee outpoint, with one namespace for both input roles.
#[derive(Default)]
pub(super) struct Spent {
    transactions: BTreeMap<Hash64, Hash64>,
    inputs: BTreeSet<(Hash64, u32)>,
}

impl Spent {
    pub(super) fn consume(&mut self, intent: Hash64, receipt: &v2::Payment) -> io::Result<()> {
        let escrow = (intent, 0);
        let fee = (receipt.fee_tx, receipt.fee_index);
        if [intent, receipt.tx, receipt.fee_tx].contains(&Hash64::default())
            || escrow == fee
            || self.transactions.contains_key(&receipt.tx)
            || self.inputs.contains(&escrow)
            || self.inputs.contains(&fee)
        {
            return Err(invalid("recovery payments reuse a transaction, escrow or fee input"));
        }
        self.transactions.insert(receipt.tx, intent);
        self.inputs.extend([escrow, fee]);
        Ok(())
    }

    pub(super) fn payment_intent(&self, tx: Hash64) -> Option<Hash64> {
        self.transactions.get(&tx).copied()
    }

    pub(super) fn matches(&self, intent: Hash64, payment: Hash64) -> bool {
        self.transactions.get(&payment) == Some(&intent)
    }
}

impl<'a> Book<'a> {
    fn legacy(&mut self, row: &'a v1::LockRow) -> io::Result<()> {
        if self.legacy.insert(row.request.id()?, row).is_some() {
            return Err(invalid("replayed V1 reservation twice"));
        }
        self.totals.legacy = self.totals.legacy.with_lock(row)?;
        Ok(())
    }

    fn reserve(&mut self, row: Reservation<'a>) -> io::Result<()> {
        let source = kaspa_consensus_core::tx::TransactionOutpoint::new(row.0.source_tx, row.0.source_index);
        if row.0.request.source != v2::Request::source_id(&source) {
            return Err(invalid("recovery reservation names another original V2 outpoint"));
        }
        if self.reservations.insert(row.0.request.id()?, (row, None)).is_some() {
            return Err(invalid("replayed V2 reservation twice"));
        }
        self.totals.payouts = self.totals.payouts.with_event(&row.unpaid())?;
        Ok(())
    }

    fn settle(&mut self, row: &'a v2::LockRow) -> io::Result<u64> {
        let receipt = row.paid.as_ref().ok_or_else(|| invalid("missing replayed payment"))?;
        let (locked, paid) = self.reservations.get_mut(&row.request.id()?).ok_or_else(|| invalid("missing replayed reservation"))?;
        if paid.is_some() || !preserved(locked.0, row) {
            return Err(invalid("replayed external payment changed or already settled its lock"));
        }
        self.spent.consume(locked.0.intent_tx, receipt)?;
        self.totals.payouts = self.totals.payouts.with_event(row)?;
        *paid = Some(receipt);
        Ok(receipt.daa)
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

// A pruned predecessor can have several surviving observations of the
// same older block. Its V1 holds, V2 reservations and receipts must all
// agree, even when the block predates the direct payment edge list.
fn prior_clocks(old: ManifestV1, prior: External<'_>) -> io::Result<BTreeMap<Hash64, u64>> {
    let mut known = BTreeMap::from([(old.block, old.daa)]);
    let events = prior
        .locks
        .iter()
        .map(|row| (row.block, row.daa))
        .chain(prior.payouts.iter().map(|row| (row.block, row.daa)))
        .chain(prior.payouts.iter().filter_map(|row| row.paid).map(|paid| (paid.block, paid.daa)));
    for (block, daa) in events {
        if daa > old.daa || known.insert(block, daa).is_some_and(|seen| seen != daa) {
            return Err(invalid("inherited obligations disagree on a block or the prior recovery clock"));
        }
    }
    Ok(known)
}

// The signed prefix must be later in DAA than both protected inputs.
// A block without a retained event need not have a known DAA. Its first
// subsequent observed clock is still an upper bound on its signing time.
// Position zero is also the upper bound for signatures before the archive.
fn signing_bounds(
    rows: &[v2::LockRow],
    path: &BTreeMap<Hash64, usize>,
    prior: &BTreeMap<Hash64, u64>,
) -> io::Result<BTreeMap<usize, u64>> {
    let mut origins = BTreeMap::new();
    for payment in rows.iter().filter_map(|row| row.paid) {
        if origins.insert(payment.tx, (payment.block, payment.daa)).is_some() {
            return Err(invalid("duplicate payment carrier in recovery history"));
        }
    }
    let mut bounds = BTreeMap::<usize, u64>::new();
    for row in rows {
        let Some(payment) = row.paid else { continue };
        let signed = path.get(&payment.prefix.block).copied().unwrap_or(0);
        let mut lower = row.daa;
        if let Some(&(block, daa)) = origins.get(&payment.fee_tx) {
            if payment.fee_index != 1 || block == payment.prefix.block || path.get(&block).is_some_and(|&at| at >= signed) {
                return Err(invalid("recovery payout signature precedes its original fee change"));
            }
            lower = lower.max(daa);
        }
        if payment.daa <= lower || prior.get(&payment.prefix.block).is_some_and(|&score| score <= lower || score > payment.daa) {
            return Err(invalid("recovery signature or payment does not follow its funding"));
        }
        let bound = bounds.entry(signed).or_default();
        *bound = (*bound).max(lower);
    }
    Ok(bounds)
}

impl<'a> History<'a> {
    pub(super) fn reconstruct(
        opening: Opening<'a>,
        path: &BTreeMap<Hash64, usize>,
        old: ManifestV1,
        corrected: ManifestV1,
        export: PaymentCut,
        installed: External<'a>,
    ) -> io::Result<Projection<'a>> {
        // The installed inventory includes all prior and corrected rows
        // exactly once (payment_path checked preservation). Check each
        // contract separately, including the unpaid tail of a detached
        // export. Never combine two alternative branches or three cuts.
        kaspa_consensus_core::palw_state_v2::external_lock::check_retained_funding(installed.locks)?;
        kaspa_consensus_core::palw_state_v2::external_payout::check_retained_funding(installed.payouts)?;
        // Drop the temporary fee-origin index before allocating the book.
        let mut signed = signing_bounds(installed.payouts, path, &prior_clocks(old, opening.prior_external)?)?.into_iter().peekable();
        let mut book = Book::default();
        // These payments are already recorded at the prior origin. Consume
        // their inputs once, but never add them to a later block's flow.
        for row in opening.prior_external.locks {
            book.legacy(row)?;
        }
        for row in opening.prior_external.payouts {
            book.reserve(Reservation(row))?;
            if row.paid.is_some() {
                book.settle(row)?;
            }
        }
        let prior = book.totals;
        let mut peak_pending = prior.payouts.pending();
        let mut at_anchor = None;
        let changes = Changes::at_blocks(installed, |block| path.get(&block).copied().filter(|&p| p != 0));
        let boundary = *path.get(&corrected.block).ok_or_else(|| invalid("missing recovery anchor in direct payment history"))?;
        // A detached tail has no native state walk. A per-row range check
        // alone would let a later reservation fund an earlier one by
        // reversing their DAAs. Follow the direct edges, carrying only
        // observed clocks across empty blocks. Equal DAAs are valid.
        let mut last = (0, old.daa);
        let mut observe = |at: usize, daa: u64| {
            if daa < last.1 || (at == last.0 && daa != last.1) {
                return Err(invalid("inconsistent block DAA in recovery payment history"));
            }
            while let Some((_, lower)) = signed.next_if(|&(position, _)| position <= at) {
                if daa <= lower {
                    return Err(invalid("signed recovery prefix cannot follow its protected inputs"));
                }
            }
            last = (at, daa);
            Ok(())
        };
        observe(0, old.daa)?;
        for at in 0..=opening.payments.len() {
            if let Some(batch) = changes.get(&at) {
                for &row in &batch.legacy {
                    observe(at, row.daa)?;
                    book.legacy(row)?;
                }
                for &row in &batch.reservations {
                    observe(at, row.0.daa)?;
                    book.reserve(row)?;
                }
                for &row in &batch.settlements {
                    observe(at, book.settle(row)?)?;
                }
            }
            // Independent openings carry sets, not an intra-block order.
            // A payment may have freed capacity before a same-block lock.
            // Only the final count of each block is unambiguous here.
            peak_pending = peak_pending.max(book.totals.payouts.pending());
            if at == boundary {
                observe(at, corrected.daa)?;
                book.compare(opening.corrected_external)?;
                at_anchor = Some(book.totals);
            }
        }
        observe(opening.payments.len(), export.daa)?;
        book.compare(installed)?;
        let anchor = at_anchor.ok_or_else(|| invalid("missing corrected V2 payout balance"))?;
        Ok(Projection { changes, peak_pending, balances: [prior, anchor, book.totals] })
    }
}

#[cfg(test)]
#[test]
fn signed_recovery_change_must_predate_the_first_known_clock_after_an_empty_signing_edge() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let mut owner = local(dir.path());
    let h = Hash64::from_u64_word;
    let (lock, origin) = payout_fixture();
    owner.manifest = ManifestV1 { block: origin.block, daa: origin.daa, ..owner.manifest };
    let old = owner.manifest;
    let paid = v2::LockRow { paid: Some(origin), ..lock };
    let other = v2::LockRow {
        request: v2::Request { nonce: 2, source: fixture_source(h(72), 0), ..lock.request },
        source_tx: h(72),
        fee_tx: h(73),
        intent_tx: h(74),
        ..lock
    };
    let signed = h(22);
    let export = PaymentCut::at(h(20), h(23));
    let payment = v2::Payment {
        tx: h(75),
        fee_tx: origin.tx,
        fee_index: 1,
        block: export.block,
        daa: export.daa,
        prefix: v2::Prefix { block: signed, root: h(77) },
        ..origin
    };
    let check = |daa, source: v2::LockRow, receipt: v2::Payment, valid| {
        let target = ManifestV1 { generation: 2, previous: old.digest().unwrap(), block: export.anchor.block, daa, ..old };
        let edges = [
            Edge { parent: old.block, block: signed, coinbase: h(40), drain: &[] },
            Edge { parent: signed, block: target.block, coinbase: h(41), drain: &[] },
            Edge { parent: target.block, block: export.block, coinbase: h(42), drain: &[] },
        ];
        let mut initial = [source, other];
        initial.sort_by_key(|row| row.request.id().unwrap().as_bytes());
        let mut end = initial;
        end.iter_mut().find(|row| row.request == other.request).unwrap().paid = Some(receipt);
        let prior = External { locks: &[], payouts: &initial };
        let verifier: Recompute = if valid {
            |_, _, _, _, _, _, _| Ok(Hash64::from_u64_word(50))
        } else {
            |_, _, _, _, _, _, _| panic!("impossible signature reached the release verifier")
        };
        let opening = Opening {
            key: Binding {
                old: old.digest().unwrap(),
                corrected: target.digest().unwrap(),
                record_sha256: "review",
                generation_sha256: "export",
                commitment: h(50),
            },
            payments: &edges,
            prior_external: prior,
            corrected_external: prior,
            exported_external: Some((export.block, External { locks: &[], payouts: &end })),
            verifier: Some(verifier),
        };
        assert_eq!(opening.preflight(&owner, target, export).is_ok(), valid);
        assert_eq!(opening.recompute(old, h(16), target, export).is_ok(), valid);
    };
    check(origin.daa, paid, payment, false);
    check(origin.daa + 1, paid, payment, true);
    check(export.daa, paid, payment, true);
    // An unrelated fee input has no inferred origin here.
    check(origin.daa, paid, v2::Payment { fee_tx: h(76), ..payment }, true);
    check(export.daa, paid, v2::Payment { fee_index: 0, ..payment }, false);
    check(export.daa, paid, v2::Payment { prefix: v2::Prefix { block: h(78), ..payment.prefix }, ..payment }, false);
    // A receipt present on the predecessor cannot shift its own clock
    // to the next DAA or to another observation of the same block.
    for daa in [old.daa - 1, old.daa + 1] {
        let changed = v2::LockRow { paid: Some(v2::Payment { daa, ..origin }), ..paid };
        check(export.daa, changed, payment, false);
    }
}

#[cfg(test)]
#[test]
fn signing_bounds_combine_the_latest_funding_without_requiring_a_distinct_payment_daa() {
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    let later = v2::LockRow { daa: lock.daa + 1, paid: Some(v2::Payment { tx: h(82), fee_tx: h(83), ..receipt }), ..lock };
    let first = v2::LockRow { paid: Some(receipt), ..lock };
    let path = BTreeMap::from([(receipt.prefix.block, 3)]);
    for rows in [[first, later], [later, first]] {
        assert_eq!(signing_bounds(&rows, &path, &BTreeMap::new()).unwrap(), BTreeMap::from([(3, later.daa)]));
    }
}

#[cfg(test)]
#[test]
fn reviewed_replay_uses_the_old_inner_signing_root_and_rejects_another_root_before_attestation() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let mut owner = local(dir.path());
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    owner.manifest.daa = lock.daa + 1;
    let old = owner.manifest;
    let prefix = v2::Prefix { block: old.block, root: h(90) };
    let paid = v2::LockRow { paid: Some(v2::Payment { prefix, ..receipt }), ..lock };
    let target = ManifestV1 { generation: 2, previous: old.digest().unwrap(), block: receipt.block, daa: receipt.daa, ..old };
    let export = PaymentCut::at_anchor(target);
    let opening = Opening {
        key: Binding {
            old: old.digest().unwrap(),
            corrected: target.digest().unwrap(),
            record_sha256: "review",
            generation_sha256: "export",
            commitment: h(51),
        },
        payments: &[Edge { parent: old.block, block: target.block, coinbase: h(41), drain: &[] }],
        prior_external: External { locks: &[], payouts: &[lock] },
        corrected_external: External { locks: &[], payouts: &[paid] },
        exported_external: None,
        verifier: Some(|_, _, _, _, _, _, _| panic!("must not attest a file-only or mismatching replay")),
    };
    opening.preflight(&owner, target, export).unwrap();
    for stale in [Hash64::default(), old.roots.state, export.anchor.root] {
        assert!(opening.recompute(old, stale, target, export).is_err());
    }
    let checked = Opening {
        verifier: Some(|old, _, _, history, _, _, _| {
            assert_eq!(history.prior, v2::Prefix { block: old.block, root: Hash64::from_u64_word(90) });
            assert_eq!(history.changes[&1].settlements[0].paid.unwrap().prefix, history.prior);
            Ok(Hash64::from_u64_word(51))
        }),
        ..opening
    };
    assert_eq!(checked.recompute(old, prefix.root, target, export).unwrap(), 1);
}

#[cfg(test)]
#[test]
fn recompute_carries_prior_payments_once_and_replays_each_later_settlement_before_the_release_function() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let old = local(dir.path()).manifest;
    let h = Hash64::from_u64_word;
    let (lock, prior) = payout_fixture();
    let old = ManifestV1 { daa: prior.daa, ..old };
    let target = ManifestV1 { generation: 2, previous: old.digest().unwrap(), block: h(20), ..old };
    let cut = PaymentCut::at(target.block, h(22));
    let previous = v2::LockRow { paid: Some(prior), ..lock };
    let pending = v2::LockRow {
        request: v2::Request { nonce: 2, source: fixture_source(h(29), 0), ..lock.request },
        source_tx: h(29),
        fee_tx: h(30),
        intent_tx: h(31),
        block: target.block,
        daa: target.daa,
        ..lock
    };
    let receipt = v2::Payment {
        tx: h(25),
        fee_index: 1,
        block: cut.block,
        daa: cut.daa,
        prefix: v2::Prefix { block: h(21), root: h(23) },
        ..prior
    };
    let edges = [
        Edge { parent: old.block, block: target.block, coinbase: h(41), drain: &[] },
        Edge { parent: target.block, block: receipt.prefix.block, coinbase: h(42), drain: &[] },
        Edge { parent: receipt.prefix.block, block: cut.block, coinbase: h(43), drain: &[] },
    ];
    let legacy = [v1::LockRow { block: cut.block, daa: cut.daa, ..legacy_fixture(lock) }];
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
                let legacy = history.balances.map(|b| (b.legacy.pending(), b.legacy.held()));
                assert_eq!(legacy, [(0, 0), (0, 0), (1, 100)]);
                let balances = history.balances.map(|b| b.payouts).map(|b| (b.rows(), b.pending(), b.held(), b.paid(), b.fees()));
                assert_eq!(balances, [(1, 0, 0, 100, 3), (2, 1, 100, 100, 5), (2, 0, 0, 200, 6)]);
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
        opening.recompute(old, h(16), target, cut)
    };
    // The two payouts spend distinct outputs of one fee transaction.
    assert_eq!(run(pending.intent_tx, receipt).unwrap(), 3);
    assert!(run(pending.intent_tx, v2::Payment { daa: cut.daa - 1, ..receipt }).is_err());
    assert!(run(pending.intent_tx, v2::Payment { tx: prior.tx, ..receipt }).is_err());
    assert!(run(pending.intent_tx, v2::Payment { fee_index: prior.fee_index, ..receipt }).is_err());
    assert!(run(lock.intent_tx, receipt).is_err());
    assert!(run(prior.fee_tx, receipt).is_err());
    assert!(run(pending.intent_tx, v2::Payment { fee_tx: lock.intent_tx, fee_index: 0, ..receipt }).is_err());
}

#[cfg(test)]
#[test]
fn recovery_preflight_and_recomputation_check_all_funding_before_the_release_reader() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let mut owner = local(dir.path());
    let h = Hash64::from_u64_word;
    let (lock, payment) = payout_fixture();
    owner.manifest = ManifestV1 { block: payment.block, daa: payment.daa, ..owner.manifest };
    let old = owner.manifest;
    let target = ManifestV1 { generation: 2, previous: old.digest().unwrap(), ..old };
    let cut = PaymentCut::at(target.block, h(60));
    let edges = [Edge { parent: old.block, block: cut.block, coinbase: h(61), drain: &[] }];
    let paid = v2::LockRow { paid: Some(payment), ..lock };
    let legacy = v1::LockRow { intent_tx: h(62), source_tx: h(63), ..legacy_fixture(lock) };
    let prior = External { locks: &[legacy], payouts: &[paid] };
    let hold = v1::LockRow {
        request: v1::Request { nonce: 2, source: h(64), ..legacy.request },
        source_tx: h(65),
        intent_tx: h(66),
        block: cut.block,
        daa: cut.daa,
    };
    let pending = v2::LockRow {
        request: v2::Request { nonce: 2, source: fixture_source(h(68), 0), ..lock.request },
        source_tx: h(68),
        intent_tx: h(69),
        fee_tx: h(70),
        block: cut.block,
        daa: cut.daa,
        ..lock
    };
    let check = |next_hold, next_lock, valid| {
        let mut locks = [legacy, next_hold];
        locks.sort_by_key(|row| row.request.id().unwrap().as_bytes());
        let mut payouts = [paid, next_lock];
        payouts.sort_by_key(|row| row.request.id().unwrap().as_bytes());
        let verifier: Recompute = if valid {
            |_, _, _, _, _, _, _| Ok(Hash64::from_u64_word(50))
        } else {
            |_, _, _, _, _, _, _| panic!("incompatible funding reached the release verifier")
        };
        let opening = Opening {
            key: Binding {
                old: old.digest().unwrap(),
                corrected: target.digest().unwrap(),
                record_sha256: "review",
                generation_sha256: "export",
                commitment: h(50),
            },
            payments: &edges,
            prior_external: prior,
            corrected_external: prior,
            exported_external: Some((cut.block, External { locks: &locks, payouts: &payouts })),
            verifier: Some(verifier),
        };
        assert_eq!(opening.preflight(&owner, target, cut).is_ok(), valid);
        assert_eq!(opening.recompute(old, h(16), target, cut).is_ok(), valid);
    };
    check(hold, pending, true);
    check(v1::LockRow { intent_tx: legacy.intent_tx, ..hold }, pending, false);
    check(v1::LockRow { request: v1::Request { source: legacy.request.source, ..hold.request }, ..hold }, pending, false);
    check(v1::LockRow { request: v1::Request { nonce: legacy.request.nonce, ..hold.request }, ..hold }, pending, false);
    for conflict in [
        v2::LockRow { source_index: 2, ..pending },
        v2::LockRow {
            request: v2::Request { source: lock.request.source, ..pending.request },
            source_tx: lock.source_tx,
            source_index: lock.source_index,
            ..pending
        },
        v2::LockRow { fee_tx: payment.fee_tx, fee_index: payment.fee_index, ..pending },
        v2::LockRow { intent_tx: payment.tx, ..pending },
        v2::LockRow {
            request: v2::Request { source: fixture_source(lock.intent_tx, 0), ..pending.request },
            source_tx: lock.intent_tx,
            source_index: 0,
            ..pending
        },
        v2::LockRow { fee_tx: payment.tx, fee_index: 1, ..pending },
        v2::LockRow { request: v2::Request { nonce: lock.request.nonce, ..pending.request }, ..pending },
    ] {
        check(hold, conflict, false);
    }
    check(
        hold,
        v2::LockRow {
            request: v2::Request { source: fixture_source(lock.intent_tx, 1), ..pending.request },
            source_tx: lock.intent_tx,
            source_index: 1,
            ..pending
        },
        true,
    );
}

#[cfg(test)]
#[test]
fn inherited_payment_clocks_are_checked_before_preflight_and_independent_recomputation() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let mut owner = local(dir.path());
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    owner.manifest = ManifestV1 { block: h(60), daa: 17, ..owner.manifest };
    let old = owner.manifest;
    let target = ManifestV1 { generation: 2, previous: old.digest().unwrap(), block: h(61), ..old };
    let cut = PaymentCut::at_anchor(target);
    let edges = [Edge { parent: old.block, block: target.block, coinbase: h(62), drain: &[] }];
    let paid = v2::LockRow { paid: Some(receipt), ..lock };
    let check = |block, daa, valid| {
        let legacy = v1::LockRow {
            request: v1::Request { source: h(63), ..legacy_fixture(lock).request },
            source_tx: h(64),
            intent_tx: h(65),
            block,
            daa,
        };
        let rows = External { locks: &[legacy], payouts: &[paid] };
        let verifier: Recompute = if valid {
            |_, _, _, _, _, _, _| Ok(Hash64::from_u64_word(50))
        } else {
            |_, _, _, _, _, _, _| panic!("conflicting inherited clocks reached the release reader")
        };
        let opening = Opening {
            key: Binding {
                old: old.digest().unwrap(),
                corrected: target.digest().unwrap(),
                record_sha256: "review",
                generation_sha256: "export",
                commitment: h(50),
            },
            payments: &edges,
            prior_external: rows,
            corrected_external: rows,
            exported_external: None,
            verifier: Some(verifier),
        };
        assert_eq!(opening.preflight(&owner, target, cut).is_ok(), valid);
        assert_eq!(opening.recompute(old, h(16), target, cut).is_ok(), valid);
    };
    check(lock.block, lock.daa, true);
    check(lock.block, lock.daa + 1, false);
    check(receipt.block, receipt.daa, true);
    check(receipt.block, receipt.daa - 1, false);
    check(receipt.prefix.block, lock.daa, false);
    check(receipt.prefix.block, lock.daa + 1, true);
    check(receipt.prefix.block, receipt.daa, true);
    check(receipt.prefix.block, receipt.daa + 1, false);
    check(h(66), receipt.daa, true);
}

#[cfg(test)]
#[test]
fn replay_requires_one_daa_per_block_and_keeps_payment_clocks_ordered_across_empty_edges() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let owner = local(dir.path());
    let old = owner.manifest;
    let h = Hash64::from_u64_word;
    let target = ManifestV1 { generation: 2, previous: old.digest().unwrap(), block: h(20), daa: 10, ..old };
    let cut = PaymentCut::at(target.block, h(24));
    let edges = [
        Edge { parent: old.block, block: target.block, coinbase: h(30), drain: &[] },
        Edge { parent: target.block, block: h(21), coinbase: h(31), drain: &[] },
        Edge { parent: h(21), block: h(22), coinbase: h(32), drain: &[] },
        Edge { parent: h(22), block: h(23), coinbase: h(33), drain: &[] },
        Edge { parent: h(23), block: cut.block, coinbase: h(34), drain: &[] },
    ];
    let empty = External { locks: &[], payouts: &[] };
    let row = payout_fixture().0;
    let inspect = |block, daa, valid| {
        let locks = [v1::LockRow { block: h(21), ..legacy_fixture(row) }];
        let payouts = [v2::LockRow { block, daa, ..row }];
        let verifier: Recompute = if valid {
            |_, _, _, _, _, _, _| Ok(Hash64::from_u64_word(50))
        } else {
            |_, _, _, _, _, _, _| panic!("inconsistent replay reached the release verifier")
        };
        let opening = Opening {
            key: Binding {
                old: old.digest().unwrap(),
                corrected: target.digest().unwrap(),
                record_sha256: "review",
                generation_sha256: "export",
                commitment: h(50),
            },
            payments: &edges,
            prior_external: empty,
            corrected_external: empty,
            exported_external: Some((cut.block, External { locks: &locks, payouts: &payouts })),
            verifier: Some(verifier),
        };
        assert_eq!(opening.preflight(&owner, target, cut).is_ok(), valid);
        assert_eq!(opening.recompute(old, h(16), target, cut).is_ok(), valid);
    };
    inspect(h(21), row.daa, true);
    inspect(h(21), row.daa + 1, false);
    inspect(h(23), row.daa - 1, false);
    inspect(h(23), row.daa, true);
    inspect(h(23), cut.daa + 1, false);
    inspect(cut.block, cut.daa - 1, false);
    inspect(cut.block, cut.daa, true);
}

#[cfg(test)]
#[test]
fn a_v2_payment_does_not_release_an_equal_inherited_v1_hold() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    let old = ManifestV1 { daa: lock.daa - 1, ..local(dir.path()).manifest };
    let target = ManifestV1 { generation: 2, previous: old.digest().unwrap(), block: lock.block, daa: lock.daa, ..old };
    let cut = PaymentCut { daa: receipt.daa, ..PaymentCut::at(target.block, receipt.block) };
    let legacy = v1::LockRow {
        request: v1::Request { source: h(63), ..legacy_fixture(lock).request },
        source_tx: h(61),
        intent_tx: h(62),
        block: old.block,
        daa: old.daa,
    };
    let paid = v2::LockRow { paid: Some(receipt), ..lock };
    let initial = External { locks: &[legacy], payouts: &[] };
    let edges = [
        Edge { parent: old.block, block: target.block, coinbase: h(40), drain: &[] },
        Edge { parent: target.block, block: receipt.prefix.block, coinbase: h(41), drain: &[] },
        Edge { parent: receipt.prefix.block, block: receipt.block, coinbase: h(42), drain: &[] },
    ];
    let opening = Opening {
        key: Binding {
            old: old.digest().unwrap(),
            corrected: target.digest().unwrap(),
            record_sha256: "review",
            generation_sha256: "export",
            commitment: h(50),
        },
        payments: &edges,
        prior_external: initial,
        corrected_external: External { payouts: &[lock], ..initial },
        exported_external: Some((cut.block, External { payouts: &[paid], ..initial })),
        verifier: Some(|_, _, _, history, _, _, _| {
            for point in history.balances {
                assert_eq!((point.legacy.pending(), point.legacy.held()), (1, 100));
            }
            assert_eq!(history.balances.map(|p| p.payouts.held()), [0, 100, 0]);
            assert_eq!(history.balances.map(|p| p.payouts.paid()), [0, 0, 100]);
            Ok(Hash64::from_u64_word(50))
        }),
    };
    let old_holds = ReplayHolds::default().with_lock(&legacy).unwrap();
    let reserved = ReplayTotals::default().with_event(&lock).unwrap();
    let observed = [ReplayTotals::default(), reserved, reserved.with_event(&paid).unwrap()]
        .map(|payouts| Balances { legacy: old_holds, payouts });
    assert_eq!(opening.recompute_observed(old, h(16), target, cut, observed, 1).unwrap(), 3);
    let reject = Opening { verifier: Some(|_, _, _, _, _, _, _| panic!("must not attest an erased legacy hold")), ..opening };
    for index in 0..3 {
        let mut wrong = observed;
        wrong[index].legacy = ReplayHolds::default();
        assert!(reject.recompute_observed(old, h(16), target, cut, wrong, 1).is_err());
    }
    let mut reclassified = observed;
    reclassified[0] = Balances { legacy: ReplayHolds::default(), payouts: reserved };
    assert!(reject.recompute_observed(old, h(16), target, cut, reclassified, 1).is_err());
}

#[cfg(test)]
#[test]
fn reviewed_payment_checks_intermediate_pending_capacity_without_inventing_a_same_block_order() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    let old = ManifestV1 { block: lock.block, daa: lock.daa, ..local(dir.path()).manifest };
    let target = ManifestV1 { generation: 2, previous: old.digest().unwrap(), ..old };
    let export = PaymentCut { daa: receipt.daa, ..PaymentCut::at(target.block, receipt.block) };
    let prior = External { locks: &[], payouts: &[lock] };
    let paid = v2::LockRow { paid: Some(receipt), ..lock };
    let edges = [
        Edge { parent: old.block, block: receipt.prefix.block, coinbase: h(40), drain: &[] },
        Edge { parent: receipt.prefix.block, block: receipt.block, coinbase: h(41), drain: &[] },
    ];
    let check = |block, daa, max_pending, valid| {
        let second = v2::LockRow {
            request: v2::Request { nonce: 2, source: fixture_source(h(43), 0), ..lock.request },
            source_tx: h(43),
            fee_tx: h(44),
            intent_tx: h(45),
            block,
            daa,
            ..lock
        };
        let mut end = [paid, second];
        end.sort_by_key(|row| row.request.id().unwrap().as_bytes());
        let verifier: Recompute = if valid {
            |_, _, _, _, _, _, _| Ok(Hash64::from_u64_word(50))
        } else {
            |_, _, _, _, _, _, _| panic!("over-capacity history reached the release verifier")
        };
        let opening = Opening {
            key: Binding {
                old: old.digest().unwrap(),
                corrected: target.digest().unwrap(),
                record_sha256: "review",
                generation_sha256: "export",
                commitment: h(50),
            },
            payments: &edges,
            prior_external: prior,
            corrected_external: prior,
            exported_external: Some((export.block, External { locks: &[], payouts: &end })),
            verifier: Some(verifier),
        };
        let one = ReplayTotals::default().with_event(&lock).unwrap();
        let after = one.with_event(&paid).unwrap().with_event(&second).unwrap();
        let totals = [one, one, after].map(|payouts| Balances { legacy: ReplayHolds::default(), payouts });
        assert!(totals.iter().all(|b| b.payouts.pending() == 1));
        let result = opening.recompute_observed(old, export.anchor.root, target, export, totals, max_pending);
        assert_eq!(result.is_ok(), valid);
    };
    check(receipt.prefix.block, lock.daa + 1, 1, false);
    check(receipt.prefix.block, lock.daa + 1, 2, true);
    check(receipt.block, receipt.daa, 1, true);
}
