//! A private append-only file with two durable head records. Publication
//! of the primary head is the point of no return. A reader never guesses
//! whether a partial payload is safe by parsing a prefix of that payload.
use super::*;
use std::io::{Seek, SeekFrom};
use std::sync::Mutex;

pub(super) const DIR: &str = ".job-resources-v1";
pub(super) const LINK: &str = ".job-resources-data-v1";
const LOG: &str = "events";
const HEAD: &str = "head";
pub(super) const CONFIRMED: &str = ".job-resources-confirmed-v1";
const MAX_EVENT: usize = state::MAX_ROW + 16 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Head {
    end: u64,
    tip: Hash64,
}

fn hash(parts: &[&[u8]]) -> Hash64 {
    let mut h = blake2b_simd::State::new();
    h.update(b"MISAKA/job-ledger/v1");
    for part in parts {
        h.update(part);
    }
    Hash64::from_bytes(*h.finalize().as_array())
}

fn regular(path: &Path, write: bool) -> io::Result<File> {
    let file = OpenOptions::new().read(true).write(write).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.mode() & 0o077 != 0 || meta.uid() != unsafe { libc::geteuid() } {
        return Err(invalid());
    }
    Ok(file)
}

fn exists(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn identity(file: &File) -> io::Result<(u64, u64)> {
    let m = file.metadata()?;
    Ok((m.dev(), m.ino()))
}

fn verify_file(root: &Path, dir: &File, data: &File) -> io::Result<()> {
    let path = root.join(DIR);
    let id = identity(data)?;
    if identity(dir)? != identity(&existing(&path)?)? || data.metadata()?.nlink() != 2
        || identity(&regular(&path.join(LOG), false)?)? != id || identity(&regular(&root.join(LINK), false)?)? != id
    {
        return Err(invalid());
    }
    Ok(())
}

fn initial(data: &mut File) -> io::Result<Head> {
    data.rewind()?;
    let mut nonce = [0u8; 64];
    data.read_exact(&mut nonce)?;
    Ok(Head { end: 64, tip: hash(&[b"start", &nonce]) })
}

impl Head {
    fn next(self, event: &[u8]) -> io::Result<Self> {
        if !(1..=MAX_EVENT).contains(&event.len()) {
            return Err(invalid());
        }
        let end = self.end.checked_add(4 + event.len() as u64).ok_or_else(invalid)?;
        Ok(Self { end, tip: hash(&[b"event", self.tip.as_byte_slice(), &end.to_le_bytes(), event]) })
    }
    fn encode(self, seed: Head) -> Vec<u8> {
        let mut body = self.end.to_le_bytes().to_vec();
        body.extend_from_slice(self.tip.as_byte_slice());
        let tag = hash(&[b"head", seed.tip.as_byte_slice(), &body]);
        body.extend_from_slice(tag.as_byte_slice());
        body
    }
    fn read(path: &Path, seed: Head) -> io::Result<Self> {
        let mut file = regular(path, false)?;
        let mut raw = [0u8; 136];
        if file.metadata()?.len() != raw.len() as u64 {
            return Err(invalid());
        }
        file.read_exact(&mut raw)?;
        let head = Self {
            end: u64::from_le_bytes(raw[..8].try_into().map_err(|_| invalid())?),
            tip: Hash64::from_bytes(raw[8..72].try_into().map_err(|_| invalid())?),
        };
        if head.end < seed.end || head.encode(seed).as_slice() != raw.as_slice() {
            return Err(invalid());
        }
        Ok(head)
    }
    fn write(self, path: &Path, label: &str, seed: Head) -> io::Result<()> {
        // A stopped publisher may leave a temporary file. Keep it inside
        // the Job directory so it cannot be mistaken for a wallet record
        // during standalone-to-shared inventory migration.
        let scratch = if label == CONFIRMED { path.join(DIR) } else { path.to_owned() };
        let mut tmp = tempfile::NamedTempFile::new_in(&scratch)?;
        tmp.write_all(&self.encode(seed))?;
        tmp.as_file().sync_all()?;
        tmp.persist(path.join(label)).map_err(|e| e.error)?;
        existing(path)?.sync_all()?;
        if label == CONFIRMED {
            existing(&scratch)?.sync_all()?;
        }
        Ok(())
    }
}

// Cache only verified records. The offset and chain digest are read from
// the volume for every request. Metadata may invalidate but cannot
// authorize a cached revision. There are no negative cache entries.
type Stamp = (i64, i64, u64);
fn stamp(data: &File) -> io::Result<Stamp> {
    let m = data.metadata()?;
    Ok((m.ctime(), m.ctime_nsec(), m.len()))
}

struct Cache {
    file: File,
    head: Head,
    state: State,
    stamp: Stamp,
}
static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn replay(root: &Path, data: &mut File, cache: &mut Option<Cache>) -> io::Result<(Head, Head)> {
    let path = root.join(DIR);
    let seed = initial(data)?;
    let confirmed = Head::read(&root.join(CONFIRMED), seed)?;
    let current = Head::read(&path.join(HEAD), seed)?;
    if confirmed.end > current.end || current.end > data.metadata()?.len() {
        return Err(invalid());
    }
    let observed = stamp(data)?;
    if let Some(c) = cache.as_ref()
        && identity(&c.file)? == identity(data)?
        && (c.head.end > current.end || c.head.end == current.end && c.head != current)
    {
        return Err(invalid());
    }
    let mut c = match cache.take() {
        Some(c) if identity(&c.file)? == identity(data)? && confirmed == current
            && (c.stamp == observed || observed.2 > c.stamp.2 && current.end > c.head.end) => c,
        _ => Cache { head: seed, file: data.try_clone()?, state: State::default(), stamp: observed },
    };
    data.seek(SeekFrom::Start(c.head.end))?;
    while c.head.end < current.end {
        let mut size = [0; 4];
        data.read_exact(&mut size)?;
        let n = u32::from_le_bytes(size) as usize;
        if !(1..=MAX_EVENT).contains(&n) || n as u64 + 4 > current.end - c.head.end {
            return Err(invalid());
        }
        let mut payload = vec![0; n];
        data.read_exact(&mut payload)?;
        let next = c.head.next(&payload)?;
        if next.end > confirmed.end && (c.head != confirmed || next != current) {
            return Err(invalid());
        }
        let event: Event = borsh::from_slice(&payload)?;
        c.state.apply(event)?;
        c.head = next;
    }
    if c.head != current || confirmed.end == current.end && confirmed != current {
        return Err(invalid());
    }
    c.stamp = observed;
    *cache = Some(c);
    Ok((current, confirmed))
}

pub(super) fn inspect<T>(root: &Path, check: impl FnOnce(&State) -> io::Result<T>) -> io::Result<T> {
    let path = root.join(DIR);
    if !exists(&path)? {
        if exists(&root.join(LINK))? || exists(&root.join(CONFIRMED))? {
            return Err(invalid());
        }
        return check(&State::default());
    }
    let dir = existing(&path)?;
    let mut data = regular(&path.join(LOG), false)?;
    verify_file(root, &dir, &data)?;
    let mut cache = CACHE.lock().map_err(|_| invalid())?;
    replay(root, &mut data, &mut cache)?;
    let result = check(&cache.as_ref().ok_or_else(invalid)?.state)?;
    verify_file(root, &dir, &data)?;
    Ok(result)
}

pub(super) struct Store {
    root: PathBuf,
    dir: File,
    file: File,
    seed: Head,
    head: Head,
    stamp: Stamp,
}

impl Store {
    pub fn open(root: &Path) -> io::Result<Self> {
        let path = root.join(DIR);
        let link = root.join(LINK);
        if !exists(&path)? && (exists(&link)? || exists(&root.join(CONFIRMED))?) {
            return Err(invalid());
        }
        let dir = private(&path)?;
        shared::lock(&dir, libc::LOCK_EX)?;
        let events = path.join(LOG);
        if !exists(&events)? {
            if exists(&link)? || exists(&path.join(HEAD))? || exists(&root.join(CONFIRMED))? {
                return Err(invalid());
            }
            let mut tmp = tempfile::NamedTempFile::new_in(&path)?;
            let mut nonce = [0; 64];
            File::open("/dev/urandom")?.read_exact(&mut nonce)?;
            tmp.write_all(&nonce)?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(&events).map_err(|e| e.error)?;
            dir.sync_all()?;
        }
        let mut file = regular(&events, true)?;
        let seed = initial(&mut file)?;
        if !exists(&link)? {
            // A stopped initialization can only have the empty header.
            if file.metadata()?.len() != seed.end || file.metadata()?.nlink() != 1 {
                return Err(invalid());
            }
            for (parent, label) in [(path.as_path(), HEAD), (root, CONFIRMED)] {
                if !exists(&parent.join(label))? {
                    seed.write(parent, label, seed)?;
                }
            }
            fs::hard_link(&events, &link)?;
        }
        existing(root)?.sync_all()?;
        verify_file(root, &dir, &file)?;
        let mut cache = CACHE.lock().map_err(|_| invalid())?;
        let (head, confirmed) = replay(root, &mut file, &mut cache)?;
        drop(cache);
        dir.sync_all()?;
        if head != confirmed {
            head.write(root, CONFIRMED, seed)?;
        }
        if file.metadata()?.len() > head.end {
            // No successful publication can have returned for this tail.
            file.set_len(head.end)?;
            file.sync_all()?;
        }
        let stamp = stamp(&file)?;
        Ok(Self { root: root.into(), file, dir, seed, head, stamp })
    }

    pub fn check(&self) -> io::Result<()> {
        verify_file(&self.root, &self.dir, &self.file)?;
        let path = self.root.join(DIR);
        if Head::read(&path.join(HEAD), self.seed)? != self.head
            || Head::read(&self.root.join(CONFIRMED), self.seed)? != self.head
            || stamp(&self.file)? != self.stamp || self.stamp.2 != self.head.end
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn append(&mut self, event: &Event) -> io::Result<()> {
        self.check()?;
        let bytes = borsh::to_vec(event)?;
        let next = self.head.next(&bytes)?;
        self.file.seek(SeekFrom::Start(self.head.end))?;
        self.file.write_all(&(bytes.len() as u32).to_le_bytes())?;
        self.file.write_all(&bytes)?;
        self.file.sync_all()?;
        let path = self.root.join(DIR);
        verify_file(&self.root, &self.dir, &self.file)?;
        next.write(&path, HEAD, self.seed)?;
        next.write(&self.root, CONFIRMED, self.seed)?;
        self.head = next;
        self.stamp = stamp(&self.file)?;
        self.check()
    }
}
