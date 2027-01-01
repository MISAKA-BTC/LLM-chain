//! Check post-restart settlements against the actual preceding publication.
//! A prepared, abandoned or detached candidate is never an issuer record.
use super::*;
use crate::pipeline::virtual_processor::VirtualStateProcessor;

impl VerifiedPayments {
    // All recovered writers must continue the durable publication. An
    // empty pending inventory only saves the historical state lookup.
    fn predecessor_for_replay(
        &self,
        previous: Option<Gc2VirtualPublication>,
        next: Gc2VirtualSidecarV2,
    ) -> io::Result<Option<(Hash64, Hash64)>> {
        let Some(Gc2VirtualPublication::Confirmed(prior)) = previous else {
            return Err(super::super::super::unavailable("missing committed predecessor of recovered writer"));
        };
        let (old, new) = (prior.base, next.base);
        if old.generation.checked_add(1) != Some(new.generation)
            || (old.network, old.genesis, old.protocol_profile) != (new.network, new.genesis, new.protocol_profile)
        {
            return Err(invalid("payout continuity crossed publication generations or profiles"));
        }
        if old.ledger_tip == new.ledger_tip {
            // Certificate and virtual metadata can advance without changing
            // the selected block. Its three execution roots cannot change.
            if (old.parent_palw_commitment, old.parent_utxo_commitment, old.parent_evm_commitment)
                != (new.parent_palw_commitment, new.parent_utxo_commitment, new.parent_evm_commitment)
            {
                return Err(invalid("same payment tip has different execution commitments"));
            }
            return Ok(None);
        }
        Ok((!self.pending.is_empty() || !self.legacy_suffix.is_empty()).then_some((old.ledger_tip, old.parent_palw_commitment)))
    }
}

// A branch can accept a replacement and settle it in one writer
// transition. Keep both openings local to this candidate.
#[derive(Debug)]
struct Change {
    row: v2::LockRow,
    new_reservation: bool,
}
type Changed = BTreeMap<Hash64, Change>;

fn cached_routes(mut accepted: impl FnMut(Hash64, Hash64) -> io::Result<bool>) -> impl FnMut(Hash64, Hash64) -> io::Result<bool> {
    let mut routes = BTreeMap::new();
    move |block, head| -> io::Result<bool> {
        if block == head {
            return Ok(true);
        }
        if let Some(&result) = routes.get(&(block, head)) {
            return Ok(result);
        }
        let result = accepted(block, head)?;
        routes.insert((block, head), result);
        Ok(result)
    }
}

fn payment_points<'a>(
    changed: &'a Changed,
    fees: &FeeChanges,
    imported: Hash64,
    tip: Hash64,
    accepted: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
) -> io::Result<BTreeMap<Hash64, protected::Requests<'a>>> {
    use protected::OpeningRow;
    let mut groups: BTreeMap<_, protected::Requests<'_>> = BTreeMap::new();
    let mut selected = cached_routes(accepted);
    for (&id, Change { row, new_reservation }) in changed {
        if *new_reservation {
            // An exclusive new acceptance follows the pinned import
            // shared by the two publications. Never read an orphan.
            if imported == row.block || !selected(imported, row.block)? {
                return Err(invalid("new payout reservation is outside the installed branch"));
            }
            groups.entry(row.block).or_default().insert(id, OpeningRow::Reservation(row));
        }
        let Some(receipt) = row.paid.as_ref() else { continue };
        if !selected(receipt.block, tip)? || !selected(receipt.prefix.block, receipt.block)? {
            return Err(invalid("new recovery payment or signature is outside the selected branch"));
        }
        groups.entry(receipt.block).or_default().insert(id, OpeningRow::Settlement(row, receipt));
        // An original signature can predate a pruned import. Only open
        // the history the installed generation actually covers.
        if selected(imported, receipt.prefix.block)? {
            groups.entry(receipt.prefix.block).or_default().insert(id, OpeningRow::Settlement(row, receipt));
        } else if *new_reservation {
            return Err(invalid("new payout signature predates its replacement reservation"));
        } else if let Some(origin) = fees.origin_block(receipt.fee_tx)
            && selected(imported, origin)?
        {
            return Err(invalid("pre-import payout signature spends change created at or after import"));
        }
    }
    Ok(groups)
}

