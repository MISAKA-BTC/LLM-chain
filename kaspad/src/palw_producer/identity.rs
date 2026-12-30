//! Read the same producer identity at admission, startup and later panel reloads.
//! W10 stores the Genesis owner as 32 raw bytes for its TB1 duties. Never
//! create a second copy or reinterpret an ordinary validator's hex file.
use kaspa_consensus_core::config::params::Params;
use kaspa_pq_validator_core::{VALIDATOR_SEED_LEN, load_validator_seed};

pub(crate) fn load_seed(path: &str, bond: Option<&str>, params: &Params) -> Result<[u8; VALIDATOR_SEED_LEN], String> {
    #[cfg(unix)]
    if params.is_paid_devnet() && params.palw_tb1_direct.is_some() {
        use kaspa_consensus_core::{palw_mode_v2::PalwConsensusMode, palw_state_v2::PalwConsensusObjectV2};
        if let (Some(bond), PalwConsensusMode::ConsensusV2(bundle)) = (bond, &params.palw_consensus_mode) {
            let outpoint = super::parse_outpoint(bond)?;
            let mut owners = bundle.genesis_objects.iter().filter_map(|row| match row {
                PalwConsensusObjectV2::BondRegistered { bond: id, pubkey, .. } if id.0 == outpoint => Some(pubkey.as_slice()),
                _ => None,
            });
            if let Some(owner) = owners.next() {
                if owners.next().is_some() {
                    return Err("ambiguous direct Genesis producer bond".into());
                }
                return genesis_seed(path, owner);
            }
        }
    }
    #[cfg(not(unix))]
    let _ = (bond, params);
    load_validator_seed(path)
}

#[cfg(unix)]
fn genesis_seed(path: &str, owner: &[u8]) -> Result<[u8; VALIDATOR_SEED_LEN], String> {
    use kaspa_pq_validator_core::ValidatorKey;
    use std::{fs, os::unix::fs::MetadataExt, path::Path};
    use zeroize::Zeroizing;

    let meta = fs::symlink_metadata(path).map_err(|_| "missing Genesis producer key")?;
    // Preserve all existing hex syntax, including surrounding whitespace.
    // Raw custody keys use the same no-follow reader as the Holder.
    let seed = Zeroizing::new(if meta.len() == VALIDATOR_SEED_LEN as u64 {
        if !meta.is_file() || meta.nlink() != 1 || meta.mode() & 0o7777 != 0o600 || meta.uid() != unsafe { libc::geteuid() } {
            return Err("expected a private unshared Genesis owner key".into());
        }
        misaka_palw_remote::tb1_exposure::common_keys::read_key(Path::new(path)).map_err(|_| "cannot read direct Genesis owner key")?
    } else {
        load_validator_seed(path)?
    });
    if ValidatorKey::from_seed(*seed).public_key() != owner {
        return Err("producer key does not own the declared Genesis bond".into());
    }
    Ok(*seed)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use kaspa_pq_validator_core::ValidatorKey;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    #[test]
    fn direct_owner_seed_uses_registered_key_and_preserves_hex_syntax() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bond-0-owner.seed");
        let file = path.to_str().unwrap();
        let raw = [b'a'; VALIDATOR_SEED_LEN];
        let owner = ValidatorKey::from_seed(raw);
        let operator = ValidatorKey::from_seed([2; VALIDATOR_SEED_LEN]);
        fs::write(&path, raw).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(load_validator_seed(file).is_err());
        assert_eq!(genesis_seed(file, owner.public_key()).unwrap(), raw);
        assert!(genesis_seed(file, operator.public_key()).is_err());
        fs::write(&path, format!("  {}\r\n", "61".repeat(VALIDATOR_SEED_LEN))).unwrap();
        assert_eq!(genesis_seed(file, owner.public_key()).unwrap(), load_validator_seed(file).unwrap());
        assert!(genesis_seed(file, operator.public_key()).is_err());
        fs::write(&path, &raw[..31]).unwrap();
        assert!(genesis_seed(file, owner.public_key()).is_err());
    }

    #[test]
    fn direct_owner_seed_refuses_shared_files_and_links() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bond-1-owner.seed");
        let link = dir.path().join("link");
        let raw = [0xff; VALIDATOR_SEED_LEN];
        let owner = ValidatorKey::from_seed(raw);
        fs::write(&path, raw).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        assert!(genesis_seed(path.to_str().unwrap(), owner.public_key()).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&path, &link).unwrap();
        assert!(genesis_seed(link.to_str().unwrap(), owner.public_key()).is_err());
        fs::hard_link(&path, dir.path().join("second")).unwrap();
        assert!(genesis_seed(path.to_str().unwrap(), owner.public_key()).is_err());
    }
}
