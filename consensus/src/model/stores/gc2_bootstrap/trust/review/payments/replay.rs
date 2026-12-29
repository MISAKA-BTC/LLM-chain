//! A selected payment review consumes rows from the native state walk and
//! only drain edges for which the node re-executed the exact original delta.
//! Keep these observations private until the final publication fence.
use super::*;

pub(super) struct Observed {
    locks: Vec<v1::LockRow>,
    payouts: Vec<v2::LockRow>,
}

impl Observed {
    pub(super) fn rows(&self) -> External<'_> {
        External { locks: &self.locks, payouts: &self.payouts }
    }
}

fn reserved<T>(count: usize) -> io::Result<Vec<T>> {
    let mut rows = Vec::new();
    rows.try_reserve_exact(count).map_err(|e| io::Error::new(io::ErrorKind::OutOfMemory, e))?;
    Ok(rows)
}

impl External<'_> {
    pub(super) fn observe(
        self,
        locks: impl FnOnce(&mut dyn FnMut(&v1::LockRow) -> io::Result<()>) -> io::Result<()>,
        payouts: impl FnOnce(&mut dyn FnMut(&v2::LockRow) -> io::Result<()>) -> io::Result<()>,
    ) -> io::Result<Observed> {
        let mut rows = Observed { locks: reserved(self.locks.len())?, payouts: reserved(self.payouts.len())? };
        locks(&mut |row| {
            if self.locks.get(rows.locks.len()) != Some(row) {
                return Err(invalid("external V1 lock differs from independent recovery history"));
            }
            rows.locks.push(*row);
            Ok(())
        })?;
        payouts(&mut |row| {
            if self.payouts.get(rows.payouts.len()) != Some(row) {
                return Err(invalid("external payout differs from independent recovery history"));
            }
            rows.payouts.push(*row);
            Ok(())
        })?;
        if rows.rows() != self {
            return Err(invalid("external obligations or payments missing from selected recovery state"));
        }
        Ok(rows)
    }

    pub(super) fn exact(self, state: &PalwChainStateV2) -> io::Result<Observed> {
        self.observe(
            |visit| state.visit_external_locks_v1(|_, row| visit(row)),
            |visit| state.visit_external_payouts_v2(|_, row| visit(row)),
        )
    }
}

pub(in super::super) struct Replay<'a> {
    cut: Publication,
    opening: Opening<'a>,
    old: ManifestV1,
    corrected: ManifestV1,
    export: Hash64,
    edges: Vec<Edge<'a>>,
    prior: Observed,
    target: Observed,
    installed: Observed,
    pub(in super::super) authenticated: u64,
}

impl Replay<'_> {
    pub(in super::super) fn verify(self, current: Publication) -> io::Result<()> {
        confirm_publication(self.cut, current)?;
        let observed = Opening {
            key: self.opening.key,
            verifier: self.opening.verifier,
            payments: &self.edges,
            prior_external: self.prior.rows(),
            corrected_external: self.target.rows(),
            exported_external: (self.corrected.block != self.export).then(|| (self.export, self.installed.rows())),
        };
        if observed.payments != self.opening.payments
            || observed.prior_external != self.opening.prior_external
            || observed.corrected_external != self.opening.corrected_external
            || observed.exported_external != self.opening.exported_external
            || self.installed.rows()
                != observed.corrected_external.installed(self.corrected.block, self.export, observed.exported_external)?
        {
            return Err(invalid("native payment openings changed before verification"));
        }
        observed.recompute(self.old, self.corrected, self.export)
    }

    pub(in super::super) fn inherited(&self, state: &PalwChainStateV2) -> io::Result<()> {
        self.installed.rows().inherited(state)
    }
}

impl<'a> Opening<'a> {
    fn read_anchors(
        self,
        guard: &Guard,
        target: ManifestV1,
        approved: &Approved<'_>,
        cut: Publication,
        params: &Params,
        native: &dyn ConsensusApi,
    ) -> io::Result<(Observed, Observed, u64)> {
        if self.key != Binding::of(approved) || target.digest()? != self.key.corrected || guard.manifest.digest()? != self.key.old {
            return Err(invalid("payment inspection belongs to another approval"));
        }

        guard.reviewing(Progress::Obligations);
        let (old_ms, prior) =
            Point::anchor(guard.manifest, None).inspect(guard, native, params, cut.tip, |s| self.prior_external.exact(s))?;
        let (authenticated, corrected) =
            Point::anchor(target, Some(approved.paid_reference)).inspect(guard, native, params, cut.tip, |s| {
                self.prior_external.inherited(s)?;
                self.corrected_external.exact(s)
            })?;
        if old_ms > guard.manifest.issued_ms || authenticated > target.issued_ms {
            return Err(invalid("independently reviewed payment anchors have different times"));
        }
        Ok((prior, corrected, authenticated))
    }

