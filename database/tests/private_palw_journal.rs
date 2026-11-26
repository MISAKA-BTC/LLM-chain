use kaspa_database::{prelude::RocksDbPreset, registry::DatabaseStorePrefixes};
use rocksdb::{DB, Direction, IteratorMode, Options};
use std::{error::Error, fs, time::Instant};

type JournalSample = Vec<(Box<[u8]>, Box<[u8]>)>;

fn saved_court_rows(count: usize) -> Result<JournalSample, Box<dyn Error>> {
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
        if sample.len() == count {
            break;
        }
    }
    assert_eq!(sample.len(), count, "cold database has insufficient large Court journals");
    Ok(sample)
}

#[test]
#[ignore = "requires a stopped S3 consensus database after the second Studio admission"]
fn compressed_court_journals_reopen_with_identical_values() -> Result<(), Box<dyn Error>> {
    let sample = saved_court_rows(16)?;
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
        let prefix = [u8::from(DatabaseStorePrefixes::PalwStateV2Deltas)];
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

#[test]
#[ignore = "requires the stopped S3 consensus database"]
fn capped_pruned_cold_tables_reopen_on_the_default_preset() -> Result<(), Box<dyn Error>> {
    use kaspa_database::prelude::StorageDbBounds;
    let sample = saved_court_rows(16)?;
    let mut sizes = Vec::new();
    for bounds in [StorageDbBounds::CONSENSUS, StorageDbBounds::PRUNED_PALW] {
        let temp = tempfile::tempdir()?;
        let mut options = Options::default();
        RocksDbPreset::Default.apply_to_options(&mut options, 2, 64 << 20, None);
        bounds.apply_to_options(&mut options);
        options.create_if_missing(true);
        let db = DB::open(&options, temp.path())?;
        for (key, value) in &sample {
            db.put(key, value)?;
        }
        db.flush()?;
        let start = Instant::now();
        let mut compact = rocksdb::CompactOptions::default();
        compact.set_bottommost_level_compaction(rocksdb::BottommostLevelCompaction::Force);
        db.compact_range_opt(None::<&[u8]>, None::<&[u8]>, &compact);
        let elapsed = start.elapsed();
        drop(db);
        let reopened = DB::open_for_read_only(&Options::default(), temp.path(), false)?;
        for (key, value) in &sample {
            assert_eq!(reopened.get_pinned(key)?.as_deref(), Some(value.as_ref()));
        }
        let mut allocated = 0;
        for file in fs::read_dir(temp.path())? {
            let path = file?.path();
            if path.extension().is_some_and(|ext| ext == "sst") {
                allocated += kaspa_utils::storage_budget::disk_usage(&path);
            }
        }
        assert!(allocated > 0);
        println!("bottommost level {:?}: {allocated} allocated SST bytes, compaction {elapsed:?}", bounds.bottommost_zstd_level);
        sizes.push(allocated);
    }
    assert!(sizes[1] < sizes[0]);
    Ok(())
}

#[test]
#[ignore = "requires a stopped S3 consensus database; writes only to temporary databases"]
fn durable_court_wal_reopens_after_writer_exit() -> Result<(), Box<dyn Error>> {
    use kaspa_database::prelude::StorageDbBounds;
    const CHILD: &str = "MISAKA_TEST_COURT_WAL_CHILD";
    if let Some(path) = std::env::var_os(CHILD) {
        let sample = saved_court_rows(2)?;
        let mut opts = Options::default();
        let mode = std::env::var("MISAKA_TEST_COURT_WAL_MODE")?;
        match mode.as_str() {
            "private" => RocksDbPreset::PrivatePalw.apply_to_options(&mut opts, 2, 64 << 20, None),
            "pruned" => StorageDbBounds::PRUNED_PALW.apply_to_options(&mut opts),
            "archival" => StorageDbBounds::ARCHIVAL_PALW.apply_to_options(&mut opts),
            "plain" => StorageDbBounds::CONSENSUS.apply_to_options(&mut opts),
            _ => return Err("unexpected writer mode".into()),
        }
        opts.create_if_missing(true);
        opts.set_error_if_exists(true);
        let db = DB::open(&opts, path)?;
        let mut batch = rocksdb::WriteBatch::default();
        for (key, value) in &sample {
            batch.put(key, value);
        }
        db.write(batch)?;
        db.flush_wal(true)?;
        // Skip RocksDB's destructor; recovery on open must replay the synced log.
        std::process::exit(31);
    }

    let sample = saved_court_rows(2)?;
    let mut sizes = Vec::new();
    for mode in ["plain", "archival", "pruned", "private"] {
        let temp = tempfile::tempdir()?;
        let status = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", "durable_court_wal_reopens_after_writer_exit", "--ignored"])
            .env(CHILD, temp.path())
            .env("MISAKA_TEST_COURT_WAL_MODE", mode)
            .status()?;
        assert_eq!(status.code(), Some(31));
        let mut logical = 0;
        let mut allocated = 0;
        for file in fs::read_dir(temp.path())? {
            let file = file?;
            let path = file.path();
            assert!(!path.extension().is_some_and(|ext| ext == "sst" || ext == "blob"), "expected WAL-only recovery");
            if path.extension().is_some_and(|ext| ext == "log") {
                logical += file.metadata()?.len();
                allocated += kaspa_utils::storage_budget::disk_usage(&path);
            }
        }
        assert!(logical > 0 && allocated > 0);
        let mut opts = Options::default();
        if mode == "plain" {
            StorageDbBounds::ARCHIVAL_PALW.apply_to_options(&mut opts);
        }
        let db = DB::open(&opts, temp.path())?;
        for (key, value) in &sample {
            assert!(db.get_pinned(key)?.as_deref() == Some(value.as_ref()), "recovered Court row differs");
        }
        println!("{mode} WAL logical={logical} allocated={allocated}, recovered {} exact rows", sample.len());
        sizes.push((logical, allocated));
    }
    assert!(sizes[1..].iter().all(|&(logical, allocated)| logical < sizes[0].0 && allocated < sizes[0].1));
    Ok(())
}
