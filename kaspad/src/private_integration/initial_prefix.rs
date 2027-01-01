//! One fresh loopback archive for ordinary validation up to, but excluding,
//! the annex pinned in a four-DB audited P2. No operator, holder, import,
//! producer configuration, or alternate clock authority is supplied here.
pub(super) mod fleet;
pub mod history;

use crate::args::Args;
use kaspa_consensus_core::config::params::Params;
use std::{fs, path::Path};

fn allowed(option: &str) -> bool {
    match option.split_once('=') {
        None => matches!(option, "--devnet" | "--archival" | "--nodnsseed" | "--disable-upnp" | "--nologfiles" | "--utxoindex"),
        Some((name, value)) => !value.is_empty() && matches!(name,
            "--appdir" | "--listen" | "--rpclisten" | "--rpclisten-json" | "--rpclisten-borsh"
            | "--evm-rpc-listen" | "--outpeers" | "--async-threads" | "--ram-scale"),
    }
}

/// Called before Args can load a config file. The common private process
/// validation still checks every resolved endpoint and the absence of peers.
pub fn check_options(options: &[String]) -> Result<(), String> {
    if std::env::vars_os().any(|(k, _)| k.to_string_lossy().starts_with("KASPAD_") || k.to_string_lossy().starts_with("MISAKA_PAID_DEVNET_CLOCK"))
        || options.iter().any(|arg| !allowed(arg))
        || !["--archival", "--devnet", "--nologfiles"].iter().all(|flag| options.iter().any(|s| s == *flag))
    {
        return Err("isolated prefix accepts explicit archival loopback options only, without KASPAD overrides".into());
    }
    Ok(())
}

/// No user-supplied end score or alternate manifest. A normal paid node
/// continues to require check_isolated_exec_annex_binding().
pub fn require_audited_prefix(params: &Params) -> Result<u64, String> {
    use kaspa_consensus::model::stores::gc2_bootstrap::{has_audited_predecessor_v1, recovery};
    let profile = params.isolated_gc2_profile().ok_or("missing isolated P2 predecessor")?;
    let end = profile.isolated_prefix_end().ok_or("expected a bare isolated P2 EXEC annex")?;
    if !params.is_paid_devnet() || profile.manifest().version != 2
        || params.palw_fast_final600.is_some() || params.palw_tx_profile.is_some()
        || params.palw_exec_schedule.is_some() || params.palw_batch_auction.is_some()
        || profile.public_activation().is_some() || profile.public_minimal_activation().is_some()
        || !has_audited_predecessor_v1(profile) || recovery::using_pinned_generation(params)
    {
        return Err("prefix requires the exact four-DB P2 audit with no successor or recovery import".into());
    }
    params.validate_palw_v2().map_err(|e| e.to_string())?;
    Ok(end)
}

pub(super) fn create_archive(args: &Args, params: &Params, directory: &Path) -> Result<(), String> {
    require_audited_prefix(params)?;
    if !args.archival || !args.no_log_files || args.unsafe_rpc || args.reset_db || args.palw_verified_resync
        || args.rocksdb_wal_dir.is_some() || args.palw_exec_realtime || args.palw_producer_key.is_some()
        || args.palw_producer_bond.is_some() || args.palw_heartbeat_miner_address.is_some()
        || crate::daemon::get_app_dir_from_args(args) != directory
    {
        return Err("prefix requires an unused archive without workers, reset, resync or external WAL".into());
    }
    fresh_directory(directory)
}

fn fresh_directory(directory: &Path) -> Result<(), String> {
    let parent = directory.parent().ok_or("prefix needs an absolute canonical parent")?;
    if !directory.is_absolute() || directory.file_name().is_none() || parent.canonicalize().ok().as_deref() != Some(parent) {
        return Err("prefix needs an absolute canonical parent".into());
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(directory).map_err(|e| format!("cannot exclusively create fresh P2 prefix archive: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_has_no_config_worker_or_import_options() {
        for value in ["--configfile=path", "-C", "--unsaferpc", "--reset-db", "--palw-verified-resync",
            "--paid-exec-realtime", "--palw-producer-key=key", "--rocksdb-wal-dir=path", "--connect=localhost", "--appdir="] {
            assert!(!allowed(value), "{value}");
        }
        assert!(allowed("--archival") && allowed("--rpclisten-json=127.0.0.1:45100"));
        assert!(require_audited_prefix(&kaspa_consensus_core::config::params::DEVNET_PARAMS).is_err());
    }

    #[test]
    fn prefix_never_reopens_an_existing_archive_even_before_its_marker() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().canonicalize().unwrap();
        let new = parent.join("p2");
        assert!(fresh_directory(Path::new("relative")).is_err());
        fresh_directory(&new).unwrap();
        assert!(fresh_directory(&new).is_err());
        fs::write(new.join("record"), b"unchanged").unwrap();
        assert!(fresh_directory(&new).is_err());
        assert_eq!(fs::read(new.join("record")).unwrap(), b"unchanged");
        #[cfg(unix)]
        {
            let alias = parent.join("alias");
            std::os::unix::fs::symlink(&new, &alias).unwrap();
            assert!(fresh_directory(&alias.join("other")).is_err());
            assert!(!new.join("other").exists());
        }
    }
}
