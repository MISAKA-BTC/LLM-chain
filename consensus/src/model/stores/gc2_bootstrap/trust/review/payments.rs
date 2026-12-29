//! The release-reviewed projection is a list of original transactions and
//! drain rows. It is local review data, not a digest domain or a wire format.
use super::*;
mod replay;
use kaspa_consensus_core::palw_state_v2::PalwPayoutV2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Edge<'a> {
    pub parent: Hash64,
    pub block: Hash64,
    pub coinbase: Hash64,
    pub drain: &'a [(Hash64, PalwPayoutV2)],
}

/// Independent release inventory keyed by the externally reviewed paid
/// commitment. This is an exact-opening check, not a new digest algorithm:
/// §15.7 assigns no binary codec for minting that commitment here. Neither
/// the review request nor the record issuer can populate this index.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Binding<'a> {
    old: Hash64,
    corrected: Hash64,
    record_sha256: &'a str,
    generation_sha256: &'a str,
    commitment: Hash64,
}

#[derive(Clone, Copy)]
pub(super) struct Opening<'a> {
    key: Binding<'a>,
    // Compiled with the independently reviewed release, never supplied
    // by a caller, a configuration file or a wire record.
    verifier: Option<Recompute>,
    pub(super) payments: &'a [Edge<'a>],
    pub(super) prior_external: External<'a>,
    pub(super) corrected_external: External<'a>,
    pub(super) exported_external: Option<(Hash64, External<'a>)>,
}

// The computation receives only replayed originals and protected points,
// never the requested commitment, a balance or an operator's verdict.
type Recompute =
    fn(ManifestV1, ManifestV1, Hash64, &[Edge<'_>], External<'_>, External<'_>, Option<(Hash64, External<'_>)>) -> io::Result<Hash64>;

impl<'a> Opening<'a> {
    fn displaced(
        self,
        old: ManifestV1,
        target: ManifestV1,
        export: Hash64,
        read: impl FnMut(&Edge<'a>) -> io::Result<()>,
    ) -> io::Result<Inherited<'a>> {
        let end = self.recompute(old, target, export)?;
        let prefix = &self.payments[..end];
        let last = prefix.last().map_or(target.block, |edge| edge.block);
        check(old.block, last, prefix, read)?;
        let installed = self.corrected_external.installed(target.block, export, self.exported_external)?;
        Ok(Inherited::Displaced(installed.payouts))
    }

    pub(super) fn require_verifier(self) -> io::Result<Recompute> {
        self.verifier.ok_or_else(|| super::super::unavailable("missing approved paid commitment verifier"))
    }

    // Verify retained independent originals even if a later reorg has
    // displaced the physical suffix. This is not the selected replay.
    pub(super) fn check_archive(self, old: ManifestV1, corrected: ManifestV1, export: Hash64) -> io::Result<()> {
        self.recompute(old, corrected, export).map(drop)
    }

    // Return the number of direct edges which must remain selected even
    // after a reorg displaces the separately approved physical export.
    fn recompute(self, old: ManifestV1, corrected: ManifestV1, export: Hash64) -> io::Result<usize> {
        if (old.digest()?, corrected.digest()?) != (self.key.old, self.key.corrected) {
            return Err(invalid("paid commitment belongs to another reviewed generation"));
        }
        let installed = self.corrected_external.installed(corrected.block, export, self.exported_external)?;
        self.prior_external.continues_in(self.corrected_external)?;
        self.corrected_external.continues_in(installed)?;
        through_export(old.block, corrected.block, export, self.payments, |_| Ok(()), || {})?;
        let boundary = anchor_boundary(old.block, corrected.block, self.payments)?;
        self.prior_external.paid_suffix(self.corrected_external, &self.payments[..boundary])?;
        let paid = self.corrected_external.paid_suffix(installed, &self.payments[boundary..])?;
        let compute = self.require_verifier()?;
        let observed =
            compute(old, corrected, export, self.payments, self.prior_external, self.corrected_external, self.exported_external)?;
        if observed == Hash64::default() || observed != self.key.commitment {
            return Err(invalid("recomputed independent paid commitment differs"));
        }
        Ok(boundary + paid)
    }
}

