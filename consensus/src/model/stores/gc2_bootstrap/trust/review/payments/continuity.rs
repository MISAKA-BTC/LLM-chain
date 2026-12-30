//! Check post-restart settlements against the actual preceding publication.
//! A prepared, abandoned or detached candidate is never an issuer record.
use super::*;
use crate::pipeline::virtual_processor::VirtualStateProcessor;

fn predecessor(previous: Option<Gc2VirtualPublication>, next: Gc2VirtualSidecarV2) -> io::Result<Option<(Hash64, Hash64)>> {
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
        if old.parent_palw_commitment != new.parent_palw_commitment {
            return Err(invalid("same payment tip has a different PALW commitment"));
        }
        return Ok(None);
    }
    Ok(Some((old.ledger_tip, old.parent_palw_commitment)))
}

impl VerifiedPayments {
    pub(in crate::model::stores::gc2_bootstrap::trust) fn check_transition(
        &self,
        processor: &VirtualStateProcessor,
        previous: impl FnOnce() -> Option<Gc2VirtualPublication>,
        next: Gc2VirtualSidecarV2,
        state: &PalwChainStateV2,
        accepted: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let Some((block, root)) = predecessor(previous(), next)? else { return Ok(()) };
        let prior = processor.palw_historical_state_checked_v1(block)?;
        if prior.block() != block || prior.committed_root() != root {
            return Err(invalid("prior payout state differs from committed writer publication"));
        }
        let result = self.check_committed(
            block,
            next.base.ledger_tip,
            |id| prior.state().external_payout_lock(id),
            |id| state.external_payout_lock(id),
            accepted,
        );
        processor.check_palw_historical_state_v1(&prior)?;
        result
    }

    fn check_committed(
        &self,
        prior_tip: Hash64,
        tip: Hash64,
        mut previous: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
        mut current: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
        mut accepted: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<()> {
        // This is a bounded primary-key lookup. Full inventory walks are
        // reserved for cold review. Several requests can share a block.
        let mut routes = BTreeMap::new();
        let mut selected = |block: Hash64, head: Hash64| -> io::Result<bool> {
            if block == head {
                return Ok(true);
            }
            if let Some(&result) = routes.get(&(block, head)) {
                return Ok(result);
            }
            let result = accepted(block, head)?;
            routes.insert((block, head), result);
            Ok(result)
        };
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
            if prior.map(reservation) == next.map(reservation) {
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
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::stores::gc2_ledger::Gc2VirtualSidecarV1;

    #[test]
    fn writer_continuity_uses_only_the_immediate_committed_confirmation() {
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
        let check = |base| predecessor(Some(prior.into()), Gc2VirtualSidecarV2 { base, ..current });
        assert_eq!(check(current.base).unwrap(), None);
        assert_eq!(
            check(Gc2VirtualSidecarV1 { ledger_tip: h(14), parent_palw_commitment: h(15), ..current.base }).unwrap(),
            Some((h(4), h(6)))
        );
        assert!(predecessor(None, current).is_err());
        assert!(predecessor(Some(base.into()), current).is_err());
        for changed in [
            Gc2VirtualSidecarV1 { parent_palw_commitment: h(15), ..current.base },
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
        let point = Snapshot { block: h(21), daa: 14, rows: std::slice::from_ref(lock) };
        cold.snapshots.insert(point.block, point);
        cold.snapshots.insert(h(22), Snapshot { block: h(22), ..point });
        cold.reopened(h(23), BTreeMap::new(), |_, _| panic!()).unwrap()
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
                history.check_committed(h(49), h(50), |_| Ok(Some(prior)), |_| Ok(Some(current)), |_, tip| Ok(tip == h(50)))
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
