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
        tip: Hash64,
        mut previous: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
        mut current: impl FnMut(Hash64) -> io::Result<Option<v2::LockRow>>,
        mut accepted: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<()> {
        // This is a bounded primary-key lookup. Full inventory walks are
        // reserved for cold review. Several requests can share a block.
        let mut displaced = BTreeSet::new();
        for &id in &self.pending {
            let Some(row) = previous(id)? else { continue };
            let Some(receipt) = row.paid else { continue };
            if current(id)? != Some(row) && displaced.insert(receipt.block) && (receipt.block == tip || accepted(receipt.block, tip)?)
            {
                return Err(super::super::super::unavailable("selected writer lost a payout made after recovery"));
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
            history.check_committed(h(24), |_| Ok(prior), |_| panic!(), |_, _| panic!()).unwrap();
        }
        history.check_committed(h(24), |_| Ok(Some(paid)), |_| Ok(Some(paid)), |_, _| panic!()).unwrap();
        for changed in [
            None,
            Some(lock),
            Some(v2::LockRow { fee: lock.fee + 1, ..paid }),
            Some(v2::LockRow { paid: Some(v2::Payment { tx: h(25), ..payment }), ..lock }),
        ] {
            let check = |tip, selected| {
                let mut selected = Some(selected);
                history.check_committed(
                    tip,
                    |_| Ok(Some(paid)),
                    |_| Ok(changed),
                    |block, to| {
                        assert_eq!((block, to), (payment.block, tip));
                        selected.take().unwrap()
                    },
                )
            };
            assert!(check(payment.block, Ok(false)).is_err());
            assert!(check(h(26), Ok(true)).is_err());
            check(h(27), Ok(false)).unwrap();
            assert_eq!(check(h(28), Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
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
            guard.veto(false, || {
                history.check_committed(Hash64::from_u64_word(50), |_| Ok(Some(prior)), |_| Ok(Some(current)), |_, _| Ok(true))
            })
        };
        assert!(veto(lock, paid).is_none());
        assert!(veto(lock, lock).is_none());
        drop(veto(paid, lock).unwrap());
        drop(guard.permit().unwrap());
        assert!(veto(paid, paid).is_none());
        drop(veto(paid, lock).unwrap().withdraw());
        assert!(guard.is_held() && guard.permit().is_err());
    }
}
