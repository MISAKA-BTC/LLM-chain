//! Bounded replay of a contiguous tail of a stopped S3 consensus DB into disposable WALs.
use kaspa_database::prelude::StorageDbBounds;
use rocksdb::{DB, IteratorMode, Options, WriteBatch, WriteOptions};
use std::{error::Error, fs, path::Path, process::Command};

fn visit_tail(source: &DB, first: u64, mut visit: impl FnMut(WriteBatch) -> Result<(), Box<dyn Error>>) -> Result<(), Box<dyn Error>> {
    let mut batches = source.get_updates_since(first.checked_sub(1).ok_or("expected positive sequence")?)?;
    let mut next = first;
    let mut bytes = 0;
    for entry in batches.by_ref() {
        let (sequence, batch) = entry?;
        assert_eq!(sequence, next);
        next += batch.len() as u64;
        bytes += batch.size_in_bytes();
        assert!(bytes <= 320 << 20, "select a smaller tail for the short fixture");
        visit(batch)?;
    }
    batches.status()?;
    assert!(next > first);
    assert_eq!(next - 1, source.latest_sequence_number());
    Ok(())
}

#[test]
#[ignore = "requires a disposable copy of a sealed S3 consensus DB and its first retained WAL sequence"]
fn sealed_wal_replay() -> Result<(), Box<dyn Error>> {
    let source_path = std::env::var_os("MISAKA_S3_WAL_FIXTURE").ok_or("missing sealed DB copy")?;
    let first = std::env::var("MISAKA_S3_WAL_FIRST")?.parse()?;
    let source = DB::open_for_read_only(&Options::default(), source_path, false)?;
    const WRITER: &str = "MISAKA_S3_TEST_WAL_WRITER";
    if let Some(scratch) = std::env::var_os(WRITER) {
        let mut outputs = Vec::new();
        for (name, bounds) in [("plain", StorageDbBounds::CONSENSUS), ("zstd", StorageDbBounds::PRUNED_PALW)] {
            let mut opts = Options::default();
            bounds.apply_to_options(&mut opts);
            opts.create_if_missing(true);
            opts.set_error_if_exists(true);
            // Isolate WAL cost from SST flush and compaction.
            opts.set_write_buffer_size(512 << 20);
            outputs.push(DB::open(&opts, Path::new(&scratch).join(name))?);
        }
        let mut count = 0;
        visit_tail(&source, first, |batch| {
            outputs[0].write(WriteBatch::from_data(batch.data()))?;
            outputs[1].write(batch)?;
            count += 1;
            Ok(())
        })?;
        for db in &outputs {
            db.flush_wal(true)?;
        }
        println!("first={first} last={} batches={count}", source.latest_sequence_number());
        std::process::exit(31);
    }
    let tmp = tempfile::tempdir()?;
    let status = Command::new(std::env::current_exe()?)
        .args(["--exact", "sealed_wal_replay", "--ignored", "--nocapture"])
        .env(WRITER, tmp.path())
        .status()?;
    assert_eq!(status.code(), Some(31));
    // Replay every native operation, including range tombstones, into a reference
    // database that never recovers from a WAL. Compare the complete resulting keyspace.
    let mut opts = Options::default();
    opts.create_if_missing(true);
    let reference = DB::open(&opts, tmp.path().join("reference"))?;
    let mut no_wal = WriteOptions::default();
    no_wal.disable_wal(true);
    let mut operations = 0;
    visit_tail(&source, first, |batch| {
        operations += batch.len();
        reference.write_opt(batch, &no_wal)?;
        Ok(())
    })?;
    let mut allocations = Vec::new();
    for name in ["plain", "zstd"] {
        let path = tmp.path().join(name);
        let mut allocated = 0;
        let mut logical = 0;
        for entry in fs::read_dir(&path)? {
            let file = entry?.path();
            match file.extension().and_then(|s| s.to_str()) {
                Some("sst" | "blob") => panic!("unexpected flush before recovery"),
                Some("log") => {
                    logical += fs::metadata(&file)?.len();
                    allocated += kaspa_utils::storage_budget::disk_usage(&file);
                }
                _ => {}
            }
        }
        assert!(allocated > 0);
        let db = DB::open(&Options::default(), path)?;
        let live = verify_recovered_rows(&db, &reference, &source)?;
        println!("{name}: operations={operations} live={live} wal_logical={logical} wal_allocated={allocated}");
        allocations.push(allocated);
    }
    assert!(allocations[1] < allocations[0]);
    Ok(())
}

fn verify_recovered_rows(db: &DB, reference: &DB, source: &DB) -> Result<usize, Box<dyn Error>> {
    let mut recovered = db.iterator(IteratorMode::Start);
    let mut live = 0;
    for row in reference.iterator(IteratorMode::Start) {
        let (key, value) = row?;
        let (actual_key, actual_value) = recovered.next().ok_or("missing recovered row")??;
        assert!(key == actual_key && value == actual_value, "recovered key/value differs from independent replay");
        assert!(source.get_pinned(&key)?.as_deref() == Some(&*value), "replayed value differs from sealed ledger");
        live += 1;
    }
    assert!(recovered.next().transpose()?.is_none(), "unexpected recovered rows");
    assert!(live > 0);
    Ok(live)
}

