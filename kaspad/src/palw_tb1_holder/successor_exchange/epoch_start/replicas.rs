//! Public, authenticated originals only. Two pre-provisioned filesystems,
//! each with its own bounded worker. A stalled mount must never hold the
//! exchange mutex or prevent reading the other copy.
use super::super::{duty_keys::startup::Original, funding::bounded_packet, retain_once};
use kaspa_consensus_core::Hash64;
use serde::Deserialize;
use std::{
    fs::{self, File},
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    thread::JoinHandle,
    time::{Duration, Instant},
};

const FILE: &str = "tb1-start-stores-v1.json";
const PIN: &str = "tb1-start-stores-v1.pin";
const MAX: usize = 20 * 1024;
const FORKS: usize = 4;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Site {
    directory: PathBuf,
    device: u64,
    inode: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    version: u16,
    genesis: Hash64,
    first_generation: u64,
    generations: u16,
    sites: [Site; 2],
}

fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}

impl Site {
    fn check(&self) -> io::Result<()> {
        let m = fs::symlink_metadata(&self.directory)?;
        if !m.is_dir() || m.dev() != self.device || m.ino() != self.inode || self.directory.canonicalize()? != self.directory {
            return Err(invalid("changed TB1 start store"));
        }
        Ok(())
    }

    fn access(&self, generation: u64, original: &[u8], write: bool) -> io::Result<Vec<u8>> {
        self.check()?;
        if original.is_empty() || original.len() > MAX {
            return Err(invalid("invalid TB1 start replica size"));
        }
        // Never replace a previous branch. Only reuse the exact public record.
        let mut vacant = None;
        for fork in 0..FORKS {
            let name = format!("tb1-start-v1-{generation}-{fork}");
            match bounded_packet(&self.directory.join(&name), MAX) {
                Ok(Some(bytes)) if bytes == original => {
                    if write {
                        File::open(&self.directory)?.sync_all()?
                    }
                    self.check()?;
                    return Ok(bytes);
                }
                Ok(None) if vacant.is_none() => vacant = Some(name),
                _ => (),
            }
        }
        if !write {
            return Err(invalid("no matching TB1 start replica"));
        }
        let name = vacant.ok_or_else(|| invalid("occupied TB1 start replica slots"))?;
        self.check()?;
        retain_once(&self.directory, &name, original)?;
        let stored = bounded_packet(&self.directory.join(name), MAX)?.ok_or(io::ErrorKind::WouldBlock)?;
        self.check()?;
        if stored != original {
            return Err(invalid("changed TB1 start replica"));
        }
        Ok(stored)
    }
}

struct Lane {
    site: Site,
    running: Option<(bool, JoinHandle<io::Result<Vec<u8>>>)>,
    saved: Option<Vec<u8>>,
    retry: Option<Instant>,
}

impl Lane {
    fn poll(&mut self, original: &Original, write: bool) -> io::Result<Option<Vec<u8>>> {
        if write && self.saved.as_deref() == Some(original.record.as_slice()) {
            return Ok(self.saved.clone());
        }
        if self.running.as_ref().is_some_and(|(_, t)| !t.is_finished()) {
            return Ok(None);
        }
        if let Some((was_write, task)) = self.running.take() {
            match task.join().map_err(|_| invalid("TB1 start store worker stopped"))? {
                Ok(bytes) if was_write == write && bytes == original.record => {
                    if write {
                        kaspa_core::debug!(
                            "[palw-tb1-holder] durable public start replica generation={} device={}",
                            original.generation,
                            self.site.device
                        );
                        self.saved = Some(bytes.clone())
                    }
                    return Ok(Some(bytes));
                }
                Ok(_) => (),
                Err(e) => {
                    self.retry = Some(Instant::now());
                    return Err(e);
                }
            }
        }
        if self.retry.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            return Ok(None);
        }
        let site = self.site.clone();
        let record = original.record.clone();
        let generation = original.generation;
        self.running = Some((
            write,
            std::thread::Builder::new().name("tb1-start-store".into()).spawn(move || site.access(generation, &record, write))?,
        ));
        Ok(None)
    }
}

