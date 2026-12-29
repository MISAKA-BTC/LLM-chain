//! A retained distribution pair is evidence only. Never restore an issuer,
//! grant a lease or infer an approval from a retry file.
use super::super::{ManifestV1, companion, review};
use super::*;
use kaspa_consensus_core::config::gc2_input::sha256_reader;
use std::sync::atomic::Ordering;

pub(super) const RETRY: &str = "retry-v1-";
const PAIR: &str = "conflicting-manifest-";

// Last completed custody scan. Before the first scan this is unknown.
// Counts describe retained files, separately from the in-memory queue.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(in super::super) struct RetryStatus {
    unfinished: usize,
    needs_original_intent: usize,
    needs_original_intent_or_independent_distribution: usize,
}

fn body(file: &File) -> io::Result<Vec<u8>> {
    let mut raw = Vec::new();
    file.take(4097).read_to_end(&mut raw)?;
    if raw.len() > 4096 {
        return Err(invalid("distribution conflict original exceeds its local bound"));
    }
    Ok(raw)
}

fn retry_file(path: &Path) -> io::Result<File> {
    let file = File::open(path)?;
    private(&file, path)?;
    file.try_lock().map_err(io::Error::from)?;
    Ok(file)
}

// The old release can reopen as a held reader after distribution advances.
// Check a real retained pair, never just the existence of a retry name.
pub(in super::super) fn retained_pair(dir: &Path, prior: ManifestV1) -> io::Result<bool> {
    let mut failure = None;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let label = entry.file_name();
        let Some(label) = label.to_str() else { continue };
        let name = label.strip_prefix(RETRY).or_else(|| label.strip_prefix(DATA)).unwrap_or(label);
        if !name.starts_with(PAIR) || !entry.file_type()?.is_file() {
            continue;
        }
        let check = || -> io::Result<()> {
            let path = entry.path();
            let file = File::open(&path)?;
            mounted::same(&file, &path)?;
            let pair = body(&file)?;
            review::conflict_pair(prior, name, &pair)?;
            if label.starts_with(RETRY) {
                // A full retry copy can identify the stopped reader even
                // when no intent was durable. It never authorizes a save.
                private(&file, &path)?;
            } else if label != name {
                let pending = Pending::new(dir, name, &[&pair])?;
                private(&file, &path)?;
                if !regular(&pending.intent)? {
                    return Err(unavailable("missing original distribution incident intent"));
                }
                let intent = File::open(&pending.intent)?;
                intent.try_lock_shared().map_err(io::Error::from)?;
                private(&intent, &pending.intent)?;
                compare(&intent, &[&pending.digest], false)?;
                private(&intent, &pending.intent)?;
            }
            mounted::same(&file, &path)
        };
        match check() {
            Ok(()) => return Ok(true),
            Err(e) => {
                failure.get_or_insert(e);
            }
        }
    }
    failure.map_or(Ok(false), Err)
}

impl Guard {
    // Called under the ordinary stop writer. A busy intent or failed stage
    // must not leave the only complete copy in the process retry queue.
    pub(in super::super) fn persist_distribution(&self, name: &str, pair: &[u8]) -> io::Result<bool> {
        let path = self.evidence.join(format!("{RETRY}{name}"));
        match self.persist_stop(name, &[pair]) {
            Ok(fresh) => {
                self.retire_copy(&path, name, pair)?;
                Ok(fresh)
            }
            Err(error) => {
                self.check_directory()?;
                let marker = self.evidence.join("stopped-v1");
                if !self.is_held() || !regular(&marker)? || !self.same_marker(&marker)? {
                    return Err(unavailable("missing stopped owner for a pending conflict"));
                }
                let mut file = match File::options().read(true).write(true).create_new(true).open(&path) {
                    Ok(file) => file,
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists && regular(&path)? => {
                        File::options().read(true).append(true).open(&path)?
                    }
                    Err(e) => return Err(e),
                };
                file.try_lock().map_err(io::Error::from)?;
                private(&file, &path)?;
                file.rewind()?;
                compare(&file, &[pair], true)?;
                file.sync_all()?;
                File::open(&self.evidence)?.sync_all()?;
                private(&file, &path)?;
                self.check_directory()?;
                Err(error)
            }
        }
    }

