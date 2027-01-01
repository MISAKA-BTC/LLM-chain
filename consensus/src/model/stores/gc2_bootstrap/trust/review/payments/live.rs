//! Keep only immutable facts from the independently opened archive.
//! Selection must be observed anew on every published writer cut.
use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(in super::super) struct Live<'a> {
    reviewed: ReviewedPoints<'a>,
    rows: External<'a>,
    // The corrected origin is checked separately. Only later receipts
    // can extend the mandatory part of this approved payment path.
    last_paid: Option<Hash64>,
    mandatory: Hash64,
    suffix: &'a [Edge<'a>],
    index: BTreeMap<Hash64, usize>,
}

impl<'a> Opening<'a> {
    pub(in super::super) fn reviewed_archive(self, reviewed: ReviewedPoints<'a>, required: usize) -> io::Result<Live<'a>> {
        let [old, corrected, export] = reviewed.snapshots;
        let rows = self.corrected_external.installed(corrected.block, export.block, self.exported_external)?;
        let suffix = self.payments.get(required..).ok_or_else(|| invalid("reviewed payment prefix exceeds its archive"))?;
        let end = self.payments[..required].last().map_or(old.block, |edge| edge.block);
        let pending = rows.selected_locks(suffix);
        let index = suffix.iter().enumerate().filter_map(|(i, e)| pending.contains(&e.block).then_some((e.block, i))).collect();
        Ok(Live { reviewed, rows, last_paid: (end != corrected.block).then_some(end), mandatory: end, suffix, index })
    }
}

impl<'a> Live<'a> {
    pub(in super::super) fn bind(
        &self,
        later: &mut Settlements<'a>,
        prior: impl FnOnce(Hash64) -> io::Result<Hash64>,
    ) -> io::Result<()> {
        later.bind(self.reviewed, prior(self.reviewed.snapshots[0].block)?)
    }

    pub(in super::super) fn check(
        &self,
        state: &PalwChainStateV2,
        tip: Hash64,
        accepted: impl Fn(Hash64, Hash64) -> io::Result<bool>,
        settlements: &mut Settlements,
    ) -> io::Result<()> {
        self.collect(|block| accepted(block, tip), |id| state.external_lock(id), |id| state.external_payout_lock(id), settlements)
    }

    #[cfg(test)]
    fn verify(
        &self,
        selected: impl FnMut(Hash64) -> io::Result<bool>,
        lock: impl FnMut(Hash64) -> io::Result<Option<v1::LockRow>>,
        payout: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
    ) -> io::Result<Settlements<'a>> {
        let mut later = Settlements::default();
        self.bind(&mut later, |_| Ok(Hash64::from_u64_word(16)))?;
        self.collect(selected, lock, payout, &mut later)?;
        Ok(later)
    }

    fn collect(
        &self,
        mut selected: impl FnMut(Hash64) -> io::Result<bool>,
        lock: impl FnMut(Hash64) -> io::Result<Option<v1::LockRow>>,
        mut payout: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
        later: &mut Settlements,
    ) -> io::Result<()> {
        if let Some(block) = self.last_paid
            && !selected(block)?
        {
            return Err(super::super::super::unavailable("selected writer lost a reviewed external payment point"));
        }
        // The last shared edge may be empty. A settlement of a pending
        // row must be later than that edge, not just later than its lock.
        let count = match self.suffix.last() {
            None => 0,
            Some(_) if self.index.is_empty() && !self.rows.payouts.iter().any(|row| row.paid.is_none()) => 0,
            Some(last) if selected(last.block)? => self.suffix.len(),
            Some(_) => selected_prefix(self.suffix, 0, selected)?,
        };
        let through = self.suffix[..count].last().map_or(self.mandatory, |edge| edge.block);
        later.check_paid(self.rows.payouts, &mut payout)?;
        later.check_locks(self.rows, through, |block| self.index.get(&block).is_none_or(|&i| i < count), lock, payout)
    }
}

#[cfg(test)]
fn reviewed_fixture() -> ReviewedRoots {
    let h = Hash64::from_u64_word;
    ReviewedRoots { anchor: v2::Prefix { block: h(90), root: h(91) }, export: v2::Prefix { block: h(92), root: h(93) } }
}

#[cfg(test)]
fn points_fixture<'a>(roots: ReviewedRoots) -> ReviewedPoints<'a> {
    ReviewedPoints {
        roots,
        snapshots: [Hash64::from_u64_word(89), roots.anchor.block, roots.export.block].map(|block| Snapshot {
            block,
            daa: 14,
            locks: &[],
            rows: &[],
        }),
    }
}