pub(in super::super) struct Stores {
    first: u64,
    end: u64,
    lanes: [Lane; 2],
}

impl Stores {
    pub(in super::super) fn open(root: &Path, genesis: Hash64, pin: bool) -> io::Result<Option<Self>> {
        let prior = bounded_packet(&root.join(PIN), 64)?;
        let Some(bytes) = bounded_packet(&root.join(FILE), 8192)? else {
            if prior.is_some() {
                return Err(invalid("missing pinned TB1 start stores"));
            }
            return Ok(None);
        };
        let config: Config = serde_json::from_slice(&bytes)?;
        let digest = blake2b_simd::blake2b(&bytes);
        let root = root.canonicalize()?;
        let [a, b] = &config.sites;
        if config.version != 1
            || config.genesis != genesis
            || !(1..=256).contains(&config.generations)
            || a.device == b.device
            || a.directory.starts_with(&b.directory)
            || b.directory.starts_with(&a.directory)
            || config.sites.iter().any(|site| {
                !site.directory.is_absolute()
                    || site.directory.starts_with(&root)
                    || root.starts_with(&site.directory)
                    || site.inode == 0
            })
            || prior.as_deref().is_some_and(|old| old != digest.as_bytes())
        {
            return Err(invalid("invalid TB1 start store configuration or pin"));
        }
        let end = config
            .first_generation
            .checked_add(u64::from(config.generations))
            .ok_or_else(|| invalid("TB1 store generation overflow"))?;
        if pin {
            retain_once(&root, PIN, digest.as_bytes())?
        }
        Ok(Some(Self {
            first: config.first_generation,
            end,
            lanes: config.sites.map(|site| Lane { site, running: None, saved: None, retry: None }),
        }))
    }

