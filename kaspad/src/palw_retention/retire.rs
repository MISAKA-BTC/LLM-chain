//! One bounded transaction per local capture group. The marker records an
//! interrupted scan, never permission to delete. Restart retires only the
//! marker, with zero credit, and must scan and authorize surviving files anew.
use super::*;
use std::{
    fs,
    io::{self, Write},
    sync::MutexGuard,
};

static RETIRE: Mutex<()> = Mutex::new(());
const MAGIC: &[u8; 4] = b"RGC1";
const SIZE: usize = 4 + 64 + 1 + 8;

pub(super) struct Intent {
    _serial: MutexGuard<'static, ()>,
    path: PathBuf,
    before: Option<u64>,
}

fn marker(dir: &Path, claim: Hash64) -> PathBuf {
    dir.join(format!("{claim}.gc-intent"))
}

fn clear(path: &Path) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    // Persist the completed unlink (or cancellation) before dropping intent.
    sync_retained_directory(dir)?;
    fs::remove_file(path)?;
    sync_retained_directory(dir)
}

pub(super) fn recover(path: &Path, claim: Hash64) -> io::Result<()> {
    let _serial = RETIRE.lock().map_err(|_| io::ErrorKind::Other)?;
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if !meta.is_file() || !(SIZE as u64..=SIZE as u64 + 17).contains(&meta.len()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut buf = [0; SIZE];
    std::io::Read::read_exact(&mut fs::File::open(path)?, &mut buf)?;
    if &buf[..4] != MAGIC || &buf[4..68] != claim.as_byte_slice() || !(1..=2).contains(&buf[68]) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    clear(path)
}

impl Intent {
    pub(super) fn prepare(row: &RetainedClaimV1) -> io::Result<Option<Self>> {
        if row.files.is_empty() {
            return Ok(None);
        }
        let dir = row.files[0].path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        if row.files.len() > 2 || row.files.iter().any(|f| f.path.parent() != Some(dir)) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let serial = RETIRE.lock().map_err(|_| io::ErrorKind::Other)?;
        let path = marker(dir, row.claim);
        let mut tmp = tempfile::Builder::new().prefix(&format!("{}.gc-", row.claim)).suffix(".partial").tempfile_in(dir)?;
        tmp.write_all(MAGIC)?;
        tmp.write_all(row.claim.as_byte_slice())?;
        tmp.write_all(&[row.files.len() as u8])?;
        tmp.write_all(&row.bytes.to_le_bytes())?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(&path).map_err(|e| e.error)?;
        sync_retained_directory(dir)?;
        Ok(Some(Self { _serial: serial, path, before: volume_space_v1(dir).map(|v| v.0) }))
    }
    pub(super) fn cancel(self) -> io::Result<()> {
        clear(&self.path)
    }

    // Keep one fixed-size local result per directory. It has no authority
    // over the next pass. A torn suffix remains an interrupted intent.
    pub(super) fn finish(self, success: bool, allocated: u64) -> io::Result<()> {
        let dir = self.path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        sync_retained_directory(dir)?;
        let observed = measured(allocated, self.before, volume_space_v1(dir).map(|v| v.0));
        let mut file = fs::OpenOptions::new().append(true).open(&self.path)?;
        file.write_all(&[u8::from(success)])?;
        file.write_all(&allocated.to_le_bytes())?;
        file.write_all(&observed.to_le_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&self.path, dir.join(".retention-gc-last-v1"))?;
        sync_retained_directory(dir)
    }
}

pub(super) fn measured(bytes: u64, before: Option<u64>, after: Option<u64>) -> u64 {
    before.zip(after).map_or(0, |(b, a)| bytes.min(a.saturating_sub(b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_intent_never_authorizes_a_replacement_or_credits_missing_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word(93001);
        let path = dir.path().join(format!("{id}.material"));
        let scan = || scan_retention_v1(dir.path(), std::time::SystemTime::now()).unwrap().0;
        fs::write(&path, b"first").unwrap();
        let rows = scan();
        let interrupted = Intent::prepare(&rows[0]).unwrap().unwrap();
        assert!(marker(dir.path(), id).exists());
        drop(interrupted);
        fs::write(&path, b"second").unwrap();
        let again = scan();
        assert!(!marker(dir.path(), id).exists());
        assert_eq!(prune_retained_claims_v1(&rows, vec![0], |_| Ok(false)), (0, 0));
        assert_eq!(prune_retained_claims_v1(&again, vec![0], |_| Ok(true)), (0, 0));
        assert_eq!(fs::read(&path).unwrap(), b"second");
        let interrupted = Intent::prepare(&again[0]).unwrap().unwrap();
        fs::remove_file(&path).unwrap();
        drop(interrupted);
        assert!(scan().is_empty());
        assert!(!marker(dir.path(), id).exists());
        assert_eq!(prune_retained_claims_v1(&again, vec![0], |_| Ok(false)), (0, 0));
    }

    #[test]
    fn range_reader_and_changed_ledger_veto_retirement_until_fresh_recheck() {
        use kaspa_consensus_core::palw_backend::PalwOriginalCaptureReaderV1;
        let dir = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word(93002);
        let path = dir.path().join(format!("{id}.material"));
        fs::write(&path, b"capture").unwrap();
        let rows = scan_retention_v1(dir.path(), std::time::SystemTime::now()).unwrap().0;
        let reader = Arc::new(RetainedReader::open_v1(&path).unwrap());
        let backend = reader.clone();
        drop(reader);
        assert_eq!(prune_retained_claims_v1(&rows, vec![0], |_| panic!("active reader")), (0, 0));
        assert_eq!(backend.read_v1(0, 7).unwrap(), b"capture");
        drop(backend);
        let mut inventory = ReclaimInventory::default();
        let result = prune_guarded(
            &rows,
            vec![0],
            |_| GcCheck::Oracle(Ok((false, Some((id, 42)), "clear"))),
            &mut inventory,
            |cut, claim, _| {
                assert_eq!(cut, Some((id, 42)));
                assert_eq!(claim, id);
                assert!(marker(dir.path(), id).exists());
                Err(io::ErrorKind::WouldBlock.into())
            },
        );
        assert_eq!(result, (0, 0));
        assert!(path.exists());
        assert_eq!(inventory.pending_groups, 1);
        assert_eq!(prune_retained_claims_v1(&rows, vec![0], |_| Ok(false)).0, 1);
    }

    #[cfg(unix)]
    #[test]
    fn two_claims_release_only_the_last_link_after_appeal_and_reorg() {
        let dir = tempfile::tempdir().unwrap();
        let [a, b] = [93003, 93004].map(Hash64::from_u64_word);
        let path = |id: Hash64| dir.path().join(format!("{id}.material"));
        let scan = || scan_retention_v1(dir.path(), std::time::SystemTime::now()).unwrap().0;
        fs::write(path(a), [51; 65536]).unwrap();
        fs::hard_link(path(a), path(b)).unwrap();
        let rows = scan();
        assert_eq!(prune_retained_claims_v1(&rows, vec![0, 1], |r| Ok(r.claim == b)), (1, 0));
        assert_eq!(fs::read(path(b)).unwrap(), vec![51; 65536]);
        let rows = scan();
        let pending = Intent::prepare(&rows[0]).unwrap().unwrap();
        drop(pending);
        let rows = scan();
        assert_eq!(prune_retained_claims_v1(&rows, vec![0], |_| Ok(true)), (0, 0));
        let allocated = unlink_allocation(&fs::metadata(path(b)).unwrap());
        assert_eq!(prune_retained_claims_v1(&rows, vec![0], |_| Ok(false)), (1, allocated));
        assert_eq!(prune_retained_claims_v1(&rows, vec![0], |_| Ok(false)), (0, 0));
    }

    #[test]
    fn reclaim_is_bounded_by_both_last_link_and_observed_headroom() {
        assert_eq!(measured(50, Some(10), Some(30)), 20);
        assert_eq!(measured(50, Some(10), Some(100)), 50);
        assert_eq!(measured(50, Some(10), Some(9)), 0);
        assert_eq!(measured(50, None, Some(10)), 0);
        assert_eq!(measured(0, Some(0), Some(10)), 0);
    }
}

#[test]
fn panel_duty_refresh_protects_both_janitors_through_last_owner() {
    let [a, b] = [93010, 93011].map(Hash64::from_u64_word);
    let mut duties = PanelPins::default();
    duties.insert(a);
    duties.replace(&[a, b].into());
    let mut other = PanelPins::default();
    other.insert(a);
    duties.replace(&[b].into());
    let pinned = |id| ACTIVE_ATTEMPT_PUBLICATIONS.lock().unwrap().contains_key(&id);
    assert!(pinned(a) && pinned(b));
    drop(other);
    assert!(!pinned(a) && pinned(b));
    drop(duties);
    assert!(!pinned(b));
}
