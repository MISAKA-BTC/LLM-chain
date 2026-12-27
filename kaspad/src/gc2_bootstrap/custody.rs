//! The signer keeps its non-rewindable journal next to its configured
//! seed, which can be outside the holder root. Never read a seed here.
use super::*;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;

pub(super) fn worker_paths(root: &Path, paths: &mut Vec<PathBuf>) -> io::Result<()> {
    paths.extend(["outbox", "custody", "common-87-keys"].map(|name| root.join(name)));
    for (filename, field) in [
        ("gc2-panel-worker.json", "workerSeed"),
        ("minimal-review-worker.json", "workerSeed"),
        ("minimal-miner-worker.json", "ownerSeed"),
    ] {
        let file = match fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(root.join(filename))
        {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            other => other?,
        };
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > 8192 {
            return Err(bad("invalid signing worker configuration extent"));
        }
        let mut raw = Vec::new();
        file.take(8193).read_to_end(&mut raw)?;
        if raw.len() as u64 != meta.len() {
            return Err(bad("signing worker configuration changed during read"));
        }
        let cfg: serde_json::Value = serde_json::from_slice(&raw)?;
        let seed = cfg
            .get(field)
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| bad("missing signing worker journal location"))?;
        // Keep both the lexical parent (where the journal lives) and
        // the seed itself. The latter may resolve through another alias.
        let key = root.join(seed);
        paths.push(key.parent().ok_or_else(|| bad("signing seed has no journal directory"))?.to_owned());
        paths.push(key);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::config::params::{DEVNET_PARAMS, MAINNET_PARAMS};
    use std::os::unix::fs::symlink;

    #[test]
    fn custody_is_protected_without_bootstrap_and_on_repeated_reset_checks() {
        let temp = tempfile::tempdir().unwrap();
        let network = temp.path().canonicalize().unwrap();
        let db = network.join("datadir");
        let holder = network.join("holder");
        let spill = network.join(kaspa_utils::storage_budget::STORAGE_TMP_DIR);
        fs::create_dir(&holder).unwrap();
        let mut args = crate::args::Args::default();
        args.reset_db = true;
        args.palw_tb1_holder_dir = Some(holder.to_string_lossy().into_owned());
        for params in [&MAINNET_PARAMS, &DEVNET_PARAMS] {
            validate_custody_paths(params, &args, &db, &network, None, None).unwrap();
            for root in [&db, &spill] {
                let path = root.join("staging").join("receipt");
                assert!(validate_custody_paths(params, &args, &db, &network, Some(&path), None).is_err());
                let transfer = [holder.clone(), path, network.join("owner")];
                assert!(validate_custody_paths(params, &args, &db, &network, None, Some(transfer)).is_err());
            }
        }
        fs::create_dir(&db).unwrap();
        symlink(&db, holder.join("outbox")).unwrap();
        assert!(validate_custody_paths(&MAINNET_PARAMS, &args, &db, &network, None, None).is_err());
        fs::remove_file(holder.join("outbox")).unwrap();
        symlink(&db, holder.join("worker")).unwrap();
        for (cfg, prop) in [
            ("minimal-miner-worker.json", "ownerSeed"),
            ("minimal-review-worker.json", "workerSeed"),
            ("gc2-panel-worker.json", "workerSeed"),
        ] {
            let path = holder.join(cfg);
            fs::write(&path, format!(r#"{{"{prop}":"worker/test.seed"}}"#)).unwrap();
            assert!(validate_custody_paths(&MAINNET_PARAMS, &args, &db, &network, None, None).is_err());
            fs::remove_file(path).unwrap();
        }
        validate_custody_paths(&MAINNET_PARAMS, &args, &db, &network, None, None).unwrap();
        args.palw_evidence_provider_dir = Some(format!("{},{}", holder.display(), db.join("provider").display()));
        assert!(validate_custody_paths(&MAINNET_PARAMS, &args, &db, &network, None, None).is_err());
    }

    #[test]
    fn custom_wal_and_temporary_spill_cannot_own_worker_signatures() {
        let temp = tempfile::tempdir().unwrap();
        let network = temp.path().canonicalize().unwrap();
        let db = network.join("datadir");
        let holder = network.join("holder");
        let mut args = crate::args::Args::default();
        args.palw_tb1_holder_dir = Some(holder.to_string_lossy().into_owned());
        args.rocksdb_wal_dir = args.palw_tb1_holder_dir.clone();
        assert!(validate_custody_paths(&MAINNET_PARAMS, &args, &db, &network, None, None).is_err());
        args.rocksdb_wal_dir = None;
        let spill = network.join(kaspa_utils::storage_budget::STORAGE_TMP_DIR);
        fs::create_dir_all(&spill).unwrap();
        symlink(&spill, network.join("palw-panel")).unwrap();
        assert!(validate_custody_paths(&MAINNET_PARAMS, &args, &db, &network, None, None).is_err());
    }
}