    /// Predecessor phase needs both independently durable copies. In the
    /// start window a single exact replica suffices. Neither supplies authority.
    pub(in super::super) fn poll(&mut self, original: &Original, write: bool) -> io::Result<Option<Vec<u8>>> {
        if !(self.first..self.end).contains(&original.generation) {
            return Err(invalid("TB1 start store outside configured range"));
        }
        let mut copies = 0;
        let mut packet = None;
        let mut error = None;
        for lane in &mut self.lanes {
            match lane.poll(original, write) {
                Ok(Some(bytes)) if bytes == original.record && bytes.ends_with(&original.packet) => {
                    copies += 1;
                    packet = Some(bytes[bytes.len() - original.packet.len()..].to_vec());
                }
                Ok(_) => (),
                Err(e) => error = Some(e),
            }
        }
        if copies == 2 || (!write && copies == 1) {
            if !write {
                kaspa_core::debug!(
                    "[palw-tb1-holder] verified restored TB1 start generation={} copies={}",
                    original.generation,
                    copies
                );
            }
            return Ok(packet);
        }
        if let Some(e) = error {
            return Err(e);
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(root: &Path) -> Site {
        let m = root.metadata().unwrap();
        Site { directory: root.canonicalize().unwrap(), device: m.dev(), inode: m.ino() }
    }

    #[test]
    fn archive_reopens_only_matching_original_and_never_replaces_another_branch() {
        let dir = tempfile::tempdir().unwrap();
        let store = site(dir.path());
        for fork in 0..FORKS {
            let record = vec![fork as u8; 80];
            assert!(store.access(2, &record, false).is_err());
            assert_eq!(store.access(2, &record, true).unwrap(), record);
            assert_eq!(store.access(2, &record, true).unwrap(), record);
        }
        assert!(store.access(2, b"overflow", true).is_err());
        assert!(store.access(3, &[0; 80], false).is_err());
        assert_eq!(store.access(2, &[0; 80], false).unwrap(), vec![0; 80]);
    }

    #[test]
    fn archive_refuses_substitution_oversize_and_changed_mount() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = site(dir.path());
        let original = b"selected";
        let path = dir.path().join("tb1-start-v1-8-0");
        store.access(8, original, true).unwrap();
        fs::write(&path, b"replaced").unwrap();
        assert!(store.access(8, original, false).is_err());
        assert!(store.access(8, &vec![0; MAX + 1], true).is_err());
        fs::write(&path, original).unwrap();
        store.inode += 1;
        assert!(store.access(8, original, false).is_err());
    }

    #[test]
    fn two_paths_on_the_same_device_are_not_independent_stores() {
        let dir = tempfile::tempdir().unwrap();
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let genesis = Hash64::from_u64_word(1);
        let row = |folder: &Path| serde_json::json!({"directory":folder.canonicalize().unwrap(),"device":9,"inode":1});
        let settings = serde_json::json!({"version":1,"genesis":genesis,"first_generation":1,"generations":6,
            "sites":[row(first.path()),row(second.path())]});
        fs::write(dir.path().join(FILE), serde_json::to_vec(&settings).unwrap()).unwrap();
        assert!(Stores::open(dir.path(), genesis, false).is_err());
        assert!(!dir.path().join(PIN).exists());
    }

    #[test]
    fn restart_cannot_drop_or_change_a_pinned_replica_policy() {
        let root = tempfile::tempdir().unwrap();
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let genesis = Hash64::from_u64_word(21);
        let mut config = serde_json::json!({"version":1, "genesis":genesis, "first_generation":4, "generations":9,
            "sites":[{"directory":a.path().canonicalize().unwrap(),"device":1,"inode":5},
                     {"directory":b.path().canonicalize().unwrap(),"device":2,"inode":6}]});
        assert!(Stores::open(root.path(), genesis, false).unwrap().is_none());
        let file = root.path().join(FILE);
        fs::write(&file, serde_json::to_vec(&config).unwrap()).unwrap();
        assert!(Stores::open(root.path(), genesis, true).unwrap().is_some());
        assert!(Stores::open(root.path(), Hash64::default(), false).is_err());
        config["generations"] = serde_json::json!(10);
        fs::write(&file, serde_json::to_vec(&config).unwrap()).unwrap();
        assert!(Stores::open(root.path(), genesis, false).is_err());
        fs::remove_file(file).unwrap();
        assert!(Stores::open(root.path(), genesis, false).is_err());
    }

    fn completed(site: Site, write: bool, result: io::Result<Vec<u8>>) -> Lane {
        let task = std::thread::spawn(move || result);
        while !task.is_finished() {
            std::thread::yield_now()
        }
        Lane { site, running: Some((write, task)), saved: None, retry: None }
    }

    #[test]
    fn incomplete_copy_is_not_prepared_but_one_exact_replica_can_restore() {
        let dir = tempfile::tempdir().unwrap();
        let packet = b"body".to_vec();
        let record = b"certified-body".to_vec();
        let original = Original { seat: 0, generation: 2, packet: packet.clone(), record: record.clone() };
        let mut stores = Stores {
            first: 1,
            end: 3,
            lanes: [
                completed(site(dir.path()), true, Ok(record.clone())),
                completed(site(dir.path()), true, Err(io::ErrorKind::NotFound.into())),
            ],
        };
        assert!(stores.poll(&original, true).is_err());
        stores.lanes =
            [completed(site(dir.path()), false, Err(io::ErrorKind::NotFound.into())), completed(site(dir.path()), false, Ok(record))];
        assert_eq!(stores.poll(&original, false).unwrap(), Some(packet));
        stores.end = 2;
        assert!(stores.poll(&original, false).is_err());
    }

    #[test]
    fn a_write_completion_is_not_a_fresh_recovery_read() {
        let dir = tempfile::tempdir().unwrap();
        let original = Original { seat: 2, generation: 5, packet: vec![1], record: vec![2, 1] };
        let mut lane = completed(site(dir.path()), true, Ok(original.record.clone()));
        assert_eq!(lane.poll(&original, false).unwrap(), None);
        let (write, task) = lane.running.take().unwrap();
        assert!(!write);
        assert!(task.join().unwrap().is_err());
    }
}