impl VerifiedPayments {
    // A V1 request can return on a different branch without ever
    // producing a V2 receipt. Check the committed and candidate views
    // by request ID and reopen only the newly selected acceptance.
    fn legacy_points(
        &self,
        imported: Hash64,
        before: Hash64,
        tip: Hash64,
        mut previous: impl FnMut(Hash64) -> io::Result<Option<v1::LockRow>>,
        mut current: impl FnMut(Hash64) -> io::Result<Option<v1::LockRow>>,
        accepted: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<BTreeMap<Hash64, BTreeMap<Hash64, v1::LockRow>>> {
        let mut groups = BTreeMap::<_, BTreeMap<_, _>>::new();
        let mut selected = cached_routes(accepted);
        for &id in &self.legacy_suffix {
            let old = previous(id)?;
            let new = current(id)?;
            if old == new {
                continue;
            }
            for (row, own, other) in [(old, before, tip), (new, tip, before)] {
                if let Some(lock) = row
                    && (lock.request.id()? != id || selected(lock.block, other)? || !selected(lock.block, own)?)
                {
                    return Err(super::super::super::unavailable("changed V1 obligation is not exclusive to its selected branch"));
                }
            }
            if let Some(lock) = new {
                if lock.block == imported || !selected(imported, lock.block)? {
                    return Err(invalid("V1 reservation is outside the installed branch"));
                }
                groups.entry(lock.block).or_default().insert(id, lock);
            }
        }
        Ok(groups)
    }

    pub(in crate::model::stores::gc2_bootstrap::trust) fn check_transition(
        &self,
        processor: &VirtualStateProcessor,
        imported: Hash64,
        previous: impl FnOnce() -> Option<Gc2VirtualPublication>,
        next: Gc2VirtualSidecarV2,
        state: &PalwChainStateV2,
        fees: &FeeChanges,
        mut accepted: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<()> {
        let Some((block, root)) = self.predecessor_for_replay(previous(), next)? else { return Ok(()) };
        let prior = processor.palw_historical_state_checked_v1(block)?;
        if prior.block() != block || prior.committed_root() != root {
            return Err(invalid("prior payout state differs from committed writer publication"));
        }
        let tip = next.base.ledger_tip;
        let result = (|| {
            let point = prior.state().last_point().ok_or_else(|| invalid("missing previous writer point"))?;
            if point.block != block {
                return Err(invalid("previous payment state belongs to another writer block"));
            }
            self.check_opened(block, point.daa_score, || prior.state().state_root())?;
            let changed = self.check_committed(
                block,
                tip,
                |id| prior.state().external_payout_lock(id),
                |id| state.external_payout_lock(id),
                &mut accepted,
            )?;
            let legacy = self.legacy_points(
                imported,
                block,
                tip,
                |id| prior.state().external_lock(id),
                |id| state.external_lock(id),
                &mut accepted,
            )?;
            let mut groups = payment_points(&changed, fees, imported, tip, accepted)?;
            for &at in legacy.keys() {
                groups.entry(at).or_default();
            }
            for (at, requests) in groups {
                let inspect = |view: &PalwChainStateV2| {
                    let point = view.last_point().ok_or_else(|| invalid("missing selected payout position"))?;
                    let inner = view.state_root();
                    self.check_opened(at, point.daa_score, || inner)?;
                    protected::check_opening(at, &requests, point.block, inner, point.daa_score, |id| view.external_payout_lock(id))?;
                    fees.check_group(at, point.daa_score, &requests, |id| view.external_payout_lock(id))?;
                    if let Some(locks) = legacy.get(&at) {
                        for (&id, row) in locks {
                            protected::check_lock_at(row, point.block, point.daa_score, view.external_lock(id)?)?;
                        }
                    }
                    Ok::<_, io::Error>(())
                };
                // These two views are already owned and fenced by this
                // transition. Other original points must be opened exactly,
                // one native reader at a time under the same history scope.
                if at == tip {
                    inspect(state)?;
                } else if at == block {
                    inspect(prior.state())?;
                } else {
                    let original = processor.palw_historical_state_checked_v1(at)?;
                    let checked = inspect(original.state());
                    processor.check_palw_historical_state_v1(&original)?;
                    checked?;
                }
            }
            Ok(())
        })();
        processor.check_palw_historical_state_v1(&prior)?;
        result
    }

    fn check_committed(
        &self,
        prior_tip: Hash64,
        tip: Hash64,
        mut previous: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
        mut current: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
        accepted: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<Changed> {
        let mut changed = Changed::new();
        // This is a bounded primary-key lookup. Full inventory walks are
        // reserved for cold review. Several requests can share a block.
        let mut selected = cached_routes(accepted);
        for &id in &self.pending {
            let prior = previous(id)?;
            let next = current(id)?;
            if prior == next {
                continue;
            }
            // A changed acceptance must belong exclusively to the side
            // that records it. In particular a previously unpaid tip
            // cannot acquire a receipt dated in its own selected prefix.
            // A genuine reorg may replace one detached acceptance with
            // another, even if their DAA scores happen to match.
            for (row, other_tip, reason) in [
                (prior, tip, "selected writer lost a payout made after recovery"),
                (next, prior_tip, "new payout contradicts the preceding committed writer state"),
            ] {
                if let Some(receipt) = row.and_then(|row| row.paid)
                    && selected(receipt.block, other_tip)?
                {
                    return Err(super::super::super::unavailable(reason));
                }
            }
            // The original lock on an orphaned export may have been
            // accepted again on another branch. The archive cannot pin
            // that replacement. Its own accepting block fixes every field
            // except the later payment, even while the request is unpaid.
            let reservation = |row: v2::LockRow| v2::LockRow { paid: None, ..row };
            let new_reservation = prior.map(reservation) != next.map(reservation);
            if let Some(row) = next.filter(|row| new_reservation || row.paid.is_some()) {
                changed.insert(id, Change { row, new_reservation });
            }
            if !new_reservation {
                continue;
            }
            for (row, own_tip, other_tip) in [(prior, prior_tip, tip), (next, tip, prior_tip)] {
                if let Some(lock) = row
                    && (selected(lock.block, other_tip)? || !selected(lock.block, own_tip)?)
                {
                    return Err(super::super::super::unavailable(
                        "changed payout reservation is not exclusive to its selected branch",
                    ));
                }
            }
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::stores::gc2_ledger::Gc2VirtualSidecarV1;

    fn adjacent_publications() -> (Gc2VirtualSidecarV2, Gc2VirtualSidecarV2) {
        let h = Hash64::from_u64_word;
        let base = Gc2VirtualSidecarV1 {
            version: 1,
            protocol_profile: h(1),
            network: h(2),
            genesis: h(3),
            ledger_tip: h(4),
            secure_head: h(5),
            parent_palw_commitment: h(6),
            parent_utxo_commitment: h(7),
            parent_evm_commitment: h(8),
            effective_order: h(9),
            virtual_binding: h(10),
            certified_index: h(11),
            generation: 5,
        };
        let prior = Gc2VirtualSidecarV2 { base, confirmed_head: h(12) };
        let current = Gc2VirtualSidecarV2 { base: Gc2VirtualSidecarV1 { generation: 6, ..base }, ..prior };
        (prior, current)
    }

    #[test]
    fn writer_continuity_uses_only_the_immediate_committed_confirmation() {
        let h = Hash64::from_u64_word;
        let (prior, current) = adjacent_publications();
        let base = prior.base;
        let history = recovered(&payout_fixture().0);
        let check = |base| history.predecessor_for_replay(Some(prior.into()), Gc2VirtualSidecarV2 { base, ..current });
        assert_eq!(check(current.base).unwrap(), None);
        assert_eq!(
            check(Gc2VirtualSidecarV1 { ledger_tip: h(14), parent_palw_commitment: h(15), ..current.base }).unwrap(),
            Some((h(4), h(6)))
        );
        assert!(history.predecessor_for_replay(None, current).is_err());
        assert!(history.predecessor_for_replay(Some(base.into()), current).is_err());
        for changed in [
            Gc2VirtualSidecarV1 { parent_palw_commitment: h(15), ..current.base },
            Gc2VirtualSidecarV1 { parent_utxo_commitment: h(16), ..current.base },
            Gc2VirtualSidecarV1 { parent_evm_commitment: h(17), ..current.base },
            Gc2VirtualSidecarV1 { generation: 7, ..current.base },
            Gc2VirtualSidecarV1 { network: h(18), ..current.base },
            Gc2VirtualSidecarV1 { protocol_profile: h(19), ..current.base },
            Gc2VirtualSidecarV1 { genesis: h(20), ..current.base },
            base,
        ] {
            assert!(check(changed).is_err());
        }
    }

    fn recovered(lock: &v2::LockRow) -> VerifiedPayments {
        let h = Hash64::from_u64_word;
        let mut cold = Settlements::default();
        let point = Snapshot { block: h(21), daa: 14, locks: &[], rows: std::slice::from_ref(lock) };
        cold.roots.extend([(point.block, h(24)), (h(22), h(25))]);
        cold.snapshots.insert(point.block, point);
        cold.snapshots.insert(h(22), Snapshot { block: h(22), ..point });
        cold.reopened(h(23), BTreeMap::new(), |_, _| panic!()).unwrap()
    }

    #[test]
    fn recovered_writer_rechecks_endpoint_and_native_payment_roots_without_promoting_receipts() {
        let h = Hash64::from_u64_word;
        let (lock, receipt) = payout_fixture();
        let reviewed = ReviewedPoints {
            roots: ReviewedRoots {
                anchor: v2::Prefix { block: h(31), root: h(41) },
                export: v2::Prefix { block: h(32), root: h(42) },
            },
            snapshots: [h(30), h(31), h(32)].map(|block| Snapshot { block, daa: lock.daa, locks: &[], rows: &[] }),
        };
        let reopen = |observed| {
            let mut cold = Settlements::default();
            cold.bind_replay(reviewed, h(40), &[])?;
            cold.record(h(32), lock.request.id()?, &lock, receipt)?;
            cold.reopened(h(33), BTreeMap::from([(h(32), observed), (receipt.block, (h(43), receipt.daa))]), |_, _| Ok(true))
        };
        assert!(reopen((h(44), lock.daa)).is_err());
        assert!(reopen((h(42), lock.daa + 1)).is_err());
        let verified = reopen((h(42), lock.daa)).unwrap();
        for (block, root, daa) in
            [(h(30), h(40), lock.daa), (h(31), h(41), lock.daa), (h(32), h(42), lock.daa), (receipt.block, h(43), receipt.daa)]
        {
            verified.check_opened(block, daa, || root).unwrap();
            assert!(verified.check_opened(block, daa, || h(50)).is_err());
            assert!(verified.check_opened(block, daa + 1, || root).is_err());
        }
        verified.check_opened(h(51), receipt.daa, || panic!("different block")).unwrap();
        verified.check_opened(receipt.prefix.block, lock.daa + 1, || panic!("receipt only")).unwrap();
        assert!(verified.prior_root(receipt.block).is_err());
    }

    #[test]
    fn recovered_writer_checks_both_reservation_clocks_against_native_payment_history() {
        let h = Hash64::from_u64_word;
        let (lock, _) = payout_fixture();
        let legacy = legacy_fixture(lock);
        let rows = External { locks: &[legacy], payouts: &[lock] };
        let mut cold = Settlements::default();
        cold.legacy_suffix.insert(legacy.request.id().unwrap());
        let tip = h(34);
        let opened = BTreeMap::from([(h(31), (h(41), lock.daa))]);
        let verified = cold.reopened(tip, opened, |_, _| panic!()).unwrap();
        let check = |block, old, new| {
            let mut current = Settlements::default();
            current.check_locks(
                rows,
                h(30),
                |_| false,
                |_| Ok(Some(v1::LockRow { block, daa: old, ..legacy })),
                |_| Ok(Some(v2::LockRow { block, daa: new, ..lock })),
            )?;
            verified.check(&current, tip, |_, _| panic!())
        };
        check(h(31), lock.daa, lock.daa).unwrap();
        assert!(check(h(31), lock.daa + 1, lock.daa).is_err());
        assert!(check(h(31), lock.daa, lock.daa + 1).is_err());
        check(h(32), lock.daa + 1, lock.daa + 1).unwrap();
    }

    #[test]
    fn live_v1_reacceptance_at_an_archive_endpoint_requires_its_exact_original() {
        let h = Hash64::from_u64_word;
        let legacy = legacy_fixture(payout_fixture().0);
        let rows = External { locks: &[legacy], payouts: &[] };
        let replacement = v1::LockRow { block: h(31), intent_tx: h(32), ..legacy };
        let check = |locks: &[v1::LockRow], current| {
            let mut history = Settlements::default();
            let point = Snapshot { block: replacement.block, daa: replacement.daa, locks, rows: &[] };
            history.snapshots.insert(point.block, point);
            history.check_locks(rows, h(30), |_| false, |_| Ok(Some(current)), |_| panic!())
        };
        check(&[replacement], replacement).unwrap();
        assert!(check(&[], replacement).is_err());
        assert!(check(&[replacement], v1::LockRow { intent_tx: h(33), ..replacement }).is_err());
        check(&[], v1::LockRow { block: h(34), ..replacement }).unwrap();
    }

    #[test]
    fn fully_settled_recovery_still_needs_the_committed_writer_but_no_historical_lock_read() {
        let h = Hash64::from_u64_word;
        let (lock, payment) = payout_fixture();
        let history = recovered(&v2::LockRow { paid: Some(payment), ..lock });
        assert!(history.pending.is_empty());
        let (prior, current) = adjacent_publications();
        let check = |base| history.predecessor_for_replay(Some(prior.into()), Gc2VirtualSidecarV2 { base, ..current });
        let missing = history.predecessor_for_replay(None, current).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::WouldBlock);
        assert!(history.predecessor_for_replay(Some(prior.base.into()), current).is_err());
        assert!(check(Gc2VirtualSidecarV1 { generation: 7, ..current.base }).is_err());
        assert!(check(Gc2VirtualSidecarV1 { parent_utxo_commitment: h(30), ..current.base }).is_err());
        assert!(check(Gc2VirtualSidecarV1 { parent_evm_commitment: Hash64::default(), ..current.base }).is_err());
        let advanced = Gc2VirtualSidecarV1 { certified_index: h(31), virtual_binding: h(32), ..current.base };
        assert_eq!(check(advanced).unwrap(), None);
        let moved = Gc2VirtualSidecarV1 { ledger_tip: h(33), parent_utxo_commitment: h(34), ..advanced };
        assert_eq!(check(moved).unwrap(), None);
        assert!(check(Gc2VirtualSidecarV1 { network: h(35), ..moved }).is_err());
    }

    #[test]
    fn payment_made_after_restart_survives_while_its_actual_accepting_block_is_selected() {
        let h = Hash64::from_u64_word;
        let (lock, payment) = payout_fixture();
        let paid = v2::LockRow { paid: Some(payment), ..lock };
        let history = recovered(&lock);
        assert_eq!(history.pending, BTreeSet::from([lock.request.id().unwrap()]));
        assert!(history.later.is_empty());
        assert!(recovered(&paid).pending.is_empty());
        // The candidate's own lock and receipt checks still run. Neither
        // an unspent nor an absent prior request establishes a payment.
        for prior in [None, Some(lock)] {
            history.check_committed(h(23), h(24), |_| Ok(prior), |_| Ok(prior), |_, _| panic!()).unwrap();
        }
        history.check_committed(h(23), h(24), |_| Ok(Some(paid)), |_| Ok(Some(paid)), |_, _| panic!()).unwrap();
        for changed in [
            None,
            Some(lock),
            Some(v2::LockRow { fee: lock.fee + 1, ..paid }),
            Some(v2::LockRow { paid: Some(v2::Payment { tx: h(25), ..payment }), ..lock }),
        ] {
            let check = |tip, selected| {
                let mut selected = Some(selected);
                history.check_committed(
                    h(23),
                    tip,
                    |_| Ok(Some(paid)),
                    |_| Ok(changed),
                    |block, to| {
                        if block == lock.block {
                            assert!(changed.is_none());
                            return Ok(to == h(23));
                        }
                        assert_eq!(block, payment.block);
                        if to == h(23) {
                            // This acceptance was present in the previous
                            // publication and cannot be rewritten there.
                            return Ok(true);
                        }
                        assert_eq!(to, tip);
                        selected.take().unwrap()
                    },
                )
            };
            assert!(check(payment.block, Ok(false)).is_err());
            assert!(check(h(26), Ok(true)).is_err());
            assert_eq!(check(h(27), Ok(false)).is_ok(), changed.is_none_or(|row| row.paid.is_none()));
            assert_eq!(check(h(28), Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
    }

    #[test]
    fn live_recovered_writer_opens_only_new_receipts_and_their_selected_signatures() {
        let h = Hash64::from_u64_word;
        let (lock, receipt) = payout_fixture();
        let paid = v2::LockRow { paid: Some(receipt), ..lock };
        let history = recovered(&lock);
        let imported = h(91);
        let tip = h(92);
        let changed = history.check_committed(h(93), tip, |_| Ok(Some(lock)), |_| Ok(Some(paid)), |_, _| Ok(false)).unwrap();
        let signed = receipt.prefix.block;
        let accepted = receipt.block;
        let points = payment_points(&changed, &FeeChanges::default(), imported, tip, |_, _| Ok(true)).unwrap();
        assert_eq!(points.len(), 2);
        let read = |block, root, daa, row| protected::check_opening(block, &points[&block], block, root, daa, |_| Ok(row));
        read(signed, receipt.prefix.root, lock.daa + 1, Some(lock)).unwrap();
        assert!(read(signed, h(94), lock.daa + 1, Some(lock)).is_err());
        assert!(read(signed, receipt.prefix.root, lock.daa + 1, Some(paid)).is_err());
        read(accepted, h(95), receipt.daa, Some(paid)).unwrap();
        assert!(read(accepted, h(95), receipt.daa, Some(lock)).is_err());
        assert!(read(accepted, h(95), receipt.daa + 1, Some(paid)).is_err());
        assert!(read(accepted, h(95), receipt.daa, None).is_err());
        for detached in [(accepted, tip), (signed, accepted)] {
            assert!(payment_points(&changed, &FeeChanges::default(), imported, tip, |a, b| Ok((a, b) != detached)).is_err());
        }
        let missing = payment_points(&changed, &FeeChanges::default(), imported, tip, |_, _| Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let older = payment_points(&changed, &FeeChanges::default(), imported, tip, |a, b| Ok((a, b) != (imported, signed))).unwrap();
        assert_eq!(older.keys().copied().collect::<Vec<_>>(), [accepted]);
        // Neither an unchanged settlement nor its legitimate removal on
        // reorg can trigger a new read of the orphaned payment.
        for current in [lock, paid] {
            let stable = history.check_committed(tip, h(96), |_| Ok(Some(paid)), |_| Ok(Some(current)), |_, _| Ok(false)).unwrap();
            assert!(payment_points(&stable, &FeeChanges::default(), imported, h(96), |_, _| panic!()).unwrap().is_empty());
        }
    }

    #[test]
    fn a_recovered_payment_cannot_use_post_import_fee_change_under_an_older_signature() {
        let h = Hash64::from_u64_word;
        let (lock, prior) = payout_fixture();
        let second = v2::LockRow {
            request: v2::Request { nonce: 2, source: h(111), ..lock.request },
            intent_tx: h(112),
            source_tx: h(113),
            fee_tx: h(114),
            ..lock
        };
        let signed = h(115);
        let receipt = v2::Payment {
            tx: h(116),
            block: h(117),
            daa: 17,
            fee_tx: prior.tx,
            fee_index: 1,
            prefix: v2::Prefix { block: signed, root: h(118) },
            ..prior
        };
        let id = second.request.id().unwrap();
        let mut ledger = Settlements::default();
        ledger.observe(id, &second, receipt).unwrap();
        let paid = v2::LockRow { paid: Some(prior), ..lock };
        ledger.check_paid(&[paid], |_| Ok(Some(paid))).unwrap();
        let fees = ledger.fee_changes().unwrap();
        let changed = Changed::from([(id, Change { row: v2::LockRow { paid: Some(receipt), ..second }, new_reservation: false })]);
        let imported = h(119);
        let plan = |covered: io::Result<bool>| {
            let mut answer = Some(covered);
            payment_points(&changed, &fees, imported, receipt.block, |from, to| {
                if (from, to) == (imported, prior.block) {
                    return answer.take().unwrap();
                }
                Ok((from, to) != (imported, signed))
            })
        };
        assert_eq!(plan(Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(plan(Ok(true)).is_err());
        assert_eq!(plan(Ok(false)).unwrap().keys().copied().collect::<Vec<_>>(), [receipt.block]);
        let selected = payment_points(&changed, &fees, imported, receipt.block, |_, _| Ok(true)).unwrap();
        let check = |row| fees.check_group(signed, prior.daa + 1, &selected[&signed], |_| Ok(Some(row)));
        assert!(check(lock).is_err());
        for changed in [
            v2::LockRow { source_tx: h(124), ..paid },
            v2::LockRow { source_index: 1, ..paid },
            v2::LockRow { fee_tx: h(125), ..paid },
            v2::LockRow { fee_index: 0, ..paid },
            v2::LockRow { fee: lock.fee + 1, ..paid },
            v2::LockRow { block: h(126), ..paid },
            v2::LockRow { daa: lock.daa - 1, ..paid },
        ] {
            assert_eq!(check(changed).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        check(paid).unwrap();
    }

    #[test]
    fn live_recovery_groups_new_payments_by_actual_block_and_discards_partial_plans() {
        let h = Hash64::from_u64_word;
        let (a, receipt) = payout_fixture();
        let b = v2::LockRow { request: v2::Request { nonce: 2, source: h(97), ..a.request }, ..a };
        let other = v2::Payment { tx: h(98), fee_tx: h(99), ..receipt };
        let changed = Changed::from([
            (a.request.id().unwrap(), Change { row: v2::LockRow { paid: Some(receipt), ..a }, new_reservation: false }),
            (b.request.id().unwrap(), Change { row: v2::LockRow { paid: Some(other), ..b }, new_reservation: false }),
        ]);
        let signed = receipt.prefix.block;
        for fail in [true, false] {
            let mut reads = Vec::new();
            let plan = payment_points(&changed, &FeeChanges::default(), h(100), receipt.block, |a, b| {
                reads.push((a, b));
                if fail && b == signed {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Ok(true)
            });
            assert_eq!(reads, [(signed, receipt.block), (h(100), signed)]);
            if fail {
                assert!(plan.is_err());
            } else {
                let groups = plan.unwrap();
                assert_eq!(groups.len(), 2);
                assert!(groups.values().all(|group| group.len() == 2));
            }
        }
    }

    #[test]
    fn recovered_writer_cannot_backdate_a_new_payment_into_the_committed_unpaid_prefix() {
        let h = Hash64::from_u64_word;
        let (lock, payment) = payout_fixture();
        let paid = v2::LockRow { paid: Some(payment), ..lock };
        let history = recovered(&lock);
        for prior in [None, Some(lock)] {
            let check = |previous, selected: io::Result<bool>| {
                let mut answer = Some(selected);
                history.check_committed(
                    previous,
                    h(65),
                    |_| Ok(prior),
                    |_| Ok(Some(paid)),
                    |block, tip| {
                        if block == lock.block {
                            assert!(prior.is_none());
                            return Ok(tip == h(65));
                        }
                        assert_eq!((block, tip), (payment.block, previous));
                        answer.take().unwrap()
                    },
                )
            };
            assert!(check(payment.block, Ok(false)).is_err());
            assert!(check(h(64), Ok(true)).is_err());
            assert_eq!(check(h(64), Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
            check(h(64), Ok(false)).unwrap();
        }
    }

    #[test]
    fn recovered_writer_checks_both_sides_of_a_replacement_even_with_equal_daa() {
        let h = Hash64::from_u64_word;
        let (lock, payment) = payout_fixture();
        let paid = v2::LockRow { paid: Some(payment), ..lock };
        let replacement = v2::Payment { block: h(70), tx: h(71), ..payment };
        let other = v2::LockRow { paid: Some(replacement), ..lock };
        let history = recovered(&lock);
        for (old_shared, new_shared) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut visits = Vec::new();
            let result = history.check_committed(
                h(72),
                h(73),
                |_| Ok(Some(paid)),
                |_| Ok(Some(other)),
                |block, tip| {
                    visits.push((block, tip));
                    Ok(if block == payment.block { old_shared } else { new_shared })
                },
            );
            assert_eq!(result.is_ok(), !(old_shared || new_shared));
            let expected = [(payment.block, h(73)), (replacement.block, h(72))];
            assert_eq!(visits.as_slice(), &expected[..if old_shared { 1 } else { 2 }]);
        }
    }

    #[test]
    fn recovered_v1_writer_reopens_only_the_new_acceptance_after_a_branch_change() {
        let h = Hash64::from_u64_word;
        let fixed = legacy_fixture(payout_fixture().0);
        let lock =
            v1::LockRow { block: h(30), request: v1::Request { nonce: 2, source: h(31), ..fixed.request }, intent_tx: h(32), ..fixed };
        let original = [fixed];
        let mut terminal = [fixed, lock];
        terminal.sort_by_key(|row| row.request.id().unwrap().as_bytes());
        let reviewed = ReviewedPoints {
            roots: ReviewedRoots {
                anchor: v2::Prefix { block: h(33), root: h(34) },
                export: v2::Prefix { block: h(35), root: h(36) },
            },
            snapshots: [
                Snapshot { block: h(37), daa: 13, locks: &original, rows: &[] },
                Snapshot { block: h(33), daa: 13, locks: &original, rows: &[] },
                Snapshot { block: h(35), daa: 14, locks: &terminal, rows: &[] },
            ],
        };
        let id = lock.request.id().unwrap();
        let before = h(41);
        let tip = h(42);
        let imported = h(43);
        let mut cold = Settlements::default();
        cold.bind_replay(reviewed, h(38), &[]).unwrap();
        let history = cold.reopened(before, BTreeMap::new(), |_, _| panic!()).unwrap();
        assert_eq!(history.legacy_suffix, BTreeSet::from([id]));
        assert!(history.pending.is_empty());
        let (prior, mut next) = adjacent_publications();
        next.base.ledger_tip = tip;
        assert!(history.predecessor_for_replay(Some(prior.into()), next).unwrap().is_some());
        let replacement = v1::LockRow { block: h(44), intent_tx: h(45), ..lock };
        let check = |old, new, selected: &[(Hash64, Hash64)]| {
            history.legacy_points(imported, before, tip, |_| Ok(old), |_| Ok(new), |a, b| Ok(selected.contains(&(a, b))))
        };
        let fork = [(lock.block, before), (replacement.block, tip), (imported, replacement.block)];
        let retained = [(lock.block, before), (lock.block, tip), (imported, lock.block)];
        assert!(check(Some(lock), Some(lock), &[]).unwrap().is_empty());
        assert!(check(Some(lock), None, &fork).unwrap().is_empty());
        assert!(check(Some(lock), None, &retained).is_err());
        assert!(check(None, Some(lock), &retained).is_err());
        assert!(check(Some(lock), Some(v1::LockRow { intent_tx: h(46), ..lock }), &retained).is_err());
        assert!(check(Some(lock), Some(replacement), &fork[..2]).is_err());
        let groups = check(Some(lock), Some(replacement), &fork).unwrap();
        assert_eq!(groups.len(), 1);
        let expected = &groups[&replacement.block][&id];
        let read = |daa, row| protected::check_lock_at(expected, replacement.block, daa, row);
        read(replacement.daa, Some(replacement)).unwrap();
        assert!(read(replacement.daa + 1, Some(replacement)).is_err());
        assert!(read(replacement.daa, Some(lock)).is_err());
        assert!(read(replacement.daa, None).is_err());
    }

    #[test]
    fn a_reaccepted_pending_request_can_move_only_between_detached_reservation_blocks() {
        let h = Hash64::from_u64_word;
        let (archived, receipt) = payout_fixture();
        let history = recovered(&archived);
        let before = h(81);
        let after = h(82);
        // Both branches detached the reviewed reservation. Its request
        // was then accepted again at the same DAA with a different fee.
        let old = v2::LockRow { block: h(83), ..archived };
        let new = v2::LockRow { block: h(84), intent_tx: h(88), fee: old.fee + 1, ..old };
        let transition = |prior, next, selected: &[(Hash64, Hash64)]| {
            history.check_committed(before, after, |_| Ok(prior), |_| Ok(next), |block, tip| Ok(selected.contains(&(block, tip))))
        };
        let retained = [(old.block, before), (old.block, after)];
        let replaced = [(old.block, before), (new.block, after)];
        transition(Some(old), Some(new), &replaced).unwrap();
        transition(Some(old), None, &replaced).unwrap();
        transition(None, Some(new), &replaced).unwrap();
        assert!(transition(Some(old), None, &retained).is_err());
        assert!(transition(None, Some(old), &retained).is_err());
        assert!(transition(Some(old), Some(v2::LockRow { fee: new.fee, ..old }), &retained).is_err());
        assert!(transition(Some(old), Some(new), &[(old.block, before)]).is_err());
        assert!(transition(Some(old), Some(new), &[(new.block, after)]).is_err());
        let paid = v2::LockRow { paid: Some(receipt), ..old };
        // A reorg may retract only the payment, leaving its reservation
        // intact. It may not remove both when just the payment detached.
        transition(Some(paid), Some(old), &retained).unwrap();
        assert!(transition(Some(paid), None, &retained).is_err());
        assert_eq!(
            history
                .check_committed(before, after, |_| Ok(Some(old)), |_| Ok(None), |_, _| Err(io::ErrorKind::WouldBlock.into()))
                .unwrap_err()
                .kind(),
            io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn writer_reopens_reaccepted_reservations_before_and_after_same_transition_payment() {
        let h = Hash64::from_u64_word;
        let (old, receipt) = payout_fixture();
        let history = recovered(&old);
        let lock = v2::LockRow { block: h(105), intent_tx: h(106), fee: old.fee + 1, ..old };
        let paid = v2::LockRow { paid: Some(receipt), ..lock };
        let (imported, before, tip) = (h(107), h(108), h(109));
        for current in [lock, paid] {
            let changed = history
                .check_committed(
                    before,
                    tip,
                    |_| Ok(Some(old)),
                    |_| Ok(Some(current)),
                    |block, head| Ok([(old.block, before), (lock.block, tip)].contains(&(block, head))),
                )
                .unwrap();
            assert!(
                payment_points(&changed, &FeeChanges::default(), imported, tip, |a, b| Ok((a, b) != (imported, lock.block))).is_err()
            );
            if current.paid.is_some() {
                assert!(
                    payment_points(&changed, &FeeChanges::default(), imported, tip, |a, b| Ok(
                        (a, b) != (imported, receipt.prefix.block)
                    ))
                    .is_err()
                );
            }
            let groups = payment_points(&changed, &FeeChanges::default(), imported, tip, |_, _| Ok(true)).unwrap();
            assert_eq!(groups.len(), if current.paid.is_some() { 3 } else { 1 });
            assert!(!groups.contains_key(&old.block));
            let read = |daa, row| protected::check_opening(lock.block, &groups[&lock.block], lock.block, h(110), daa, |_| Ok(row));
            read(lock.daa, Some(lock)).unwrap();
            assert!(read(lock.daa + 1, Some(lock)).is_err());
            for prior in [None, Some(old), Some(paid), Some(v2::LockRow { fee: old.fee, ..lock })] {
                assert!(read(lock.daa, prior).is_err());
            }
        }
    }

    #[test]
    fn changed_reservations_share_one_ancestry_lookup_per_block_and_publication() {
        let h = Hash64::from_u64_word;
        let (one, _) = payout_fixture();
        let two = v2::LockRow { request: v2::Request { nonce: 2, source: h(85), ..one.request }, ..one };
        let mut history = recovered(&one);
        assert!(history.pending.insert(two.request.id().unwrap()));
        let mut calls = Vec::new();
        history
            .check_committed(
                h(86),
                h(87),
                |id| Ok(Some(if id == one.request.id()? { one } else { two })),
                |_| Ok(None),
                |block, tip| {
                    calls.push((block, tip));
                    Ok(tip == h(86))
                },
            )
            .unwrap();
        assert_eq!(calls, [(one.block, h(87)), (one.block, h(86))]);
    }

    #[cfg(unix)]
    #[test]
    fn an_abandoned_writer_candidate_never_publishes_or_revokes_a_post_restart_receipt() {
        use super::super::super::super::tests::local;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let guard = local(dir.path());
        guard.seal(true).unwrap();
        guard.publish_companion().unwrap();
        let (lock, payment) = payout_fixture();
        let paid = v2::LockRow { paid: Some(payment), ..lock };
        let history = recovered(&lock);
        let veto = |prior, current| {
            guard.veto(None, || {
                let h = Hash64::from_u64_word;
                history.check_committed(h(49), h(50), |_| Ok(Some(prior)), |_| Ok(Some(current)), |_, tip| Ok(tip == h(50))).map(drop)
            })
        };
        let replaced = v2::LockRow { fee: lock.fee + 1, ..lock };
        drop(veto(lock, replaced).unwrap());
        drop(guard.permit().unwrap());
        assert!(veto(lock, paid).is_none());
        let backdated = v2::LockRow { paid: Some(v2::Payment { block: Hash64::from_u64_word(49), ..payment }), ..lock };
        drop(veto(lock, backdated).unwrap());
        drop(guard.permit().unwrap());
        assert!(veto(lock, lock).is_none());
        drop(veto(paid, lock).unwrap());
        drop(guard.permit().unwrap());
        assert!(veto(paid, paid).is_none());
        drop(veto(paid, lock).unwrap().withdraw());
        assert!(guard.is_held() && guard.permit().is_err());
    }
}