    // A reorg above a confirmed origin can displace the later export.
    // Still replay every selected payment through the protected checkpoint.
    pub(in super::super) fn replay_protected_prefix(
        self,
        guard: &Guard,
        target: ManifestV1,
        approved: &Approved<'_>,
        cut: Publication,
        params: &Params,
        native: &dyn ConsensusApi,
    ) -> io::Result<()> {
        self.read_anchors(guard, target, approved, cut, params, native)?;
        let end = anchor_boundary(guard.manifest.block, target.block, self.payments)?;
        check(guard.manifest.block, target.block, &self.payments[..end], |edge| {
            native.gc2_review_payment_edge_v3(cut.tip, edge.parent, edge.block, edge.coinbase, edge.drain)
        })
    }

    pub(in super::super) fn replay(
        self,
        guard: &Guard,
        target: ManifestV1,
        approved: &Approved<'_>,
        export: &ReviewTip,
        cut: Publication,
        params: &Params,
        native: &dyn ConsensusApi,
    ) -> io::Result<Replay<'a>> {
        continuity([guard.manifest.block, target.block, export.block, cut.tip], |a, b| native.palw_gc2_checked_ancestor_v1(a, b))?;
        let (prior, corrected, authenticated) = self.read_anchors(guard, target, approved, cut, params, native)?;
        guard.reviewing(Progress::Payments);
        let mut edges = reserved(self.payments.len())?;
        through_export(
            guard.manifest.block,
            target.block,
            export.block,
            self.payments,
            |edge| {
                // This API confirms exact bytes, order and amount against
                // the selected coinbase, journal and recomputed child.
                native.gc2_review_payment_edge_v3(cut.tip, edge.parent, edge.block, edge.coinbase, edge.drain)?;
                edges.push(*edge);
                Ok(())
            },
            || guard.reviewing(Progress::PhysicalPayments),
        )?;
        let exported = Point {
            block: export.block,
            blue: export.blue,
            daa: export.daa,
            clock: None,
            utxo: export.utxo,
            evm: export.evm,
            palw: export.palw,
            inner: Some(export.inner),
            liabilities: export.liabilities,
            materials: export.materials,
        };
        guard.reviewing(Progress::ExternalPayments);
        let expected = self.corrected_external.installed(target.block, export.block, self.exported_external)?;
        let (export_ms, installed) = exported.inspect(guard, native, params, cut.tip, |s| {
            self.corrected_external.inherited(s)?;
            expected.exact(s)
        })?;
        if export_ms != export.timestamp {
            return Err(invalid("independently reviewed payment points have different times"));
        }
        Ok(Replay {
            cut,
            opening: self,
            old: guard.manifest,
            corrected: target,
            export: export.block,
            edges,
            prior,
            target: corrected,
            installed,
            authenticated,
        })
    }
}

#[cfg(test)]
#[test]
fn selected_payment_verification_requires_replayed_edges_and_the_same_publication() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let old = local(dir.path()).manifest;
    let h = Hash64::from_u64_word;
    let corrected = ManifestV1 { generation: 2, previous: old.digest().unwrap(), block: h(3), ..old };
    let cut = Publication { tip: h(4), generation: 5, import_epoch: 6 };
    let drain = [(h(7), PalwPayoutV2 { payload: h(8), amount: 9 })];
    let first = Edge { parent: old.block, block: corrected.block, coinbase: h(10), drain: &[] };
    let second = Edge { parent: corrected.block, block: cut.tip, coinbase: h(11), drain: &drain };
    let edges = [first, second];
    let empty = External { locks: &[], payouts: &[] };
    let opening = Opening {
        key: Binding {
            old: old.digest().unwrap(),
            corrected: corrected.digest().unwrap(),
            record_sha256: "a",
            generation_sha256: "b",
            commitment: h(12),
        },
        verifier: Some(|old, corrected, export, rows, _, _, suffix| {
            assert_eq!(rows.len(), 2);
            assert_eq!((rows[0].parent, rows[0].block, rows[1].block), (old.block, corrected.block, export));
            assert!(rows[0].drain.is_empty());
            assert_eq!(rows[1].drain[0].1.amount, 9);
            assert_eq!(suffix.unwrap().0, export);
            Ok(Hash64::from_u64_word(12))
        }),
        payments: &edges,
        prior_external: empty,
        corrected_external: empty,
        exported_external: Some((cut.tip, empty)),
    };
    let native = PalwChainStateV2::genesis();
    let observed = || Replay {
        cut,
        opening,
        old,
        corrected,
        export: cut.tip,
        edges: edges.to_vec(),
        prior: empty.exact(&native).unwrap(),
        target: empty.exact(&native).unwrap(),
        installed: empty.exact(&native).unwrap(),
        authenticated: 10,
    };
    observed().verify(cut).unwrap();
    assert!(observed().verify(Publication { import_epoch: 7, ..cut }).is_err());
    let mut skipped = observed();
    skipped.edges.remove(0);
    assert!(skipped.verify(cut).is_err());
    let mut moved = observed();
    moved.edges[1].coinbase = h(21);
    assert!(moved.verify(cut).is_err());
    let mut incomplete = observed();
    incomplete.edges[1].drain = &[];
    assert!(incomplete.verify(cut).is_err());
    let mut no_verifier = observed();
    no_verifier.opening.verifier = None;
    assert_eq!(no_verifier.verify(cut).unwrap_err().kind(), io::ErrorKind::WouldBlock);
}