const INDEPENDENT: &[Opening<'static>] = &[];

impl<'a> Binding<'a> {
    fn of(approved: &Approved<'a>) -> Self {
        Self {
            old: approved.old.digest,
            corrected: approved.corrected.digest,
            record_sha256: approved.record.sha256,
            generation_sha256: approved.generation_sha256,
            commitment: approved.paid,
        }
    }
}

pub(super) fn independent(approved: &Approved<'_>) -> io::Result<Opening<'static>> {
    lookup(INDEPENDENT, Binding::of(approved))
}

fn lookup<'a>(rows: &[Opening<'a>], requested: Binding<'_>) -> io::Result<Opening<'a>> {
    let mut matching = rows.iter().filter(|entry| {
        let key = entry.key;
        (key.old, key.corrected) == (requested.old, requested.corrected) && key.record_sha256 == requested.record_sha256
    });
    let opening = *matching.next().ok_or_else(|| super::super::unavailable("missing independent paid commitment originals"))?;
    if matching.next().is_some()
        || requested.commitment == Hash64::default()
        || requested.commitment != opening.key.commitment
        || requested.generation_sha256 != opening.key.generation_sha256
    {
        return Err(invalid("ambiguous or mismatched independent paid history"));
    }
    // A different cause inventory can have a different record hash. For
    // the same old and new pins and the same physical export, however, the
    // selected payments and all three external histories are unique.
    for other in rows {
        let key = other.key;
        // An independent release can approve different exports of the
        // same anchor. It cannot reinterpret its exact protected accounts,
        // even when it is the predecessor of a subsequent recovery.
        for (pin, accounts) in [(requested.old, opening.prior_external), (requested.corrected, opening.corrected_external)] {
            if (pin == key.old && accounts != other.prior_external) || (pin == key.corrected && accounts != other.corrected_external) {
                return Err(invalid("conflicting external payment originals for one protected anchor"));
            }
        }
        if (key.old, key.corrected, key.generation_sha256) == (requested.old, requested.corrected, requested.generation_sha256)
            && key.record_sha256 != requested.record_sha256
            && (key.commitment != requested.commitment
                || other.payments != opening.payments
                || other.prior_external != opening.prior_external
                || other.corrected_external != opening.corrected_external
                || other.exported_external != opening.exported_external)
        {
            return Err(invalid("competing paid openings for the same recovery export"));
        }
    }
    Ok(opening)
}

#[cfg(test)]
#[test]
fn a_paid_pin_needs_an_independent_opening_for_both_issuers_record_and_export() {
    let h = Hash64::from_u64_word;
    let key = Binding { old: h(1), corrected: h(2), record_sha256: "record", generation_sha256: "export", commitment: h(3) };
    let empty = External { locks: &[], payouts: &[] };
    let opening =
        Opening { key, verifier: None, payments: &[], prior_external: empty, corrected_external: empty, exported_external: None };
    assert!(lookup(&[opening], key).is_ok());
    assert!(lookup(&[], key).is_err());
    assert!(lookup(&[opening, opening], key).is_err());
    for changed in [
        Binding { old: h(4), ..key },
        Binding { corrected: h(4), ..key },
        Binding { commitment: h(4), ..key },
        Binding { generation_sha256: "another export", ..key },
        Binding { record_sha256: "another record", ..key },
    ] {
        assert!(lookup(&[opening], changed).is_err());
    }
    let ambiguous = Opening { key: Binding { commitment: h(4), ..key }, ..opening };
    assert!(lookup(&[opening, ambiguous], key).is_err());
    let separate = Opening { key: Binding { record_sha256: "other", ..key }, ..opening };
    assert!(lookup(&[opening, separate], key).is_ok());
    let edges = [Edge { parent: h(8), block: h(9), coinbase: h(10), drain: &[] }];
    for other in [
        Opening { key: Binding { commitment: h(4), ..separate.key }, ..separate },
        Opening { payments: &edges, ..separate },
        Opening { exported_external: Some((h(9), empty)), ..separate },
    ] {
        assert!(lookup(&[opening, other], key).is_err());
        assert!(lookup(&[other, opening], other.key).is_err());
        let later = Opening { key: Binding { generation_sha256: "later", ..other.key }, ..other };
        assert!(lookup(&[opening, later], key).is_ok());
    }
}

#[cfg(test)]
#[test]
fn matching_record_pins_do_not_replace_recomputation_on_the_corrected_reader() {
    use super::super::tests::local;
    let d = kaspa_database::utils::get_kaspa_tempdir();
    let old = local(d.path()).manifest;
    let later = ManifestV1 { generation: old.generation + 1, previous: old.digest().unwrap(), ..old };
    let h = Hash64::from_u64_word;
    let key = Binding {
        old: old.digest().unwrap(),
        corrected: later.digest().unwrap(),
        record_sha256: "a",
        generation_sha256: "b",
        commitment: h(10),
    };
    let empty = External { locks: &[], payouts: &[] };
    let opening =
        Opening { key, verifier: None, payments: &[], prior_external: empty, corrected_external: empty, exported_external: None };
    assert_eq!(opening.recompute(old, later, later.block).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    let different = Opening { verifier: Some(|_, _, _, _, _, _, _| Ok(Hash64::from_u64_word(11))), ..opening };
    assert!(different.recompute(old, later, later.block).is_err());
    let same = Opening {
        verifier: Some(|_, _, at, edges, _, _, suffix| {
            assert!(edges.is_empty() && suffix.is_none() && at != Hash64::default());
            Ok(Hash64::from_u64_word(10))
        }),
        ..opening
    };
    same.recompute(old, later, later.block).unwrap();
    assert!(same.recompute(later, old, later.block).is_err());
    assert!(same.recompute(old, later, h(99)).is_err());
}

// Require even zero-drain edges. The native reader checks each direct parent,
// the selected body and full delta replay, so unchanged end balances cannot
// stand in for the original payment history.
pub(super) fn check<'a>(
    mut prior: Hash64,
    target: Hash64,
    rows: &[Edge<'a>],
    mut read: impl FnMut(&Edge<'a>) -> io::Result<()>,
) -> io::Result<()> {
    for row in rows {
        if prior == target || prior != row.parent || prior == row.block || [row.block, row.coinbase].contains(&Hash64::default()) {
            return Err(invalid("independent payment history contains a gap or another payment point"));
        }
        read(row)?;
        prior = row.block;
    }
    if prior != target {
        return Err(invalid("independent paid history does not reach the recovery point"));
    }
    Ok(())
}

fn anchor_boundary(prior: Hash64, anchor: Hash64, rows: &[Edge<'_>]) -> io::Result<usize> {
    if prior == anchor {
        return Ok(0);
    }
    rows.iter()
        .position(|edge| edge.block == anchor)
        .map(|i| i + 1)
        .ok_or_else(|| super::super::unavailable("missing payment edge to the corrected anchor"))
}

/// The protected checkpoint is an interior point whenever a reviewed
/// physical export includes a later selected tip. Replay both legs with
/// their independent original drains, including every empty parent edge.
pub(super) fn through_export<'a>(
    prior: Hash64,
    anchor: Hash64,
    export: Hash64,
    rows: &[Edge<'a>],
    mut read: impl FnMut(&Edge<'a>) -> io::Result<()>,
    suffix: impl FnOnce(),
) -> io::Result<()> {
    // A retained list must not walk back to an earlier block on the
    // opposite side of the checkpoint, even on a displaced export.
    let mut blocks = BTreeSet::from([prior]);
    if rows.iter().any(|row| !blocks.insert(row.block)) {
        return Err(invalid("independent payment history revisits an earlier block"));
    }
    let boundary = anchor_boundary(prior, anchor, rows)?;
    let (before, after) = rows.split_at(boundary);
    check(prior, anchor, before, |edge| read(edge))?;
    if anchor != export {
        suffix();
        if after.is_empty() {
            return Err(super::super::unavailable("missing payment originals through the physical export"));
        }
    }
    check(anchor, export, after, |edge| read(edge))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_export_needs_every_payment_edge_on_both_sides_of_the_anchor() {
        let h = Hash64::from_u64_word;
        let a = Edge { parent: h(1), block: h(2), coinbase: h(4), drain: &[] };
        let b = Edge { parent: h(2), block: h(3), coinbase: h(5), drain: &[] };
        let mut seen = Vec::new();
        through_export(
            h(1),
            h(2),
            h(3),
            &[a, b],
            |edge| {
                seen.push(edge.block);
                Ok(())
            },
            || {},
        )
        .unwrap();
        assert_eq!(seen, [h(2), h(3)]);
        through_export(h(1), h(1), h(3), &[a, b], |_| Ok(()), || {}).unwrap();
        through_export(h(1), h(2), h(2), &[a], |_| Ok(()), || panic!()).unwrap();
        let across = [a, Edge { block: h(1), ..b }, Edge { parent: h(1), ..b }];
        assert!(through_export(h(1), h(2), h(3), &across, |_| panic!(), || panic!()).is_err());
        for rows in [vec![a], vec![b], vec![a, b, b], vec![Edge { block: h(3), ..a }]] {
            assert!(through_export(h(1), h(2), h(3), &rows, |_| Ok(()), || {}).is_err());
        }
        assert!(
            through_export(
                h(1),
                h(2),
                h(3),
                &[a, b],
                |edge| {
                    if edge.block == h(3) {
                        return Err(io::ErrorKind::NotFound.into());
                    }
                    Ok(())
                },
                || {}
            )
            .is_err()
        );
    }

    #[test]
    fn recovery_reads_every_direct_parent_including_empty_drains_before_accepting_the_target() {
        let h = Hash64::from_u64_word;
        let a = Edge { parent: h(1), block: h(2), coinbase: h(4), drain: &[] };
        let b = Edge { parent: h(2), block: h(3), coinbase: h(5), drain: &[] };
        let mut ids = vec![];
        check(h(1), h(3), &[a, b], |e| {
            ids.push(e.coinbase);
            Ok(())
        })
        .unwrap();
        assert_eq!(ids, vec![h(4), h(5)]);
        for rows in
            [vec![], vec![a], vec![b], vec![a, a, b], vec![a, b, b], vec![b, a], vec![a, Edge { coinbase: Hash64::default(), ..b }]]
        {
            assert!(check(h(1), h(3), &rows, |_| Ok(())).is_err());
        }
        assert!(check(h(1), h(3), &[a, b], |_| Err(io::ErrorKind::NotFound.into())).is_err());
        assert!(check(h(1), h(1), &[a], |_| Ok(())).is_err());
        check(h(1), h(1), &[], |_| unreachable!()).unwrap();
    }
}

use kaspa_consensus_core::{market_external_v1 as v1, market_external_v2 as v2, palw_state_v2::PalwChainStateV2};

/// Original locks in each version's authenticated primary-key order. Include
/// pending requests. A missing paid row cannot turn into a new payable balance.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct External<'a> {
    pub locks: &'a [v1::LockRow],
    pub payouts: &'a [v2::LockRow],
}

impl<'a> External<'a> {
    /// Independent of the operator's file. A subset check alone would
    /// allow an unreviewed payment on a formerly pending request, or an
    /// extra lock in a later physical export. Keep direct delta replay as
    /// well: an endpoint comparison cannot establish transition order.
    pub(super) fn installed(self, anchor: Hash64, export: Hash64, approved: Option<(Hash64, Self)>) -> io::Result<Self> {
        match (anchor == export, approved) {
            (true, None) => Ok(self),
            (false, Some((point, rows))) if point == export => Ok(rows),
            (false, None) => Err(super::super::unavailable("missing approved external obligations at the installed tip")),
            _ => Err(invalid("ambiguous or misplaced external obligations in recovery approval")),
        }
    }

    // Archived projections still have to preserve prior obligations even
    // when their suffix is no longer selected. Compare in native primary
    // key byte order, including every additional row in the next projection.
    fn continues_in(self, next: External<'_>) -> io::Result<()> {
        fn compare<T>(
            old: &[T],
            next: &[T],
            key: impl Fn(&T) -> io::Result<Hash64>,
            keeps: impl Fn(&T, &T) -> bool,
        ) -> io::Result<()> {
            let mut pending = old.iter().peekable();
            let mut previous: Option<Hash64> = None;
            for row in next {
                let id = key(row)?;
                if previous.is_some_and(|k| k.as_byte_slice() >= id.as_byte_slice()) {
                    return Err(invalid("repeated or unordered independent external payment"));
                }
                previous = Some(id);
                if let Some(&prior) = pending.peek() {
                    let expected = key(prior)?;
                    if expected.as_byte_slice() < id.as_byte_slice() || (expected == id && !keeps(prior, row)) {
                        return Err(invalid("independent external obligation lost or changed"));
                    }
                    if expected == id {
                        let _ = pending.next();
                    }
                }
            }
            if pending.next().is_some() {
                return Err(invalid("incomplete independent payment history"));
            }
            Ok(())
        }
        compare(self.locks, next.locks, |r| r.request.id(), |a, b| a == b)?;
        compare(self.payouts, next.payouts, |r| r.request.id(), preserved)
    }

    // Both lists are already checked in native key order by continues_in.
    // A pending row may settle, and a newly introduced request may settle
    // before the export. Both need an original edge after the anchor.
    // DAA alone cannot order payments in the same clock interval.
    fn paid_suffix(self, installed: External<'_>, suffix: &[Edge<'_>]) -> io::Result<usize> {
        let mut old = self.payouts.iter().peekable();
        let mut due = BTreeSet::new();
        for row in installed.payouts {
            let was_paid = if old.peek().is_some_and(|prior| prior.request == row.request) {
                old.next().is_some_and(|prior| prior.paid.is_some())
            } else {
                false
            };
            if !was_paid && let Some(receipt) = row.paid {
                due.insert(receipt.block);
            }
        }
        let mut end = 0;
        for (i, edge) in suffix.iter().enumerate() {
            if due.remove(&edge.block) {
                end = i + 1;
            }
        }
        if !due.is_empty() || old.next().is_some() {
            return Err(invalid("approved payout has no original edge after the protected anchor"));
        }
        Ok(end)
    }

    pub(super) fn inherited(self, state: &PalwChainStateV2) -> io::Result<()> {
        for row in self.locks {
            if state.external_lock(row.request.id()?)?.as_ref() != Some(row) {
                return Err(invalid("prior external V1 lock was lost or changed"));
            }
        }
        for row in self.payouts {
            let next = state.external_payout_lock(row.request.id()?)?.ok_or_else(|| invalid("prior payout was lost"))?;
            if !preserved(row, &next) {
                return Err(invalid("prior payout, reservation or paid receipt changed"));
            }
        }
        Ok(())
    }
}

// An orphaned export is not a source of new reservations. Its independently
// reviewed paid rows still constrain a later recovery and every cold reopen.
// They are local stop conditions, never authority to resend a payment.
pub(super) enum Inherited<'a> {
    Selected(External<'a>),
    Displaced(&'a [v2::LockRow]),
}

impl Inherited<'_> {
    pub(super) fn inherited(&self, state: &PalwChainStateV2) -> io::Result<()> {
        match self {
            Self::Selected(rows) => rows.inherited(state),
            Self::Displaced(rows) => check_paid(rows, |id| state.external_payout_lock(id)),
        }
    }
}

fn check_paid(rows: &[v2::LockRow], mut read: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>) -> io::Result<()> {
    for row in rows.iter().filter(|r| r.paid.is_some()) {
        if read(row.request.id()?)?.as_ref() != Some(row) {
            return Err(super::super::unavailable("selected history lost or replaced a previously approved payout"));
        }
    }
    Ok(())
}

fn preserved(old: &v2::LockRow, next: &v2::LockRow) -> bool {
    (old.paid.is_none() || old.paid == next.paid) && *old == v2::LockRow { paid: old.paid, ..*next }
}

#[cfg(test)]
fn payout_fixture() -> (v2::LockRow, v2::Payment) {
    let h = Hash64::from_u64_word;
    let request = v2::Request {
        network: h(1),
        genesis: h(2),
        owner: h(3),
        asset: h(4),
        amount: 100,
        destination: h(5),
        nonce: 1,
        source: h(6),
        policy: h(7),
    };
    let lock = v2::LockRow {
        request,
        source_tx: h(8),
        source_index: 0,
        fee_tx: h(9),
        fee_index: 1,
        fee: 2,
        paid: None,
        intent_tx: h(10),
        block: h(11),
        daa: 13,
    };
    let receipt = v2::Payment {
        tx: h(12),
        block: h(13),
        daa: 15,
        fee_tx: h(14),
        fee_index: 0,
        fee: 1,
        prefix: v2::Prefix { block: h(15), root: h(16) },
    };
    (lock, receipt)
}

#[cfg(test)]
#[test]
fn external_payment_cannot_disappear_move_or_replace_an_older_obligation() {
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    let request = lock.request;
    let paid = v2::LockRow { paid: Some(receipt), ..lock };
    let pending = [lock];
    let settled = [paid];
    let before = External { locks: &[], payouts: &pending };
    let after = External { locks: &[], payouts: &settled };
    assert_eq!(before.installed(h(1), h(1), None).unwrap().payouts, &pending);
    assert_eq!(before.installed(h(1), h(2), Some((h(2), after))).unwrap().payouts, &settled);
    assert!(before.installed(h(1), h(1), Some((h(1), before))).is_err());
    assert!(before.installed(h(1), h(2), None).is_err());
    assert!(before.installed(h(1), h(2), Some((h(3), after))).is_err());
    let empty = PalwChainStateV2::genesis();
    let missing = External { locks: &[], payouts: &[] };
    missing.exact(&empty).unwrap();
    missing.continues_in(before).unwrap();
    before.continues_in(after).unwrap();
    after.continues_in(after).unwrap();
    assert!(after.continues_in(before).is_err());
    assert!(before.continues_in(missing).is_err());
    assert!(missing.continues_in(External { locks: &[], payouts: &[paid, paid] }).is_err());
    assert!(before.exact(&empty).is_err());
    assert!(after.exact(&empty).is_err());
    let walked = after.observe(|_| Ok(()), |visit| visit(&paid)).unwrap();
    assert_eq!(walked.rows().payouts, &settled);
    assert!(!std::ptr::eq(walked.rows().payouts, after.payouts));
    assert!(after.observe(|_| Ok(()), |visit| visit(&lock)).is_err());
    assert!(
        after
            .observe(
                |_| Ok(()),
                |visit| {
                    visit(&paid)?;
                    visit(&paid)
                }
            )
            .is_err()
    );
    assert!(
        after
            .observe(
                |_| Ok(()),
                |visit| {
                    visit(&paid)?;
                    Err(io::ErrorKind::WouldBlock.into())
                }
            )
            .is_err()
    );
    // Even a reader which ignores a rejected extra callback cannot
    // turn its already complete prefix into an exact observation.
    assert!(
        after
            .observe(
                |_| Ok(()),
                |visit| {
                    visit(&paid)?;
                    let _ = visit(&paid);
                    Ok(())
                }
            )
            .is_err()
    );
    assert!(preserved(&lock, &lock));
    assert!(preserved(&lock, &paid));
    assert!(preserved(&paid, &paid));
    assert!(!preserved(&paid, &lock));
    assert!(!preserved(&paid, &v2::LockRow { paid: Some(v2::Payment { tx: h(17), ..receipt }), ..paid }));
    assert!(!preserved(&lock, &v2::LockRow { fee_tx: h(18), ..paid }));
    assert!(!preserved(&lock, &v2::LockRow { request: v2::Request { amount: 99, ..request }, ..paid }));
}

#[cfg(test)]
#[test]
fn detached_export_replays_through_the_last_paid_edge_and_keeps_every_original_receipt() {
    use super::super::tests::local;
    let d = kaspa_database::utils::get_kaspa_tempdir();
    let old = local(d.path()).manifest;
    let h = Hash64::from_u64_word;
    let target = ManifestV1 { block: h(20), generation: old.generation + 1, previous: old.digest().unwrap(), ..old };
    let (lock, receipt) = payout_fixture();
    let paid = v2::LockRow { paid: Some(receipt), ..lock };
    let other = v2::LockRow {
        request: v2::Request { nonce: 2, source: h(29), ..lock.request },
        source_tx: h(44),
        fee_tx: h(45),
        intent_tx: h(46),
        paid: Some(v2::Payment { tx: h(30), fee_tx: h(47), block: h(23), ..receipt }),
        ..lock
    };
    let earlier = [lock];
    let mut rows = [other, paid];
    rows.sort_by_key(|row| row.request.id().unwrap().as_bytes());
    let edges = [
        Edge { parent: old.block, block: target.block, coinbase: h(31), drain: &[] },
        Edge { parent: target.block, block: h(21), coinbase: h(32), drain: &[] },
        Edge { parent: h(21), block: receipt.block, coinbase: h(33), drain: &[] },
        Edge { parent: receipt.block, block: h(23), coinbase: h(34), drain: &[] },
        Edge { parent: h(23), block: h(24), coinbase: h(35), drain: &[] },
    ];
    let original = External { locks: &[], payouts: &earlier };
    let installed = External { locks: &[], payouts: &rows };
    let opening = Opening {
        key: Binding {
            old: old.digest().unwrap(),
            corrected: target.digest().unwrap(),
            record_sha256: "recovery",
            generation_sha256: "export",
            commitment: h(40),
        },
        payments: &edges,
        verifier: Some(|_, _, _, _, _, _, _| Ok(Hash64::from_u64_word(40))),
        prior_external: original,
        corrected_external: original,
        exported_external: Some((h(24), installed)),
    };
    // Both receipts have the same DAA. The independent edge order fixes
    // the last mandatory child and excludes only the displaced tail.
    assert_eq!(opening.recompute(old, target, h(24)).unwrap(), 4);
    let mut visited = Vec::new();
    let retained = opening
        .displaced(old, target, h(24), |edge| {
            visited.push(edge.block);
            Ok(())
        })
        .unwrap();
    assert!(retained.inherited(&PalwChainStateV2::genesis()).is_err());
    for missing in [target.block, h(21), receipt.block, h(23)] {
        assert!(
            opening
                .displaced(old, target, h(24), |edge| {
                    if edge.block == missing { Err(io::ErrorKind::NotFound.into()) } else { Ok(()) }
                })
                .is_err()
        );
    }
    assert_eq!(visited, [target.block, h(21), receipt.block, h(23)]);
    assert!(original.paid_suffix(installed, &edges[1..3]).is_err());
    assert!(original.paid_suffix(installed, &edges[3..]).is_err());
    assert_eq!(installed.paid_suffix(installed, &[]).unwrap(), 0);
    assert_eq!(original.paid_suffix(original, &edges[1..]).unwrap(), 0);
    check_paid(&earlier, |_| panic!("pending requests do not authorize payment")).unwrap();
    check_paid(&rows, |id| Ok(rows.iter().find(|r| r.request.id().unwrap() == id).copied())).unwrap();
    for changed in [
        None,
        Some(lock),
        Some(v2::LockRow { fee: 5, ..paid }),
        Some(v2::LockRow { paid: Some(v2::Payment { prefix: v2::Prefix { root: h(42), ..receipt.prefix }, ..receipt }), ..paid }),
    ] {
        assert!(check_paid(&rows, |id| Ok(if id == paid.request.id()? { changed } else { Some(other) })).is_err());
    }
    assert!(check_paid(&rows, |_| Err(io::ErrorKind::NotFound.into())).is_err());
    let unchanged = Opening { exported_external: Some((h(24), original)), ..opening };
    let unspent = unchanged
        .displaced(old, target, h(24), |edge| {
            assert_eq!(edge.block, target.block);
            Ok(())
        })
        .unwrap();
    unspent.inherited(&PalwChainStateV2::genesis()).unwrap();
}

#[cfg(test)]
#[test]
fn independent_recoveries_must_agree_on_every_shared_protected_payment_point() {
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    let pending = [lock];
    let paid = [v2::LockRow { paid: Some(receipt), ..lock }];
    let old = External { locks: &[], payouts: &pending };
    let new = External { locks: &[], payouts: &paid };
    let first = Opening {
        key: Binding { old: h(1), corrected: h(2), record_sha256: "first", generation_sha256: "a", commitment: h(10) },
        verifier: None,
        payments: &[],
        prior_external: old,
        corrected_external: new,
        exported_external: None,
    };
    let later = Opening {
        key: Binding { old: h(2), corrected: h(3), record_sha256: "second", generation_sha256: "b", commitment: h(11) },
        prior_external: new,
        ..first
    };
    let other_export = Opening { key: Binding { record_sha256: "third", generation_sha256: "c", ..first.key }, ..first };
    assert!(lookup(&[first, later, other_export], first.key).is_ok());
    for conflict in [
        Opening { prior_external: old, ..later },
        Opening { prior_external: new, ..other_export },
        Opening { corrected_external: old, ..other_export },
    ] {
        assert!(lookup(&[first, conflict], first.key).is_err());
        assert!(lookup(&[first, conflict], conflict.key).is_err());
    }
}
