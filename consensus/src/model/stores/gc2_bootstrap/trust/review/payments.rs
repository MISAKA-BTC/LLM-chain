//! The release-reviewed projection is a list of original transactions and
//! drain rows. It is local review data, not a digest domain or a wire format.
use super::*;
mod continuity;
mod live;
mod protected;
pub(in crate::model::stores::gc2_bootstrap::trust) use protected::FeeChanges;
mod recompute;
mod replay;
use kaspa_consensus_core::palw_state_v2::{
    PALW_V2_MAX_PAYOUTS_PER_BLOCK, PalwPayoutV2,
    external_lock::ReplayHolds,
    external_payout::{ReplayTotals, ReviewedFunding},
};
pub(super) use live::Live;
pub(super) use replay::Recomputed;
use std::collections::BTreeMap;

// The V1 principal is an outstanding hold for the life of MXLOCK01.
// V2 receipts and fees can only change the separate MXLOCK02 balance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Balances {
    legacy: ReplayHolds,
    payouts: ReplayTotals,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Edge<'a> {
    pub parent: Hash64,
    pub block: Hash64,
    pub coinbase: Hash64,
    pub drain: &'a [(Hash64, PalwPayoutV2)],
}

// These heads come from the same pinned generation as the export.
// They describe its original history even if a reorg later detached
// part of it. They are never substituted for the live writer's heads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PaymentCut {
    anchor: v2::Prefix,
    block: Hash64,
    inner: Hash64,
    daa: u64,
    effective_order: Hash64,
    confirmed: Hash64,
    secure: Hash64,
}

impl PaymentCut {
    pub(super) fn from_approved(approved: &Approved<'_>, export: &ReviewTip) -> Self {
        Self {
            anchor: v2::Prefix { block: approved.anchor, root: approved.paid_reference },
            block: export.block,
            inner: export.inner,
            daa: export.daa,
            effective_order: export.effective_order,
            confirmed: export.confirmed_head,
            secure: export.secure_head,
        }
    }

    pub(super) fn roots(self) -> ReviewedRoots {
        ReviewedRoots { anchor: self.anchor, export: v2::Prefix { block: self.block, root: self.inner } }
    }

    fn confirm(self, anchor: Hash64, path: &BTreeMap<Hash64, usize>) -> io::Result<()> {
        if self.anchor.block != anchor {
            return Err(invalid("payment cut belongs to a different corrected anchor"));
        }
        progress::confirmed_prefix(anchor, self.confirmed, self.secure, self.block, |low, high| {
            let position = |block| path.get(&block).copied().ok_or_else(|| super::super::unavailable("missing original payment head"));
            Ok(position(low)? <= position(high)?)
        })
    }

    #[cfg(test)]
    fn at_anchor(anchor: ManifestV1) -> Self {
        Self { daa: anchor.daa, ..Self::at(anchor.block, anchor.block) }
    }

    #[cfg(test)]
    fn at(anchor: Hash64, block: Hash64) -> Self {
        let h = Hash64::from_u64_word;
        Self {
            anchor: v2::Prefix { block: anchor, root: h(16) },
            block,
            inner: if anchor == block { h(16) } else { h(17) },
            daa: 17,
            effective_order: h(18),
            confirmed: block,
            secure: block,
        }
    }
}

/// Independent release inventory keyed by the externally reviewed paid
/// commitment. This is an exact-opening check, not a new digest algorithm:
/// §15.7 assigns no binary codec for minting that commitment here. Neither
/// the review request nor the record issuer can populate this index.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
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

// Include the reviewed order, heads and all three signing roots even if the
// terminal block and drains recur on a later selection. Do not pass the
// requested commitment, a balance or an operator's verdict.
type Recompute = fn(
    ManifestV1,
    ManifestV1,
    PaymentCut,
    &recompute::History<'_>,
    External<'_>,
    External<'_>,
    Option<(Hash64, External<'_>)>,
) -> io::Result<Hash64>;

impl<'a> Opening<'a> {
    // Decide which archive edges are still required before native replay.
    // The paid verifier runs on those observations in replay_protected_prefix.
    fn read_displaced_prefix(
        self,
        old: ManifestV1,
        target: ManifestV1,
        export: PaymentCut,
        read: impl FnMut(&Edge<'a>) -> io::Result<()>,
        selected: impl FnMut(Hash64) -> io::Result<bool>,
    ) -> io::Result<Inherited<'a>> {
        let required = self.inventory(old, target, export)?;
        let end = selected_prefix(self.payments, required, selected)?;
        let prefix = &self.payments[..end];
        let last = prefix.last().map_or(target.block, |edge| edge.block);
        check(old.block, last, prefix, read)?;
        let installed = self.corrected_external.installed(target.block, export.block, self.exported_external)?;
        // Include pending locks that predate the first retained edge. They,
        // too, were still unpaid at the last common block.
        let mut selected = installed.lock_blocks();
        for edge in &self.payments[end..] {
            selected.remove(&edge.block);
        }
        Ok(Inherited::Displaced { rows: installed, selected, through: last })
    }

    // A later recovery can start at our corrected pin, inside our
    // physical export. Align both lists there before looking for the
    // fork. Neither export has to be the currently selected one.
    fn shared_history(self, other: Self, anchor: Hash64) -> io::Result<()> {
        let prior = self.payments.first().map_or(anchor, |edge| edge.parent);
        let successor = self.key.corrected == other.key.old;
        let start = if successor { anchor_boundary(prior, anchor, self.payments)? } else { 0 };
        let common = self.payments[start..].iter().zip(other.payments).take_while(|(a, b)| a == b).count();
        let (left, removed) = self.split_export(prior, anchor, start + common)?;
        let (right, displaced) = if successor {
            let export = other.payments.last().map_or(anchor, |edge| edge.block);
            let path = through_export(anchor, anchor, export, other.payments, |_| Ok(()), || {})?;
            if self.payments[..start].iter().any(|edge| path.contains_key(&edge.parent)) {
                return Err(invalid("successor payment history revisits a block before its protected origin"));
            }
            // Compare only the terminal inventory here. The successor's
            // own approval and replay still have to establish its pin.
            let rows = match other.exported_external {
                None => other.corrected_external,
                Some((block, rows)) if block == export && export != anchor => rows,
                _ => return Err(invalid("successor external obligations belong to a different export")),
            };
            let tail = path.into_iter().filter_map(|(block, position)| (position > common).then_some(block)).collect();
            (rows, tail)
        } else {
            other.split_export(prior, anchor, common)?
        };
        // An accepted child fixes its direct parent, coinbase and ordered
        // drain. A changed edge or a later rejoin is a disagreement even
        // when one of the two physical exports is no longer selected.
        if !removed.is_disjoint(&displaced) {
            return Err(invalid("conflicting originals for a shared recovery payment block"));
        }
        // The first two children can have different coinbases, but
        // neither can change the payable queue of their common parent.
        if let (Some(a), Some(b)) = (self.payments.get(start + common), other.payments.get(common))
            && a.drain != b.drain
        {
            return Err(invalid("recovery branches disagree on the first drain after their common parent"));
        }
        if !left.same_at_join(&removed, right, &displaced) {
            return Err(invalid("independent recovery exports disagree on shared external obligations"));
        }
        Ok(())
    }

    fn split_export(self, prior: Hash64, anchor: Hash64, common: usize) -> io::Result<(External<'a>, BTreeSet<Hash64>)> {
        let export = self.payments.last().map_or(prior, |edge| edge.block);
        let rows = self.corrected_external.installed(anchor, export, self.exported_external)?;
        let path = through_export(prior, anchor, export, self.payments, |_| Ok(()), || {})?;
        Ok((rows, path.into_iter().filter_map(|(block, position)| (position > common).then_some(block)).collect()))
    }

    pub(super) fn require_verifier(self) -> io::Result<Recompute> {
        self.verifier.ok_or_else(|| super::super::unavailable("missing approved paid commitment verifier"))
    }

    // On a stopped reader check that all originals can be opened before
    // requesting native history. Never run the corrected verifier here.
    pub(super) fn preflight(self, owner: &Guard, corrected: ManifestV1, export: PaymentCut) -> io::Result<()> {
        self.reconstruct(owner.manifest, corrected, export)?;
        let _ = self.require_verifier().inspect_err(|_| owner.reviewing(Progress::PaymentReader))?;
        Ok(())
    }

    // Return the number of direct edges which must remain selected even
    // after a reorg displaces the separately approved physical export.
    fn inventory(self, old: ManifestV1, corrected: ManifestV1, export: PaymentCut) -> io::Result<usize> {
        self.payment_path(old, corrected, export).map(|(paid, _, _)| paid)
    }

    fn payment_path(
        self,
        old: ManifestV1,
        corrected: ManifestV1,
        export: PaymentCut,
    ) -> io::Result<(usize, BTreeMap<Hash64, usize>, External<'a>)> {
        if (old.digest()?, corrected.digest()?) != (self.key.old, self.key.corrected) {
            return Err(invalid("paid commitment belongs to another reviewed generation"));
        }
        let installed = self.corrected_external.installed(corrected.block, export.block, self.exported_external)?;
        self.prior_external.continues_in(self.corrected_external)?;
        self.corrected_external.continues_in(installed)?;
        let path = through_export(old.block, corrected.block, export.block, self.payments, |_| Ok(()), || {})?;
        export.confirm(corrected.block, &path)?;
        let boundary = *path.get(&corrected.block).ok_or_else(|| invalid("missing protected payment position"))?;
        self.prior_external.paid_suffix(self.corrected_external, &path, 0, boundary)?;
        let paid = self.corrected_external.paid_suffix(installed, &path, boundary, self.payments.len())?;
        Ok((paid, path, installed))
    }

    // A file-only check can replay the declared changes and detect
    // duplicate spends. It cannot supply the old native signing root.
    fn reconstruct(
        self,
        old: ManifestV1,
        corrected: ManifestV1,
        export: PaymentCut,
    ) -> io::Result<(usize, recompute::Projection<'a>)> {
        let (paid, path, installed) = self.payment_path(old, corrected, export)?;
        let changes = recompute::History::reconstruct(self, &path, old, corrected, export, installed)?;
        Ok((paid, changes))
    }

    // Test-only archive fixtures have no native route. Derive their
    // reference totals in snapshot order, independently of edge replay.
    #[cfg(test)]
    fn recompute(self, old: ManifestV1, prior_root: Hash64, corrected: ManifestV1, export: PaymentCut) -> io::Result<usize> {
        let snapshot = |view: External<'_>| {
            let mut total = Balances::default();
            total.legacy = view.locks.iter().try_fold(total.legacy, ReplayHolds::with_lock)?;
            for row in view.payouts {
                total.payouts = total.payouts.with_event(&v2::LockRow { paid: None, ..*row })?;
                if row.paid.is_some() {
                    total.payouts = total.payouts.with_event(row)?;
                }
            }
            Ok::<_, io::Error>(total)
        };
        let end = self.exported_external.map_or(self.corrected_external, |(_, rows)| rows);
        let totals = [snapshot(self.prior_external)?, snapshot(self.corrected_external)?, snapshot(end)?];
        self.recompute_observed(old, prior_root, corrected, export, totals, totals[2].payouts.rows())
    }

    fn recompute_observed(
        self,
        old: ManifestV1,
        prior_root: Hash64,
        corrected: ManifestV1,
        export: PaymentCut,
        observed: [Balances; 3],
        max_pending: u32,
    ) -> io::Result<usize> {
        // Rebuild from this selected replay, never from a cached preflight.
        let compute = self.require_verifier()?;
        let (paid, recompute::Projection { changes, peak_pending, balances }) = self.reconstruct(old, corrected, export)?;
        if peak_pending > max_pending {
            return Err(invalid("intermediate external payout reservations exceed the original contract limit"));
        }
        if balances != observed {
            return Err(invalid("replayed obligations differ from original V1 holds or V2 payout balances"));
        }
        let prior = v2::Prefix { block: old.block, root: prior_root };
        let roots = export.roots();
        let mut pins = BTreeMap::new();
        for point in [prior, roots.anchor, roots.export] {
            pin_root(&mut pins, point)?;
        }
        // On a displaced export the release function runs before the
        // ordinary writer collects its snapshots. Check every signed
        // receipt against the opened endpoints before invoking it.
        let installed = self.exported_external.map_or(self.corrected_external, |(_, rows)| rows);
        for payment in installed.payouts.iter().filter_map(|row| row.paid) {
            pin_root(&mut pins, payment.prefix)?;
        }
        let history = recompute::History { prior, edges: self.payments, changes, balances };
        let observed =
            compute(old, corrected, export, &history, self.prior_external, self.corrected_external, self.exported_external)?;
        if observed == Hash64::default() || observed != self.key.commitment {
            return Err(invalid("recomputed independent paid commitment differs"));
        }
        Ok(paid)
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

// A release can ship either index first. Resolve the exact pair of
// readers before opening any files, without executing either reader.
// Status inspection must not walk payment edges or open native state.
fn resolve<'a>(rows: &[Opening<'a>], approved: &Approved<'_>) -> Result<Opening<'a>, (Progress, io::Error)> {
    let _ = approved.require_decoder().map_err(|e| (Progress::RecordReader, e))?;
    let opening = select(rows, Binding::of(approved)).map_err(|e| (Progress::PaymentBinding, e))?;
    let _ = opening.require_verifier().map_err(|e| (Progress::PaymentReader, e))?;
    Ok(opening)
}

pub(super) fn missing_reader(approved: &Approved<'_>) -> Option<Progress> {
    resolve(INDEPENDENT, approved).err().map(|(step, _)| step)
}

pub(super) fn independent(approved: &Approved<'_>) -> io::Result<Opening<'static>> {
    let opening = resolve(INDEPENDENT, approved).map_err(|(_, error)| error)?;
    reconcile(INDEPENDENT, opening, approved.anchor)
}

#[cfg(test)]
fn lookup<'a>(rows: &[Opening<'a>], requested: Binding<'_>, anchor: Hash64) -> io::Result<Opening<'a>> {
    reconcile(rows, select(rows, requested)?, anchor)
}

fn select<'a>(rows: &[Opening<'a>], requested: Binding<'_>) -> io::Result<Opening<'a>> {
    // The decoded independent record itself names both manifests.
    // Filtering by those manifests first would hide a second opening
    // that reuses the same original for an incompatible issuer pair.
    let mut matching = rows.iter().filter(|entry| entry.key.record_sha256 == requested.record_sha256);
    let opening = *matching.next().ok_or_else(|| super::super::unavailable("missing independent paid commitment originals"))?;
    if matching.next().is_some() || requested.commitment == Hash64::default() || requested != opening.key {
        return Err(invalid("ambiguous or mismatched independent paid history"));
    }
    Ok(opening)
}

