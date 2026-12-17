use super::RocksDbPreset;
use rocksdb::{DB, Options, statistics::Ticker};

fn options(cache: Option<usize>) -> Options {
    let mut opts = Options::default();
    RocksDbPreset::Default.apply_to_options(&mut opts, 1, 64 << 20, cache);
    opts.create_if_missing(true);
    opts.enable_statistics();
    opts
}

#[test]
fn ibd_absent_keys_and_mixed_tables_survive_filter_upgrade_and_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let old = options(None);
    let new = options(Some(4 << 20));
    {
        let db = DB::open(&old, dir.path()).unwrap();
        db.put(b"legacy", b"before").unwrap();
        db.put(b"removed", b"stale").unwrap();
        db.flush().unwrap();
    }
    {
        let db = DB::open(&new, dir.path()).unwrap();
        assert_eq!(db.get(b"legacy").unwrap().as_deref(), Some(&b"before"[..]));
        db.delete(b"removed").unwrap();
        for i in 0..4096u64 {
            db.put((i * 2).to_be_bytes(), i.to_le_bytes()).unwrap();
        }
        db.flush().unwrap();
    }
    for opts in [&new, &old] {
        let db = DB::open(opts, dir.path()).unwrap();
        assert_eq!(db.get(b"legacy").unwrap().as_deref(), Some(&b"before"[..]));
        assert!(db.get(b"removed").unwrap().is_none());
        for i in 0..4096u64 {
            assert_eq!(db.get_pinned((i * 2).to_be_bytes()).unwrap().unwrap().as_ref(), i.to_le_bytes());
            assert!(db.get_pinned((i * 2 + 1).to_be_bytes()).unwrap().is_none());
        }
    }
    assert!(new.get_ticker_count(Ticker::BloomFilterUseful) > 0);
}
