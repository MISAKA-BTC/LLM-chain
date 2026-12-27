//! Shared local heartbeat mining checks. They do not change peer block acceptance.
use kaspa_consensus_core::{
    BlockHash, BlockHashSet, api::ConsensusApi, hashing::tx::hash, subnets::SUBNETWORK_ID_NATIVE, tx::Transaction,
};

/// Keep legacy Testnet-12 coverage. The normal V2 decision does not depend
/// on the network name, the presence of a test clock or a local producer.
pub(super) fn guard_view(v2: bool, legacy_t12: bool, isolated_gc2: bool) -> bool {
    (v2 || legacy_t12) && !isolated_gc2
}

/// A solution may finish in the last nonce window after the parent changed.
/// Pin the direct parents and the producer view to one published generation.
/// No lock is held between the nonce search, preflight and actual submission.
pub(super) fn current(
    api: &dyn ConsensusApi,
    selected: BlockHash,
    direct: &[BlockHash],
    daa: u64,
    epoch: u64,
    active: impl FnOnce() -> bool,
) -> bool {
    let Some(generation) = api.palw_producer_read_generation_v1() else { return false };
    let parents = api.get_virtual_parents();
    parents.contains(&selected)
        && parents.len() == direct.len()
        && parents == direct.iter().copied().collect::<BlockHashSet>()
        && api.palw_producer_view_current_v1(selected, daa, epoch)
        && active()
        && api.palw_producer_read_generation_v1() == Some(generation)
}

/// Only a native transfer prefix can be extended by a late local packet.
/// An empty prefix is the original coinbase-only watcher.
pub(super) fn native_prefix(transactions: &[Transaction]) -> bool {
    transactions.iter().all(|tx| tx.subnetwork_id == SUBNETWORK_ID_NATIVE)
}

pub(super) fn retains_transfers(original: &[Transaction], replacement: &[Transaction]) -> bool {
    replacement.len() > original.len()
        && replacement.iter().zip(original).all(|(new, old)| new.id() == old.id() && hash(new) == hash(old))
}