#[derive(Debug, Default)]
struct Overlap {
    total: u64,
    wal: u64,
    input_sst: u64,
    output_sst: u64,
}

fn scan_overlap(path: &Path, inputs: &std::collections::HashSet<String>) -> std::io::Result<Overlap> {
    let mut sample = Overlap::default();
    for entry in fs::read_dir(path)? {
        let file = entry?.path();
        let meta = match fs::symlink_metadata(&file) {
            Ok(meta) if meta.is_file() => meta,
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue, // flush/compaction retired it
            Err(e) => return Err(e),
        };
        let bytes = kaspa_utils::storage_budget::allocated_bytes(&meta);
        sample.total += bytes;
        match file.extension().and_then(|s| s.to_str()) {
            Some("log") => sample.wal += bytes,
            Some("sst") if inputs.contains(file.file_name().unwrap().to_str().unwrap()) => sample.input_sst += bytes,
            Some("sst") => sample.output_sst += bytes,
            _ => {}
        }
    }
    Ok(sample)
}

#[test]
#[ignore = "requires a disposable copy of a sealed S3 consensus DB and its first retained WAL sequence"]
fn sealed_wal_compaction_overlap() -> Result<(), Box<dyn Error>> {
    use std::{
        collections::HashSet,
        thread,
        time::{Duration, Instant},
    };
    let source_path = std::env::var_os("MISAKA_S3_WAL_FIXTURE").ok_or("missing sealed DB copy")?;
    let first = std::env::var("MISAKA_S3_WAL_FIRST")?.parse()?;
    let source = DB::open_for_read_only(&Options::default(), source_path, false)?;
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("pruned");
    let mut opts = Options::default();
    StorageDbBounds::PRUNED_PALW.apply_to_options(&mut opts);
    opts.create_if_missing(true);
    // Keep control of when compaction starts. Node admission and the finality rules
    // are outside this isolated DB fixture.
    opts.set_disable_auto_compactions(true);
    opts.set_write_buffer_size(512 << 20);
    let db = DB::open(&opts, &path)?;
    let mut batches = Vec::new();
    visit_tail(&source, first, |batch| {
        batches.push(batch);
        Ok(())
    })?;
    assert!(batches.len() >= 6);
    let tail = batches.split_off(batches.len() * 2 / 3);
    let interval = batches.len().div_ceil(3);
    for (i, batch) in batches.into_iter().enumerate() {
        db.write(batch)?;
        if (i + 1) % interval == 0 {
            db.flush()?;
        }
    }
    db.flush()?;
    let inputs: HashSet<_> = db.live_files()?.into_iter().map(|f| f.name.trim_start_matches('/').to_owned()).collect();
    assert!(inputs.len() >= 2);
    let before = scan_overlap(&path, &inputs)?;
    let active = || db.property_int_value("rocksdb.num-running-compactions").unwrap().expect("native compaction counter") > 0;
    let mut peak = Overlap::default();
    let mut observations = 0;
    thread::scope(|scope| -> Result<(), Box<dyn Error>> {
        let worker = scope.spawn(|| {
            let mut opts = rocksdb::CompactOptions::default();
            opts.set_bottommost_level_compaction(rocksdb::BottommostLevelCompaction::Force);
            db.compact_range_opt(None::<&[u8]>, None::<&[u8]>, &opts);
        });
        let started = Instant::now();
        while !active() {
            assert!(!worker.is_finished() && started.elapsed() < Duration::from_secs(10), "did not observe compaction start");
            thread::sleep(Duration::from_millis(1));
        }
        let mut observe = || -> std::io::Result<()> {
            if active() {
                let sample = scan_overlap(&path, &inputs)?;
                if active() && sample.wal > 0 && sample.input_sst > 0 && sample.output_sst > 0 {
                    observations += 1;
                    if sample.total > peak.total {
                        peak = sample;
                    }
                }
            }
            Ok(())
        };
        for batch in tail {
            db.write(batch)?;
            observe()?;
        }
        db.flush_wal(true)?;
        while !worker.is_finished() {
            observe()?;
            thread::sleep(Duration::from_millis(2));
        }
        worker.join().unwrap();
        Ok(())
    })?;
    assert!(observations > 0, "expected old and new SSTs alongside the new WAL during native compaction");
    assert!(db.live_files()?.iter().all(|f| !inputs.contains(f.name.trim_start_matches('/'))));
    let after = scan_overlap(&path, &inputs)?;
    assert!(after.input_sst == 0 && after.wal > 0 && after.output_sst > 0);
    drop(db);
    let reopened = DB::open(&Options::default(), &path)?;
    let reference = DB::open(&opts, tmp.path().join("reference"))?;
    let mut no_wal = WriteOptions::default();
    no_wal.disable_wal(true);
    visit_tail(&source, first, |batch| {
        reference.write_opt(batch, &no_wal)?;
        Ok(())
    })?;
    let live = verify_recovered_rows(&reopened, &reference, &source)?;
    println!("pre={before:?} overlap={peak:?} observations={observations} post={after:?} live={live}");
    Ok(())
}
