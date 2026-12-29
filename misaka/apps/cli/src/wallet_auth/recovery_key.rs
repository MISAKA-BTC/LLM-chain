//! The registration station combines two strictly public exports. Recovery
//! custody is an offline operation with no ML seed or wallet input.
use super::{CliError, CliResult, Deserialize, KEY_PAIR_BYTES, Path, error};
use kaspa_hashes::blake2b_512_address_payload;
use misaka_pq_auth::account::recovery_key::Public;
use zeroize::Zeroizing;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MlExport<'a> {
    ok: bool,
    public_key: &'a str,
    public_key_bytes: usize,
    address_payload: &'a str,
    // Only the actual public key and its native owner are authoritative.
    #[serde(rename = "address")]
    _address: &'a str,
    #[serde(rename = "validator_id")]
    _validator_id: &'a str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoveryExport<'a> {
    slh_dsa_shake_256s_public_key: &'a str,
}

fn public_input(path: &Path) -> Result<Zeroizing<Vec<u8>>, CliError> {
    // Reject accidental raw private input without reflecting it in diagnostics.
    use std::io::Read;
    const MAX: usize = 16384;
    let mut data = Zeroizing::new(Vec::with_capacity(MAX + 1));
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let file = options.read(true).open(path).map_err(error)?;
    if !file.metadata().map_err(error)?.is_file() {
        return Err(error("expected a regular public export"));
    }
    file.take(MAX as u64 + 1).read_to_end(&mut data).map_err(error)?;
    if data.len() > MAX {
        return Err(error("public export too large"));
    }
    Ok(data)
}

pub(super) fn pair(ml: &Path, recovery: &Path, out: &str) -> CliResult {
    let a = public_input(ml)?;
    let b = public_input(recovery)?;
    let ml: MlExport<'_> = serde_json::from_slice(&a).map_err(|_| error("expected key pubkey JSON"))?;
    let slh: RecoveryExport<'_> = serde_json::from_slice(&b).map_err(|_| error("expected recovery-public JSON"))?;
    let mut keys = [0; KEY_PAIR_BYTES];
    let (spend, backup) = keys.split_at_mut(KEY_PAIR_BYTES - std::mem::size_of::<Public>());
    let pk = slh.slh_dsa_shake_256s_public_key;
    if !ml.ok
        || ml.public_key_bytes != spend.len()
        || ml.public_key.len() != 2 * spend.len()
        || pk.len() != 2 * backup.len()
        || faster_hex::hex_decode(ml.public_key.as_bytes(), spend).is_err()
        || faster_hex::hex_decode(pk.as_bytes(), backup).is_err()
        || faster_hex::hex_string(blake2b_512_address_payload(spend).as_byte_slice()) != ml.address_payload
    {
        return Err(error("invalid public key pair or ML owner"));
    }
    // This file contains only public keys. AccountPolicy::prepare and the
    // selected owner review still check generation, ownership and policy.
    crate::keys::write_key_file_0600(out, &keys)
}

#[cfg(unix)]
pub(super) mod custodian {
    use super::*;
    use kaspa_wallet_core::{
        encryption::{decrypt_xchacha20poly1305, encrypt_xchacha20poly1305},
        prelude::Secret,
    };
    use misaka_pq_auth::account::recovery_key::{self, PRIVATE_BYTES, Private};
    use std::{
        fs::{File, OpenOptions},
        io::Read,
        os::unix::fs::{MetadataExt, OpenOptionsExt},
    };

    fn private_dir(path: &Path) -> Result<File, CliError> {
        let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let dir = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(dir).map_err(error)?;
        let m = dir.metadata().map_err(error)?;
        if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o777 != 0o700 {
            return Err(error("recovery custodian requires its own directory at mode 0700"));
        }
        Ok(dir)
    }

    // Only accept the current wallet envelope. No plaintext or legacy
    // wallet fallback: recovery keys were never issued in either format.
    const SEALED: usize = 4 + 16 + 24 + PRIVATE_BYTES + 16;

    fn password() -> Result<Secret, CliError> {
        piped_key_password("recovery")
    }

