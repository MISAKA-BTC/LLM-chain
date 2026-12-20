//! Use the selected transition's real native journal. DB lifetime and
//! write failure boundaries are exercised independently of the P2P harness.
use super::*;
use rocksdb::{DB, Options, WriteBatch, WriteOptions};

pub(super) fn reopen(initial: &PalwChainStateV2, before: Hash64, after: Hash64, journal: &[u8]) {
    let root = tempfile::tempdir().unwrap();
    let mut opts = Options::default();
    opts.create_if_missing(true);
    opts.set_max_background_jobs(1);
    for replica in 0..4 {
        let path = root.path().join(replica.to_string());
        let open = || DB::open(&opts, &path).unwrap();
        let stage = || {
            let mut tx = WriteBatch::default();
            tx.put(b"journal", journal);
            tx.put(b"root", after.as_byte_slice());
            tx
        };
        let mut durable = WriteOptions::default();
        durable.set_sync(true);
        {
            let db = open();
            db.put_opt(b"root", before.as_byte_slice(), &durable)
                .unwrap();
            drop(stage()); // Interrupted before submitting the selected block.
        }
        {
            let db = open();
            assert!(db.get(b"journal").unwrap().is_none());
            assert_eq!(db.get(b"root").unwrap().unwrap(), before.as_byte_slice());
            db.write_opt(stage(), &durable).unwrap();
        }
        let db = open();
        let expected = Hash64::from_slice(&db.get(b"root").unwrap().unwrap());
        let entries: Vec<PalwDeltaEntryV2> =
            borsh::from_slice(&db.get(b"journal").unwrap().unwrap()).unwrap();
        let mut state = initial.clone();
        let apply = |s: &mut PalwChainStateV2| {
            assert_eq!(s.state_root(), before);
            for e in &entries {
                apply_delta_entry(s, e, false).unwrap();
            }
            assert_eq!(s.state_root(), expected);
            check_snapshot(
                s.kernel_route.as_ref().unwrap(),
                &BTreeSet::new(),
                Some(&s.pending_payouts),
            )
            .unwrap();
        };
        apply(&mut state);
        assert_ne!(state.state_root(), before);
        for e in entries.iter().rev() {
            apply_delta_entry(&mut state, e, true).unwrap();
        }
        apply(&mut state);
        assert_eq!(state.state_root(), after);
    }
}
