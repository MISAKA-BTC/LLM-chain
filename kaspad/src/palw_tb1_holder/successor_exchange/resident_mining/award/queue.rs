//! File protocol shared with paid_submission::selected_award::try_offer.
//! The producer sees only the parent file. Earlier durable grants count
//! after a crash even when that file was never made visible.
use kaspa_consensus_core::{Hash64, palw_state_v2::moe3_award::source_template_reference};
use serde_json::Value;
use std::{
    fs::{File, OpenOptions},
    io::{self, ErrorKind, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

fn invalid(reason: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, reason)
}

fn source_grant_name(genesis: Hash64, reservation: Hash64, index: u16) -> String {
    let mut key = blake2b_simd::State::new();
    key.update(b"MISAKA/producer/source-allowance/v1");
    key.update(genesis.as_byte_slice());
    key.update(reservation.as_byte_slice());
    format!(".source-{}-{index}.json", key.finalize().to_hex())
}

fn lock(directory: &Path) -> io::Result<Option<File>> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(directory)?;
    loop {
        // SAFETY: the descriptor is owned until all three installs finish.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(Some(file));
        }
        let error = io::Error::last_os_error();
        match error.kind() {
            ErrorKind::WouldBlock => return Ok(None),
            ErrorKind::Interrupted => continue,
            _ => return Err(error),
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    parent: Hash64,
    extra_data: String,
}

fn check(bytes: &[u8], genesis: Hash64, parent: Option<Hash64>, reservation: Option<Hash64>) -> io::Result<()> {
    if bytes.len() > 4096 {
        return Err(invalid("oversize producer source request"));
    }
    let source: Request = serde_json::from_slice(bytes)?;
    let job = source_template_reference(genesis, source.extra_data.as_bytes()).map_err(invalid)?;
    if source.parent == Hash64::default()
        || job.reservation == Hash64::default()
        || parent.is_some_and(|pin| pin != source.parent)
        || reservation.is_some_and(|pin| pin != job.reservation)
    {
        return Err(invalid("source request differs from the parent or reservation"));
    }
    Ok(())
}

// Only an absent regular child is an empty slot. A malformed record,
// dangling link or unreadable grant cannot create a new allowance.
fn occupied(
    path: &Path,
    genesis: Hash64,
    parent: Option<Hash64>,
    reservation: Option<Hash64>,
    request: &Value,
) -> io::Result<Option<bool>> {
    let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !file.metadata()?.is_file() {
        return Err(invalid("source request is not a regular file"));
    }
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes)?;
    check(&bytes, genesis, parent, reservation)?;
    Ok(Some(serde_json::from_slice::<Value>(&bytes)? == *request))
}

enum Slot {
    Retained(PathBuf),
    Free(PathBuf),
    Exhausted,
}

// A producer queue can live on a different volume. Keep the two charged
// slot digests in the payer journal before making the parent visible.
// Replacing or losing a queue cannot silently refresh a signed allowance.
fn mirror_name(path: &Path) -> io::Result<String> {
    let name = path.file_name().ok_or_else(|| invalid("missing source grant name"))?;
    Ok(format!("resident-award-slot-{}", blake2b_simd::blake2b(name.as_encoded_bytes()).to_hex()))
}

fn grant_digest(bytes: &[u8]) -> [u8; 64] {
    *blake2b_simd::blake2b(bytes).as_array()
}

fn check_mirror(journal: &Path, path: &Path) -> io::Result<()> {
    let Some(pin) = super::bounded_packet(&journal.join(mirror_name(path)?), 64)? else { return Ok(()) };
    let Some(bytes) = super::bounded_packet(path, 4096)? else { return Err(invalid("resident Award grant disappeared")) };
    if pin.as_slice() != grant_digest(&bytes).as_slice() {
        return Err(invalid("resident Award grant changed"));
    }
    Ok(())
}

fn grant(
    directory: &Path,
    journal: &Path,
    genesis: Hash64,
    reservation: Option<Hash64>,
    limit: u16,
    request: &Value,
) -> io::Result<Slot> {
    for index in 0..limit {
        let name = match reservation {
            Some(job) => source_grant_name(genesis, job, index),
            None => format!(".session-{genesis}-{index}.json"),
        };
        let path = directory.join(name);
        check_mirror(journal, &path)?;
        match occupied(&path, genesis, None, reservation, request)? {
            Some(true) => return Ok(Slot::Retained(path)),
            Some(false) => continue,
            None => return Ok(Slot::Free(path)),
        }
    }
    Ok(Slot::Exhausted)
}