fn reconcile<'a>(rows: &[Opening<'a>], opening: Opening<'a>, anchor: Hash64) -> io::Result<Opening<'a>> {
    let requested = opening.key;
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
        // Check a consecutive pair in chronological order regardless
        // of which release is being reopened or which table row came first.
        if requested.corrected == key.old {
            opening.shared_history(*other, anchor)?;
        } else if key.corrected == requested.old {
            let previous = opening.payments.first().map_or(anchor, |edge| edge.parent);
            other.shared_history(opening, previous)?;
        }
        if (key.old, key.corrected) != (requested.old, requested.corrected) || key.record_sha256 == requested.record_sha256 {
            continue;
        }
        if key.generation_sha256 != requested.generation_sha256 {
            opening.shared_history(*other, anchor)?;
        } else if key.commitment != requested.commitment
            || other.payments != opening.payments
            || other.exported_external != opening.exported_external
        {
            return Err(invalid("competing paid openings for the same recovery export"));
        }
    }
    Ok(opening)
}

#[cfg(test)]
#[test]
fn recovery_resolves_both_reviewed_readers_before_opening_the_record_or_recomputing() {
    use super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let old = local(dir.path());
    let h = Hash64::from_u64_word;
    let target = ManifestV1 { generation: old.manifest.generation + 1, previous: old.operator, ..old.manifest };
    let facts = record::Facts {
        old: old.operator,
        corrected: target.digest().unwrap(),
        verifier: target.verifier,
        profile: target.roots.policy,
        anchor: target.block,
        state: target.roots.state,
        certified: target.roots.authorization_index,
        liabilities: target.roots.liabilities,
        paid: h(64),
        causes: vec!["lost-custody-v1".into()],
    };
    let raw = borsh::to_vec(&facts).unwrap();
    let digest = sha256_reader(raw.as_slice()).unwrap();
    let approved = Approved {
        old: old.release,
        corrected: Release { digest: facts.corrected, ..old.release },
        local_handoff: false,
        decoder: Some(record::fixture),
        record: Original { sha256: &digest, bytes: raw.len() as u64 },
        generation_sha256: "generation",
        original_end_ms: target.expires_ms,
        paid_reference: h(65),
        profile: facts.profile,
        anchor: facts.anchor,
        state: facts.state,
        certified: facts.certified,
        liabilities: facts.liabilities,
        paid: facts.paid,
        causes: &[Cause { name: "lost-custody-v1", original: Original { sha256: "original", bytes: 1 } }],
    };
    let empty = External { locks: &[], payouts: &[] };
    let opening = Opening {
        key: Binding::of(&approved),
        verifier: Some(|_, _, _, _, _, _, _| panic!("lookup must not attest payment")),
        payments: &[],
        prior_external: empty,
        corrected_external: empty,
        exported_external: None,
    };
    let no_decoder = Approved { decoder: None, ..approved };
    assert_eq!(resolve(&[opening], &no_decoder).err().unwrap().0, Progress::RecordReader);
    let no_verifier = Opening { verifier: None, ..opening };
    let (step, error) = resolve(&[no_verifier], &approved).err().unwrap();
    assert_eq!((step, error.kind()), (Progress::PaymentReader, io::ErrorKind::WouldBlock));
    let stale = Opening { key: Binding { generation_sha256: "previous", ..opening.key }, ..opening };
    for missing in [&[][..], &[stale][..], &[opening, opening][..]] {
        assert_eq!(resolve(missing, &approved).err().unwrap().0, Progress::PaymentBinding);
    }
    let waiting = Approved { decoder: Some(|_| panic!("lookup must not decode")), ..approved };
    assert!(resolve(&[opening], &waiting).is_ok());

    let complete = Opening { verifier: Some(|_, _, _, _, _, _, _| Ok(Hash64::from_u64_word(64))), ..opening };
    let ready = resolve(&[complete], &approved).unwrap();
    let path = dir.path().join("record");
    fs::write(&path, raw).unwrap();
    approved.check_record(&path, old.manifest, target).unwrap();
    ready.recompute(old.manifest, h(16), target, PaymentCut::at_anchor(target)).unwrap();
    let wrong = Opening { verifier: Some(|_, _, _, _, _, _, _| Ok(Hash64::from_u64_word(66))), ..complete };
    assert!(resolve(&[wrong], &approved).unwrap().recompute(old.manifest, h(16), target, PaymentCut::at_anchor(target)).is_err());
    assert!(!approved.local_handoff);
}