    fn retire_copy(&self, path: &Path, name: &str, pair: &[u8]) -> io::Result<()> {
        if !regular(path)? {
            return Ok(());
        }
        self.check_directory()?;
        let copy = retry_file(path)?;
        compare(&copy, &[pair], false)?;
        let pending = Pending::new(&self.evidence, name, &[pair])?;
        let original = File::open(&pending.original)?;
        mounted::same(&original, &pending.original)?;
        compare(&original, &[pair], false)?;
        original.sync_all()?;
        let directory = File::open(&self.evidence)?;
        directory.sync_all()?;
        if regular(&pending.intent)? || regular(&pending.data)? {
            return Err(unavailable("distribution conflict publication remains incomplete"));
        }
        self.check_directory()?;
        private(&copy, path)?;
        mounted::same(&original, &pending.original)?;
        fs::remove_file(path)?;
        directory.sync_all()?;
        self.check_directory()
    }

    pub(in super::super) fn check_stopped_owner(&self) -> io::Result<()> {
        self.check_directory()?;
        self.manifest.check_pins(self.release, self.operator)?;
        let path = self.evidence.join(companion::OWNER);
        let marker = self.evidence.join("stopped-v1");
        if !self.is_held()
            || regular(&self.evidence.join(super::super::HEALTHY))?
            || !regular(&marker)?
            || !self.same_marker(&marker)?
            || !regular(&path)?
        {
            return Err(unavailable("pending conflict belongs to another stopped issuer"));
        }
        let owner = File::open(&path)?;
        self.remember_issuer(&owner)?;
        if ManifestV1::decode(&body(&owner)?)? != self.manifest {
            return Err(invalid("pending conflict has another owner"));
        }
        mounted::same(&owner, &path)?;
        self.check_directory()
    }

    // The live writer latches custody loss when even its intent could not
    // be reserved. A copy must not erase that fact across a restart, even
    // when another incident has already been made durable.
    pub(in super::super) fn conflict_without_intent(&self, label: &str) -> io::Result<bool> {
        let Some(name) = label.strip_prefix(RETRY).or_else(|| label.strip_prefix(DATA)) else { return Ok(false) };
        Ok(name.starts_with(PAIR) && !regular(&self.evidence.join(format!("{INTENT}{name}")))? && !regular(&self.evidence.join(name))?)
    }

    // During cold adoption the factory additionally requires the approved
    // original's exact length and digest before finishing an existing save.
    pub(in super::super) fn finish_distribution(&self, name: &str, approved: Option<(&str, u64)>) -> io::Result<()> {
        if !name.starts_with(PAIR) || !review::valid_cause(name) {
            return Err(invalid("noncanonical distribution incident name"));
        }
        if approved.is_none() && !self.published.load(Ordering::Acquire) {
            return Err(unavailable("distribution retry awaits the verified stopped owner"));
        }
        let _writer = self.writers.try_write().map_err(|_| unavailable("distribution writer active"))?;
        self.check_stopped_owner()?;
        let copy_path = self.evidence.join(format!("{RETRY}{name}"));
        let (source, pending) = self.incident_path(name)?;
        let has_copy = regular(&copy_path)?;
        if !pending && regular(&self.evidence.join(format!("{DATA}{name}")))? {
            return Err(unavailable("restore the original intent for this incomplete distribution save"));
        }
        if !has_copy && !pending {
            return Ok(());
        }
        if !pending && !regular(&source)? {
            return Err(unavailable("restore the original intent or independently reobserve the rejected distribution"));
        }
        let path = if has_copy { &copy_path } else { &source };
        if !regular(path)? {
            return Err(unavailable("missing retained conflict pair"));
        }
        let file = if has_copy { retry_file(path)? } else { File::open(path)? };
        mounted::same(&file, path)?;
        let pair = body(&file)?;
        review::conflict_pair(self.manifest, name, &pair)?;
        if let Some((digest, length)) = approved
            && (pair.len() as u64 != length || sha256_reader(pair.as_slice())? != digest)
        {
            return Err(invalid("retained conflict differs from the approved original"));
        }
        mounted::same(&file, path)?;
        let save = Pending::new(&self.evidence, name, &[&pair])?;
        if pending {
            // Never manufacture a missing intent from a file on disk.
            let intent = save.begin(self, true)?;
            self.check_stopped_owner()?;
            if !regular(&save.original)? {
                save.publish(self, &[&pair])?;
            }
            let original = File::open(&save.original)?;
            mounted::same(&original, &save.original)?;
            compare(&original, &[&pair], false)?;
            save.finish(self, &intent, &original)?;
        }
        drop(file);
        self.check_stopped_owner()?;
        self.retire_copy(&copy_path, name, &pair)?;
        self.reviewing(review::Progress::Originals);
        Ok(())
    }

