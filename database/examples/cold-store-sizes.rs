//! Estimate compressed SST bytes by store in a stopped consensus database.
//! WAL, filesystem sharing and bytes reclaimable at pruning are separate measurements.
use kaspa_database::registry::DatabaseStorePrefixes;
use num_traits::FromPrimitive;
use rocksdb::{DB, Options, Range};
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let path = args.next().ok_or("expected a stopped consensus DB directory")?;
    if args.next().is_some() {
        return Err("expected one database directory".into());
    }
    let mut opts = Options::default();
    opts.set_max_open_files(32);
    let db = DB::open_for_read_only(&opts, path, false)?;
    let bounds: Vec<_> = (0..=u8::MAX).map(|key| [key]).collect();
    let ranges: Vec<_> = bounds.windows(2).map(|pair| Range::new(&pair[0], &pair[1])).collect();
    println!("prefix\tstore\testimated_flushed_bytes");
    for (prefix, bytes) in (0..u8::MAX).zip(db.get_approximate_sizes(&ranges)) {
        if bytes > 0 {
            let store = DatabaseStorePrefixes::from_u8(prefix).map_or_else(|| "Unknown".into(), |key| format!("{key:?}"));
            println!("{prefix}\t{store}\t{bytes}");
        }
    }
    Ok(())
}