#[cfg(test)]
#[test]
fn a_paid_pin_needs_an_independent_opening_for_both_issuers_record_and_export() {
    let h = Hash64::from_u64_word;
    let key = Binding { old: h(1), corrected: h(2), record_sha256: "record", generation_sha256: "export", commitment: h(3) };
    let empty = External { locks: &[], payouts: &[] };
    let opening =
        Opening { key, verifier: None, payments: &[], prior_external: empty, corrected_external: empty, exported_external: None };
    assert!(lookup(&[opening], key, h(8)).is_ok());
    assert!(lookup(&[], key, h(8)).is_err());
    assert!(lookup(&[opening, opening], key, h(8)).is_err());
    for changed in [
        Binding { old: h(4), ..key },
        Binding { corrected: h(4), ..key },
        Binding { commitment: h(4), ..key },
        Binding { generation_sha256: "another export", ..key },
        Binding { record_sha256: "another record", ..key },
    ] {
        assert!(lookup(&[opening], changed, h(8)).is_err());
    }
    let ambiguous = Opening { key: Binding { commitment: h(4), ..key }, ..opening };
    assert!(lookup(&[opening, ambiguous], key, h(8)).is_err());
    let separate = Opening { key: Binding { record_sha256: "other", ..key }, ..opening };
    assert!(lookup(&[opening, separate], key, h(8)).is_ok());
    let edges = [Edge { parent: h(8), block: h(9), coinbase: h(10), drain: &[] }];
    for (other, valid_later) in [
        (Opening { key: Binding { commitment: h(4), ..separate.key }, ..separate }, true),
        (Opening { payments: &edges, ..separate }, false),
        (Opening { exported_external: Some((h(9), empty)), ..separate }, false),
    ] {
        assert!(lookup(&[opening, other], key, h(8)).is_err());
        assert!(lookup(&[other, opening], other.key, h(8)).is_err());
        let later = Opening { key: Binding { generation_sha256: "later", ..other.key }, ..other };
        // Changing a file pin alone cannot turn a missing edge or missing
        // terminal snapshot into an independent, later export.
        assert_eq!(lookup(&[opening, later], key, h(8)).is_ok(), valid_later);
    }
    let later = Opening {
        key: Binding { generation_sha256: "later", ..separate.key },
        payments: &edges,
        exported_external: Some((h(9), empty)),
        ..separate
    };
    assert!(lookup(&[opening, later], key, h(8)).is_ok());
}

#[cfg(test)]
#[test]
fn one_independent_payment_record_cannot_reopen_under_two_manifest_pairs() {
    let h = Hash64::from_u64_word;
    let empty = External { locks: &[], payouts: &[] };
    let key = Binding { old: h(1), corrected: h(2), record_sha256: "original", generation_sha256: "inventory", commitment: h(3) };
    let original =
        Opening { key, verifier: None, payments: &[], prior_external: empty, corrected_external: empty, exported_external: None };
    for changed in [Binding { old: h(4), ..key }, Binding { corrected: h(5), ..key }, Binding { old: h(4), corrected: h(5), ..key }] {
        let other = Opening { key: changed, ..original };
        for rows in [[original, other], [other, original]] {
            assert!(lookup(&rows, key, h(8)).is_err());
            assert!(lookup(&rows, changed, h(8)).is_err());
        }
        let distinct = Opening { key: Binding { record_sha256: "other", ..changed }, ..other };
        assert!(lookup(&[original, distinct], key, h(8)).is_ok());
    }
}