pub(super) fn publish(
    directory: &Path,
    journal: &Path,
    genesis: Hash64,
    reservation: Hash64,
    parent: Hash64,
    limits: (u16, u16),
    request: &Value,
    current: impl Fn() -> io::Result<()>,
) -> io::Result<bool> {
    let (max_requests, session_max_requests) = limits;
    if max_requests == 0 || session_max_requests == 0 || genesis == Hash64::default() {
        return Err(invalid("missing finite source publication authority"));
    }
    let bytes = serde_json::to_vec(request)?;
    check(&bytes, genesis, Some(parent), Some(reservation))?;
    let Some(guard) = lock(directory)? else { return Ok(false) };
    let pinned = guard.metadata()?;
    let verify = || {
        current()?;
        let actual = directory.symlink_metadata()?;
        if (actual.dev(), actual.ino()) != (pinned.dev(), pinned.ino()) {
            return Err(invalid("source queue directory changed under lock"));
        }
        Ok(())
    };
    verify()?;
    let path = directory.join(format!("{parent}.json"));
    if let Some(same) = occupied(&path, genesis, Some(parent), None, request)? {
        if same {
            guard.sync_all()?;
            verify()?;
        }
        return Ok(same);
    }

    // Do not debit a session while a job is exhausted or vice versa.
    let session = grant(directory, journal, genesis, None, session_max_requests, request)?;
    if matches!(session, Slot::Exhausted) {
        return Ok(false);
    }
    let job = grant(directory, journal, genesis, Some(reservation), max_requests, request)?;
    if matches!(job, Slot::Exhausted) {
        return Ok(false);
    }
    for (index, slot) in [session, job, Slot::Free(path)].into_iter().enumerate() {
        let target = match slot {
            Slot::Retained(path) => path,
            Slot::Exhausted => return Ok(false),
            Slot::Free(target) => {
                let mut tmp = tempfile::NamedTempFile::new_in(directory)?;
                tmp.write_all(&bytes)?;
                tmp.as_file().sync_all()?;
                verify()?;
                match tmp.persist_noclobber(&target) {
                    Ok(_) => (),
                    Err(e) if e.error.kind() == ErrorKind::AlreadyExists => {
                        if occupied(&target, genesis, None, None, request)? != Some(true) {
                            return Ok(false);
                        }
                    }
                    Err(e) => return Err(e.error),
                }
                target
            }
        };
        guard.sync_all()?;
        if index < 2 {
            let raw = super::bounded_packet(&target, 4096)?.ok_or_else(|| invalid("source grant missing before publication"))?;
            if serde_json::from_slice::<Value>(&raw)? != *request {
                return Err(invalid("source grant changed before publication"));
            }
            super::retain_once(journal, &mirror_name(&target)?, &grant_digest(&raw))?;
        }
    }
    verify()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        palw_model_market_v1::moe2::award_reference::Moe2AwardReference, palw_state_v2::moe3_award::source_template_request_at,
    };
    use std::{fs, os::unix::fs::symlink};

    fn request(genesis: Hash64, reservation: Hash64, parent: Hash64) -> Value {
        let job = Moe2AwardReference {
            claim: Hash64::from_u64_word(11),
            attempt: [2; 32],
            close: Hash64::from_u64_word(3),
            slot: 4,
            reservation,
        };
        let extra = source_template_request_at(genesis, job, true);
        serde_json::json!({"parent":parent, "extraData":String::from_utf8(extra).unwrap()})
    }

    #[test]
    fn cli_source_grants_and_parent_pin_are_shared_across_resident_turns() {
        let dir = tempfile::tempdir().unwrap();
        let journal = tempfile::tempdir().unwrap();
        let genesis = Hash64::from_bytes([0x11; 64]);
        let job = Hash64::from_bytes([0x22; 64]);
        let h = Hash64::from_u64_word;
        let name = source_grant_name(genesis, job, 0);
        assert_eq!(
            name,
            ".source-72c311055132daaec49dd6e71cfb7d5997e9ea8d039ffbfadb7b66ccd3ce6a15c75748e9c41d456b6d224afa11187e1710404afca3e78b885dade1178e829511-0.json"
        );
        let offer = |job, parent| {
            publish(dir.path(), journal.path(), genesis, job, parent, (1, 2), &request(genesis, job, parent), || Ok(())).unwrap()
        };
        assert!(offer(job, h(1)));
        assert!(offer(job, h(1)));
        assert!(!offer(h(2), h(1)));
        assert!(!offer(job, h(2)));
        let bytes = serde_json::to_vec(&request(genesis, job, h(1))).unwrap();
        for file in [name, format!(".session-{genesis}-0.json"), format!("{}.json", h(1))] {
            assert_eq!(fs::read(dir.path().join(file)).unwrap(), bytes);
        }
        assert_eq!(dir.path().read_dir().unwrap().count(), 3);
        assert!(offer(h(2), h(2)));
        assert!(!offer(h(3), h(3)));
        assert_eq!(dir.path().read_dir().unwrap().count(), 6);
    }

    #[test]
    fn stale_publication_retains_both_kinds_of_partial_grants_without_recharging() {
        let h = Hash64::from_u64_word;
        let (genesis, job, parent) = (h(1), h(2), h(3));
        let packet = request(genesis, job, parent);
        for after_job in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let journal = tempfile::tempdir().unwrap();
            let session = dir.path().join(format!(".session-{genesis}-0.json"));
            let grant = dir.path().join(source_grant_name(genesis, job, 0));
            let stale = publish(dir.path(), journal.path(), genesis, job, parent, (1, 1), &packet, || {
                if session.exists() && grant.exists() == after_job {
                    return Err(ErrorKind::WouldBlock.into());
                }
                Ok(())
            });
            assert_eq!(stale.unwrap_err().kind(), ErrorKind::WouldBlock);
            assert!(session.is_file());
            assert_eq!(grant.exists(), after_job);
            assert!(!dir.path().join(format!("{parent}.json")).exists());
            assert!(
                !publish(dir.path(), journal.path(), genesis, job, h(4), (1, 1), &request(genesis, job, h(4)), || Ok(())).unwrap()
            );
            assert!(publish(dir.path(), journal.path(), genesis, job, parent, (1, 1), &packet, || Ok(())).unwrap());
            assert_eq!(dir.path().read_dir().unwrap().count(), 3);
        }
    }

    #[test]
    fn competing_install_never_replaces_the_parent_or_reissues_a_partial_grant() {
        let dir = tempfile::tempdir().unwrap();
        let journal = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let (genesis, job, parent) = (h(1), h(2), h(3));
        let path = dir.path().join(format!("{parent}.json"));
        let winner = request(genesis, h(4), parent);
        let packet = request(genesis, job, parent);
        let grant = dir.path().join(source_grant_name(genesis, job, 0));
        let accepted = publish(dir.path(), journal.path(), genesis, job, parent, (1, 1), &packet, || {
            if grant.is_file() && !path.exists() {
                fs::write(&path, serde_json::to_vec(&winner)?)?;
            }
            Ok(())
        })
        .unwrap();
        assert!(!accepted);
        assert_eq!(fs::read(&path).unwrap(), serde_json::to_vec(&winner).unwrap());
        assert_eq!(fs::read(&grant).unwrap(), serde_json::to_vec(&packet).unwrap());
        // Like CLI try_offer, a matching parent is already published.
        // Never debit a new grant on behalf of an existing publication.
        assert!(publish(dir.path(), journal.path(), genesis, h(4), parent, (1, 1), &winner, || Ok(())).unwrap());
        assert_eq!(dir.path().read_dir().unwrap().count(), 3);
    }

    #[test]
    fn lost_producer_queue_never_refreshes_payer_allowance() {
        let journal = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let (genesis, job) = (h(1), h(2));
        let submit =
            |dir: &Path, parent| publish(dir, journal.path(), genesis, job, parent, (2, 2), &request(genesis, job, parent), || Ok(()));
        let first = tempfile::tempdir().unwrap();
        assert!(submit(first.path(), h(3)).unwrap());
        let replacement = tempfile::tempdir().unwrap();
        assert_eq!(submit(replacement.path(), h(4)).unwrap_err().kind(), ErrorKind::InvalidData);
        assert!(replacement.path().read_dir().unwrap().next().is_none());
        let original = first.path().join(source_grant_name(genesis, job, 0));
        fs::write(&original, serde_json::to_vec(&request(genesis, job, h(7))).unwrap()).unwrap();
        assert_eq!(submit(first.path(), h(4)).unwrap_err().kind(), ErrorKind::InvalidData);
        assert!(!first.path().join(format!("{}.json", h(4))).exists());
    }

    #[test]
    fn busy_directory_and_invalid_grants_never_create_a_request() {
        let dir = tempfile::tempdir().unwrap();
        let journal = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let (genesis, job, parent) = (h(1), h(2), h(3));
        let packet = request(genesis, job, parent);
        let offer = || publish(dir.path(), journal.path(), genesis, job, parent, (2, 2), &packet, || Ok(()));
        let held = lock(dir.path()).unwrap().unwrap();
        assert!(!offer().unwrap());
        drop(held);
        assert!(publish(dir.path(), journal.path(), genesis, h(9), parent, (2, 2), &packet, || Ok(())).is_err());
        assert!(publish(dir.path(), journal.path(), genesis, job, h(9), (2, 2), &packet, || Ok(())).is_err());
        assert!(publish(dir.path(), journal.path(), genesis, job, parent, (0, 2), &packet, || Ok(())).is_err());
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
        let grant = dir.path().join(source_grant_name(genesis, job, 0));
        symlink("missing", &grant).unwrap();
        assert!(offer().is_err());
        fs::remove_file(&grant).unwrap();
        fs::write(&grant, [b' '; 4097]).unwrap();
        assert!(offer().is_err());
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }
}
