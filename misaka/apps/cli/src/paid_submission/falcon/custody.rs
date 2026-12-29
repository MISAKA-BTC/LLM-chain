//! Offline storage only. Registration and spending still verify the key
//! against the selected account or its dual management approval.
use super::{CliError, CliResult, Public, SECRET_SIZE, WalletKey, error};
use crate::wallet_auth::piped_key_password;
use kaspa_wallet_core::{
    encryption::{decrypt_xchacha20poly1305, encrypt_xchacha20poly1305},
    prelude::Secret,
};
use std::{
    fs::{self, File, Metadata, OpenOptions, Permissions},
    io::{Read, Write},
    os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
};
use zeroize::Zeroizing;

const SEALED: usize = 4 + 16 + 24 + SECRET_SIZE + 16;

fn parent(path: &Path) -> &Path {
    path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

fn same(a: &Metadata, b: &Metadata) -> bool {
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

fn directory(path: &Path, private: bool) -> Result<File, CliError> {
    let dir = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(parent(path)).map_err(error)?;
    let m = dir.metadata().map_err(error)?;
    if private && (m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o7777 != 0o700) {
        return Err(error("KWE1 requires an owned private directory at mode 0700"));
    }
    Ok(dir)
}

fn fresh(path: &Path, private: bool) -> Result<File, CliError> {
    let dir = directory(path, private)?;
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(dir),
        _ => Err(error("refusing to reuse or replace a Falcon key path")),
    }
}

pub(super) struct Source<'a> {
    path: &'a Path,
    file: File,
    directory: Option<File>,
}

impl<'a> Source<'a> {
    pub(super) fn open(path: &'a Path, encrypted: bool, other_inputs: &[&Path]) -> Result<Self, CliError> {
        let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).map_err(error)?;
        let m = file.metadata().map_err(error)?;
        let sealed = m.len() == SEALED as u64;
        if !sealed && (encrypted || m.len() != SECRET_SIZE as u64) {
            return Err(error("unexpected Falcon key format or length"));
        }
        let source = Self { path, file, directory: sealed.then(|| directory(path, true)).transpose()? };
        source.check()?;
        let mut prefix = Zeroizing::new([0u8; 4]);
        source.file.read_exact_at(&mut prefix[..], 0).map_err(error)?;
        if sealed != (&prefix[..] == b"KWE1") {
            return Err(error("Falcon key header and length disagree"));
        }
        for input in other_inputs {
            match fs::metadata(input) {
                Ok(entry) if same(&m, &entry) => {
                    return Err(error("Falcon secret must be separate from all other inputs and outputs"));
                }
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(error(e)),
                _ => (),
            }
        }
        Ok(source)
    }

    fn check(&self) -> CliResult {
        let m = self.file.metadata().map_err(error)?;
        let expected = if self.directory.is_some() { SEALED } else { SECRET_SIZE };
        if !m.is_file()
            || m.uid() != unsafe { libc::geteuid() }
            || m.mode() & 0o7777 != 0o600
            || m.nlink() != 1
            || m.len() != expected as u64
            || !same(&m, &fs::symlink_metadata(self.path).map_err(error)?)
        {
            return Err(error("expected an owned single-link regular Falcon key file at mode 0600"));
        }
        if let Some(held) = &self.directory {
            if !same(&held.metadata().map_err(error)?, &directory(self.path, true)?.metadata().map_err(error)?) {
                return Err(error("Falcon key directory changed"));
            }
        }
        Ok(())
    }

    pub(super) fn unlock(self) -> Result<WalletKey, CliError> {
        let secret = self.directory.is_some().then(|| piped_key_password("Falcon")).transpose()?;
        self.load(secret.as_ref())
    }

    fn load(mut self, password: Option<&Secret>) -> Result<WalletKey, CliError> {
        self.check()?;
        let sealed = self.directory.is_some();
        let mut bytes = Zeroizing::new(vec![0u8; if sealed { SEALED } else { SECRET_SIZE }]);
        self.file.read_exact(&mut bytes).map_err(error)?;
        if self.file.read(&mut Zeroizing::new([0u8; 1])[..]).map_err(error)? != 0 {
            return Err(error("trailing Falcon key data"));
        }
        self.check()?;
        let raw = if sealed {
            // The shared wallet reader also knows legacy formats. Never
            // downgrade an encrypted Falcon file to a legacy wallet or raw key.
            if !bytes.starts_with(b"KWE1") {
                return Err(error("expected an authenticated KWE1 Falcon key"));
            }
            let password = password.ok_or_else(|| error("encrypted Falcon key requires a piped password"))?;
            let plain = decrypt_xchacha20poly1305(&bytes, password).map_err(|_| error("cannot open encrypted Falcon key"))?;
            if plain.as_ref().len() != SECRET_SIZE {
                return Err(error("wrong decrypted Falcon key length"));
            }
            Zeroizing::new(plain.as_ref().to_vec())
        } else {
            bytes
        };
        let key = WalletKey::open(raw).ok_or_else(|| error("invalid Falcon secret"))?;
        self.check()?;
        Ok(key)
    }
}

