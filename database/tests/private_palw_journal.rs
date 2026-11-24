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
    Ok(())
}
