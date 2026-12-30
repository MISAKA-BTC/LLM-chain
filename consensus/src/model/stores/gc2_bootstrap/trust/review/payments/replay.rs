//! A selected payment review consumes rows from the native state walk and
//! only drain edges for which the node re-executed the exact original delta.
//! Keep these observations private until the final publication fence.
use super::*;
use kaspa_consensus_core::api::Gc2ReviewedPaymentEdgeV3;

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
        let mut rejected = false;
        locks(&mut |row| {
            if rejected || self.locks.get(rows.locks.len()) != Some(row) {
                rejected = true;
                return Err(invalid("external V1 lock differs from independent recovery history"));
            }
            rows.locks.push(*row);
            Ok(())
        })?;
        payouts(&mut |row| {
            if rejected || self.payouts.get(rows.payouts.len()) != Some(row) {
                rejected = true;
                return Err(invalid("external payout differs from independent recovery history"));
            }
            rows.payouts.push(*row);
            Ok(())
        })?;
        if rejected || rows.rows() != self {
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

fn observed_edge(cut: Publication, row: &Gc2ReviewedPaymentEdgeV3) -> io::Result<Edge<'_>> {
    if (row.tip, row.generation) != (cut.tip, cut.generation) {
        return Err(super::super::super::unavailable("payment edge belongs to a different selected publication"));
    }
    Ok(Edge { parent: row.parent, block: row.block, coinbase: row.coinbase, drain: &row.drain })
}

fn read_edge(
    cut: Publication,
    expected: &Edge<'_>,
    read: impl FnOnce(Hash64, Hash64) -> io::Result<Gc2ReviewedPaymentEdgeV3>,
) -> io::Result<Gc2ReviewedPaymentEdgeV3> {
    // Never give the reader an expected coinbase, parent or drain to
    // return in place of a missing body or an unavailable journal.
    let row = read(cut.tip, expected.block)?;
    if observed_edge(cut, &row)? != *expected {
        return Err(invalid("replayed payment edge differs from independent originals"));
    }
    Ok(row)
}

fn selected_edge(cut: Publication, edge: &Edge<'_>, reader: Reader<'_>) -> io::Result<Gc2ReviewedPaymentEdgeV3> {
    read_edge(cut, edge, |tip, child| reader.read_route(|native| native.gc2_read_payment_edge_v3(tip, child)))
}

pub(in super::super) struct Replay<'a> {
    cut: Publication,
    opening: Opening<'a>,
    old: ManifestV1,
    corrected: ManifestV1,
    export: Hash64,
    edges: Vec<Gc2ReviewedPaymentEdgeV3>,
    prior: Observed,
    pub(in super::super) prior_root: Hash64,
    target: Observed,
    installed: Observed,
    pub(in super::super) authenticated: u64,
}