fn check_public(key: &WalletKey, expected: Option<&str>) -> CliResult {
    if let Some(hex) = expected {
        let hex = hex.strip_prefix("0x").unwrap_or(hex);
        let mut public = [0; std::mem::size_of::<Public>()];
        if hex.len() != public.len() * 2 || faster_hex::hex_decode(hex.as_bytes(), &mut public).is_err() || &public != key.public() {
            return Err(error("Falcon key does not match the expected public key"));
        }
    }
    Ok(())
}

fn show(key: &WalletKey) -> CliResult {
    println!("{}", faster_hex::hex_string(key.public()));
    Ok(())
}

fn save(out: &Path, dir: &File, key: &WalletKey, password: Option<&Secret>) -> CliResult {
    let encrypted = password.is_some();
    let ciphertext = password
        .map(|pw| {
            let data = encrypt_xchacha20poly1305(key.secret_for_storage(), pw).map_err(|_| error("cannot seal Falcon key"))?;
            if data.len() != SEALED || !data.starts_with(b"KWE1") {
                return Err(error("unexpected wallet encryption envelope"));
            }
            Ok::<_, CliError>(data)
        })
        .transpose()?;
    let data = ciphertext.as_deref().unwrap_or_else(|| key.secret_for_storage());
    let pinned = dir.metadata().map_err(error)?;
    let check = || {
        if !same(&pinned, &directory(out, encrypted)?.metadata().map_err(error)?) {
            return Err(error("Falcon output directory changed"));
        }
        Ok(())
    };
    check()?;
    let mut stage = tempfile::NamedTempFile::new_in(parent(out)).map_err(error)?;
    stage.as_file().set_permissions(Permissions::from_mode(0o600)).map_err(error)?;
    check()?;
    let m = stage.as_file().metadata().map_err(error)?;
    if m.nlink() != 1
        || m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o7777 != 0o600
        || !same(&m, &fs::symlink_metadata(stage.path()).map_err(error)?)
    {
        return Err(error("Falcon key staging file is not private"));
    }
    stage.write_all(data).map_err(error)?;
    stage.as_file().sync_all().map_err(error)?;
    let current = fs::symlink_metadata(stage.path()).map_err(error)?;
    if !same(&m, &current) || current.len() != data.len() as u64 || current.nlink() != 1 || current.mode() & 0o7777 != 0o600 {
        return Err(error("Falcon staged key changed"));
    }
    let mut bytes = Zeroizing::new(vec![0; data.len()]);
    stage.as_file().read_exact_at(&mut bytes, 0).map_err(error)?;
    if bytes.as_slice() != data {
        return Err(error("Falcon staged bytes differ from the original"));
    }
    drop(bytes);
    check()?;
    let file = stage.persist_noclobber(out).map_err(|_| error("refusing to overwrite a Falcon key"))?;
    dir.sync_all().map_err(error)?;
    let copy = Source::open(out, encrypted, &[])?;
    if !same(&file.metadata().map_err(error)?, &copy.file.metadata().map_err(error)?) {
        return Err(error("published Falcon key changed"));
    }
    let restored = copy.load(password)?;
    check()?;
    if restored.public() != key.public() || restored.secret_for_storage() != key.secret_for_storage() {
        return Err(error("Falcon key readback differs from its original"));
    }
    Ok(())
}

pub(super) fn generate(out: &Path, encrypted: bool) -> CliResult {
    let dir = fresh(out, encrypted)?;
    let password = encrypted.then(|| piped_key_password("Falcon")).transpose()?;
    let key = WalletKey::generate().ok_or_else(|| error("Falcon key generation failed"))?;
    save(out, &dir, &key, password.as_ref())?;
    show(&key)
}

pub(super) fn inspect(path: &Path, expected: Option<&str>) -> CliResult {
    let key = Source::open(path, false, &[])?.unlock()?;
    check_public(&key, expected)?;
    show(&key)
}

pub(super) fn copy(path: &Path, out: &Path, expected: Option<&str>, restore: bool) -> CliResult {
    copy_with(path, out, expected, restore, || piped_key_password("Falcon"))
}