    pub(crate) fn piped_key_password(purpose: &'static str) -> Result<Secret, CliError> {
        use std::os::{fd::AsFd, unix::fs::FileTypeExt};
        let pipe = File::from(std::io::stdin().as_fd().try_clone_to_owned().map_err(error)?);
        if !pipe.metadata().map_err(error)?.file_type().is_fifo() {
            return Err(error(format!("pipe an independent {purpose} password to stdin")));
        }
        const LIMIT: usize = 4096;
        let mut data = Zeroizing::new(Vec::with_capacity(LIMIT + 1));
        pipe.take(LIMIT as u64 + 1).read_to_end(&mut data).map_err(|_| error(format!("cannot read {purpose} password")))?;
        if data.len() > LIMIT || data.iter().all(u8::is_ascii_whitespace) {
            return Err(error(format!("expected a nonempty {purpose} password of at most 4096 bytes")));
        }
        Ok(Secret::new(std::mem::take(&mut *data)))
    }

    fn load(path: &Path, password: &Secret) -> Result<Private, CliError> {
        let _dir = private_dir(path)?;
        let mut file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).map_err(error)?;
        let m = file.metadata().map_err(error)?;
        if !m.is_file()
            || m.uid() != unsafe { libc::geteuid() }
            || m.mode() & 0o777 != 0o600
            || m.nlink() != 1
            || m.len() != SEALED as u64
        {
            return Err(error("expected a private, single-link encrypted recovery file at mode 0600"));
        }
        let mut bytes = Zeroizing::new([0u8; SEALED]);
        file.read_exact(&mut bytes[..]).map_err(error)?;
        if file.read(&mut Zeroizing::new([0u8; 1])[..]).map_err(error)? != 0 || !bytes.starts_with(b"KWE1") {
            return Err(error("expected a complete KWE1 recovery file"));
        }
        let plain = decrypt_xchacha20poly1305(&bytes[..], password).map_err(|_| error("cannot open recovery file"))?;
        let mut raw = Zeroizing::new([0u8; PRIVATE_BYTES]);
        if plain.as_ref().len() != PRIVATE_BYTES {
            return Err(error("wrong recovery key size"));
        }
        raw.copy_from_slice(plain.as_ref());
        Ok(raw)
    }

    fn export(pk: Public) -> CliResult {
        println!("{}", serde_json::json!({"slh_dsa_shake_256s_public_key":faster_hex::hex_string(&pk)}));
        Ok(())
    }

    fn check(key: &Private) -> Result<Public, CliError> {
        recovery_key::reopen(key).ok_or_else(|| error("invalid FIPS 205 key or mismatched public root"))
    }

    fn exact_copy(secret: &Private, restored: &Private) -> bool {
        secret[..] == restored[..]
    }

    fn save(out: &str, secret: &Private, expected: Public, password: &Secret) -> CliResult {
        use std::{io::Write, os::unix::fs::PermissionsExt};
        let path = Path::new(out);
        let dir = private_dir(path)?;
        let ciphertext = encrypt_xchacha20poly1305(&secret[..], password).map_err(|_| error("cannot seal recovery file"))?;
        if ciphertext.len() != SEALED || !ciphertext.starts_with(b"KWE1") {
            return Err(error("wallet returned an unexpected recovery envelope"));
        }
        // Even an interrupted temporary file contains only authenticated ciphertext.
        let mut stage = tempfile::NamedTempFile::new_in(path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")))
            .map_err(error)?;
        stage.as_file().set_permissions(std::fs::Permissions::from_mode(0o600)).map_err(error)?;
        stage.write_all(&ciphertext).map_err(error)?;
        stage.as_file().sync_all().map_err(error)?;
        stage.persist_noclobber(path).map_err(|_| error("refusing to replace or overwrite a recovery key"))?;
        dir.sync_all().map_err(error)?;
        let restored = load(path, password)?;
        if !exact_copy(secret, &restored) || check(&restored)? != expected {
            return Err(error("recovery copy differs from its original"));
        }
        export(expected)
    }

    pub(in crate::wallet_auth) fn generate(out: &str) -> CliResult {
        private_dir(Path::new(out))?;
        let password = password()?;
        let (pk, secret) = recovery_key::generate().ok_or_else(|| error("recovery entropy unavailable"))?;
        save(out, &secret, pk, &password)
    }

    pub(in crate::wallet_auth) fn backup(path: &Path, out: &str) -> CliResult {
        let a = private_dir(path)?.metadata().map_err(error)?;
        let b = private_dir(Path::new(out))?.metadata().map_err(error)?;
        if (a.dev(), a.ino()) == (b.dev(), b.ino()) {
            return Err(error("use a separate private backup directory"));
        }
        let password = password()?;
        let secret = load(path, &password)?;
        save(out, &secret, check(&secret)?, &password)
    }

    pub(in crate::wallet_auth) fn public(path: &Path) -> CliResult {
        export(check(&load(path, &password()?)?)?)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{
            fs,
            os::unix::fs::{PermissionsExt, symlink},
        };

        #[test]
        fn public_root_alone_cannot_validate_a_backup() {
            let original = Zeroizing::new([9; PRIVATE_BYTES]);
            let mut copy = original.clone();
            assert!(exact_copy(&original, &copy));
            copy[32] ^= 1; // SK.prf is not covered by the public root.
            assert!(!exact_copy(&original, &copy));
        }

        #[test]
        fn recovery_copy_rejects_aliases_wrong_mode_and_truncation() {
            let dir = tempfile::tempdir().unwrap();
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
            let path = dir.path().join("example");
            let alias = dir.path().join("alias");
            let password = Secret::from("only a fixture");
            let mut sealed = encrypt_xchacha20poly1305(&[0; PRIVATE_BYTES], &password).unwrap();
            crate::keys::write_key_file_0600(path.to_str().unwrap(), &sealed).unwrap();
            assert!(load(&path, &Secret::from("different")).is_err());
            sealed[SEALED - 1] ^= 1;
            fs::write(&path, &sealed).unwrap();
            assert!(load(&path, &password).is_err());
            sealed[SEALED - 1] ^= 1;
            fs::write(&path, &sealed).unwrap();
            assert!(load(&path, &password).is_ok());
            assert!(backup(&path, alias.to_str().unwrap()).is_err());
            symlink(&path, &alias).unwrap();
            assert!(load(&alias, &password).is_err());
            fs::hard_link(&path, dir.path().join("hard")).unwrap();
            assert!(load(&path, &password).is_err());
            fs::remove_file(dir.path().join("hard")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
            assert!(load(&path, &password).is_err());
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            fs::write(&path, &sealed[..SEALED - 1]).unwrap();
            assert!(load(&path, &password).is_err());
            fs::write(&path, [0; PRIVATE_BYTES]).unwrap();
            assert!(load(&path, &password).is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn two_public_exports_reopen_enrollment_without_joining_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("ml.json");
        let b = dir.path().join("slh.json");
        let out = dir.path().join("pair");
        let ml = [17; 2592];
        let slh = [31; 64];
        let owner = blake2b_512_address_payload(&ml);
        let mut ordinary = serde_json::json!({"ok":true,"public_key":faster_hex::hex_string(&ml),
            "public_key_bytes":ml.len(),"address_payload":faster_hex::hex_string(owner.as_byte_slice()),
            "address":"unused","validator_id":"unused"});
        let mut recovery = serde_json::json!({"slh_dsa_shake_256s_public_key":faster_hex::hex_string(&slh)});
        fs::write(&a, ordinary.to_string()).unwrap();
        fs::write(&b, recovery.to_string()).unwrap();
        let combine = || pair(&a, &b, out.to_str().unwrap());
        combine().unwrap();
        let keys = fs::read(&out).unwrap();
        assert_eq!(keys, [ml.as_slice(), slh.as_slice()].concat());
        let network = kaspa_hashes::Hash64::from_u64_word(1);
        assert!(misaka_pq_auth::account::AccountPolicy::prepare(network, owner, None, &keys, false).is_some());
        assert!(combine().is_err());
        fs::remove_file(&out).unwrap();
        assert!(pair(&b, &a, out.to_str().unwrap()).is_err());
        recovery["seed"] = serde_json::json!("rejected");
        fs::write(&b, recovery.to_string()).unwrap();
        assert!(combine().is_err());
        recovery.as_object_mut().unwrap().remove("seed");
        fs::write(&b, recovery.to_string()).unwrap();
        ordinary["address_payload"] = serde_json::json!("00".repeat(64));
        fs::write(&a, ordinary.to_string()).unwrap();
        assert!(combine().is_err());
        assert!(!out.exists());
    }
}