#[cfg(test)]
#[test]
fn recovered_writers_recheck_paid_points_and_only_still_selected_locks_after_reorg() {
    use super::super::super::tests::local;
    let temp = kaspa_database::utils::get_kaspa_tempdir();
    let old = local(temp.path()).manifest;
    let h = Hash64::from_u64_word;
    let target = ManifestV1 { block: h(20), generation: old.generation + 1, previous: old.digest().unwrap(), ..old };
    let (lock, receipt) = payout_fixture();
    // The reservation and its signature predate this first retained pin.
    let lock = v2::LockRow { daa: old.daa - 1, ..lock };
    let paid = v2::LockRow { paid: Some(receipt), ..lock };
    let legacy = legacy_fixture(lock);
    let later = v1::LockRow {
        block: h(21),
        daa: 17,
        source_tx: h(42),
        intent_tx: h(43),
        request: v1::Request { nonce: 9, source: h(44), ..legacy.request },
    };
    let mut locks = [legacy, later];
    locks.sort_by_key(|row| row.request.id().unwrap().as_bytes());
    let edges = [
        Edge { parent: old.block, block: target.block, coinbase: h(31), drain: &[] },
        Edge { parent: target.block, block: receipt.block, coinbase: h(32), drain: &[] },
        Edge { parent: receipt.block, block: later.block, coinbase: h(33), drain: &[] },
    ];
    let settled = [paid];
    let earlier = External { locks: &[legacy], payouts: &[lock] };
    let opening = Opening {
        key: Binding {
            old: old.digest().unwrap(),
            corrected: target.digest().unwrap(),
            record_sha256: "r",
            generation_sha256: "g",
            commitment: h(40),
        },
        payments: &edges,
        verifier: Some(|_, _, _, _, _, _, _| Ok(Hash64::from_u64_word(40))),
        prior_external: earlier,
        corrected_external: earlier,
        exported_external: Some((later.block, External { locks: &locks, payouts: &settled })),
    };
    let reviewed = ReviewedRoots {
        anchor: v2::Prefix { block: target.block, root: h(91) },
        export: v2::Prefix { block: later.block, root: h(93) },
    };
    let cut = PaymentCut { anchor: reviewed.anchor, inner: reviewed.export.root, ..PaymentCut::at(target.block, later.block) };
    let check = |export: PaymentCut| {
        let points = opening.points(old, target, export.roots(), export.daa)?;
        opening.reviewed_archive(points, opening.recompute(old, h(16), target, export)?)
    };
    assert!(check(PaymentCut { block: reviewed_fixture().export.block, ..cut }).is_err());
    let live = check(cut).unwrap();
    assert_eq!(live.last_paid, Some(receipt.block));
    assert_eq!(live.index, BTreeMap::from([(later.block, 0)]));
    let read = |id| Ok(locks.iter().find(|row| row.request.id().unwrap() == id).copied());
    live.verify(|_| Ok(true), read, |_| Ok(Some(paid))).unwrap();
    // Same archive, another selected tip. Losing a paid point vetoes
    // issuance even if the old receipt bytes are available elsewhere.
    assert!(live.verify(|block| Ok(block != receipt.block), read, |_| Ok(Some(paid))).is_err());
    assert!(live.verify(|_| Ok(true), read, |_| Ok(Some(lock))).is_err());
    assert!(live.verify(|_| Ok(true), read, |_| Ok(None)).is_err());
    let retained = |id| Ok((legacy.request.id()? == id).then_some(legacy));
    assert!(live.verify(|_| Ok(true), retained, |_| Ok(Some(paid))).is_err());
    live.verify(|block| Ok(block != later.block), retained, |_| Ok(Some(paid))).unwrap();
    assert!(live.verify(|block| Ok(block != later.block), |_| Ok(None), |_| Ok(Some(paid))).is_err());
    assert!(
        live.verify(
            |block| if block == later.block { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(true) },
            read,
            |_| Ok(Some(paid))
        )
        .is_err()
    );
    // A second selection of the original branch must require its lock again.
    assert!(live.verify(|_| Ok(true), retained, |_| Ok(Some(paid))).is_err());
}

#[cfg(test)]
#[test]
fn a_changed_writer_cut_rechecks_pending_payouts_on_both_sides_of_a_fork() {
    let (first, receipt) = payout_fixture();
    let second = v2::LockRow { request: v2::Request { nonce: 2, ..first.request }, block: Hash64::from_u64_word(87), ..first };
    let rows = [first, second];
    let live = Live {
        reviewed: points_fixture(reviewed_fixture()),
        rows: External { locks: &[], payouts: &rows },
        last_paid: None,
        mandatory: Hash64::from_u64_word(86),
        suffix: &[
            Edge { parent: Hash64::from_u64_word(86), block: first.block, coinbase: Hash64::from_u64_word(88), drain: &[] },
            Edge { parent: first.block, block: second.block, coinbase: Hash64::from_u64_word(89), drain: &[] },
        ],
        index: BTreeMap::from([(first.block, 0), (second.block, 1)]),
    };
    let selected = |block| Ok(block == first.block);
    let settled = v2::LockRow { paid: Some(receipt), ..first };
    live.verify(
        selected,
        |_| panic!(),
        |id| {
            if id == first.request.id()? {
                return Ok(Some(settled));
            }
            assert_eq!(id, second.request.id()?);
            Ok(None)
        },
    )
    .unwrap();
    assert!(live.verify(selected, |_| panic!(), |_| Ok(Some(v2::LockRow { fee: first.fee + 1, ..first }))).is_err());
    assert!(live.verify(|_| Ok(true), |_| panic!(), |_| Ok(Some(settled))).is_err());
    live.verify(|_| Ok(false), |_| panic!(), |_| Ok(None)).unwrap();
}