#[cfg(all(test, unix))]
#[test]
fn stopped_payment_preflight_requires_both_legs_and_the_independent_reader_before_native_replay() {
    use super::super::tests::local;
    let temp = kaspa_database::utils::get_kaspa_tempdir();
    let owner = local(temp.path());
    owner.seal(true).unwrap();
    owner.publish_companion().unwrap();
    let prior = owner.manifest;
    owner.stop_conflict(prior, ManifestV1 { expires_ms: 19, ..prior }).unwrap();
    let h = Hash64::from_u64_word;
    let target = ManifestV1 { block: h(60), generation: 2, previous: owner.operator, ..prior };
    let export = h(61);
    let edges = [
        Edge { parent: prior.block, block: target.block, coinbase: h(62), drain: &[] },
        Edge { parent: target.block, block: export, coinbase: h(63), drain: &[] },
    ];
    let empty = External { locks: &[], payouts: &[] };
    let opening = Opening {
        key: Binding {
            old: owner.operator,
            corrected: target.digest().unwrap(),
            record_sha256: "record",
            generation_sha256: "generation",
            commitment: h(64),
        },
        verifier: Some(|_, _, _, _, _, _, _| panic!("preflight cannot attest payment")),
        payments: &edges,
        prior_external: empty,
        corrected_external: empty,
        exported_external: Some((export, empty)),
    };
    for missing in [
        Opening { payments: &edges[1..], ..opening },
        Opening { payments: &edges[..1], ..opening },
        Opening { exported_external: None, ..opening },
        Opening { key: Binding { corrected: h(65), ..opening.key }, ..opening },
    ] {
        owner.reviewing(Progress::PaymentBinding);
        assert!(missing.preflight(&owner, target, PaymentCut::at(target.block, export)).is_err());
        owner.awaiting_review_reader();
        assert_eq!(*owner.review_progress.lock().unwrap(), Progress::PaymentBinding);
    }
    let missing = Opening { verifier: None, ..opening };
    assert_eq!(missing.preflight(&owner, target, PaymentCut::at(target.block, export)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    owner.awaiting_review_reader();
    assert_eq!(*owner.review_progress.lock().unwrap(), Progress::PaymentReader);
    opening.preflight(&owner, target, PaymentCut::at(target.block, export)).unwrap();
    owner.reviewing(Progress::IssuerSwitch);
    owner.awaiting_review_reader();
    assert_eq!(*owner.review_progress.lock().unwrap(), Progress::AwaitReader);
    assert!(owner.is_held() && owner.permit().is_err());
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
    assert_eq!(opening.recompute(old, h(16), later, PaymentCut::at_anchor(later)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    let different = Opening { verifier: Some(|_, _, _, _, _, _, _| Ok(Hash64::from_u64_word(11))), ..opening };
    assert!(different.recompute(old, h(16), later, PaymentCut::at_anchor(later)).is_err());
    let same = Opening {
        verifier: Some(|_, _, at, history, _, _, suffix| {
            assert!(history.edges.is_empty() && history.changes.is_empty() && suffix.is_none() && at.block != Hash64::default());
            Ok(Hash64::from_u64_word(10))
        }),
        ..opening
    };
    same.recompute(old, h(16), later, PaymentCut::at_anchor(later)).unwrap();
    assert!(same.recompute(later, h(16), old, PaymentCut::at_anchor(later)).is_err());
    assert!(same.recompute(old, h(16), later, PaymentCut::at(later.block, h(99))).is_err());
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
        // A displaced suffix has no selected child delta to reject a
        // malformed drain. Apply the same queue width and key order as
        // drain_consumed_queues_v2 even on that archived suffix.
        if row.drain.len() > PALW_V2_MAX_PAYOUTS_PER_BLOCK || row.drain.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
            return Err(invalid("reviewed payment drain exceeds or reorders the native queue prefix"));
        }
        read(row)?;
        prior = row.block;
    }
    if prior != target {
        return Err(invalid("independent paid history does not reach the recovery point"));
    }
    Ok(())
}

// The caller has already established that the export tip is detached.
// Mandatory receipts give a lower bound, not the end of shared history.
// Search the authenticated direct path even if no pending lock names an
// intermediate block. Each returned edge is then replayed on the live cut.
fn selected_prefix(path: &[Edge<'_>], required: usize, mut selected: impl FnMut(Hash64) -> io::Result<bool>) -> io::Result<usize> {
    if required >= path.len() {
        return Err(super::super::unavailable("detached recovery export contains a mandatory payment point"));
    }
    let mut start = required;
    let mut end = path.len() - 1;
    while start < end {
        let mid = start + (end - start) / 2;
        if selected(path[mid].block)? {
            start = mid + 1;
        } else {
            end = mid;
        }
    }
    Ok(start)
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
) -> io::Result<BTreeMap<Hash64, usize>> {
    // A retained list must not walk back to an earlier block on the
    // opposite side of the checkpoint, even on a displaced export.
    let mut blocks = BTreeMap::from([(prior, 0)]);
    if rows.iter().enumerate().any(|(i, row)| blocks.insert(row.block, i + 1).is_some()) {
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
    check(anchor, export, after, read)?;
    Ok(blocks)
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
        let path = through_export(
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
        assert_eq!(path, BTreeMap::from([(h(1), 0), (h(2), 1), (h(3), 2)]));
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

    // Project for comparison only. A later lock did not exist at the
    // join, and a later settlement was still pending there. Never alter
    // the retained receipt or grant a new payment on this projection.
    fn same_at_join(self, tail: &BTreeSet<Hash64>, other: Self, other_tail: &BTreeSet<Hash64>) -> bool {
        fn before(mut row: v2::LockRow, tail: &BTreeSet<Hash64>) -> Option<v2::LockRow> {
            if tail.contains(&row.block) {
                return None;
            }
            if row.paid.is_some_and(|receipt| tail.contains(&receipt.block)) {
                row.paid = None;
            }
            Some(row)
        }
        self.locks
            .iter()
            .filter(|row| !tail.contains(&row.block))
            .eq(other.locks.iter().filter(|row| !other_tail.contains(&row.block)))
            && self
                .payouts
                .iter()
                .filter_map(|&row| before(row, tail))
                .eq(other.payouts.iter().filter_map(|&row| before(row, other_tail)))
    }

    // Compare the two snapshots in authenticated key order. A newly
    // recorded lock or payment must have a direct edge in this leg. Rows
    // already present at the old pin may predate the retained history.
    // Return the absolute end of the prefix needed after a reorg. An
    // unpaid lock on a detached tail does not extend that prefix.
    fn paid_suffix(self, installed: External<'_>, path: &BTreeMap<Hash64, usize>, start: usize, end: usize) -> io::Result<usize> {
        let position = |block: Hash64, new: bool| {
            let at = path.get(&block).copied();
            if at.is_some_and(|i| i > end) || at.is_some_and(|i| i > start) != new {
                return Err(invalid("external obligation or payment lies outside its original recovery interval"));
            }
            Ok(at)
        };
        let mut locks = self.locks.iter().peekable();
        for row in installed.locks {
            let existing = locks.next_if(|old| old.request == row.request).is_some();
            let _ = position(row.block, !existing)?;
        }
        let mut payouts = self.payouts.iter().peekable();
        let mut required = start;
        for row in installed.payouts {
            let old = payouts.next_if(|old| old.request == row.request);
            let locked = position(row.block, old.is_none())?;
            let Some(receipt) = row.paid else { continue };
            let paid = position(receipt.block, old.is_none_or(|old| old.paid.is_none()))?;
            let protected = path.get(&receipt.prefix.block).copied();
            // The signed prefix must strictly follow the lock and precede
            // the payment, even across the corrected anchor or equal DAAs.
            if receipt.daa <= row.daa
                || receipt.prefix.block == row.block
                || receipt.prefix.block == receipt.block
                || receipt.block == row.block
                || locked.is_some_and(|i| protected.is_none_or(|p| p <= i))
                || protected.is_some_and(|p| paid.is_none_or(|i| i <= p))
            {
                return Err(invalid("external payment does not follow the original protected lock"));
            }
            if let Some(at) = paid {
                required = required.max(at);
            }
        }
        if locks.next().is_some() || payouts.next().is_some() {
            return Err(invalid("independent payment history omitted a prior obligation"));
        }
        Ok(required)
    }

    fn lock_blocks(self) -> BTreeSet<Hash64> {
        self.locks
            .iter()
            .map(|row| row.block)
            .chain(self.payouts.iter().filter(|row| row.paid.is_none()).map(|row| row.block))
            .collect()
    }

    fn selected_locks(self, prefix: &[Edge<'_>]) -> BTreeSet<Hash64> {
        let pending = self.lock_blocks();
        prefix.iter().filter_map(|edge| pending.contains(&edge.block).then_some(edge.block)).collect()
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

// Payout signatures bind the inner PALW root, not the committed
// wrapper. Both endpoints come from the independently pinned generation.
// A detached export remains a fact about that block, never a requirement
// that a new branch keep the export selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ReviewedRoots {
    anchor: v2::Prefix,
    export: v2::Prefix,
}

// Payouts are signed against a protected state containing the exact
// pending lock. Keep the independently opened slices, including empty
// ones. An unrepresented intermediate block is left to native replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Snapshot<'a> {
    block: Hash64,
    daa: u64,
    locks: &'a [v1::LockRow],
    rows: &'a [v2::LockRow],
}

impl<'a> Snapshot<'a> {
    fn find<T>(mut rows: &'a [T], id: Hash64, key: impl Fn(&T) -> io::Result<Hash64>) -> io::Result<&'a T> {
        // The independently opened inventories use native byte order.
        // Search without copying the archive or re-reading selected state.
        while !rows.is_empty() {
            let mid = rows.len() / 2;
            let prior = &rows[mid];
            match key(prior)?.as_byte_slice().cmp(id.as_byte_slice()) {
                std::cmp::Ordering::Less => rows = &rows[mid + 1..],
                std::cmp::Ordering::Greater => rows = &rows[..mid],
                std::cmp::Ordering::Equal => return Ok(prior),
            }
        }
        Err(invalid("reviewed payment point has no matching external obligation"))
    }

    fn payout(self, id: Hash64) -> io::Result<&'a v2::LockRow> {
        Self::find(self.rows, id, |row| row.request.id())
    }

    fn lock(self, id: Hash64) -> io::Result<&'a v1::LockRow> {
        Self::find(self.locks, id, |row| row.request.id())
    }

    fn check(self, id: Hash64, lock: &v2::LockRow, receipt: v2::Payment) -> io::Result<()> {
        protected::check_opened_row(self.block, self.daa, self.payout(id)?, lock, receipt)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ReviewedPoints<'a> {
    roots: ReviewedRoots,
    snapshots: [Snapshot<'a>; 3],
}

impl<'a> Opening<'a> {
    pub(super) fn points(
        self,
        old: ManifestV1,
        target: ManifestV1,
        roots: ReviewedRoots,
        export_daa: u64,
    ) -> io::Result<ReviewedPoints<'a>> {
        if roots.anchor.block != target.block {
            return Err(invalid("payment roots belong to a different recovery anchor"));
        }
        let export = roots.export.block;
        let installed = self.corrected_external.installed(target.block, export, self.exported_external)?;
        Ok(ReviewedPoints {
            roots,
            snapshots: [
                Snapshot { block: old.block, daa: old.daa, locks: self.prior_external.locks, rows: self.prior_external.payouts },
                Snapshot {
                    block: target.block,
                    daa: target.daa,
                    locks: self.corrected_external.locks,
                    rows: self.corrected_external.payouts,
                },
                Snapshot { block: export, daa: export_daa, locks: installed.locks, rows: installed.payouts },
            ],
        })
    }
}

// ReviewedFunding already retains the reservation inputs, intent and
// accepting DAA. Keep the other two original reservation fields here so
// that a signed fee change can be checked without retaining a second
// inventory of requests and receipts.
#[derive(Clone, Copy, PartialEq, Eq)]
struct SelectedFunding {
    inputs: ReviewedFunding,
    block: Hash64,
    fee: u64,
}

impl From<&v2::LockRow> for SelectedFunding {
    fn from(row: &v2::LockRow) -> Self {
        Self { inputs: ReviewedFunding::from(row), block: row.block, fee: row.fee }
    }
}

// A matching lock may have settled since the reviewed snapshot. The
// accepting block must strictly follow the last shared unpaid point and
// still belong to this tip. Do the ancestry reads after the schedule
// callback releases the state reader. Multiple payments may share a block.
#[derive(Default)]
pub(super) struct Settlements<'a> {
    snapshots: BTreeMap<Hash64, Snapshot<'a>>,
    prior_roots: BTreeMap<Hash64, Hash64>,
    replayed: Vec<&'a [Edge<'a>]>,
    legacy_suffix: BTreeSet<Hash64>,
    reaccepted_v1: BTreeMap<Hash64, v1::LockRow>,
    later: BTreeSet<(Hash64, Hash64)>,
    // A detached reservation is never itself required on the new branch.
    // Keep selected replacements for reservation and signed-point replay.
    reaccepted: BTreeMap<Hash64, v2::LockRow>,
    signed: BTreeSet<(Hash64, Hash64)>,
    roots: BTreeMap<Hash64, Hash64>,
    receipts: BTreeMap<Hash64, (v2::Payment, u64)>,
    spent: recompute::Spent,
    // Only the selected observations are combined, never competing
    // reservations from two branches or the unselected export itself.
    funding: BTreeMap<Hash64, SelectedFunding>,
}

fn pin_root(roots: &mut BTreeMap<Hash64, Hash64>, prefix: v2::Prefix) -> io::Result<()> {
    if [prefix.block, prefix.root].contains(&Hash64::default()) || *roots.entry(prefix.block).or_insert(prefix.root) != prefix.root {
        return Err(invalid("recovery payment history disagrees on the signed protected state"));
    }
    Ok(())
}

impl<'a> Settlements<'a> {
    // Collect every generation before inspecting the first receipt. This
    // keeps the check independent of which archive contained it first.
    pub(super) fn bind(&mut self, reviewed: ReviewedPoints<'a>, prior_root: Hash64) -> io::Result<()> {
        if !self.funding.is_empty() || !self.receipts.is_empty() || !self.reaccepted.is_empty() || !self.reaccepted_v1.is_empty() {
            return Err(invalid("reviewed payment snapshots changed during settlement checks"));
        }
        let predecessor = reviewed.snapshots[0].block;
        pin_root(&mut self.roots, v2::Prefix { block: predecessor, root: prior_root })?;
        pin_root(&mut self.roots, reviewed.roots.anchor)?;
        pin_root(&mut self.roots, reviewed.roots.export)?;
        for point in reviewed.snapshots {
            if *self.snapshots.entry(point.block).or_insert(point) != point {
                return Err(invalid("recovery approvals disagree on the external obligations of one block"));
            }
        }
        self.prior_roots.insert(predecessor, prior_root);
        Ok(())
    }

    // One accepting block can settle several requests with different
    // protected openings. A signed prefix may precede or follow the last
    // reviewed unpaid cut, but must lie strictly between lock and payout.
    fn record(&mut self, through: Hash64, request: Hash64, locked: &v2::LockRow, receipt: v2::Payment) -> io::Result<()> {
        self.observe(request, locked, receipt)?;
        self.later.insert((through, receipt.block));
        self.signed.insert((locked.block, receipt.prefix.block));
        self.signed.insert((receipt.prefix.block, receipt.block));
        Ok(())
    }

    // Different approved cuts often contain the same request. Count the
    // exact selected receipt once, but keep every unpaid-cut constraint
    // in record(). The same receipt must still spend the same escrow.
    // Distinct payments may share a parent but never either input.
    fn observe(&mut self, request: Hash64, locked: &v2::LockRow, receipt: v2::Payment) -> io::Result<()> {
        for block in [receipt.prefix.block, receipt.block] {
            if let Some(point) = self.snapshots.get(&block) {
                point.check(request, locked, receipt)?;
            }
        }
        if let Some(original) = self.receipts.get(&request) {
            return if *original == (receipt, locked.daa) && self.spent.matches(locked.intent_tx, receipt.tx) {
                Ok(())
            } else {
                Err(invalid("recovery request has two payment receipts"))
            };
        }
        self.spent.consume(locked.intent_tx, &receipt)?;
        pin_root(&mut self.roots, receipt.prefix)?;
        self.receipts.insert(request, (receipt, locked.daa));
        Ok(())
    }

    fn observe_funding(&mut self, id: Hash64, row: &v2::LockRow) -> io::Result<()> {
        let funding = SelectedFunding::from(row);
        if *self.funding.entry(id).or_insert(funding) != funding {
            return Err(invalid("different funding for a single selected payout request"));
        }
        Ok(())
    }

    fn check_paid(&mut self, rows: &[v2::LockRow], mut read: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>) -> io::Result<()> {
        for row in rows {
            let Some(receipt) = row.paid else { continue };
            let id = row.request.id()?;
            if read(id)?.as_ref() != Some(row) {
                return Err(super::super::unavailable("selected history lost or replaced a previously approved payout"));
            }
            self.observe_funding(id, row)?;
            self.observe(id, row, receipt)?;
        }
        Ok(())
    }

    // Only a complete review may carry authenticated predecessor roots
    // forward to publication. Do not retain roots learned from receipts.
    pub(super) fn confirm(
        self,
        tip: Hash64,
        mut accepted: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<BTreeMap<Hash64, Hash64>> {
        // Individual primary reads do not check funding across requests.
        // Include still-unpaid locks and reacceptances alongside receipts.
        ReviewedFunding::check(self.funding.values().map(|row| &row.inputs)).map_err(|e| match e.kind() {
            io::ErrorKind::InvalidData => invalid("selected recovery requests reuse funding or spend incompatible change"),
            _ => e,
        })?;
        drop(self.funding);
        for (through, event) in self.later {
            if [through, event, tip].contains(&Hash64::default())
                || through == tip
                || through == event
                || !accepted(through, event)?
                || (event != tip && !accepted(event, tip)?)
            {
                return Err(invalid("later reservation or payment does not follow the selected recovery prefix"));
            }
        }
        for (from, to) in self.signed {
            if from == Hash64::default() || from == to || !accepted(from, to)? {
                return Err(invalid("recovered payout no longer follows its original lock and signed prefix"));
            }
        }
        Ok(self.prior_roots)
    }
}

// Only validated cold-open observations can be passed to a writer.
// These are additional checks on the same selected history, not a new
// approval or a reason to require a detached acceptance block.
#[derive(Default, Debug, PartialEq, Eq)]
pub(in crate::model::stores::gc2_bootstrap::trust) struct VerifiedPayments {
    prior_roots: BTreeMap<Hash64, Hash64>,
    // Only independently reviewed endpoints and native points actually
    // opened at restart. Receipt-only prefixes are not authenticated here.
    opened: BTreeMap<Hash64, (Hash64, u64)>,
    later: BTreeMap<Hash64, (v2::Payment, u64)>,
    reaccepted: BTreeMap<Hash64, v2::LockRow>,
    pending: BTreeSet<Hash64>,
    legacy_suffix: BTreeSet<Hash64>,
    reaccepted_v1: BTreeMap<Hash64, v1::LockRow>,
}

impl Settlements<'_> {
    pub(super) fn reopened(
        mut self,
        tip: Hash64,
        mut opened: BTreeMap<Hash64, (Hash64, u64)>,
        accepted: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<VerifiedPayments> {
        // Every independently approved receipt remains mandatory, even
        // across a reorg, and is already covered by check_paid().
        // Carry only later settlements of previously pending requests.
        let mut later = std::mem::take(&mut self.receipts);
        // Keep one lookup key per reviewed pending request, including
        // those on a displaced export that may be selected again. A paid
        // row at any approved point is already mandatory on every cut.
        let mut pending = BTreeSet::new();
        for snapshot in self.snapshots.values() {
            // bind() pinned these inner roots before inspecting any receipt.
            // Do not carry the rest of self.roots into the live owner.
            let root = *self.roots.get(&snapshot.block).ok_or_else(|| invalid("missing reviewed payment endpoint root"))?;
            let expected = (root, snapshot.daa);
            if *opened.entry(snapshot.block).or_insert(expected) != expected {
                return Err(invalid("reopened payment history differs from the reviewed endpoint"));
            }
            for row in snapshot.rows.iter().filter(|row| row.paid.is_none()) {
                pending.insert(row.request.id()?);
            }
        }
        for snapshot in self.snapshots.values() {
            if later.is_empty() && pending.is_empty() {
                break;
            }
            for row in snapshot.rows.iter().filter(|row| row.paid.is_some()) {
                let id = row.request.id()?;
                later.remove(&id);
                pending.remove(&id);
            }
        }
        // A replacement reservation may have no receipt yet. Keep the
        // exact unpaid row opened at its acceptance, even after settlement.
        let mut reaccepted = std::mem::take(&mut self.reaccepted);
        reaccepted.retain(|id, _| pending.contains(id));
        let legacy_suffix = std::mem::take(&mut self.legacy_suffix);
        let reaccepted_v1 = std::mem::take(&mut self.reaccepted_v1);
        let prior_roots = self.confirm(tip, accepted)?;
        Ok(VerifiedPayments { prior_roots, opened, later, reaccepted, pending, legacy_suffix, reaccepted_v1 })
    }
}

impl VerifiedPayments {
    #[cfg(test)]
    pub(in crate::model::stores::gc2_bootstrap::trust) fn fixture(roots: BTreeMap<Hash64, Hash64>) -> Self {
        Self { prior_roots: roots, ..Self::default() }
    }

    pub(in crate::model::stores::gc2_bootstrap::trust) fn prior_root(&self, block: Hash64) -> io::Result<Hash64> {
        self.prior_roots.get(&block).copied().ok_or_else(|| super::super::unavailable("missing selected predecessor payout root"))
    }

    // Re-selecting a detached point cannot change its inner state. The
    // committed wrapper and a matching individual receipt are insufficient.
    // Unrelated tips do not require a second state root computation.
    pub(super) fn check_opened(&self, block: Hash64, daa: u64, inner: impl FnOnce() -> Hash64) -> io::Result<()> {
        if let Some(&(root, clock)) = self.opened.get(&block)
            && (daa != clock || inner() != root)
        {
            return Err(invalid("writer differs from the reopened payment state or clock"));
        }
        Ok(())
    }

    pub(super) fn check(
        &self,
        current: &Settlements<'_>,
        tip: Hash64,
        mut accepted: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<()> {
        // One accepting block may include many of these requests. Only
        // query changed records and visit a detached block once per cut.
        let mut detached = BTreeSet::new();
        // A V1 request has no settlement record. Its accepting state is
        // still binding on a live prefix read, even without a transition
        // from which to reopen the previous publication.
        current.check_legacy_scope(&self.legacy_suffix)?;
        for (id, lock) in &self.reaccepted_v1 {
            if current.reaccepted_v1.get(id) != Some(lock)
                && detached.insert(lock.block)
                && (lock.block == tip || accepted(lock.block, tip)?)
            {
                return Err(super::super::unavailable("selected writer lost or changed a V1 reservation verified at restart"));
            }
        }
        for (id, reservation) in &self.reaccepted {
            // The payment may be undone independently of its reservation.
            // Compare the unpaid projection, including the intent and fees.
            if current.reaccepted.get(id) != Some(reservation)
                && detached.insert(reservation.block)
                && (reservation.block == tip || accepted(reservation.block, tip)?)
            {
                return Err(super::super::unavailable(
                    "selected writer lost or changed a replacement reservation verified at restart",
                ));
            }
        }
        for (id, original) in &self.later {
            let (receipt, _) = original;
            if current.receipts.get(id) != Some(original)
                && detached.insert(receipt.block)
                && (receipt.block == tip || accepted(receipt.block, tip)?)
            {
                return Err(super::super::unavailable("selected writer lost or changed a payout verified at restart"));
            }
        }
        // Live prefix reads may have no previous writer transition to
        // replay. A replacement can still name a block opened at restart.
        for (block, daa) in current
            .reaccepted_v1
            .values()
            .map(|row| (row.block, row.daa))
            .chain(current.reaccepted.values().map(|row| (row.block, row.daa)))
        {
            if self.opened.get(&block).is_some_and(|&(_, clock)| daa != clock) {
                return Err(invalid("replacement reservation moved the clock of a reopened payment block"));
            }
        }
        for (receipt, locked) in current.receipts.values() {
            if let Some(&(_, daa)) = self.opened.get(&receipt.block)
                && receipt.daa != daa
            {
                return Err(invalid("selected payout moved the clock of an already opened payment block"));
            }
            if let Some(&(root, daa)) = self.opened.get(&receipt.prefix.block)
                && (receipt.prefix.root != root || *locked >= daa || daa > receipt.daa)
            {
                return Err(invalid("selected payout conflicts with the reopened intermediate history"));
            }
        }
        Ok(())
    }
}

// A detached tail cannot introduce reservations. The direct prefix we
// replayed is still selected: keep its locks as well as every paid row.
// These checks cannot authorize a resend.
pub(super) enum Inherited<'a> {
    Selected(External<'a>, Hash64),
    Displaced { rows: External<'a>, selected: BTreeSet<Hash64>, through: Hash64 },
}

impl Inherited<'_> {
    pub(super) fn inherited(&self, state: &PalwChainStateV2, later: &mut Settlements) -> io::Result<()> {
        self.inspect(|id| state.external_lock(id), |id| state.external_payout_lock(id), later)
    }

    fn inspect(
        &self,
        lock: impl FnMut(Hash64) -> io::Result<Option<v1::LockRow>>,
        mut payout: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
        later: &mut Settlements,
    ) -> io::Result<()> {
        let (rows, through, selected) = match self {
            Self::Selected(rows, through) => (*rows, *through, None),
            Self::Displaced { rows, selected, through } => (*rows, *through, Some(selected)),
        };
        later.check_paid(rows.payouts, &mut payout)?;
        later.check_locks(rows, through, |block| selected.is_none_or(|blocks| blocks.contains(&block)), lock, payout)
    }
}

#[cfg(test)]
fn check_selected_locks(
    rows: External<'_>,
    selected: &BTreeSet<Hash64>,
    lock: impl FnMut(Hash64) -> io::Result<Option<v1::LockRow>>,
    payout: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
) -> io::Result<()> {
    Inherited::Displaced { rows, selected: selected.clone(), through: Hash64::from_u64_word(35) }.inspect(
        lock,
        payout,
        &mut Settlements::default(),
    )
}

impl Settlements<'_> {
    // Only cold review derives this set from the independent originals.
    // The published owner keeps it across selections. A live collection
    // starts empty and must never treat that as permission to skip V1.
    fn check_legacy_scope(&self, suffix: &BTreeSet<Hash64>) -> io::Result<()> {
        if self.reaccepted_v1.keys().any(|id| !suffix.contains(id)) {
            return Err(invalid("replacement V1 obligation outside reviewed history"));
        }
        Ok(())
    }

    fn check_locks(
        &mut self,
        rows: External<'_>,
        through: Hash64,
        selected: impl Fn(Hash64) -> bool,
        mut lock: impl FnMut(Hash64) -> io::Result<Option<v1::LockRow>>,
        mut payout: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
    ) -> io::Result<()> {
        for prior in rows.locks {
            if selected(prior.block) {
                if lock(prior.request.id()?)?.as_ref() != Some(prior) {
                    return Err(invalid("selected recovery prefix lost a V1 lock"));
                }
            } else {
                // Read this request on the selected branch only. A second
                // reorg may have displaced even an unchanged replacement.
                let id = prior.request.id()?;
                let Some(current) = lock(id)? else { continue };
                if current.request != prior.request
                    || current.block == prior.block
                    || *self.reaccepted_v1.entry(id).or_insert(current) != current
                {
                    return Err(invalid("invalid replacement V1 obligation on the selected branch"));
                }
                if let Some(point) = self.snapshots.get(&current.block) {
                    protected::check_lock_at(&current, point.block, point.daa, Some(*point.lock(id)?))?;
                }
                self.later.insert((through, current.block));
            }
        }
        for prior in rows.payouts.iter().filter(|row| row.paid.is_none()) {
            let id = prior.request.id()?;
            let current = payout(id)?;
            if selected(prior.block) {
                let row = current
                    .filter(|row| preserved(prior, row))
                    .ok_or_else(|| invalid("selected recovery prefix lost or changed a pending payout"))?;
                self.observe_funding(id, &row)?;
                if let Some(receipt) = row.paid {
                    self.record(through, id, prior, receipt)?;
                }
                continue;
            }
            // Only look up the same request in the selected state. Absence
            // is valid. If reaccepted, the new lock must follow the shared
            // history and may have a different fee and intent transaction.
            let Some(row) = current else { continue };
            if row.request != prior.request || row.block == prior.block {
                return Err(invalid("replacement payout still refers to a detached lock or another request"));
            }
            self.observe_funding(id, &row)?;
            self.later.insert((through, row.block));
            let pending = v2::LockRow { paid: None, ..row };
            if let Some(point) = self.snapshots.get(&row.block) {
                protected::check_reservation(point.block, point.daa, point.payout(id)?, &pending)?;
            }
            if *self.reaccepted.entry(id).or_insert(pending) != pending {
                return Err(invalid("conflicting reaccepted payout reservations on one selection"));
            }
            if let Some(receipt) = row.paid {
                self.record(through, id, &pending, receipt)?;
            }
        }
        Ok(())
    }
}

fn preserved(old: &v2::LockRow, next: &v2::LockRow) -> bool {
    (old.paid.is_none() || old.paid == next.paid) && *old == v2::LockRow { paid: old.paid, ..*next }
}

#[cfg(test)]
fn fixture_source(transaction: Hash64, index: u32) -> Hash64 {
    v2::Request::source_id(&kaspa_consensus_core::tx::TransactionOutpoint::new(transaction, index))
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
        source: fixture_source(h(8), 0),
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
fn legacy_fixture(lock: v2::LockRow) -> v1::LockRow {
    let h = Hash64::from_u64_word;
    v1::LockRow {
        request: v1::Request {
            network: h(1),
            genesis: h(2),
            owner: h(3),
            asset: h(4),
            amount: 100,
            destination: h(5),
            nonce: 1,
            source: h(6),
            policy: h(7),
        },
        source_tx: h(8),
        intent_tx: h(9),
        block: lock.block,
        daa: lock.daa,
    }
}

#[cfg(test)]
#[test]
fn displaced_export_keeps_pending_locks_only_on_the_replayed_prefix_and_allows_later_payment() {
    let (lock, receipt) = payout_fixture();
    let legacy = legacy_fixture(lock);
    let rows = External { locks: &[legacy], payouts: &[lock] };
    check_selected_locks(
        rows,
        &BTreeSet::new(),
        |id| {
            assert_eq!(id, legacy.request.id()?);
            Ok(None)
        },
        |id| {
            assert_eq!(id, lock.request.id()?);
            Ok(None)
        },
    )
    .unwrap();
    let h = Hash64::from_u64_word;
    let edges = [
        Edge { parent: h(10), block: lock.block, coinbase: h(40), drain: &[] },
        Edge { parent: lock.block, block: h(12), coinbase: h(41), drain: &[] },
        Edge { parent: h(12), block: h(13), coinbase: h(42), drain: &[] },
    ];
    let later = [v2::LockRow { block: h(12), ..lock }, v2::LockRow { block: h(13), ..lock }];
    let mixed = External { locks: &[legacy], payouts: &later };
    let end = selected_prefix(&edges, 1, |block| {
        assert_eq!(block, h(12));
        Ok(true)
    })
    .unwrap();
    assert_eq!(mixed.selected_locks(&edges[..end]), BTreeSet::from([lock.block, h(12)]));
    assert!(selected_prefix(&edges, 1, |_| Err(io::ErrorKind::WouldBlock.into())).is_err());
    assert_eq!(rows.selected_locks(&edges[..end]), BTreeSet::from([lock.block]));
    assert!(selected_prefix(&edges, edges.len(), |_| panic!()).is_err());
    let selected = BTreeSet::from([lock.block]);
    let check = |v1, v2| check_selected_locks(rows, &selected, |_| Ok(v1), |_| Ok(v2));
    assert!(check(None, Some(lock)).is_err());
    assert!(check(Some(legacy), None).is_err());
    assert!(check(Some(legacy), Some(v2::LockRow { fee: lock.fee + 1, ..lock })).is_err());
    check(Some(legacy), Some(lock)).unwrap();
    check(Some(legacy), Some(v2::LockRow { paid: Some(receipt), ..lock })).unwrap();
}

#[cfg(test)]
#[test]
fn reopening_never_applies_a_later_receipt_to_the_same_unpaid_publication() {
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    let row = v2::LockRow { paid: Some(receipt), ..lock };
    let rows = External { locks: &[], payouts: &[lock] };
    let inspect = |previous: &Inherited<'_>| {
        let mut later = Settlements::default();
        previous
            .inspect(
                |_| panic!(),
                |id| {
                    assert_eq!(id, lock.request.id()?);
                    Ok(Some(row))
                },
                &mut later,
            )
            .unwrap();
        later
    };
    for previous in
        [Inherited::Selected(rows, h(40)), Inherited::Displaced { rows, selected: BTreeSet::from([lock.block]), through: h(40) }]
    {
        assert!(inspect(&previous).confirm(h(40), |_, _| panic!("same unpaid cut")).is_err());
        let selected = |a, b| {
            Ok([(h(40), receipt.block), (lock.block, receipt.prefix.block), (receipt.prefix.block, receipt.block)].contains(&(a, b)))
        };
        inspect(&previous).confirm(receipt.block, selected).unwrap();
        assert!(inspect(&previous).confirm(h(41), selected).is_err());
    }
}

#[cfg(test)]
#[test]
fn recovery_requires_each_new_external_lock_in_its_own_interval_even_if_unpaid() {
    let h = Hash64::from_u64_word;
    let path = BTreeMap::from([(h(10), 0), (h(11), 1), (h(12), 2)]);
    let (lock, _) = payout_fixture();
    let empty = External { locks: &[], payouts: &[] };
    let legacy = legacy_fixture(lock);
    for block in [h(10), h(11), h(12), h(99)] {
        let locks = [v1::LockRow { block, ..legacy }];
        let payouts = [v2::LockRow { block, ..lock }];
        for added in [External { locks: &locks, ..empty }, External { payouts: &payouts, ..empty }] {
            assert_eq!(empty.paid_suffix(added, &path, 0, 1).is_ok(), block == h(11));
            assert_eq!(empty.paid_suffix(added, &path, 1, 2).is_ok(), block == h(12));
            assert_eq!(added.paid_suffix(added, &path, 0, 2).is_ok(), block == h(10) || block == h(99));
            assert!(empty.paid_suffix(added, &path, 1, 1).is_err());
        }
    }
}

#[cfg(test)]
#[test]
fn a_later_payment_needs_its_protected_prefix_between_lock_and_payout_across_the_anchor() {
    let h = Hash64::from_u64_word;
    let path = BTreeMap::from([(h(10), 0), (h(11), 1), (h(12), 2), (h(13), 3), (h(14), 4)]);
    let (lock, receipt) = payout_fixture();
    let pending = [lock];
    let before = External { locks: &[], payouts: &pending };
    let check = |block: Hash64, prefix: Hash64, daa: u64| {
        let payment = v2::Payment { block, daa, prefix: v2::Prefix { block: prefix, ..receipt.prefix }, ..receipt };
        let rows = [v2::LockRow { paid: Some(payment), ..lock }];
        let after = External { locks: &[], payouts: &rows };
        before.continues_in(after)?;
        before.paid_suffix(after, &path, 2, 4)
    };
    assert_eq!(check(h(13), h(12), receipt.daa).unwrap(), 3);
    assert_eq!(check(h(14), h(13), receipt.daa).unwrap(), 4);
    for prefix in [h(99), h(10), h(11), h(13), h(14)] {
        assert!(check(h(13), prefix, receipt.daa).is_err());
    }
    assert!(check(h(12), h(11), receipt.daa).is_err());
    assert!(check(h(13), h(12), lock.daa).is_err());
}

#[cfg(test)]
#[test]
fn same_export_payment_recomputation_receives_original_heads_order_and_signing_roots() {
    use super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let guard = local(dir.path());
    let old = guard.manifest;
    let h = Hash64::from_u64_word;
    let target = ManifestV1 { block: h(3), generation: old.generation + 1, previous: old.digest().unwrap(), ..old };
    let approved = Approved {
        corrected: Release { digest: target.digest().unwrap(), ..guard.release },
        anchor: target.block,
        paid_reference: h(21),
        paid: h(22),
        ..super::tests::approval_fixture(guard.release)
    };
    let tip = ReviewTip {
        block: h(6),
        timestamp: 1,
        daa: 17,
        blue: 8,
        utxo: h(7),
        evm: h(8),
        inner: h(9),
        palw: h(10),
        liabilities: h(11),
        materials: Gc2ReviewedMaterialsV3 { root: h(12), source_references: 4, required_source_pairs: 2 },
        predecessor: old.block,
        schedule: String::new(),
        certified_index: target.roots.authorization_index,
        effective_order: h(13),
        secure_head: h(5),
        confirmed_head: h(4),
    };
    let edges = [
        Edge { parent: old.block, block: target.block, coinbase: h(31), drain: &[] },
        Edge { parent: target.block, block: h(4), coinbase: h(32), drain: &[] },
        Edge { parent: h(4), block: h(5), coinbase: h(33), drain: &[] },
        Edge { parent: h(5), block: h(6), coinbase: h(34), drain: &[] },
    ];
    let empty = External { locks: &[], payouts: &[] };
    let opening = Opening {
        key: Binding::of(&approved),
        payments: &edges,
        verifier: Some(|_, _, cut, _, _, _, _| {
            let h = Hash64::from_u64_word;
            if (cut.confirmed, cut.secure, cut.block, cut.daa, cut.effective_order) != (h(4), h(5), h(6), 17, h(13))
                || (cut.anchor.block, cut.anchor.root, cut.inner) != (h(3), h(21), h(9))
            {
                return Err(invalid("another reviewed payment cut"));
            }
            Ok(h(22))
        }),
        prior_external: empty,
        corrected_external: empty,
        exported_external: Some((tip.block, empty)),
    };
    let original = PaymentCut::from_approved(&approved, &tip);
    opening.recompute(old, h(16), target, original).unwrap();
    // Each alternative remains a well-ordered path with the very same
    // payments. The release function must be able to tell them apart.
    for changed in [
        PaymentCut { confirmed: target.block, ..original },
        PaymentCut { secure: tip.block, ..original },
        PaymentCut { effective_order: h(14), ..original },
        PaymentCut { daa: 18, ..original },
        PaymentCut { anchor: v2::Prefix { root: h(15), ..original.anchor }, ..original },
        PaymentCut { inner: tip.palw, ..original },
    ] {
        opening.inventory(old, target, changed).unwrap();
        assert!(opening.recompute(old, h(16), target, changed).is_err());
    }
}

#[cfg(test)]
#[test]
fn archived_payment_heads_must_fit_the_original_edges_even_after_the_export_is_detached() {
    use super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let owner = local(dir.path());
    let old = owner.manifest;
    let h = Hash64::from_u64_word;
    let target = ManifestV1 { block: h(3), generation: old.generation + 1, previous: old.digest().unwrap(), ..old };
    let edges = [
        Edge { parent: old.block, block: target.block, coinbase: h(21), drain: &[] },
        Edge { parent: target.block, block: h(4), coinbase: h(22), drain: &[] },
        Edge { parent: h(4), block: h(5), coinbase: h(23), drain: &[] },
        Edge { parent: h(5), block: h(6), coinbase: h(24), drain: &[] },
    ];
    let empty = External { locks: &[], payouts: &[] };
    let opening = Opening {
        key: Binding {
            old: old.digest().unwrap(),
            corrected: target.digest().unwrap(),
            record_sha256: "original",
            generation_sha256: "retired",
            commitment: h(30),
        },
        payments: &edges,
        verifier: Some(|_, _, _, _, _, _, _| panic!("a misplaced head cannot enter the verifier")),
        prior_external: empty,
        corrected_external: empty,
        exported_external: Some((h(6), empty)),
    };
    let original = PaymentCut { confirmed: h(4), secure: h(5), ..PaymentCut::at(target.block, h(6)) };
    for wrong in [
        PaymentCut { confirmed: old.block, ..original },
        PaymentCut { confirmed: h(5), secure: h(4), ..original },
        PaymentCut { confirmed: h(31), ..original },
        PaymentCut { secure: h(32), ..original },
        PaymentCut { secure: Hash64::default(), ..original },
    ] {
        assert!(opening.preflight(&owner, target, wrong).is_err());
        assert!(opening.recompute(old, h(16), target, wrong).is_err());
        assert!(opening.read_displaced_prefix(old, target, wrong, |_| panic!(), |_| panic!()).is_err());
    }
    // A correct archival order need not still be selected above the
    // protected anchor. Never read the detached suffix as native history.
    for cut in [original, PaymentCut { confirmed: target.block, secure: target.block, ..original }] {
        opening.preflight(&owner, target, cut).unwrap();
        let retained = opening
            .read_displaced_prefix(
                old,
                target,
                cut,
                |edge| {
                    assert_eq!(edge.block, target.block);
                    Ok(())
                },
                |_| Ok(false),
            )
            .unwrap();
        assert!(matches!(retained, Inherited::Displaced { through, .. } if through == target.block));
    }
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
    // The reservation and its signature predate this first retained pin.
    let lock = v2::LockRow { daa: old.daa - 1, ..lock };
    let paid = v2::LockRow { paid: Some(receipt), ..lock };
    let other = v2::LockRow {
        request: v2::Request { nonce: 2, source: fixture_source(h(44), 0), ..lock.request },
        source_tx: h(44),
        fee_tx: h(45),
        intent_tx: h(46),
        daa: target.daa,
        block: h(21),
        paid: Some(v2::Payment {
            tx: h(30),
            fee_tx: h(47),
            block: h(23),
            prefix: v2::Prefix { block: receipt.block, ..receipt.prefix },
            ..receipt
        }),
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
    assert_eq!(opening.recompute(old, h(16), target, PaymentCut::at(target.block, h(24))).unwrap(), 4);
    let mut invalid_rows = rows;
    let moved = invalid_rows.iter_mut().find(|row| row.request == other.request).unwrap();
    moved.paid.as_mut().unwrap().prefix.block = h(24);
    let wrong = Opening { exported_external: Some((h(24), External { locks: &[], payouts: &invalid_rows })), ..opening };
    assert!(
        wrong
            .read_displaced_prefix(
                old,
                target,
                PaymentCut::at(target.block, h(24)),
                |_| panic!("unverified payment reached native replay"),
                |_| panic!()
            )
            .is_err()
    );
    let mut visited = Vec::new();
    let retained = opening
        .read_displaced_prefix(
            old,
            target,
            PaymentCut::at(target.block, h(24)),
            |edge| {
                visited.push(edge.block);
                Ok(())
            },
            |_| panic!(),
        )
        .unwrap();
    assert!(retained.inherited(&PalwChainStateV2::genesis(), &mut Settlements::default()).is_err());
    let Inherited::Displaced { selected, .. } = &retained else { panic!("unexpected selected export") };
    assert!(selected.is_empty());
    for missing in [target.block, h(21), receipt.block, h(23)] {
        assert!(
            opening
                .read_displaced_prefix(
                    old,
                    target,
                    PaymentCut::at(target.block, h(24)),
                    |edge| { if edge.block == missing { Err(io::ErrorKind::NotFound.into()) } else { Ok(()) } },
                    |_| panic!()
                )
                .is_err()
        );
    }
    assert_eq!(visited, [target.block, h(21), receipt.block, h(23)]);
    let path = through_export(old.block, target.block, h(24), &edges, |_| Ok(()), || {}).unwrap();
    assert!(original.paid_suffix(installed, &path, 1, 3).is_err());
    assert!(original.paid_suffix(installed, &path, 3, 5).is_err());
    assert_eq!(installed.paid_suffix(installed, &path, 5, 5).unwrap(), 5);
    assert_eq!(original.paid_suffix(original, &path, 1, 5).unwrap(), 1);
    Settlements::default().check_paid(&earlier, |_| panic!("pending requests do not authorize payment")).unwrap();
    Settlements::default().check_paid(&rows, |id| Ok(rows.iter().find(|r| r.request.id().unwrap() == id).copied())).unwrap();
    for changed in [
        None,
        Some(lock),
        Some(v2::LockRow { fee: 5, ..paid }),
        Some(v2::LockRow { paid: Some(v2::Payment { prefix: v2::Prefix { root: h(42), ..receipt.prefix }, ..receipt }), ..paid }),
    ] {
        assert!(
            Settlements::default().check_paid(&rows, |id| Ok(if id == paid.request.id()? { changed } else { Some(other) })).is_err()
        );
    }
    assert!(Settlements::default().check_paid(&rows, |_| Err(io::ErrorKind::NotFound.into())).is_err());
    let unchanged = Opening { exported_external: Some((h(24), original)), ..opening };
    let unspent = unchanged
        .read_displaced_prefix(
            old,
            target,
            PaymentCut::at(target.block, h(24)),
            |edge| {
                assert_eq!(edge.block, target.block);
                Ok(())
            },
            |_| Ok(false),
        )
        .unwrap();
    // Its original lock predates the reviewed edges. Detaching the
    // export does not turn a missing pre-existing reservation into success.
    let Inherited::Displaced { selected, through, .. } = &unspent else { panic!() };
    assert_eq!(selected, &BTreeSet::from([lock.block]));
    assert_eq!(*through, target.block);
    assert!(unspent.inherited(&PalwChainStateV2::genesis(), &mut Settlements::default()).is_err());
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
    assert!(lookup(&[first, later, other_export], first.key, h(8)).is_ok());
    for conflict in [
        Opening { prior_external: old, ..later },
        Opening { prior_external: new, ..other_export },
        Opening { corrected_external: old, ..other_export },
    ] {
        assert!(lookup(&[first, conflict], first.key, h(8)).is_err());
        assert!(lookup(&[first, conflict], conflict.key, h(8)).is_err());
    }
}

#[cfg(test)]
#[test]
fn consecutive_recoveries_reconcile_the_previous_export_from_the_shared_pin_in_both_directions() {
    fn check_pair(first: Opening<'_>, next: Opening<'_>, anchor: Hash64, corrected: Hash64, expected: bool) {
        for rows in [[first, next], [next, first]] {
            assert_eq!(lookup(&rows, first.key, anchor).is_ok(), expected);
            assert_eq!(lookup(&rows, next.key, corrected).is_ok(), expected);
        }
    }

    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    let pending = [lock];
    let paid = [v2::LockRow { paid: Some(receipt), ..lock }];
    let empty = External { locks: &[], payouts: &[] };
    let reserved = External { locks: &[], payouts: &pending };
    let settled = External { locks: &[], payouts: &paid };
    let drain = [(h(50), PalwPayoutV2 { payload: h(51), amount: 10 })];
    let pin = Edge { parent: h(10), block: lock.block, coinbase: h(21), drain: &[] };
    let signed = Edge { parent: pin.block, block: receipt.prefix.block, coinbase: h(22), drain: &[] };
    let payout = Edge { parent: signed.block, block: receipt.block, coinbase: h(23), drain: &[] };
    let child = Edge { parent: payout.block, block: h(17), coinbase: h(24), drain: &drain };
    let fork = Edge { block: h(18), coinbase: h(25), ..child };
    let path = [pin, signed, payout, child];
    let branch = [signed, payout, fork];
    let first = Opening {
        key: Binding { old: h(31), corrected: h(32), record_sha256: "first", generation_sha256: "a", commitment: h(41) },
        verifier: None,
        payments: &path,
        prior_external: empty,
        corrected_external: reserved,
        exported_external: Some((child.block, settled)),
    };
    let next = Opening {
        key: Binding { old: h(32), corrected: h(33), record_sha256: "next", generation_sha256: "b", commitment: h(42) },
        verifier: None,
        payments: &branch,
        prior_external: reserved,
        corrected_external: settled,
        exported_external: None,
    };
    // Reopening the successor cannot use its complete snapshot to
    // replace a missing previous export. Retry against the restored pair.
    let missing = Opening { exported_external: None, ..first };
    for (key, anchor) in [(first.key, pin.block), (next.key, fork.block)] {
        assert_eq!(lookup(&[missing, next], key, anchor).err().unwrap().kind(), io::ErrorKind::WouldBlock);
    }
    check_pair(first, next, pin.block, fork.block, true);
    let early = Opening { payments: &path[..2], exported_external: Some((signed.block, reserved)), ..first };
    check_pair(early, next, pin.block, fork.block, true);
    let displaced = Opening { corrected_external: reserved, exported_external: Some((fork.block, settled)), ..next };
    check_pair(first, displaced, pin.block, signed.block, true);

    let altered = [v2::LockRow { paid: Some(v2::Payment { tx: h(99), ..receipt }), ..lock }];
    let changed = External { locks: &[], payouts: &altered };
    check_pair(first, Opening { corrected_external: changed, ..next }, pin.block, fork.block, false);
    check_pair(first, Opening { exported_external: Some((fork.block, changed)), ..displaced }, pin.block, signed.block, false);
    for bad in [
        [signed, Edge { coinbase: h(27), ..payout }, fork],
        [signed, payout, Edge { drain: &[], ..fork }],
        [signed, payout, Edge { block: pin.parent, ..fork }],
    ] {
        check_pair(first, Opening { payments: &bad, ..next }, pin.block, bad[2].block, false);
    }
    let rejoined = [signed, payout, fork, Edge { parent: fork.block, ..child }];
    check_pair(first, Opening { payments: &rejoined, ..next }, pin.block, child.block, false);
}

#[cfg(test)]
#[test]
fn recovery_exports_require_the_same_original_edges_and_drain_order_before_a_fork() {
    let h = Hash64::from_u64_word;
    let empty = External { locks: &[], payouts: &[] };
    let drain = [(h(21), PalwPayoutV2 { payload: h(31), amount: 10 }), (h(22), PalwPayoutV2 { payload: h(32), amount: 20 })];
    let reversed = [drain[1], drain[0]];
    let edge = Edge { parent: h(10), block: h(11), coinbase: h(101), drain: &drain };
    let left = [edge, Edge { parent: edge.block, block: h(12), coinbase: h(102), drain: &[] }];
    let right = [edge, Edge { parent: edge.block, block: h(14), coinbase: h(104), drain: &[] }];
    let first = Opening {
        key: Binding { old: h(1), corrected: h(2), record_sha256: "first", generation_sha256: "a", commitment: h(3) },
        verifier: None,
        payments: &left,
        prior_external: empty,
        corrected_external: empty,
        exported_external: Some((h(12), empty)),
    };
    let second = Opening {
        key: Binding { record_sha256: "second", generation_sha256: "b", commitment: h(4), ..first.key },
        payments: &right,
        exported_external: Some((h(14), empty)),
        ..first
    };
    assert!(lookup(&[first, second], first.key, edge.block).is_ok());
    assert!(lookup(&[second, first], second.key, edge.block).is_ok());
    for changed in [
        Edge { parent: h(19), ..edge },
        Edge { coinbase: h(105), ..edge },
        Edge { drain: &reversed, ..edge },
        Edge { drain: &[], ..edge },
    ] {
        let rows = [changed, right[1]];
        let conflict = Opening { payments: &rows, ..second };
        assert!(lookup(&[first, conflict], first.key, edge.block).is_err());
        assert!(lookup(&[conflict, first], conflict.key, edge.block).is_err());
    }
    let rejoined = [edge, right[1], Edge { parent: right[1].block, ..left[1] }];
    let conflict = Opening { payments: &rejoined, exported_external: first.exported_external, ..second };
    assert!(lookup(&[first, conflict], first.key, edge.block).is_err());
}

#[cfg(test)]
#[test]
fn recovery_exports_compare_shared_locks_before_later_settlement_and_keep_shared_receipts() {
    let h = Hash64::from_u64_word;
    let (lock, receipt) = payout_fixture();
    let legacy = [legacy_fixture(lock)];
    let pending = [lock];
    let paid = [v2::LockRow { paid: Some(receipt), ..lock }];
    let empty = External { locks: &[], payouts: &[] };
    let early = External { locks: &legacy, payouts: &pending };
    let settled = External { locks: &legacy, payouts: &paid };
    let path = [
        Edge { parent: h(10), block: lock.block, coinbase: h(31), drain: &[] },
        Edge { parent: lock.block, block: receipt.prefix.block, coinbase: h(32), drain: &[] },
        Edge { parent: receipt.prefix.block, block: receipt.block, coinbase: h(33), drain: &[] },
        Edge { parent: receipt.block, block: h(17), coinbase: h(34), drain: &[] },
    ];
    let first = Opening {
        key: Binding { old: h(1), corrected: h(2), record_sha256: "first", generation_sha256: "a", commitment: h(4) },
        verifier: None,
        payments: &path[..1],
        prior_external: empty,
        corrected_external: empty,
        exported_external: Some((lock.block, early)),
    };
    let second = Opening {
        key: Binding { record_sha256: "second", generation_sha256: "b", commitment: h(5), ..first.key },
        payments: &path[..3],
        exported_external: Some((receipt.block, settled)),
        ..first
    };
    let third = Opening {
        key: Binding { record_sha256: "third", generation_sha256: "c", commitment: h(6), ..first.key },
        payments: &path,
        exported_external: Some((h(17), settled)),
        ..first
    };
    for key in [first.key, second.key, third.key] {
        assert!(lookup(&[first, second, third], key, h(10)).is_ok());
    }
    let changed = [v2::LockRow { fee: lock.fee + 1, ..paid[0] }];
    for conflicting in [empty, External { locks: &[], ..settled }, External { payouts: &changed, ..settled }] {
        let bad = Opening { exported_external: Some((receipt.block, conflicting)), ..second };
        assert!(lookup(&[bad, first], first.key, h(10)).is_err());
    }
    let altered = [v2::LockRow { paid: Some(v2::Payment { tx: h(25), ..receipt }), ..lock }];
    for conflicting in [early, External { payouts: &altered, ..settled }] {
        let bad = Opening { exported_external: Some((h(17), conflicting)), ..third };
        assert!(lookup(&[second, bad], bad.key, h(10)).is_err());
    }
}

#[cfg(test)]
#[test]
fn later_settlement_cannot_reinterpret_a_prefix_retained_by_an_approved_receipt() {
    let h = Hash64::from_u64_word;
    let (one, receipt) = payout_fixture();
    let paid = v2::LockRow { paid: Some(receipt), ..one };
    let two = v2::LockRow {
        request: v2::Request { nonce: 2, source: h(44), ..one.request },
        intent_tx: h(31),
        source_tx: h(32),
        fee_tx: h(33),
        ..one
    };
    let approved_rows = [paid];
    let pending_rows = [two];
    let prior = Inherited::Selected(External { locks: &[], payouts: &approved_rows }, h(40));
    let pending = Inherited::Selected(External { locks: &[], payouts: &pending_rows }, h(40));
    for first in [true, false] {
        for root in [receipt.prefix.root, h(99), Hash64::default()] {
            let later =
                v2::Payment { tx: h(41), fee_tx: h(42), block: h(43), prefix: v2::Prefix { root, ..receipt.prefix }, ..receipt };
            let mut observed = Settlements::default();
            let mut inspect = |snapshot: &Inherited<'_>| {
                snapshot.inspect(
                    |_| panic!(),
                    |id| {
                        if id == paid.request.id()? {
                            Ok(Some(paid))
                        } else {
                            assert_eq!(id, two.request.id()?);
                            Ok(Some(v2::LockRow { paid: Some(later), ..two }))
                        }
                    },
                    &mut observed,
                )
            };
            let snapshots = if first { [&prior, &pending] } else { [&pending, &prior] };
            assert_eq!(snapshots.into_iter().try_for_each(&mut inspect).is_ok(), root == receipt.prefix.root);
        }
    }
}