    pub(in super::super) fn resume_distributions(&self) -> io::Result<()> {
        if !self.is_held() || !self.published.load(Ordering::Acquire) {
            return Ok(());
        }
        self.clock.lock().map_err(|_| unavailable("conflict retry status unavailable"))?.retry_status = None;
        self.check_directory()?;
        let mut status = RetryStatus::default();
        let mut failure = None;
        for entry in fs::read_dir(&self.evidence)? {
            let entry = entry?;
            let label = entry.file_name();
            let Some(label) = label.to_str() else { continue };
            let Some(name) = label.strip_prefix(RETRY).or_else(|| label.strip_prefix(INTENT)).or_else(|| label.strip_prefix(DATA))
            else {
                continue;
            };
            if !name.starts_with(PAIR) {
                continue;
            }
            let copy = self.evidence.join(format!("{RETRY}{name}"));
            let intent = self.evidence.join(format!("{INTENT}{name}"));
            // Inspect each incident once, even across an interrupted link.
            if !label.starts_with(RETRY) && fs::symlink_metadata(&copy).is_ok()
                || label.starts_with(DATA) && fs::symlink_metadata(&intent).is_ok()
            {
                continue;
            }
            if let Err(error) = self.finish_distribution(name, None) {
                status.unfinished += 1;
                if matches!(regular(&intent), Ok(false)) {
                    if matches!(regular(&self.evidence.join(format!("{DATA}{name}"))), Ok(true)) {
                        status.needs_original_intent += 1;
                    } else if matches!(regular(&self.evidence.join(name)), Ok(false)) {
                        status.needs_original_intent_or_independent_distribution += 1;
                    }
                }
                failure.get_or_insert(error);
            }
        }
        self.check_directory()?;
        self.clock.lock().map_err(|_| unavailable("conflict retry status unavailable"))?.retry_status = Some(status);
        if let Some(error) = failure {
            self.reviewing(review::Progress::IncompleteOriginal);
            return Err(error);
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::super::{Input, Observation, idle, open_guard, tests::local};
    use super::*;
    use kaspa_database::utils::get_kaspa_tempdir;

    fn incident(guard: &Guard, delta: u64) -> (String, ManifestV1, Vec<u8>, Pending) {
        let rejected = ManifestV1 { expires_ms: guard.manifest.expires_ms + delta, ..guard.manifest };
        let name = format!("{PAIR}{}", rejected.digest().unwrap());
        let pair = borsh::to_vec(&(guard.manifest, rejected)).unwrap();
        let pending = Pending::new(&guard.evidence, &name, &[&pair]).unwrap();
        (name, rejected, pair, pending)
    }

    #[test]
    fn restart_retries_the_exact_busy_conflict_after_distribution_advances_without_reviving_the_issuer() {
        let d = get_kaspa_tempdir();
        let outside = get_kaspa_tempdir();
        let mut g = local(d.path());
        g.source = outside.path().join("channel");
        g.seal(true).unwrap();
        g.publish_companion().unwrap();
        g.published.store(true, Ordering::Release);
        g.mark_stopped().unwrap();
        let (name, rejected, pair, pending) = incident(&g, 1);
        let copy = g.evidence.join(format!("{RETRY}{name}"));
        let prior = g.manifest;
        let release = g.release;
        let input = Input {
            manifest: g.source.clone(),
            operator_digest: g.operator,
            evidence: g.evidence.clone(),
            recovery_review: None,
            recovery_history: Vec::new(),
            notice_archive: None,
        };
        fs::write(&input.manifest, borsh::to_vec(&rejected).unwrap()).unwrap();
        let busy = pending.begin(&g, false).unwrap();
        g.clock.lock().unwrap().last_check = None;
        assert!(g.observe_idle().is_err());
        assert_eq!(fs::read(&copy).unwrap(), pair);
        assert!(!pending.original.exists() && !pending.data.exists());
        drop(g);
        drop(busy);
        assert_eq!(idle::for_start(&input, release).unwrap(), (prior, true));
        let next = ManifestV1 { generation: prior.generation + 1, previous: release.digest, ..prior };
        fs::write(&input.manifest, borsh::to_vec(&next).unwrap()).unwrap();
        assert_eq!(idle::for_start(&input, release).unwrap(), (prior, true));
        let reader = open_guard(&input, prior, release, None, true, None, Vec::new()).unwrap();
        assert!(reader.clock.lock().unwrap().pending_conflicts.is_empty());
        assert_eq!(reader.observe_idle().unwrap().0, Observation::Held);
        assert!(copy.exists() && pending.intent.exists() && !pending.original.exists());
        reader.prepare_stopped_reader();
        reader.published.store(true, Ordering::Release);
        assert_eq!(reader.observe_idle().unwrap().0, Observation::Held);
        assert_eq!(fs::read(&pending.original).unwrap(), pair);
        assert!(!copy.exists() && !pending.intent.exists() && !pending.data.exists());
        assert!(reader.permit().is_err());
        assert_eq!(idle::for_start(&input, release).unwrap(), (prior, true));
        assert_eq!(super::super::super::read(&input.manifest).unwrap(), next);
    }

    #[test]
    fn partial_or_unmatched_saves_do_not_hide_a_second_complete_pair_or_an_already_linked_original() {
        let d = get_kaspa_tempdir();
        let g = local(d.path());
        g.seal(true).unwrap();
        g.publish_companion().unwrap();
        g.mark_stopped().unwrap();
        let (first, _, a, first_save) = incident(&g, 1);
        let (_, _, b, second) = incident(&g, 2);
        let (third, _, c, linked) = incident(&g, 3);
        drop(first_save.begin(&g, false).unwrap());
        fs::write(&first_save.data, &a[..8]).unwrap();
        drop(second.begin(&g, false).unwrap());
        fs::write(&second.data, &b).unwrap();
        let intent = linked.begin(&g, false).unwrap();
        linked.publish(&g, &[&c]).unwrap();
        drop(intent);
        let retired = g.evidence.join(format!("{RETRY}{third}"));
        fs::write(&retired, &c).unwrap();
        drop(g);
        let after = local(d.path());
        after.held.store(true, Ordering::Release);
        after.prepare_stopped_reader();
        after.published.store(true, Ordering::Release);
        assert!(after.observe_idle().is_err());
        assert!(first_save.intent.exists() && !first_save.original.exists());
        assert_eq!(fs::read(&first_save.data).unwrap(), &a[..8]);
        assert_eq!(fs::read(second.original).unwrap(), b);
        assert_eq!(fs::read(linked.original).unwrap(), c);
        assert!(!second.intent.exists() && !linked.data.exists() && !linked.intent.exists() && !retired.exists());
        let copy = after.evidence.join(format!("{RETRY}{first}"));
        fs::write(&copy, &b).unwrap();
        assert!(after.observe_idle().is_err());
        assert_eq!(fs::read(&first_save.data).unwrap(), &a[..8]);
        fs::write(&copy, &a).unwrap();
        fs::write(&first_save.intent, [0; 32]).unwrap();
        assert!(after.observe_idle().is_err());
        assert!(copy.exists() && !first_save.original.exists());
        fs::write(&first_save.intent, first_save.digest).unwrap();
        assert_eq!(after.observe_idle().unwrap().0, Observation::Held);
        assert_eq!(fs::read(&first_save.original).unwrap(), a);
        assert!(!copy.exists() && !first_save.intent.exists() && !first_save.data.exists());
        assert!(after.permit().is_err());
    }

    #[test]
    fn retry_without_intent_reopens_only_held_and_waits_for_the_original_independent_distribution() {
        let d = get_kaspa_tempdir();
        let outside = get_kaspa_tempdir();
        let g = local(d.path());
        g.seal(true).unwrap();
        g.publish_companion().unwrap();
        g.mark_stopped().unwrap();
        let (name, rejected, pair, save) = incident(&g, 1);
        let copy = g.evidence.join(format!("{RETRY}{name}"));
        let input = Input {
            manifest: outside.path().join("channel"),
            operator_digest: g.operator,
            evidence: g.evidence.clone(),
            recovery_review: None,
            recovery_history: Vec::new(),
            notice_archive: None,
        };
        let prior = g.manifest;
        let release = g.release;
        let next = ManifestV1 { generation: prior.generation + 1, previous: release.digest, ..prior };
        fs::write(&input.manifest, borsh::to_vec(&next).unwrap()).unwrap();
        fs::write(&copy, &pair[..8]).unwrap();
        assert!(idle::for_start(&input, release).is_err());
        fs::write(&copy, &pair).unwrap();
        drop(g);
        assert_eq!(idle::for_start(&input, release).unwrap(), (prior, true));
        let reader = open_guard(&input, prior, release, None, true, None, Vec::new()).unwrap();
        reader.prepare_stopped_reader();
        reader.published.store(true, Ordering::Release);
        assert_eq!(reader.observe_idle().unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let status = reader.clock.lock().unwrap().retry_status.unwrap();
        assert_eq!(status.unfinished, 1);
        assert_eq!(status.needs_original_intent_or_independent_distribution, 1);
        assert!(!save.intent.exists() && !save.original.exists());
        assert!(reader.permit().is_err());
        fs::write(&input.manifest, borsh::to_vec(&rejected).unwrap()).unwrap();
        assert_eq!(idle::for_start(&input, release).unwrap(), (prior, true));
        // A changed file alone does not change the monitoring schedule.
        assert!(reader.observe_idle().is_err());
        assert!(!save.intent.exists() && !save.original.exists());
        reader.clock.lock().unwrap().last_check = None;
        assert!(reader.observe_idle().is_err()); // original distribution conflict
        assert_eq!(fs::read(&save.original).unwrap(), pair);
        assert!(!copy.exists() && !save.intent.exists());
        assert_eq!(reader.clock.lock().unwrap().retry_status.unwrap().unfinished, 0);
        assert_eq!(fs::read(reader.evidence.join("lost-custody-v1")).unwrap(), borsh::to_vec(&prior).unwrap());
        assert!(reader.is_held() && reader.permit().is_err());
    }

    #[test]
    fn retry_copy_alone_cannot_issue_an_intent_or_override_the_independent_original() {
        let d = get_kaspa_tempdir();
        let g = local(d.path());
        g.seal(true).unwrap();
        g.publish_companion().unwrap();
        g.mark_stopped().unwrap();
        let (name, _, pair, save) = incident(&g, 1);
        let copy = g.evidence.join(format!("{RETRY}{name}"));
        let pin = sha256_reader(pair.as_slice()).unwrap();
        let approved = Some((pin.as_str(), pair.len() as u64));
        fs::write(&copy, &pair).unwrap();
        assert!(g.finish_distribution(&name, approved).is_err());
        assert!(!save.intent.exists() && !save.original.exists());
        drop(save.begin(&g, false).unwrap());
        // Publication now installs the local reader before the companion
        // lock opens. Only a cold, unpublished reader needs the explicit pin.
        assert!(g.published.load(Ordering::Acquire));
        let outside = get_kaspa_tempdir();
        let input = Input {
            manifest: outside.path().join("channel"),
            operator_digest: g.operator,
            evidence: g.evidence.clone(),
            recovery_review: None,
            recovery_history: Vec::new(),
            notice_archive: None,
        };
        let (prior, release) = (g.manifest, g.release);
        drop(g);
        let g = open_guard(&input, prior, release, None, true, None, Vec::new()).unwrap();
        assert!(g.is_held() && !g.published.load(Ordering::Acquire));
        assert_eq!(g.finish_distribution(&name, None).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(g.finish_distribution(&name, Some(("wrong", pair.len() as u64))).is_err());
        assert!(g.finish_distribution(&name, Some((&pin, 1))).is_err());
        let alias = g.evidence.join("alias");
        fs::hard_link(&copy, &alias).unwrap();
        assert!(g.finish_distribution(&name, approved).is_err());
        fs::remove_file(alias).unwrap();
        assert!(copy.exists() && save.intent.exists() && !save.original.exists());
        g.finish_distribution(&name, approved).unwrap();
        assert_eq!(fs::read(&save.original).unwrap(), pair);
        assert!(g.is_held() && g.permit().is_err());
    }
}
