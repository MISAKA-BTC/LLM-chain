//! Only public approvals. Never restore a journal or reserve a signing slot.
use super::*;
use misaka_palw_remote::tb1_exposure::resident_authority::enrollment::{FILE, ROLES};
use std::{
    fs::{File, OpenOptions},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    pub(super) approval: Hash64,
    pub(super) worker_exchange: PathBuf,
    pub(super) owner_exchange: PathBuf,
}

struct Pin {
    path: PathBuf,
    file: File,
    bytes: Vec<u8>,
}

impl Pin {
    fn open(path: &Path, limit: usize) -> io::Result<Self> {
        if !path.is_absolute() || path.canonicalize()?.as_os_str() != path.as_os_str() {
            return Err(invalid("expected canonical transfer material path"));
        }
        let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 || meta.len() > limit as u64 {
            return Err(invalid("expected one bounded public transfer record"));
        }
        let bytes = bounded_packet(path, limit)?.ok_or(io::ErrorKind::NotFound)?;
        let pin = Self { path: path.to_owned(), file, bytes };
        pin.check()?;
        Ok(pin)
    }

    fn check(&self) -> io::Result<()> {
        let old = self.file.metadata()?;
        let current = self.path.symlink_metadata()?;
        if !current.is_file()
            || current.nlink() != 1
            || (old.dev(), old.ino()) != (current.dev(), current.ino())
            || bounded_packet(&self.path, self.bytes.len())?.as_deref() != Some(self.bytes.as_slice())
        {
            return Err(invalid("transfer authority changed; reopen after review"));
        }
        Ok(())
    }
}

pub(super) struct Authority {
    pub(super) config: Config,
    pub(super) worker: Worker,
    pub(super) grant: Mandate,
    pins: Vec<Pin>,
}

impl Authority {
    pub(super) fn open(params: &Params, path: &Path) -> io::Result<Self> {
        let spec = Pin::open(path, 8192)?;
        let config: Config = serde_json::from_slice(&spec.bytes)?;
        let root = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        if root.parent().is_none() || root.file_name().is_some_and(|name| name == "exchange") {
            return Err(invalid("transfer needs its own public approval directory"));
        }
        for dir in [&config.worker_exchange, &config.owner_exchange] {
            if !dir.is_absolute() || dir.starts_with(root) || root.starts_with(dir) {
                return Err(invalid("separate transfer approvals from public mounts"));
            }
        }
        for name in [
            "owner-mode",
            "worker-mode",
            "common-87-keys",
            "resident-duty-owner-87.seed",
            "resident-duty-operator-87.seed",
            "ready-fee.seed",
        ] {
            match root.join(name).symlink_metadata() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                _ => return Err(invalid("transfer cannot share a signing directory")),
            }
        }
        let policy = Pin::open(&root.join(DUTY_KEY_POLICY_FILE), 65536)?;
        let signed: SignedDutyKeyPolicyV1 = serde_json::from_slice(&policy.bytes)?;
        let keys = signed.verify()?;
        let terms = signed.terms;
        terms.check_mainnet_schedule(params, terms.not_before_daa)?;
        let record = Pin::open(&root.join(FILE), 65536)?;
        let grant: Mandate = serde_json::from_slice(&record.bytes)?;
        grant.scope(&terms)?;
        if grant.id()? != config.approval || params.palw_tb1_generation.is_none_or(|r| !r.candidate_intent || r.id() != grant.rules) {
            return Err(invalid("transfer authority or generation rules differ"));
        }
        let mut pins = vec![spec, policy, record];
        for role in ROLES {
            let proof = Pin::open(&root.join(format!("role-intent-{role}.approval")), 2592 + 4627)?;
            grant.verify(role, &proof.bytes)?;
            pins.push(proof);
        }
        // Worker::open restores and writes signing records; only construct
        // the read-side view required by enrollment and check_live here.
        let worker = Worker {
            root: root.into(),
            journal: root.into(),
            params: params.clone(),
            id: terms.id()?,
            terms,
            keys,
            activation: None,
            intents: Vec::new(),
            role_cursor: 0,
            role_references: BTreeMap::new(),
        };
        let value = Self { config, worker, grant, pins };
        value.check_pins()?;
        Ok(value)
    }
    fn check_pins(&self) -> io::Result<()> {
        for pin in &self.pins {
            pin.check()?;
        }
        Ok(())
    }
    pub(super) fn check(&self) -> io::Result<()> {
        self.check_pins()?;
        for name in ["role-intent.stop", "duty-transfer.stop"] {
            match self.worker.root.join(name).symlink_metadata() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Ok(_) => return Err(io::ErrorKind::WouldBlock.into()),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approvals_are_pinned_to_contents_and_inode() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().canonicalize().unwrap().join("public");
        std::fs::write(&path, b"approved").unwrap();
        let pin = Pin::open(&path, 8).unwrap();
        assert!(Pin::open(&path, 7).is_err());
        std::fs::write(&path, b"replaced").unwrap();
        assert!(pin.check().is_err());
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"approved").unwrap();
        assert!(pin.check().is_err());
    }
}