fn copy_with(
    path: &Path,
    out: &Path,
    expected: Option<&str>,
    restore: bool,
    password: impl FnOnce() -> Result<Secret, CliError>,
) -> CliResult {
    if restore && expected.is_none() {
        return Err(error("restore requires the original public key"));
    }
    let source = Source::open(path, restore, &[])?;
    let dir = fresh(out, true)?;
    if same(&fs::metadata(parent(path)).map_err(error)?, &dir.metadata().map_err(error)?) {
        return Err(error("use a separate private directory for the Falcon backup or restoration"));
    }
    let password = password()?;
    let key = source.load(Some(&password))?;
    check_public(&key, expected)?;
    save(out, &dir, &key, Some(&password))?;
    show(&key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn home() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), Permissions::from_mode(0o700)).unwrap();
        dir
    }

    #[test]
    fn custody_refuses_alias_replacement_truncation_and_permission_drift_before_unlocking() {
        let home = home();
        let path = home.path().join("key");
        let alias = home.path().join("alias");
        fs::write(&path, vec![0x59; SECRET_SIZE]).unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
        let original = Source::open(&path, false, &[]).unwrap();
        assert!(Source::open(&path, true, &[]).is_err());
        assert!(Source::open(&path, false, &[&path]).is_err());
        assert!(fresh(&path, true).is_err());
        symlink(&path, &alias).unwrap();
        assert!(Source::open(&alias, false, &[]).is_err());
        assert!(Source::open(&path, false, &[&alias]).is_err());
        fs::remove_file(&alias).unwrap();
        fs::hard_link(&path, &alias).unwrap();
        assert!(Source::open(&path, false, &[]).is_err());
        fs::remove_file(&alias).unwrap();
        fs::rename(&path, &alias).unwrap();
        fs::copy(&alias, &path).unwrap();
        assert!(original.check().is_err());
        fs::set_permissions(&path, Permissions::from_mode(0o640)).unwrap();
        assert!(Source::open(&path, false, &[]).is_err());
        fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
        let mut fake = vec![0; SEALED];
        fs::write(&path, &fake).unwrap();
        assert!(Source::open(&path, false, &[]).is_err());
        fake[..4].copy_from_slice(b"KWE1");
        fs::write(&path, &fake[..SECRET_SIZE]).unwrap();
        assert!(Source::open(&path, false, &[]).is_err());
        fs::write(&path, &fake).unwrap();
        assert!(Source::open(&path, false, &[]).unwrap().load(None).is_err());
        fs::set_permissions(home.path(), Permissions::from_mode(0o755)).unwrap();
        assert!(Source::open(&path, false, &[]).is_err());
        fs::write(&path, vec![0x59; SECRET_SIZE]).unwrap();
        assert!(Source::open(&path, false, &[]).is_ok());
    }

    #[test]
    fn raw_falcon_backup_and_encrypted_restore_check_public_identity_and_preserve_every_original() {
        let (a, b, c) = (home(), home(), home());
        let raw = a.path().join("key");
        let backup = b.path().join("key");
        let restored = c.path().join("key");
        let key = WalletKey::generate().unwrap();
        let expected = faster_hex::hex_string(key.public());
        let password = || Ok(Secret::new(b"fixture only\n".to_vec()));
        save(&raw, &fresh(&raw, false).unwrap(), &key, None).unwrap();
        assert_eq!(Source::open(&raw, false, &[]).unwrap().unlock().unwrap().public(), key.public());
        assert!(copy_with(&raw, &a.path().join("./dup"), None, false, || panic!("same directory")).is_err());
        assert!(copy_with(&raw, &backup, Some(&expected), true, || panic!("raw restore")).is_err());
        let alias = c.path().join("link");
        symlink(a.path(), &alias).unwrap();
        assert!(copy_with(&raw, &alias.join("copy"), None, false, || panic!("directory alias")).is_err());
        copy_with(&raw, &backup, Some(&expected), false, password).unwrap();
        let sealed = fs::read(&backup).unwrap();
        assert!(sealed.starts_with(b"KWE1") && sealed.len() == SEALED);
        assert!(copy_with(&raw, &backup, None, false, || panic!("overwrite")).is_err());
        assert!(copy_with(&backup, &restored, None, true, || panic!("missing public pin")).is_err());
        assert!(copy_with(&backup, &restored, Some(&expected), true, || Ok(Secret::new(b"wrong".to_vec()))).is_err());
        assert!(copy_with(&backup, &restored, Some(&"00".repeat(897)), true, password).is_err());
        assert!(!restored.exists());
        copy_with(&backup, &restored, Some(&expected), true, password).unwrap();
        let actual = Source::open(&restored, true, &[]).unwrap().load(Some(&password().unwrap())).unwrap();
        assert!(actual.secret_for_storage() == key.secret_for_storage());
        assert!(Source::open(&raw, false, &[]).unwrap().unlock().unwrap().secret_for_storage() == key.secret_for_storage());
        assert_eq!(fs::read(&backup).unwrap(), sealed);
        let mut altered = fs::read(&restored).unwrap();
        assert_ne!(altered, sealed);
        altered[SEALED - 1] ^= 1;
        fs::write(&restored, altered).unwrap();
        assert!(Source::open(&restored, false, &[]).unwrap().load(Some(&password().unwrap())).is_err());
    }
}
