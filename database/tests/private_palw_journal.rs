use kaspa_database::{prelude::RocksDbPreset, registry::DatabaseStorePrefixes};
use rocksdb::{DB, Direction, IteratorMode, Options};
use std::{error::Error, fs, time::Instant};

#[test]
#[ignore = "requires a stopped S3 consensus database after the second Studio admission"]
fn compressed_court_journals_reopen_with_identical_values() -> Result<(), Box<dyn Error>> {
    let source = std::env::var_os("MISAKA_S3_COLD_CONSENSUS").ok_or("missing S3 consensus directory")?;
    let archive = DB::open_for_read_only(&Options::default(), source, false)?;
    let prefix = [u8::from(DatabaseStorePrefixes::PalwStateV2Deltas)];
    let mut sample = Vec::new();
    for row in archive.iterator(IteratorMode::From(&prefix, Direction::Forward)) {
        let (key, value) = row?;
        if !key.starts_with(&prefix) {
            break;
        }
        if value.len() > 8 << 20 {
            sample.push((key, value));
        }
        if sample.len() == 16 {
            break;
        }
    }
    assert_eq!(sample.len(), 16, "cold database has insufficient large Court journals");
    let temp = tempfile::tempdir()?;
    let mut sizes = Vec::new();
    for preset in [RocksDbPreset::Hdd, RocksDbPreset::PrivatePalw] {
        let path = temp.path().join(preset.to_string());
        let start = Instant::now();
        let mut options = Options::default();
        options.create_if_missing(true);
        preset.apply_to_options(&mut options, 2, 64 << 20, None);
        {
            let db = DB::open(&options, &path)?;
            for (key, value) in &sample {
                db.put(key, value)?;
            }
            db.flush()?;
        }
        let mut stored = 0;
        for file in fs::read_dir(&path)? {
            let file = file?;
            if matches!(file.path().extension().and_then(|s| s.to_str()), Some("sst" | "blob")) {
                stored += file.metadata()?.len();
            }
        }
        let mut resumed = Options::default();
        RocksDbPreset::PrivatePalw.apply_to_options(&mut resumed, 2, 64 << 20, None);
        let db = DB::open(&resumed, path)?;
        for (key, value) in &sample {
            assert!(db.get_pinned(key)?.is_some_and(|got| got.as_ref() == value.as_ref()), "journal differs after restart");
        }
        println!("{preset} stored {stored} bytes in {:.3} seconds including reopen and readback", start.elapsed().as_secs_f64());
        sizes.push(stored);
    }
    assert!(sizes[1] < sizes[0]);

    let legacy = temp.path().join(RocksDbPreset::Hdd.to_string());
    let blob_bytes = || -> Result<u64, std::io::Error> {
        fs::read_dir(&legacy)?.try_fold(0u64, |total, entry| {
            let file = entry?;
            Ok(total + if file.path().extension().is_some_and(|v| v == "blob") { file.metadata()?.len() } else { 0 })
        })
    };
    // This fixture writes fresh DBs and never clones or links their files.
    let allocated_before = kaspa_utils::storage_budget::disk_usage(&legacy);
    let old_blobs = blob_bytes()?;
    assert!(old_blobs > 0);
    let mut options = Options::default();
    RocksDbPreset::PrivatePalw.apply_to_options(&mut options, 2, 64 << 20, None);
    {
        let db = DB::open(&options, &legacy)?;
        let mut compact = rocksdb::CompactOptions::default();
        compact.set_bottommost_level_compaction(rocksdb::BottommostLevelCompaction::Force);
        db.compact_range_opt(Some(prefix), Some([prefix[0] + 1]), &compact);
    }
    let db = DB::open_for_read_only(&options, &legacy, false)?;
    for (key, value) in &sample {
        assert_eq!(db.get_pinned(key)?.as_deref(), Some(value.as_ref()));
    }
    assert_eq!(blob_bytes()?, 0);
    drop(db);
    let allocated_after = kaspa_utils::storage_budget::disk_usage(&legacy);
    assert!(allocated_after > 0 && allocated_after < allocated_before);
    println!("legacy blob bytes retired={old_blobs}, allocated bytes before={allocated_before} after={allocated_after}");
    Ok(())
}