/// The normal pool builder may put a carrier lane before native payments.
/// Only refresh for the prepared close if the old signed transfers still
/// appear in order. A new ordinary payment alone cannot interrupt mining.
pub(super) fn close_extension(
    original: &[Transaction],
    replacement: &[Transaction],
    purpose: kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose,
) -> bool {
    use super::exec_close_wait::{Traffic, traffic};
    if original.is_empty()
        || !native_prefix(original)
        || replacement.len() <= original.len()
        || traffic(replacement) != Traffic::Close(purpose)
    {
        return false;
    }
    let mut remaining = replacement.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_NATIVE);
    original.iter().all(|old| remaining.find(|new| new.id() == old.id()).is_some_and(|new| hash(new) == hash(old)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn all_v2_dag_views_are_guarded_including_private_permits() {
        for legacy_t12 in [false, true] {
            assert!(guard_view(true, legacy_t12, false));
            assert!(!guard_view(true, legacy_t12, true));
            assert_eq!(guard_view(false, legacy_t12, false), legacy_t12);
            assert!(!guard_view(false, legacy_t12, true));
        }
    }

    struct Reader {
        generation: AtomicU64,
        parents: BlockHashSet,
    }

    impl ConsensusApi for Reader {
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            Some(self.generation.load(Ordering::Relaxed))
        }
        fn get_virtual_parents(&self) -> BlockHashSet {
            self.parents.clone()
        }
        fn palw_producer_view_current_v1(&self, selected: BlockHash, daa: u64, epoch: u64) -> bool {
            selected == BlockHash::from_u64_word(1) && daa == 12 && epoch == 3
        }
    }

    #[test]
    fn final_window_requires_the_same_live_parent_set_clock_and_import() {
        let [tip, side, other] = [1, 2, 3].map(BlockHash::from_u64_word);
        let api = Reader { generation: AtomicU64::new(9), parents: [tip, side].into_iter().collect() };
        assert!(current(&api, tip, &[side, tip], 12, 3, || true));
        for stale in [&[tip][..], &[tip, other], &[tip, tip], &[tip, side, side]] {
            assert!(!current(&api, tip, stale, 12, 3, || true));
        }
        assert!(!current(&api, side, &[tip, side], 12, 3, || true));
        assert!(!current(&api, tip, &[tip, side], 13, 3, || true));
        assert!(!current(&api, tip, &[tip, side], 12, 4, || true));
        assert!(!current(&api, tip, &[tip, side], 12, 3, || false));
        assert!(!current(&api, tip, &[tip, side], 12, 3, || {
            api.generation.fetch_add(2, Ordering::Relaxed);
            true
        }));
        let missing = Reader { generation: AtomicU64::new(9), parents: [side].into_iter().collect() };
        assert!(!current(&missing, tip, &[side], 12, 3, || true));
        struct Unknown;
        impl ConsensusApi for Unknown {}
        assert!(!current(&Unknown, tip, &[tip, side], 12, 3, || true));
    }

    #[tokio::test]
    async fn changed_view_prevents_new_pointer_and_preserves_an_existing_one() {
        use super::super::submitted_child;
        use std::cell::Cell;
        let tip = BlockHash::from_u64_word(1);
        let api = Reader { generation: AtomicU64::new(9), parents: [tip].into_iter().collect() };
        for (before, after, sent) in [(13, 12, false), (12, 13, false), (12, 12, true)] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("packet.json");
            let daa = Cell::new(before);
            let parent = tip.as_bytes();
            let child = [4; 64];
            let permitted = submitted_child::record_current(
                &path,
                parent,
                child,
                || std::future::ready(Ok(current(&api, tip, &[tip], daa.get(), 3, || true))),
                || {
                    submitted_child::write(&path, parent, child)?;
                    daa.set(after);
                    Ok(())
                },
            )
            .await
            .unwrap();
            assert_eq!(permitted, sent);
            assert_eq!(submitted_child::read(&path, parent).unwrap(), (before == 12).then_some(child));
        }
    }

    #[test]
    fn side_parent_arriving_in_the_winning_window_escapes_periodic_polling() {
        use super::super::{GrindOutcomeV1, grind_nonce_windows_v1};
        let [tip, side] = [1, 2].map(BlockHash::from_u64_word);
        let mut api = Reader { generation: AtomicU64::new(9), parents: [tip].into_iter().collect() };
        let mut polls = 0;
        assert!(current(&api, tip, &[tip], 12, 3, || true));
        let result = grind_nonce_windows_v1(
            8,
            4,
            |range| {
                if range.start == 0 {
                    return None;
                }
                api.parents.insert(side);
                api.generation.fetch_add(1, Ordering::Relaxed);
                Some(7)
            },
            || false,
            || {
                polls += 1;
                false
            },
        );
        assert_eq!(result, GrindOutcomeV1::Found(7));
        assert_eq!(polls, 1);
        assert!(!current(&api, tip, &[tip], 12, 3, || true));
        assert!(current(&api, tip, &[tip, side], 12, 3, || true));
    }

    #[test]
    fn same_id_with_a_different_signature_cannot_replace_a_transfer() {
        use kaspa_consensus_core::tx::TransactionInput;
        let transfer = |sig| {
            let input = TransactionInput::new(Default::default(), vec![sig], 0, 0);
            Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![])
        };
        let original = transfer(1);
        let changed = transfer(2);
        let packet = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![3]);
        assert_eq!(original.id(), changed.id());
        assert_ne!(hash(&original), hash(&changed));
        let role = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, b"TB1CRF01".to_vec());
        assert!(!close_extension(
            std::slice::from_ref(&original),
            &[role, changed.clone()],
            kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose::Role
        ));
        assert!(!retains_transfers(&[original], &[changed, packet]));
    }

    #[test]
    fn only_the_prepared_pool_close_with_intact_payments_can_interrupt_a_transfer_body() {
        use kaspa_consensus_core::palw_tb1::{
            exec_close_carrier::EXEC_CLOSE_CARRIER_TAG, panel_policy::PANEL_CLOSE_TAG, rebootstrap::RecoveryPurpose,
        };
        let tx = |net, data: &[u8]| Transaction::new(0, vec![], vec![], 0, net, 0, data.to_vec());
        let [a, b, c] = [1, 2, 3].map(|n| tx(SUBNETWORK_ID_NATIVE, &[n]));
        let original = [a.clone(), b.clone()];
        for (tag, purpose) in [
            (EXEC_CLOSE_CARRIER_TAG, RecoveryPurpose::Exec),
            (PANEL_CLOSE_TAG, RecoveryPurpose::Panel),
            (b"TB1CRF01", RecoveryPurpose::Role),
        ] {
            let close = tx(SUBNETWORK_ID_PALW_LIFECYCLE, tag);
            let first = [close.clone(), a.clone(), b.clone()];
            for requested in RecoveryPurpose::ORDERED {
                assert_eq!(close_extension(&original, &first, requested), purpose == requested);
            }
            assert!(close_extension(&original, &[a.clone(), close.clone(), c.clone(), b.clone()], purpose));
            assert!(close_extension(&original, &[a.clone(), b.clone(), close.clone()], purpose));
            assert!(!close_extension(&original, &[a.clone(), c.clone(), close.clone()], purpose));
            assert!(!close_extension(&original, &[b.clone(), a.clone(), close.clone()], purpose));
            assert!(!close_extension(&original, &[a.clone(), b.clone(), tx(SUBNETWORK_ID_NATIVE, tag)], purpose));
            assert!(!close_extension(&[close], &first, purpose));
            assert!(!close_extension(&[], &first, purpose));
        }
    }

    #[tokio::test]
    async fn pool_refresh_waits_for_the_matching_close_and_the_live_parent_view() {
        use kaspa_consensus_core::palw_tb1::{panel_policy::PANEL_CLOSE_TAG, rebootstrap::RecoveryPurpose};
        use std::{cell::Cell, time::Duration};
        let [tip, side] = [1, 2].map(BlockHash::from_u64_word);
        let api = Reader { generation: AtomicU64::new(9), parents: [tip, side].into_iter().collect() };
        let tx = |net, data: &[u8]| Transaction::new(0, vec![], vec![], 0, net, 0, data.to_vec());
        let payment = tx(SUBNETWORK_ID_NATIVE, &[1]);
        let role = tx(SUBNETWORK_ID_PALW_LIFECYCLE, b"TB1CRF01");
        let panel = tx(SUBNETWORK_ID_PALW_LIFECYCLE, PANEL_CLOSE_TAG);
        let arrivals = [
            (tx(SUBNETWORK_ID_NATIVE, &[2]), 12),
            (panel, 12),
            (role.clone(), 13),
            (role, 12),
        ];
        let attempts = Cell::new(0);
        let refresh = super::super::template_refresh::on_admission(
            (0, 0),
            || (attempts.get() as u64 + 1, 0),
            || {
                let (extra, daa) = &arrivals[attempts.get()];
                attempts.set(attempts.get() + 1);
                std::future::ready(
                    close_extension(std::slice::from_ref(&payment), &[extra.clone(), payment.clone()], RecoveryPurpose::Role)
                        && current(&api, tip, &[tip, side], *daa, 3, || true),
                )
            },
        );
        tokio::time::timeout(Duration::from_secs(3), refresh).await.unwrap();
        assert_eq!(attempts.get(), arrivals.len());
    }

    #[test]
    fn late_mail_cannot_interrupt_specialized_work_or_displace_a_payment() {
        let tx = |net, n| Transaction::new(0, vec![], vec![], 0, net, 0, vec![n]);
        let a = tx(SUBNETWORK_ID_NATIVE, 1);
        let b = tx(SUBNETWORK_ID_NATIVE, 2);
        let packet = tx(SUBNETWORK_ID_PALW_LIFECYCLE, 3);
        let plain = [a.clone(), b.clone()];
        assert!(native_prefix(&[]) && native_prefix(&plain));
        assert!(!native_prefix(&[a.clone(), packet.clone()]));
        assert!(retains_transfers(&plain, &[a.clone(), b.clone(), packet.clone()]));
        assert!(!retains_transfers(&plain, &plain));
        assert!(!retains_transfers(&plain, &[b.clone(), packet.clone()]));
        assert!(!retains_transfers(&plain, &[b.clone(), a, packet]));
    }
}
