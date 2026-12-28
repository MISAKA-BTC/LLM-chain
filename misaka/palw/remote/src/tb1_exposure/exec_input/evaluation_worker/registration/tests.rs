use super::*;
use kaspa_consensus_core::{errors::pruning::PruningImportError, pruning::PruningImportSessionStateV1};
use std::{
    sync::atomic::{AtomicU64, Ordering::SeqCst},
    time::Duration,
};

const ROUNDS: Digest64 = [23; 64];
const TARGET: (Digest64, Digest64) = ([2; 64], [3; 64]);

#[test]
fn target_alone_does_not_open_the_original_multi_slot_freeze() {
    let preparation = Hash64::from_u64_word(8);
    let mut roster = Roster::default();
    roster.observe(3, [1; 64], [4; 64]).unwrap();
    roster.observe(9, TARGET.0, TARGET.1).unwrap();
    let expected = input_set_root(preparation, ROUNDS, &roster.allocations).unwrap();
    roster.check(preparation, ROUNDS, expected, 9, TARGET).unwrap();
    assert!(roster.check(preparation, ROUNDS, expected, 3, TARGET).is_err());
    assert!(roster.check(preparation, ROUNDS, expected, 9, ([2; 64], [5; 64])).is_err());
    assert!(roster.check(preparation, [22; 64], expected, 9, TARGET).is_err());
    assert!(roster.check(Hash64::from_u64_word(7), ROUNDS, expected, 9, TARGET).is_err());

    for other in [None, Some(([7; 64], [4; 64])), Some(([1; 64], [8; 64]))] {
        let mut altered = Roster::default();
        if let Some((key, funding)) = other {
            altered.observe(3, key, funding).unwrap();
        }
        altered.observe(9, TARGET.0, TARGET.1).unwrap();
        assert!(altered.check(preparation, ROUNDS, expected, 9, TARGET).is_err());
    }
}

#[test]
fn repeated_registration_out_of_order_or_missing_target_is_not_a_batch() {
    let preparation = Hash64::from_u64_word(8);
    let mut roster = Roster::default();
    roster.observe(9, TARGET.0, TARGET.1).unwrap();
    assert!(roster.observe(8, [4; 64], [5; 64]).is_err());
    assert!(roster.observe(9, [4; 64], [5; 64]).is_err());
    assert!(roster.observe(10, TARGET.0, [6; 64]).is_err());
    let expected = input_set_root(preparation, ROUNDS, &roster.allocations).unwrap();
    assert!(roster.check(preparation, ROUNDS, expected, 10, TARGET).is_err());
    assert!(signature(&[1; 32]).is_err());
}

#[test]
fn selected_registration_cannot_be_reused_across_an_import_or_publication() {
    #[derive(Default)]
    struct View {
        tip: AtomicU64,
        epoch: AtomicU64,
        generation: AtomicU64,
        ibd: AtomicU64,
    }
    impl ConsensusApi for View {
        fn get_sink(&self) -> Hash64 {
            Hash64::from_u64_word(self.tip.load(SeqCst))
        }
        fn pruning_import_status(&self) -> Result<(PruningImportSessionStateV1, bool), PruningImportError> {
            Ok((PruningImportSessionStateV1 { epoch: self.epoch.load(SeqCst), ..Default::default() }, true))
        }
        fn is_consensus_in_transitional_ibd_state(&self) -> bool {
            self.ibd.load(SeqCst) != 0
        }
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            Some(self.generation.load(SeqCst))
        }
    }
    let view = View::default();
    let (_, _, expired) = selected_view(&view, view.get_sink(), Instant::now()).unwrap();
    assert_eq!(expired().unwrap_err().kind(), io::ErrorKind::TimedOut);
    for changed in [&view.tip, &view.epoch, &view.generation, &view.ibd] {
        let (_, _, check) = selected_view(&view, view.get_sink(), Instant::now() + Duration::from_secs(60)).unwrap();
        check().unwrap();
        changed.fetch_add(1, SeqCst);
        assert_eq!(check().unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
}

fn sample_scope() -> RosterScope {
    RosterScope {
        tip: Hash64::from_u64_word(1),
        epoch: 2,
        generation: 3,
        actor: Hash64::from_u64_word(4),
        original: Hash64::from_u64_word(5),
        receipt: Hash64::from_u64_word(6),
        expiry: 100,
        close: Hash64::from_u64_word(7),
        slot: 8,
        registration: [9; 64],
        funding: [10; 64],
        payload: [11; 64],
    }
}

fn sample_row() -> io::Result<SignedTarget> {
    use kaspa_consensus_core::palw_tb1::panel_reply_carrier::PANEL_REPLY_SIGNATURE_BYTES;
    Ok(SignedTarget { owner: MLDSA87Signature::new([0; PANEL_REPLY_SIGNATURE_BYTES]), consent: None })
}

#[test]
fn same_publication_can_reuse_only_the_exact_signed_roster() {
    let cache = RosterCache::default();
    let key = sample_scope();
    let other = Hash64::from_u64_word(99);
    for changed in [
        RosterScope { tip: other, ..key.clone() },
        RosterScope { epoch: 20, ..key.clone() },
        RosterScope { generation: 30, ..key.clone() },
        RosterScope { actor: other, ..key.clone() },
        RosterScope { original: other, ..key.clone() },
        RosterScope { receipt: other, ..key.clone() },
        RosterScope { expiry: 101, ..key.clone() },
        RosterScope { close: other, ..key.clone() },
        RosterScope { slot: 10, ..key.clone() },
        RosterScope { registration: [19; 64], ..key.clone() },
        RosterScope { funding: [20; 64], ..key.clone() },
        RosterScope { payload: [21; 64], ..key.clone() },
    ] {
        let first = cache.checked(key.clone(), || Ok(()), sample_row).unwrap();
        let second = cache.checked(key.clone(), || Ok(()), || panic!("duplicate full verification")).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert!(cache.checked(changed, || Ok(()), || Err(invalid("changed row"))).is_err());
    }
}

#[test]
fn stale_or_interrupted_verification_never_authorizes_reuse() {
    let cache = RosterCache::default();
    let stale = || Err(io::ErrorKind::WouldBlock.into());
    let valid = std::cell::Cell::new(true);
    let current = || if valid.replace(false) { Ok(()) } else { stale() };
    assert!(cache.checked(sample_scope(), current, sample_row).is_err());
    assert!(cache.checked(sample_scope(), || Ok(()), || Err(invalid("not verified"))).is_err());
    cache.checked(sample_scope(), || Ok(()), sample_row).unwrap();
    assert!(cache.checked(sample_scope(), stale, || panic!("stale publication")).is_err());
}