#[cfg(test)]
#[test]
fn recovered_writer_counts_reaccepted_requests_once_and_rejects_reused_transactions_or_fees() {
    let h = Hash64::from_u64_word;
    let (first, receipt) = payout_fixture();
    let second = v2::LockRow { request: v2::Request { nonce: 2, source: h(77), ..first.request }, ..first };
    let live = Live {
        reviewed: points_fixture(reviewed_fixture()),
        rows: External { locks: &[], payouts: &[first, second] },
        last_paid: None,
        mandatory: h(75),
        suffix: &[Edge { parent: h(75), block: first.block, coinbase: h(76), drain: &[] }],
        index: BTreeMap::from([(first.block, 0)]),
    };
    let replacement = v2::LockRow { block: h(80), intent_tx: h(81), fee: first.fee + 1, paid: Some(receipt), ..first };
    let verify = |selected, other| {
        live.verify(
            |_| Ok(selected),
            |_| panic!(),
            |id| {
                if id == first.request.id()? {
                    return Ok(Some(replacement));
                }
                assert_eq!(id, second.request.id()?);
                Ok(Some(v2::LockRow { block: h(80), intent_tx: h(82), paid: Some(other), ..second }))
            },
        )
    };
    let next = v2::Payment { tx: h(83), fee_index: receipt.fee_index + 1, ..receipt };
    assert_eq!(verify(false, next).unwrap().receipts.len(), 2);
    assert!(verify(false, v2::Payment { tx: receipt.tx, ..next }).is_err());
    assert!(verify(false, v2::Payment { fee_index: receipt.fee_index, ..next }).is_err());
    assert!(verify(true, next).is_err());
    assert_eq!(
        live.verify(|_| Ok(false), |_| panic!(), |_| Err(io::ErrorKind::WouldBlock.into())).err().unwrap().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[cfg(test)]
#[test]
fn reopened_v1_obligation_tracks_its_replacement_across_writer_cuts() {
    let h = Hash64::from_u64_word;
    let original = legacy_fixture(payout_fixture().0);
    let id = original.request.id().unwrap();
    let replacement = v1::LockRow { block: h(80), intent_tx: h(81), ..original };
    let through = h(79);
    let tip = h(82);
    let locks = [original];
    let rows = External { locks: &locks, payouts: &[] };
    let mut roots = reviewed_fixture();
    roots.anchor.block = through;
    roots.export.block = original.block;
    let mut reviewed = points_fixture(roots);
    reviewed.snapshots[2].locks = &locks;
    let suffix = [Edge { parent: through, block: original.block, coinbase: h(83), drain: &[] }];
    let live =
        Live { reviewed, rows, mandatory: through, last_paid: None, suffix: &suffix, index: BTreeMap::from([(original.block, 0)]) };
    let cold = |row| {
        let mut ledger = Settlements::default();
        ledger.bind_replay(reviewed, h(88), &suffix).unwrap();
        Inherited::Displaced { rows, through, selected: BTreeSet::new() }.inspect(|_| Ok(row), |_| panic!(), &mut ledger).unwrap();
        ledger.reopened(tip, BTreeMap::new(), |_, _| Ok(true)).unwrap()
    };
    let verified = cold(Some(replacement));
    assert_ne!(verified, cold(None));
    let collect = |row| {
        live.verify(
            |_| Ok(false),
            |key| {
                assert_eq!(key, id);
                Ok(row)
            },
            |_| panic!(),
        )
        .unwrap()
    };
    let unchanged = collect(Some(replacement));
    verified.check(&unchanged, tip, |_, _| panic!("unchanged replacement")).unwrap();
    assert!(cold(None).check(&unchanged, tip, |_, _| panic!()).is_ok());
    assert!(VerifiedPayments::default().check(&unchanged, tip, |_, _| panic!()).is_err());
    // Unchanged bytes across consecutive publications cannot make an
    // orphaned acceptance live or move it behind the shared ancestor.
    for missing in [(through, replacement.block), (replacement.block, tip)] {
        assert!(collect(Some(replacement)).confirm(tip, |a, b| Ok((a, b) != missing)).is_err());
    }
    unchanged.confirm(tip, |_, _| Ok(true)).unwrap();
    for row in [None, Some(v1::LockRow { intent_tx: h(85), ..replacement })] {
        let changed = collect(row);
        assert!(verified.check(&changed, replacement.block, |_, _| panic!()).is_err());
        assert!(verified.check(&changed, tip, |_, _| Ok(true)).is_err());
        let wait = verified.check(&changed, tip, |_, _| Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(wait.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
    // A genuine branch change can remove or replace the lock.
    for row in [None, Some(v1::LockRow { block: h(86), intent_tx: h(87), ..replacement })] {
        let changed = collect(row);
        verified.check(&changed, tip, |block, _| Ok(block != replacement.block)).unwrap();
        changed.confirm(tip, |block, _| Ok(block != replacement.block)).unwrap();
    }
    let original_again = live.verify(|_| Ok(true), |_| Ok(Some(original)), |_| panic!()).unwrap();
    verified.check(&original_again, tip, |_, _| Ok(false)).unwrap();
}

#[cfg(test)]
#[test]
fn reopened_replacement_keeps_its_original_intent_until_the_reservation_itself_is_detached() {
    let h = Hash64::from_u64_word;
    let (archived, payment) = payout_fixture();
    let rows = [archived];
    let mut roots = reviewed_fixture();
    roots.export.block = archived.block;
    let mut reviewed = points_fixture(roots);
    reviewed.snapshots[2].rows = &rows;
    let edge = [Edge { parent: roots.anchor.block, block: archived.block, coinbase: h(76), drain: &[] }];
    let live = Live {
        reviewed,
        rows: External { locks: &[], payouts: &rows },
        last_paid: None,
        mandatory: roots.anchor.block,
        suffix: &edge,
        index: BTreeMap::from([(archived.block, 0)]),
    };
    let lock = v2::LockRow { block: h(80), intent_tx: h(81), ..archived };
    let paid = v2::LockRow { paid: Some(payment), ..lock };
    let collect = |row| live.verify(|_| Ok(false), |_| panic!(), |_| Ok(row)).unwrap();
    let open = |row| collect(Some(row)).reopened(h(82), BTreeMap::new(), |_, _| Ok(true)).unwrap();
    let unpaid = open(lock);
    let settled = open(paid);
    let tip = h(83);
    unpaid.check(&collect(Some(paid)), tip, |_, _| panic!("only payment changed")).unwrap();
    settled
        .check(&collect(Some(lock)), tip, |block, _| {
            assert_eq!(block, payment.block);
            Ok(false)
        })
        .unwrap();

    // A matching receipt and reservation clock cannot substitute another original.
    for changed in [
        v2::LockRow { intent_tx: h(84), ..paid },
        v2::LockRow { fee: lock.fee + 1, ..paid },
        v2::LockRow { source_index: lock.source_index + 1, ..paid },
    ] {
        assert_ne!(settled, open(changed));
        let current = collect(Some(changed));
        let hold = settled.check(&current, tip, |block, selected| {
            assert_eq!((block, selected), (lock.block, tip));
            Ok(true)
        });
        assert_eq!(hold.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
    let absent = collect(None);
    assert!(unpaid.check(&absent, lock.block, |_, _| panic!("reservation at tip")).is_err());
    let retry = unpaid.check(&absent, tip, |_, _| Err(io::ErrorKind::WouldBlock.into()));
    assert_eq!(retry.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    unpaid.check(&absent, tip, |_, _| Ok(false)).unwrap();
    let original = live.verify(|_| Ok(true), |_| panic!(), |_| Ok(Some(archived))).unwrap();
    settled.check(&original, tip, |_, _| Ok(false)).unwrap();
    assert!(unpaid.check(&absent, tip, |_, _| Ok(true)).is_err());
}

#[cfg(test)]
#[test]
fn later_payout_must_follow_the_last_shared_unpaid_block_even_on_a_detached_export() {
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    let edges = [
        Edge { parent: h(20), block: h(21), coinbase: h(31), drain: &[] },
        Edge { parent: h(21), block: h(22), coinbase: h(32), drain: &[] },
    ];
    let live = Live {
        reviewed: points_fixture(reviewed_fixture()),
        rows: External { locks: &[], payouts: &[lock] },
        last_paid: None,
        mandatory: h(20),
        suffix: &edges,
        index: BTreeMap::new(),
    };
    let check = |shared, paid, tip| {
        let row = v2::LockRow { paid: Some(v2::Payment { block: h(paid), ..receipt }), ..lock };
        let later = live.verify(
            |block| Ok(block == h(21) && shared >= 21 || block == h(22) && shared == 22),
            |_| panic!(),
            |_| Ok(Some(row)),
        )?;
        later.confirm(h(tip), |a, b| {
            if b == h(99) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok([(h(shared), h(23)), (h(23), h(24)), (lock.block, receipt.prefix.block), (receipt.prefix.block, h(23))]
                .contains(&(a, b)))
        })
    };
    for through in [20, 21, 22] {
        check(through, 23, 23).unwrap();
        check(through, 23, 24).unwrap();
        assert!(check(through, through, 24).is_err());
        assert!(check(through, 19, 24).is_err());
        assert!(check(through, 23, 25).is_err());
        assert_eq!(check(through, 23, 99).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
}

#[cfg(test)]
#[test]
fn one_accepting_block_does_not_merge_distinct_signed_payout_prefixes() {
    let h = Hash64::from_u64_word;
    let (one, receipt) = payout_fixture();
    let two = v2::LockRow {
        request: v2::Request { nonce: 2, source: h(44), ..one.request },
        block: h(30),
        intent_tx: h(31),
        source_tx: h(32),
        fee_tx: h(33),
        ..one
    };
    let other = v2::Payment { tx: h(34), fee_tx: h(35), prefix: v2::Prefix { block: h(36), root: h(37) }, ..receipt };
    let live = Live {
        reviewed: points_fixture(reviewed_fixture()),
        rows: External { locks: &[], payouts: &[one, two] },
        last_paid: None,
        mandatory: h(40),
        suffix: &[],
        index: BTreeMap::new(),
    };
    let read = || {
        live.verify(
            |_| panic!(),
            |_| panic!(),
            |id| {
                if id == one.request.id()? {
                    Ok(Some(v2::LockRow { paid: Some(receipt), ..one }))
                } else {
                    assert_eq!(id, two.request.id()?);
                    Ok(Some(v2::LockRow { paid: Some(other), ..two }))
                }
            },
        )
    };
    let links = [
        (h(40), receipt.block),
        (one.block, receipt.prefix.block),
        (receipt.prefix.block, receipt.block),
        (two.block, other.prefix.block),
        (other.prefix.block, other.block),
    ];
    read().unwrap().confirm(receipt.block, |a, b| Ok(links.contains(&(a, b)))).unwrap();
    for missing in links {
        assert!(read().unwrap().confirm(receipt.block, |a, b| Ok((a, b) != missing)).is_err());
    }
    let held = read().unwrap().confirm(receipt.block, |a, b| {
        if (a, b) == (two.block, other.prefix.block) { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(true) }
    });
    assert_eq!(held.unwrap_err().kind(), io::ErrorKind::WouldBlock);
}

#[cfg(test)]
#[test]
fn overlapping_writer_archives_keep_one_receipt_and_every_unpaid_cut() {
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    let paid = v2::LockRow { paid: Some(receipt), ..lock };
    let collect = |through, prior, observed, ledger: &mut Settlements| {
        let archive = Live {
            reviewed: points_fixture(reviewed_fixture()),
            rows: External { locks: &[], payouts: &[prior] },
            last_paid: None,
            mandatory: through,
            suffix: &[],
            index: BTreeMap::new(),
        };
        archive.collect(|_| panic!(), |_| panic!(), |_| Ok(Some(observed)), ledger)
    };
    let history = || {
        let mut ledger = Settlements::default();
        collect(h(40), lock, paid, &mut ledger).unwrap();
        collect(h(41), lock, paid, &mut ledger).unwrap();
        collect(h(42), paid, paid, &mut ledger).unwrap();
        collect(h(43), paid, paid, &mut ledger).unwrap();
        assert_eq!(ledger.receipts.len(), 1);
        ledger
    };
    history().confirm(h(43), |_, _| Ok(true)).unwrap();
    for through in [h(40), h(41)] {
        assert!(history().confirm(h(43), |a, b| Ok((a, b) != (through, receipt.block))).is_err());
    }
    let replacement = v2::LockRow { paid: Some(v2::Payment { tx: h(44), fee_tx: h(45), ..receipt }), ..lock };
    assert!(collect(h(46), lock, replacement, &mut history()).is_err());
}

#[cfg(test)]
#[test]
fn a_single_receipt_must_match_the_reviewed_anchor_or_export_even_across_archives() {
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    let paid = v2::LockRow { paid: Some(receipt), ..lock };
    for at_anchor in [false, true] {
        for root in [receipt.prefix.root, h(70)] {
            let pin = v2::Prefix { root, ..receipt.prefix };
            let reviewed = if at_anchor {
                ReviewedRoots { anchor: pin, ..reviewed_fixture() }
            } else {
                ReviewedRoots { export: pin, ..reviewed_fixture() }
            };
            let pending = [lock];
            let mut points = points_fixture(reviewed);
            points.snapshots[if at_anchor { 1 } else { 2 }].rows = &pending;
            let earlier = Live {
                reviewed: points,
                rows: External { locks: &[], payouts: &pending },
                last_paid: None,
                mandatory: reviewed.anchor.block,
                suffix: &[],
                index: BTreeMap::new(),
            };
            for prior in [lock, paid] {
                let rows = External { locks: &[], payouts: &[prior] };
                let later = Live {
                    reviewed: points_fixture(ReviewedRoots {
                        anchor: v2::Prefix { block: h(71), root: h(72) },
                        export: v2::Prefix { block: h(73), root: h(74) },
                    }),
                    rows,
                    last_paid: None,
                    mandatory: h(71),
                    suffix: &[],
                    index: BTreeMap::new(),
                };
                for cuts in [[&earlier, &later], [&later, &earlier]] {
                    let mut ledger = Settlements::default();
                    for archive in cuts {
                        archive.bind(&mut ledger, |_| Ok(h(88))).unwrap();
                    }
                    let result = cuts
                        .into_iter()
                        .try_for_each(|archive| archive.collect(|_| panic!(), |_| panic!(), |_| Ok(Some(paid)), &mut ledger));
                    assert_eq!(result.is_ok(), root == receipt.prefix.root);
                }
                let mut cold = Settlements::default();
                cold.bind(points, h(88)).unwrap();
                let result = Inherited::Selected(rows, h(71)).inspect(|_| panic!(), |_| Ok(Some(paid)), &mut cold);
                assert_eq!(result.is_ok(), root == receipt.prefix.root);
            }
        }
    }
}

#[cfg(test)]
#[test]
fn overlapping_recovery_snapshots_must_retain_the_same_v1_inventory() {
    let h = Hash64::from_u64_word;
    let lock = legacy_fixture(payout_fixture().0);
    let original = [lock];
    let replaced = [v1::LockRow { source_tx: h(101), ..lock }];
    for slot in 0..3 {
        let mut points = points_fixture(reviewed_fixture());
        points.snapshots[slot].locks = &original;
        for (locks, accepted) in [(&original[..], true), (&replaced[..], false), (&[][..], false)] {
            let mut later = points;
            later.snapshots[slot].locks = locks;
            let mut settlement = Settlements::default();
            settlement.bind(points, h(100)).unwrap();
            assert_eq!(settlement.bind(later, h(100)).is_ok(), accepted);
        }
    }
}

#[cfg(test)]
#[test]
fn a_shared_approved_block_keeps_one_inner_root_without_requiring_its_export_to_remain_selected() {
    let first = reviewed_fixture();
    let prior = Hash64::from_u64_word(88);
    let mut settlements = Settlements::default();
    settlements.bind(points_fixture(first), prior).unwrap();
    settlements.bind(points_fixture(ReviewedRoots { anchor: first.export, export: first.export }), prior).unwrap();
    settlements.confirm(Hash64::from_u64_word(94), |_, _| panic!("no payment requires this export")).unwrap();
    let changed = v2::Prefix { root: Hash64::from_u64_word(95), ..first.export };
    let mut settlements = Settlements::default();
    settlements.bind(points_fixture(first), prior).unwrap();
    assert!(settlements.bind(points_fixture(ReviewedRoots { anchor: changed, export: changed }), prior).is_err());
    assert!(Settlements::default().bind(points_fixture(ReviewedRoots { anchor: first.export, export: changed }), prior).is_err());
}

#[cfg(test)]
#[test]
fn recovered_payout_requires_the_exact_unpaid_lock_at_every_known_signed_prefix() {
    use super::super::super::tests::local;
    let temp = kaspa_database::utils::get_kaspa_tempdir();
    let manifest = local(temp.path()).manifest;
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    let paid = v2::LockRow { paid: Some(receipt), ..lock };
    let changed = v2::LockRow { fee: lock.fee + 1, ..lock };
    assert_eq!(changed.request.id().unwrap(), lock.request.id().unwrap());
    let pending = [lock];
    let different = [changed];
    let settled = [paid];
    for slot in 0..3 {
        for (rows, daa, valid) in [
            (&pending[..], lock.daa + 1, true),
            (&pending[..], receipt.daa, true),
            (&pending[..], lock.daa, false),
            (&pending[..], receipt.daa + 1, false),
            (&[][..], lock.daa + 1, false),
            (&different[..], lock.daa + 1, false),
            (&settled[..], lock.daa + 1, false),
        ] {
            let mut points = [h(70), h(71), h(72)];
            points[slot] = receipt.prefix.block;
            let old = ManifestV1 { block: points[0], daa, ..manifest };
            let target = ManifestV1 { block: points[1], daa, ..manifest };
            let roots = ReviewedRoots {
                anchor: v2::Prefix { block: target.block, root: receipt.prefix.root },
                export: v2::Prefix { block: points[2], root: receipt.prefix.root },
            };
            let mut archived = [External { locks: &[], payouts: &pending }; 3];
            archived[slot].payouts = rows;
            let opening = Opening {
                key: Binding { old: h(1), corrected: h(2), record_sha256: "r", generation_sha256: "g", commitment: h(3) },
                verifier: None,
                payments: &[],
                prior_external: archived[0],
                corrected_external: archived[1],
                exported_external: Some((points[2], archived[2])),
            };
            let reviewed = opening.points(old, target, roots, daa).unwrap();
            for prior in [&pending, &settled] {
                let rows = External { locks: &[], payouts: prior };
                let mut cold = Settlements::default();
                cold.bind(reviewed, h(16)).unwrap();
                let result = Inherited::Selected(rows, h(80)).inspect(|_| panic!(), |_| Ok(Some(paid)), &mut cold);
                assert_eq!(result.is_ok(), valid);
                let live = Live { reviewed, rows, last_paid: None, mandatory: h(80), suffix: &[], index: BTreeMap::new() };
                assert_eq!(live.verify(|_| panic!(), |_| panic!(), |_| Ok(Some(paid))).is_ok(), valid);
            }
        }
    }
}

#[cfg(test)]
#[test]
fn signed_predecessor_payouts_require_the_inner_root_from_the_replayed_reservations() {
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    let paid = v2::LockRow { paid: Some(receipt), ..lock };
    let pending = [lock];
    let mut points = points_fixture(reviewed_fixture());
    points.snapshots[0] = Snapshot { block: receipt.prefix.block, daa: receipt.daa, locks: &[], rows: &pending };
    let mut cold = Settlements::default();
    cold.bind(points, h(16)).unwrap();
    // A different payment may refer to an intermediate block. That
    // signature cannot supply the retained predecessor opening.
    let other = v2::LockRow { request: v2::Request { nonce: 2, ..lock.request }, ..lock };
    let another = v2::Payment { tx: h(52), fee_tx: h(53), prefix: v2::Prefix { block: h(50), root: h(51) }, ..receipt };
    cold.observe(other.request.id().unwrap(), &other, another).unwrap();
    let roots = cold.confirm(h(80), |_, _| panic!()).unwrap();
    assert_eq!(roots, BTreeMap::from([(receipt.prefix.block, h(16))]));
    for prior in [lock, paid] {
        let rows = External { locks: &[], payouts: &[prior] };
        let live = Live { reviewed: points, rows, last_paid: None, mandatory: h(80), suffix: &[], index: BTreeMap::new() };
        let mut missing = Settlements::default();
        let error = live.bind(&mut missing, |_| Err(io::ErrorKind::WouldBlock.into())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(missing.prior_roots.is_empty());
        assert!(live.bind(&mut missing, |_| Ok(Hash64::default())).is_err());
        for (root, valid) in [(roots[&receipt.prefix.block], true), (h(55), false)] {
            let mut cold = Settlements::default();
            cold.bind(points, root).unwrap();
            let selected = Inherited::Selected(rows, h(80));
            assert_eq!(selected.inspect(|_| panic!(), |_| Ok(Some(paid)), &mut cold).is_ok(), valid);
            let mut resumed = Settlements::default();
            live.bind(&mut resumed, |block| {
                assert_eq!(block, receipt.prefix.block);
                Ok(root)
            })
            .unwrap();
            let collect = live.collect(|_| panic!(), |_| panic!(), |_| Ok(Some(paid)), &mut resumed);
            assert_eq!(collect.is_ok(), valid);
        }
    }
    let mut shared = Settlements::default();
    shared.bind(points, h(16)).unwrap();
    assert!(shared.bind(points, h(55)).is_err());
}

#[cfg(test)]
#[test]
fn protected_payout_lookup_uses_native_request_key_order_and_never_a_neighbouring_lock() {
    let (lock, receipt) = payout_fixture();
    let mut locks = [1, 2, 3, 4, 5].map(|nonce| v2::LockRow { request: v2::Request { nonce, ..lock.request }, ..lock });
    locks.sort_by_key(|row| row.request.id().unwrap().as_bytes());
    let point = Snapshot { block: receipt.prefix.block, daa: receipt.daa, locks: &[], rows: &locks };
    for row in &locks {
        point.check(row.request.id().unwrap(), row, receipt).unwrap();
    }
    let missing = [locks[0], locks[1], locks[3], locks[4]];
    let partial = Snapshot { rows: &missing, ..point };
    assert!(partial.check(locks[2].request.id().unwrap(), &locks[2], receipt).is_err());
}

#[cfg(test)]
#[test]
fn shared_recovery_points_cannot_disagree_on_pending_payouts_or_their_clock() {
    let (lock, receipt) = payout_fixture();
    let pending = [lock];
    let paid = [v2::LockRow { paid: Some(receipt), ..lock }];
    let mut first = points_fixture(reviewed_fixture());
    first.snapshots[2].rows = &pending;
    let original = first.snapshots[2];
    for (point, valid) in [
        (original, true),
        (Snapshot { rows: &[], ..original }, false),
        (Snapshot { rows: &paid, ..original }, false),
        (Snapshot { daa: original.daa + 1, ..original }, false),
    ] {
        let mut next = points_fixture(reviewed_fixture());
        next.snapshots[2] = point;
        for pair in [[first, next], [next, first]] {
            let mut ledger = Settlements::default();
            assert_eq!(pair.into_iter().try_for_each(|archive| ledger.bind(archive, Hash64::from_u64_word(88))).is_ok(), valid);
        }
    }
}

#[cfg(test)]
#[test]
fn writer_refuses_a_reused_payment_transaction_or_fee_output_across_recovery_generations() {
    let h = Hash64::from_u64_word;
    let (one, receipt) = payout_fixture();
    let paid = v2::LockRow { paid: Some(receipt), ..one };
    let two = v2::LockRow {
        request: v2::Request { nonce: 2, source: h(44), ..one.request },
        source_tx: h(32),
        fee_tx: h(33),
        intent_tx: h(34),
        ..one
    };
    let independent = v2::Payment { tx: h(35), fee_index: receipt.fee_index + 1, ..receipt };
    for (payment, valid) in [
        (independent, true),
        (v2::Payment { tx: receipt.tx, ..independent }, false),
        (v2::Payment { fee_index: receipt.fee_index, ..independent }, false),
        (v2::Payment { fee_tx: one.intent_tx, fee_index: 0, ..independent }, false),
        (v2::Payment { fee_tx: one.intent_tx, fee_index: 1, ..independent }, false),
        (v2::Payment { fee_tx: two.intent_tx, fee_index: 0, ..independent }, false),
        (v2::Payment { prefix: v2::Prefix { root: h(42), ..receipt.prefix }, ..independent }, false),
    ] {
        let other = v2::LockRow { paid: Some(payment), ..two };
        for second in [two, other] {
            for reverse in [false, true] {
                let mut ledger = Settlements::default();
                let inspect = |prior| {
                    let archive = Live {
                        reviewed: points_fixture(reviewed_fixture()),
                        rows: External { locks: &[], payouts: &[prior] },
                        last_paid: None,
                        mandatory: h(40),
                        suffix: &[],
                        index: BTreeMap::new(),
                    };
                    archive.collect(
                        |_| panic!(),
                        |_| panic!(),
                        |id| Ok(Some(if id == one.request.id()? { paid } else { other })),
                        &mut ledger,
                    )
                };
                let cuts = if reverse { [second, paid] } else { [paid, second] };
                let result = cuts.into_iter().try_for_each(inspect).and_then(|_| ledger.confirm(h(90), |_, _| Ok(true)));
                assert_eq!(result.is_ok(), valid);
            }
        }
    }
}

#[cfg(test)]
#[test]
fn restored_and_live_writers_check_selected_reservation_inputs_and_change_across_archives() {
    use kaspa_consensus_core::tx::TransactionOutpoint;
    let h = Hash64::from_u64_word;
    let (first, receipt) = payout_fixture();
    let paid = v2::LockRow { paid: Some(receipt), ..first };
    let replacement = v2::LockRow {
        request: v2::Request {
            source: v2::Request::source_id(&TransactionOutpoint::new(first.intent_tx, 1)),
            nonce: 2,
            ..first.request
        },
        block: h(49),
        daa: receipt.daa + 1,
        intent_tx: h(50),
        source_tx: first.intent_tx,
        source_index: 1,
        fee_tx: h(51),
        ..first
    };
    // The orphan and the selected receipt both spent the same fee input.
    // Only the selected replacement may be counted on this publication.
    let orphan = v2::LockRow { block: h(48), intent_tx: h(52), fee_tx: receipt.fee_tx, fee_index: receipt.fee_index, ..replacement };
    let check = |current: Option<v2::LockRow>, live: bool| {
        let mut ledger = Settlements::default();
        let earlier = External { locks: &[], payouts: &[paid] };
        let later = External { locks: &[], payouts: &[orphan] };
        let selected = |id| if id == first.request.id().unwrap() { Ok(Some(paid)) } else { Ok(current) };
        if live {
            let edge = [Edge { parent: h(40), block: orphan.block, coinbase: h(55), drain: &[] }];
            let archive = Live {
                reviewed: points_fixture(reviewed_fixture()),
                rows: later,
                last_paid: None,
                mandatory: h(40),
                suffix: &edge,
                index: BTreeMap::from([(orphan.block, 0)]),
            };
            archive.collect(|_| Ok(false), |_| panic!(), selected, &mut ledger)?;
            let prior = Live { rows: earlier, suffix: &[], index: BTreeMap::new(), ..archive };
            prior.collect(|_| panic!(), |_| panic!(), selected, &mut ledger)?;
            ledger.confirm(h(56), |_, _| Ok(true)).map(drop)
        } else {
            Inherited::Selected(earlier, h(40)).inspect(|_| panic!(), selected, &mut ledger)?;
            Inherited::Displaced { rows: later, through: h(40), selected: BTreeSet::new() }.inspect(
                |_| panic!(),
                selected,
                &mut ledger,
            )?;
            ledger.reopened(h(56), BTreeMap::new(), |_, _| Ok(true)).map(drop)
        }
    };
    for live in [true, false] {
        check(None, live).unwrap();
        check(Some(replacement), live).unwrap();
        let paid_later = v2::Payment {
            fee_tx: receipt.tx,
            fee_index: 1,
            tx: h(61),
            daa: replacement.daa + 2,
            block: h(62),
            prefix: v2::Prefix { block: h(63), root: h(64) },
            ..receipt
        };
        // Escrow change can pay a later payout fee, not a reservation fee.
        check(Some(v2::LockRow { paid: Some(paid_later), ..replacement }), live).unwrap();
        for changed in [
            v2::LockRow { daa: first.daa, ..replacement },
            v2::LockRow { fee_tx: receipt.tx, fee_index: 1, ..replacement },
            v2::LockRow { fee_tx: receipt.fee_tx, fee_index: receipt.fee_index, ..replacement },
            v2::LockRow { fee_tx: first.source_tx, fee_index: first.source_index, ..replacement },
            v2::LockRow { fee_tx: first.fee_tx, fee_index: first.fee_index, ..replacement },
            v2::LockRow { intent_tx: receipt.tx, ..replacement },
            v2::LockRow { paid: Some(v2::Payment { fee_index: 0, ..paid_later }), ..replacement },
        ] {
            assert_eq!(check(Some(changed), live).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }
}

#[cfg(test)]
#[test]
fn recovered_writer_deduplicates_an_archived_receipt_only_for_its_original_escrow() {
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    let paid = v2::LockRow { paid: Some(receipt), ..lock };
    let id = lock.request.id().unwrap();
    let mut ledger = Settlements::default();
    ledger.check_paid(&[paid], |_| Ok(Some(paid))).unwrap();
    // The same payment can appear in a later archive and a pending
    // opening. Count it once, while preserving the pending cut.
    ledger.record(h(50), id, &lock, receipt).unwrap();
    assert_eq!(ledger.receipts.len(), 1);
    assert!(ledger.later.contains(&(h(50), receipt.block)));
    let changed = v2::LockRow { intent_tx: h(51), ..paid };
    assert!(ledger.check_paid(&[changed], |_| Ok(Some(changed))).is_err());
    let other = v2::LockRow { request: v2::Request { source: h(52), nonce: 2, ..lock.request }, ..lock };
    let another = v2::Payment { tx: h(53), fee_tx: h(54), ..receipt };
    let other_id = other.request.id().unwrap();
    // A new receipt cannot spend output zero of a prior intent, or a
    // fee output already spent in the original history as its escrow.
    for intent_tx in [lock.intent_tx, receipt.fee_tx] {
        let pending = v2::LockRow { intent_tx, ..other };
        assert!(ledger.record(h(55), other_id, &pending, another).is_err());
    }
    ledger.record(h(55), other_id, &v2::LockRow { intent_tx: h(56), ..other }, another).unwrap();
    assert_eq!(ledger.receipts.len(), 2);
}
