//! Keep only immutable facts from the independently opened archive.
//! Selection must be observed anew on every published writer cut.
use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(in super::super) struct Live<'a> {
    rows: External<'a>,
    // The corrected origin is checked separately. Only later receipts
    // can extend the mandatory part of this approved payment path.
    last_paid: Option<Hash64>,
    later_locks: Vec<Hash64>,
    index: BTreeMap<Hash64, usize>,
}

impl<'a> Opening<'a> {
    pub(in super::super) fn check_archive(self, old: ManifestV1, corrected: ManifestV1, export: Hash64) -> io::Result<Live<'a>> {
        let required = self.recompute(old, corrected, export)?;
        let rows = self.corrected_external.installed(corrected.block, export, self.exported_external)?;
        let end = required.checked_sub(1).map(|i| self.payments[i].block).unwrap_or(old.block);
        let suffix = &self.payments[required..];
        let pending = rows.selected_locks(suffix);
        let later_locks: Vec<_> = suffix.iter().filter_map(|e| pending.contains(&e.block).then_some(e.block)).collect();
        let index = later_locks.iter().enumerate().map(|(i, &block)| (block, i)).collect();
        Ok(Live { rows, last_paid: (end != corrected.block).then_some(end), later_locks, index })
    }
}

impl Live<'_> {
    pub(in super::super) fn check(
        &self,
        state: &PalwChainStateV2,
        selected: impl FnMut(Hash64) -> io::Result<bool>,
    ) -> io::Result<()> {
        self.verify(selected, |id| state.external_lock(id), |id| state.external_payout_lock(id))
    }

    fn verify(
        &self,
        mut selected: impl FnMut(Hash64) -> io::Result<bool>,
        lock: impl FnMut(Hash64) -> io::Result<Option<v1::LockRow>>,
        mut payout: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
    ) -> io::Result<()> {
        if let Some(block) = self.last_paid
            && !selected(block)?
        {
            return Err(super::super::super::unavailable("selected writer lost a reviewed external payment point"));
        }
        // The path is direct and ordered, including empty drains. Only the
        // positions of pending locks can affect which rows to inherit.
        let (mut lo, mut hi) = (0, self.later_locks.len());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if selected(self.later_locks[mid])? {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        check_paid(self.rows.payouts, &mut payout)?;
        check_required_locks(self.rows, |block| self.index.get(&block).is_none_or(|&i| i < lo), lock, payout)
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
    let paid = v2::LockRow { paid: Some(receipt), ..lock };
    let legacy = legacy_fixture(lock);
    let later = v1::LockRow { block: h(21), request: v1::Request { nonce: 9, ..legacy.request }, ..legacy };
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
    let live = opening.check_archive(old, target, later.block).unwrap();
    assert_eq!(live.last_paid, Some(receipt.block));
    assert_eq!(live.later_locks, [later.block]);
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
        rows: External { locks: &[], payouts: &rows },
        last_paid: None,
        later_locks: vec![first.block, second.block],
        index: BTreeMap::from([(first.block, 0), (second.block, 1)]),
    };
    let selected = |block| Ok(block == first.block);
    let settled = v2::LockRow { paid: Some(receipt), ..first };
    live.verify(
        selected,
        |_| panic!(),
        |id| {
            assert_eq!(id, first.request.id()?);
            Ok(Some(settled))
        },
    )
    .unwrap();
    assert!(live.verify(selected, |_| panic!(), |_| Ok(Some(v2::LockRow { fee: first.fee + 1, ..first }))).is_err());
    assert!(live.verify(|_| Ok(true), |_| panic!(), |_| Ok(Some(settled))).is_err());
    live.verify(|_| Ok(false), |_| panic!(), |_| panic!()).unwrap();
}