impl Replay<'_> {
    pub(in super::super) fn verify(self, current: Publication) -> io::Result<()> {
        confirm_publication(self.cut, current)?;
        let mut edges = reserved(self.edges.len())?;
        for row in &self.edges {
            edges.push(observed_edge(current, row)?);
        }
        let observed = Opening {
            key: self.opening.key,
            verifier: self.opening.verifier,
            payments: &edges,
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
        observed.recompute(self.old, self.corrected, self.export).map(drop)
    }

    pub(in super::super) fn inherited(&self, state: &PalwChainStateV2, later: &mut Settlements) -> io::Result<()> {
        Inherited::Selected(self.installed.rows(), self.export).inherited(state, later)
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
        reader: Reader<'_>,
    ) -> io::Result<(Observed, Observed, u64, Hash64)> {
        if self.key != Binding::of(approved) || target.digest()? != self.key.corrected || guard.manifest.digest()? != self.key.old {
            return Err(invalid("payment inspection belongs to another approval"));
        }

        // The predecessor manifest may commit a wrapper around the
        // inner root. Take the signing root from the same verified state
        // which supplied the original reservations, never the manifest.
        guard.reviewing(Progress::PriorPayments);
        let (old_ms, (prior, prior_root)) = reader.read_route(|native| {
            Point::anchor(guard.manifest, None)
                .inspect(guard, native, params, cut.tip, |s| Ok((self.prior_external.exact(s)?, s.state_root())))
        })?;
        guard.reviewing(Progress::Obligations);
        let (authenticated, corrected) = reader.read_route(|native| {
            Point::anchor(target, Some(approved.paid_reference)).inspect(guard, native, params, cut.tip, |s| {
                self.prior_external.inherited(s)?;
                self.corrected_external.exact(s)
            })
        })?;
        if old_ms > guard.manifest.issued_ms || authenticated > target.issued_ms {
            return Err(invalid("independently reviewed payment anchors have different times"));
        }
        Ok((prior, corrected, authenticated, prior_root))
    }

    // A reorg above a confirmed origin can displace the later export.
    // Replay all common blocks, including any native payments after the
    // last external receipt. The edge reader checks ancestry, the body,
    // exact delta, ordered drain and consensus faults on each parent.
    pub(in super::super) fn replay_protected_prefix(
        self,
        guard: &Guard,
        target: ManifestV1,
        approved: &Approved<'_>,
        export: Hash64,
        cut: Publication,
        params: &Params,
        reader: Reader<'_>,
    ) -> io::Result<(Inherited<'a>, Hash64)> {
        let (_, _, _, prior_root) = self.read_anchors(guard, target, approved, cut, params, reader)?;
        guard.reviewing(Progress::PaidCommitment);
        let _ = self.require_verifier()?;
        guard.reviewing(Progress::Payments);
        let prefix = self.displaced(
            guard.manifest,
            target,
            export,
            |edge| selected_edge(cut, edge, reader).map(drop),
            |block| reader.ancestor(block, cut.tip),
        )?;
        Ok((prefix, prior_root))
    }

    pub(in super::super) fn replay(
        self,
        guard: &Guard,
        target: ManifestV1,
        approved: &Approved<'_>,
        export: &ReviewTip,
        cut: Publication,
        params: &Params,
        reader: Reader<'_>,
    ) -> io::Result<Replay<'a>> {
        continuity([guard.manifest.block, target.block, export.block, cut.tip], |a, b| reader.ancestor(a, b))?;
        let (prior, corrected, authenticated, prior_root) = self.read_anchors(guard, target, approved, cut, params, reader)?;
        guard.reviewing(Progress::Payments);
        let mut edges = reserved(self.payments.len())?;
        through_export(
            guard.manifest.block,
            target.block,
            export.block,
            self.payments,
            |edge| {
                edges.push(selected_edge(cut, edge, reader)?);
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
            materials: Materials::Export(export.materials),
        };
        guard.reviewing(Progress::ExternalPayments);
        let expected = self.corrected_external.installed(target.block, export.block, self.exported_external)?;
        let (export_ms, installed) = reader.read_route(|native| {
            exported.inspect(guard, native, params, cut.tip, |s| {
                self.corrected_external.inherited(s)?;
                expected.exact(s)
            })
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
            prior_root,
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
        edges: edges
            .iter()
            .map(|edge| Gc2ReviewedPaymentEdgeV3 {
                tip: cut.tip,
                generation: cut.generation,
                parent: edge.parent,
                block: edge.block,
                coinbase: edge.coinbase,
                drain: edge.drain.to_vec(),
            })
            .collect(),
        prior: empty.exact(&native).unwrap(),
        prior_root: native.state_root(),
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
    incomplete.edges[1].drain.clear();
    assert!(incomplete.verify(cut).is_err());
    let mut stale = observed();
    stale.edges[0].generation += 1;
    assert_eq!(stale.verify(cut).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    let mut no_verifier = observed();
    no_verifier.opening.verifier = None;
    assert_eq!(no_verifier.verify(cut).unwrap_err().kind(), io::ErrorKind::WouldBlock);
}

#[cfg(test)]
#[test]
fn detached_export_replays_shared_native_drains_and_empty_edges_without_external_locks() {
    use super::super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let old = local(dir.path()).manifest;
    let h = Hash64::from_u64_word;
    let target = ManifestV1 { generation: 2, previous: old.digest().unwrap(), block: h(3), ..old };
    let cut = Publication { tip: h(9), generation: 5, import_epoch: 6 };
    let drain = [(h(7), PalwPayoutV2 { payload: h(8), amount: 9 })];
    let edges = [
        Edge { parent: old.block, block: target.block, coinbase: h(10), drain: &[] },
        Edge { parent: target.block, block: h(4), coinbase: h(11), drain: &drain },
        Edge { parent: h(4), block: h(5), coinbase: h(12), drain: &[] },
        Edge { parent: h(5), block: h(6), coinbase: h(13), drain: &drain },
        Edge { parent: h(6), block: h(7), coinbase: h(14), drain: &[] },
    ];
    let empty = External { locks: &[], payouts: &[] };
    let opening = Opening {
        key: Binding {
            old: old.digest().unwrap(),
            corrected: target.digest().unwrap(),
            record_sha256: "review",
            generation_sha256: "export",
            commitment: h(20),
        },
        verifier: Some(|_, _, _, _, _, _, _| Ok(Hash64::from_u64_word(20))),
        payments: &edges,
        prior_external: empty,
        corrected_external: empty,
        exported_external: Some((h(7), empty)),
    };
    let replay = |changed| {
        let mut visited = Vec::new();
        opening.displaced(
            old,
            target,
            h(7),
            |edge| {
                read_edge(cut, edge, |tip, block| {
                    assert_ne!(block, h(6));
                    assert_ne!(block, h(7));
                    visited.push(block);
                    let mut row = Gc2ReviewedPaymentEdgeV3 {
                        tip,
                        generation: cut.generation,
                        parent: edge.parent,
                        block,
                        coinbase: edge.coinbase,
                        drain: edge.drain.to_vec(),
                    };
                    if block == changed {
                        if block == h(4) {
                            row.drain.clear();
                        } else {
                            row.coinbase = h(40);
                        }
                    }
                    Ok(row)
                })
                .map(drop)
            },
            |block| Ok(block == h(4) || block == h(5)),
        )?;
        Ok::<_, io::Error>(visited)
    };
    assert_eq!(replay(h(99)).unwrap(), [target.block, h(4), h(5)]);
    for changed in [h(4), h(5)] {
        assert_eq!(replay(changed).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}

#[cfg(test)]
#[test]
fn native_paid_rows_are_owned_and_match_every_original_in_the_reviewed_publication() {
    let h = Hash64::from_u64_word;
    let cut = Publication { tip: h(1), generation: 2, import_epoch: 3 };
    let drain = [(h(7), PalwPayoutV2 { payload: h(8), amount: 9 }), (h(10), PalwPayoutV2 { payload: h(11), amount: 12 })];
    let expected = Edge { parent: h(4), block: h(5), coinbase: h(6), drain: &drain };
    let native = |tip, block| Gc2ReviewedPaymentEdgeV3 {
        tip,
        generation: cut.generation,
        parent: h(4),
        block,
        coinbase: h(6),
        drain: drain.to_vec(),
    };
    let row = read_edge(cut, &expected, |tip, block| Ok(native(tip, block))).unwrap();
    assert_ne!(row.drain.as_ptr(), expected.drain.as_ptr());
    let missing = || read_edge(cut, &expected, |_, _| Err(io::ErrorKind::Unsupported.into()));
    assert_eq!(missing().unwrap_err().kind(), io::ErrorKind::Unsupported);
    for change in 0..9 {
        let result = read_edge(cut, &expected, |tip, block| {
            let mut row = native(tip, block);
            match change {
                0 => row.tip = h(80),
                1 => row.generation += 1,
                2 => row.parent = h(81),
                3 => row.block = h(82),
                4 => row.coinbase = h(83),
                5 => row.drain.reverse(),
                6 => row.drain[1].1.amount += 1,
                7 => row.drain[0].1.payload = h(84),
                _ => row.drain.clear(),
            }
            Ok(row)
        });
        let kind = if change < 2 { io::ErrorKind::WouldBlock } else { io::ErrorKind::InvalidData };
        assert_eq!(result.unwrap_err().kind(), kind);
    }
    let empty = Edge { drain: &[], ..expected };
    read_edge(cut, &empty, |tip, block| Ok(Gc2ReviewedPaymentEdgeV3 { drain: vec![], ..native(tip, block) })).unwrap();
}
