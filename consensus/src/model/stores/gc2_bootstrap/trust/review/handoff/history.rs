//! The active recovery receipt covers the newest retired receipt, which
//! covers the one before it. A normal update changes only the live owner.
//! A new recovery moves that owner and its receipt into the same batch
//! that selects the next stopped-to-corrected transition.
use super::*;

const PREFIX: &[u8] = b"gc2/t13/trust/recovery-history/v1/";

fn key(generation: u64) -> Vec<u8> {
    [PREFIX, &generation.to_le_bytes()].concat()
}

fn rows(props: &Properties) -> io::Result<(usize, Option<(u64, &[u8])>)> {
    let mut count = 0;
    let mut newest = None;
    for (name, row) in props {
        let Some(tail) = name.strip_prefix(PREFIX) else { continue };
        let generation = u64::from_le_bytes(tail.try_into().map_err(|_| invalid("malformed recovery history key"))?);
        if row.is_empty() {
            return Err(invalid("missing recovery history row"));
        }
        count += 1;
        if newest.is_none_or(|(prior, _)| generation > prior) {
            newest = Some((generation, row.as_slice()));
        }
    }
    Ok((count, newest))
}

// Local metadata only. Preserve the original receipt bytes when there
// has been no previous incident. The approved record and wire never change.
pub(super) fn bind(mut raw: Vec<u8>, props: &Properties) -> io::Result<Vec<u8>> {
    if let Some((generation, previous)) = rows(props)?.1 {
        raw.extend(borsh::to_vec(&(generation, sha256_reader(previous)?))?);
    }
    Ok(raw)
}

#[derive(borsh::BorshSerialize, borsh::BorshDeserialize)]
struct Retired {
    head: Hash64,
    owner: Vec<u8>,
    receipt: Vec<u8>,
    continuity: Option<Vec<u8>>,
    protected: u64,
    observed: u64,
}

fn time(props: &Properties, name: &[u8]) -> io::Result<u64> {
    props
        .get(name)
        .and_then(|raw| raw.as_slice().try_into().ok())
        .map(u64::from_le_bytes)
        .filter(|v| *v != 0)
        .ok_or_else(|| invalid("missing retained recovery clock"))
}

/// The first correction's own clock, independent of a later ordinary
/// publication. Local management only, never part of the approved record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub(super) struct Adopted {
    protected: u64,
    observed: u64,
}

impl Adopted {
    pub(super) fn read(props: &Properties) -> io::Result<Self> {
        Ok(Self { protected: time(props, PROTECTED)?, observed: time(props, OBSERVED)? })
    }

    fn check(self, target: ManifestV1, original_end_ms: u64, terminal_utc: u64) -> io::Result<u64> {
        target.bootstrap_until(self.protected, self.observed, self.observed, original_end_ms)?;
        if self.observed > terminal_utc {
            return Err(invalid("ordinary successor predates the original recovery"));
        }
        Ok(self.observed)
    }
}

impl Archive {
    pub(super) fn bind_adoption(&self, saved: Option<Adopted>, props: &Properties) -> io::Result<u64> {
        let terminal = time(props, OBSERVED)?;
        let upper = match saved {
            Some(clock) => clock.check(self.target, self.original_end_ms, terminal)?,
            None => terminal, // Legacy ordinary successor without the original UTC.
        };
        if self.adoption.get_or_init(|| saved) != &saved {
            return Err(invalid("original recovery clock changed during handoff"));
        }
        Ok(upper)
    }

    pub(super) fn confirm_adoption_header(&self, authenticated: u64) -> io::Result<()> {
        match self.adoption.get().ok_or_else(|| invalid("recovery adoption not bound to management"))? {
            Some(saved) if saved.protected != authenticated => {
                return Err(invalid("selected header differs from the original recovery clock"));
            }
            None => {
                // A legacy link cannot prove the adoption UTC. Reject an
                // interval already empty at issuance without treating that
                // earliest possible instant as an actual observation.
                let start = self.target.issued_ms;
                self.target.bootstrap_until(authenticated, start, start, self.original_end_ms)?;
            }
            Some(_) => {}
        }
        Ok(())
    }
}

// An interrupted or completed transfer must have been valid at the
// recorded UTC, even if the target would be fresh now. A historical cut
// cannot grant a new window. Ordinary successors keep their own window.
pub(super) fn committed_time(props: &Properties, head: ManifestV1, original_end_ms: u64) -> io::Result<u64> {
    let observed = time(props, OBSERVED)?;
    head.bootstrap_until(time(props, PROTECTED)?, observed, observed, original_end_ms)?;
    Ok(observed)
}

fn retire(props: &mut Properties, generation: u64) -> io::Result<()> {
    let name = key(generation);
    let head = successor::head(props)?;
    if generation > head.generation || props.contains_key(&name) || rows(props)?.1.is_some_and(|(prior, _)| prior >= generation) {
        return Err(invalid("recovery history must extend its last generation"));
    }
    let archived = Retired {
        head: head.digest()?,
        owner: successor::verified(props)?.to_vec(),
        receipt: props.get(HANDOFF).ok_or_else(|| invalid("missing prior recovery receipt"))?.clone(),
        continuity: props.get(successor::CONTINUITY).cloned(),
        protected: time(props, PROTECTED)?,
        observed: time(props, OBSERVED)?,
    };
    head.bootstrap_until(archived.protected, archived.observed, archived.observed, u64::MAX)?;
    if archived.receipt.is_empty() {
        return Err(invalid("invalid prior recovery publication"));
    }
    let row = borsh::to_vec(&archived)?;
    props.insert(name, row);
    props.remove(HANDOFF);
    props.remove(successor::CONTINUITY);
    Ok(())
}

// A terminal head is the next recovery's actual stopped issuer, which
// can be many ordinary adoptions beyond the preceding corrected release.
fn project(
    props: &Properties,
    generation: u64,
    preceding: Option<u64>,
    terminal: ManifestV1,
    owner: &[u8],
    latest_utc: u64,
) -> io::Result<(Properties, u64)> {
    let row = props.get(&key(generation)).ok_or_else(|| invalid("missing prior handoff"))?;
    let saved: Retired = borsh::from_slice(row)?;
    // Validate the adoption at its recorded time, without requiring
    // the retired issuer to be fresh today or extending its window.
    terminal.bootstrap_until(saved.protected, saved.observed, saved.observed, u64::MAX)?;
    let raw = borsh::to_vec(&terminal)?;
    if saved.head != terminal.digest()?
        || props.get(&trust::key(terminal.generation)) != Some(&raw)
        || saved.owner != owner
        || saved.observed > latest_utc
        || generation > terminal.generation
    {
        return Err(invalid("prior handoff has another stopped head, database or clock"));
    }
    let mut view = Properties::from([
        (HEAD.to_vec(), raw),
        (VERIFIED.to_vec(), saved.owner),
        (HANDOFF.to_vec(), saved.receipt),
        (PROTECTED.to_vec(), saved.protected.to_le_bytes().to_vec()),
        (OBSERVED.to_vec(), saved.observed.to_le_bytes().to_vec()),
    ]);
    if let Some(binding) = saved.continuity {
        view.insert(successor::CONTINUITY.to_vec(), binding);
    }
    let manifest = trust::key(generation);
    view.insert(manifest.clone(), props.get(&manifest).ok_or_else(|| invalid("missing corrected manifest in lineage"))?.clone());
    if let Some(prior) = preceding {
        let name = key(prior);
        view.insert(name.clone(), props.get(&name).ok_or_else(|| invalid("missing recovery lineage predecessor"))?.clone());
    }
    Ok((view, saved.observed))
}

pub(in crate::model::stores::gc2_bootstrap::trust) fn load_history(
    input: &Input,
    profile: Gc2Profile,
    installed: Release,
) -> io::Result<Vec<Archive>> {
    if input.recovery_history.is_empty() {
        return Ok(Vec::new());
    }
    let active = input.recovery_review.as_ref().ok_or_else(|| invalid("missing current recovery request"))?;
    let mut records = BTreeSet::from([active.sha256.as_str()]);
    let mut paths = BTreeSet::new();
    if let Some(path) = active.archive() {
        paths.insert(path);
    }
    let mut prior = Vec::<Archive>::new();
    for request in &input.recovery_history {
        if !records.insert(&request.sha256) || !paths.insert(request.destination(&input.evidence)?) {
            return Err(invalid("reused recovery record or archive"));
        }
        let archive = open_record(request, &input.evidence, profile, installed)?;
        if prior.last().is_some_and(|a| a.target.generation > archive.old.manifest.generation) {
            return Err(invalid("prior recoveries must be listed in adoption order"));
        }
        prior.push(archive);
    }
    Ok(prior)
}

fn check_saved<'a>(
    history: &'a [Archive],
    mut terminal: &'a Guard,
    destination: &Path,
    props: &Properties,
    mut owner: Vec<u8>,
    mut utc: u64,
) -> io::Result<()> {
    if rows(props)?.0 != history.len() {
        return Err(invalid("recovery inventory does not cover the retained history"));
    }
    for (i, archive) in history.iter().enumerate().rev() {
        let preceding = i.checked_sub(1).map(|n| history[n].target.generation);
        let (view, _) = project(props, archive.target.generation, preceding, terminal.manifest, &owner, utc)?;
        let input = archive.old.review.as_ref().ok_or_else(|| invalid("missing historical approval"))?;
        // check_chain has already authenticated all retained manifest rows
        // from the real head. Only a projection of that same chain is read.
        (owner, utc) = archive.verify_link(terminal, &view, input)?;
        archive.verify_originals(destination)?;
        // The terminal is the predecessor of the following correction,
        // possibly after several ordinary updates. Its own retained header
        // must match that predecessor's selected payment replay.
        terminal.bind_stopped_time(&view)?;
        terminal = &archive.old;
    }
    Ok(())
}

impl Guard {
    // A first recovery has no retired handoff to authenticate the old
    // observation. It also runs before the factory's ordinary restart
    // check. Never overwrite a missing or future UTC with the new one.
    // The predecessor had to be fresh when adopted, not today.
    pub(super) fn bind_predecessor_clock(&self, props: &Properties, now: u64) -> io::Result<()> {
        let end = self.history.last().filter(|a| a.target == self.manifest).map_or(u64::MAX, |a| a.original_end_ms);
        if committed_time(props, self.manifest, end)? > now {
            return Err(trust::unavailable("recovery UTC predates the stopped issuer's recorded adoption"));
        }
        self.bind_stopped_time(props)
    }

    // Keep the stopped owner's original protected timestamp for comparison
    // only. Never transfer it to the corrected owner or advance the local
    // UTC observation because the historical image was read again.
    fn bind_stopped_time(&self, props: &Properties) -> io::Result<()> {
        let protected = time(props, PROTECTED)?;
        if !self.is_held() || successor::head(props)? != self.manifest || protected > self.manifest.issued_ms {
            return Err(invalid("protected time belongs to another stopped recovery owner"));
        }
        let mut clock = self.clock.lock().map_err(|_| trust::unavailable("stopped issuer clock unavailable"))?;
        if *clock.authenticated.get_or_insert(protected) != protected {
            return Err(invalid("stopped issuer changed its retained protected time"));
        }
        Ok(())
    }

    pub(super) fn save_prior(&self, props: &mut Properties) -> io::Result<()> {
        if let Some(active) = self.history.last() {
            retire(props, active.target.generation)
        } else if props.contains_key(HANDOFF) || props.contains_key(successor::CONTINUITY) || rows(props)?.0 != 0 {
            Err(invalid("a new recovery may not discard prior handoffs"))
        } else {
            Ok(())
        }
    }

    pub(super) fn pending_history(&self, props: &Properties, destination: &Path) -> io::Result<()> {
        if props.contains_key(successor::CONTINUITY) {
            return Err(invalid("an interrupted handoff cannot have a subsequent adoption"));
        }
        check_saved(&self.history, self, destination, props, successor::verified(props)?.to_vec(), time(props, OBSERVED)?)
    }

    pub(in crate::model::stores::gc2_bootstrap::trust) fn verify_handoff(&self, props: &Properties) -> io::Result<()> {
        let (active, earlier) = match (&self.archived, self.history.split_last()) {
            (Some(active), _) => (active, self.history.as_slice()),
            // While reviewing another incident, the previous recovery
            // remains the live receipt until the new batch commits.
            (None, Some((active, earlier))) if self.is_held() && self.review.is_some() => (active, earlier),
            (None, None) if !props.contains_key(HANDOFF) && !props.contains_key(successor::CONTINUITY) && rows(props)?.0 == 0 => {
                return Ok(());
            }
            _ => return Err(invalid("restore the explicit recovery records and archives")),
        };
        if trust::custody_entry(props)?.1 != self.evidence.as_os_str().as_encoded_bytes() {
            return Err(invalid("recovered owner has another custody path"));
        }
        let input = active.old.review.as_ref().ok_or_else(|| invalid("missing prior recovery record"))?;
        let head = successor::head(props)?;
        if head != active.target {
            committed_time(props, head, u64::MAX)?;
        }
        let (owner, utc) = active.verify_chain(self, props, input)?;
        self.verify_local_issuer(props, self.manifest)?;
        active.verify_originals(&self.evidence)?;
        check_saved(earlier, &active.old, &self.evidence, props, owner, utc)?;
        self.confirm_archives()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::model::stores::gc2_bootstrap::trust::tests::local;

    fn next(prior: ManifestV1) -> ManifestV1 {
        ManifestV1 { generation: prior.generation + 1, previous: prior.digest().unwrap(), ..prior }
    }

    fn set_head(props: &mut Properties, head: ManifestV1, observed: u64) {
        let raw = borsh::to_vec(&head).unwrap();
        props.insert(HEAD.to_vec(), raw.clone());
        props.insert(trust::key(head.generation), raw);
        props.insert(OBSERVED.to_vec(), observed.to_le_bytes().to_vec());
        props.insert(PROTECTED.to_vec(), 9u64.to_le_bytes().to_vec());
    }

    #[test]
    fn ordinary_updates_cannot_extend_or_predate_the_original_correction_window() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let target = next(local(dir.path()).manifest);
        let deadline = target.issued_ms + 2;
        let saved = Adopted { protected: target.issued_ms - 1, observed: deadline - 1 };
        assert_eq!(saved.check(target, deadline, target.expires_ms + 1).unwrap(), deadline - 1);
        assert_eq!(saved.check(target, deadline, saved.observed).unwrap(), saved.observed);
        assert!(saved.check(target, deadline, saved.observed - 1).is_err());
        let expired = Adopted { observed: deadline, ..saved };
        assert!(expired.check(target, deadline, target.expires_ms + 1).is_err());
        let early = Adopted { observed: target.issued_ms - 1, ..saved };
        assert!(early.check(target, deadline, target.expires_ms + 1).is_err());
    }

    #[test]
    fn recovered_head_must_have_been_fresh_at_its_saved_observation() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let target = next(local(dir.path()).manifest);
        let mut props = Properties::new();
        let deadline = target.issued_ms + 2;
        for (observed, accepted) in [
            (target.issued_ms - 1, false),
            (target.issued_ms, true),
            (deadline - 1, true),
            (deadline, false),
            (target.expires_ms, false),
        ] {
            set_head(&mut props, target, observed);
            assert_eq!(committed_time(&props, target, deadline).is_ok(), accepted);
        }
        set_head(&mut props, target, target.issued_ms);
        for protected in [0u64, target.issued_ms + 1] {
            props.insert(PROTECTED.to_vec(), protected.to_le_bytes().to_vec());
            assert!(committed_time(&props, target, deadline).is_err());
        }
        let later = next(target);
        set_head(&mut props, later, deadline);
        assert_eq!(committed_time(&props, later, u64::MAX).unwrap(), deadline);
        props.remove(OBSERVED);
        assert!(committed_time(&props, later, u64::MAX).is_err());
    }

    #[test]
    fn first_handoff_cannot_erase_a_missing_expired_or_future_predecessor_observation() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let old = local(dir.path());
        old.seal(true).unwrap();
        old.publish_companion().unwrap();
        old.stop_conflict(old.manifest, ManifestV1 { expires_ms: 19, ..old.manifest }).unwrap();
        let mut props = Properties::new();
        let accepted = old.manifest.issued_ms + 1;
        set_head(&mut props, old.manifest, accepted);
        let later = old.manifest.expires_ms + 1;
        let initial = old.clock.lock().unwrap().high_water;
        for stamp in [0, old.manifest.issued_ms - 1, old.manifest.expires_ms] {
            props.insert(OBSERVED.to_vec(), stamp.to_le_bytes().to_vec());
            assert!(old.bind_predecessor_clock(&props, later).is_err());
        }
        props.remove(OBSERVED);
        assert!(old.bind_predecessor_clock(&props, later).is_err());
        props.insert(OBSERVED.to_vec(), vec![1; 7]);
        assert!(old.bind_predecessor_clock(&props, later).is_err());
        set_head(&mut props, old.manifest, accepted);
        assert_eq!(old.bind_predecessor_clock(&props, accepted - 1).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(old.clock.lock().unwrap().authenticated.is_none());
        // Replaying after expiry is allowed. A rollback between replay
        // and the actual management write must still veto that write.
        old.bind_predecessor_clock(&props, later).unwrap();
        assert!(old.bind_predecessor_clock(&props, accepted - 1).is_err());
        old.bind_predecessor_clock(&props, accepted).unwrap();
        old.check_predecessor_time(9).unwrap();
        assert_eq!(old.clock.lock().unwrap().high_water, initial);
        assert!(old.is_held() && old.permit().is_err());
    }

    #[test]
    fn stopped_payment_replay_uses_only_its_own_retained_header_and_never_renews_the_clock() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let old = local(dir.path());
        let mut props = Properties::new();
        set_head(&mut props, old.manifest, 11);
        assert!(old.bind_stopped_time(&props).is_err());
        old.seal(true).unwrap();
        old.publish_companion().unwrap();
        old.stop_conflict(old.manifest, ManifestV1 { expires_ms: 19, ..old.manifest }).unwrap();
        let observed = old.clock.lock().unwrap().high_water;
        // The earliest predecessor may lack a retained management row.
        // Its timestamp still comes from the selected native header.
        old.check_predecessor_time(8).unwrap();
        assert!(old.check_predecessor_time(0).is_err());
        assert!(old.check_predecessor_time(old.manifest.issued_ms + 1).is_err());
        let mut missing = props.clone();
        missing.remove(PROTECTED);
        assert!(old.bind_stopped_time(&missing).is_err());
        for other in [0, old.manifest.issued_ms + 1] {
            missing.insert(PROTECTED.to_vec(), other.to_le_bytes().to_vec());
            assert!(old.bind_stopped_time(&missing).is_err());
        }
        old.bind_stopped_time(&props).unwrap();
        old.check_predecessor_time(9).unwrap();
        assert!(old.check_predecessor_time(8).is_err());
        let mut changed = props.clone();
        changed.insert(PROTECTED.to_vec(), 8u64.to_le_bytes().to_vec());
        assert!(old.bind_stopped_time(&changed).is_err());
        set_head(&mut changed, next(old.manifest), 12);
        assert!(old.bind_stopped_time(&changed).is_err());
        old.bind_stopped_time(&props).unwrap();
        old.check_predecessor_time(9).unwrap();
        assert_eq!(old.clock.lock().unwrap().high_water, observed);
        assert!(old.is_held() && old.permit().is_err());
    }

    #[test]
    fn repeated_recovery_binds_each_prior_record_and_refuses_gaps_or_clock_rollback() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let a = local(dir.path()).manifest;
        let b = next(a);
        let c = next(b);
        let d = next(c);
        let owner = vec![5; 80];
        let mut props = Properties::from([(VERIFIED.to_vec(), owner.clone())]);
        set_head(&mut props, a, 10);
        set_head(&mut props, b, 11);
        let first = bind(b"first".to_vec(), &props).unwrap();
        assert_eq!(first, b"first");
        props.insert(HANDOFF.to_vec(), first.clone());
        retire(&mut props, 2).unwrap();
        let after_first = props.clone();
        assert!(retire(&mut props, 2).is_err());
        assert_eq!(props, after_first);
        set_head(&mut props, c, 12);
        let second = bind(b"second".to_vec(), &props).unwrap();
        props.insert(HANDOFF.to_vec(), second.clone());
        retire(&mut props, 3).unwrap();
        set_head(&mut props, d, 13);
        let third = bind(b"third".to_vec(), &props).unwrap();
        props.insert(HANDOFF.to_vec(), third.clone());
        trust::check_chain(&props, d).unwrap();
        let (recent, at) = project(&props, 3, Some(2), c, &owner, 13).unwrap();
        assert_eq!(recent.get(HANDOFF), Some(&second));
        assert_eq!(bind(b"second".to_vec(), &recent).unwrap(), second);
        let (old, _) = project(&props, 2, None, b, &owner, at).unwrap();
        assert_eq!(old.get(HANDOFF), Some(&first));
        assert_eq!(bind(b"first".to_vec(), &old).unwrap(), first);
        assert!(project(&props, 2, None, c, &owner, at).is_err());
        assert!(project(&props, 2, None, b, &[6; 80], at).is_err());
        assert!(project(&props, 2, None, b, &owner, 10).is_err());
        let mut expired = props.clone();
        let mut row: Retired = borsh::from_slice(&expired[&key(2)]).unwrap();
        row.observed = b.expires_ms;
        expired.insert(key(2), borsh::to_vec(&row).unwrap());
        assert!(project(&expired, 2, None, b, &owner, b.expires_ms).is_err());
        let mut missing = props.clone();
        missing.remove(&key(3));
        assert_ne!(bind(b"third".to_vec(), &missing).unwrap(), third);
        missing.remove(&key(2));
        assert!(project(&missing, 2, None, b, &owner, at).is_err());
        let mut altered = props.clone();
        let mut row: Retired = borsh::from_slice(&altered[&key(2)]).unwrap();
        row.receipt.push(0);
        altered.insert(key(2), borsh::to_vec(&row).unwrap());
        let (history, _) = project(&altered, 3, Some(2), c, &owner, 13).unwrap();
        assert_ne!(bind(b"second".to_vec(), &history).unwrap(), second);
        altered.insert(PREFIX.to_vec(), vec![0]);
        assert!(bind(b"third".to_vec(), &altered).is_err());
    }

    #[test]
    fn repeated_stop_after_an_ordinary_update_keeps_the_original_owner_across_each_move() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let root = dir.path().canonicalize().unwrap();
        let archive = root.join("archive");
        fs::create_dir(&archive).unwrap();
        let first_dir = archive.join("original");
        let active = root.join("active");
        let second_dir = root.join("second");
        for path in [&first_dir, &active, &second_dir] {
            fs::create_dir(path).unwrap();
        }
        let mut first = local(&first_dir);
        first.seal(true).unwrap();
        first.publish_companion().unwrap();
        let a = first.manifest;
        first.stop_conflict(a, ManifestV1 { expires_ms: 19, ..a }).unwrap();
        let b = next(a);
        let c = next(b);
        let d = next(c);
        let mut old_request = super::super::tests::request(&root, b);
        old_request.adopt = Some(Adoption { archive: archive.clone(), record_sha256: old_request.sha256.clone() });
        first.source = old_request.manifest.clone();
        fs::write(&first.source, borsh::to_vec(&b).unwrap()).unwrap();
        fs::write(&old_request.record, b"fixture").unwrap();
        fs::write(&old_request.generation, b"export").unwrap();
        let approved = Approved {
            old: first.release,
            local_handoff: false,
            decoder: None,
            record: Original { sha256: &old_request.sha256, bytes: 7 },
            corrected: Release { digest: b.digest().unwrap(), ..first.release },
            generation_sha256: &old_request.generation_sha256,
            original_end_ms: b.issued_ms + 2,
            paid_reference: old_request.paid,
            profile: b.roots.policy,
            anchor: b.block,
            state: b.roots.state,
            certified: b.roots.authorization_index,
            liabilities: b.roots.liabilities,
            paid: old_request.paid,
            causes: &[],
        };
        let originals = sources::Sources::capture(&first, &old_request, &approved).unwrap();
        let prior = Archive {
            old: Arc::new(first),
            target: b,
            adoption: Default::default(),
            issuer: Default::default(),
            current: Default::default(),
            originals,
            payments: Default::default(),
            original_end_ms: b.issued_ms + 2,
        };
        let mut current = local(&active);
        current.manifest = c;
        let live = active.join(companion::OWNER);
        fs::write(&live, borsh::to_vec(&b).unwrap()).unwrap();
        fs::write(active.join(HEALTHY), b.genesis.as_byte_slice()).unwrap();
        let mut props =
            Properties::from([(VERIFIED.to_vec(), vec![2; 80]), (CUSTODY.to_vec(), active.as_os_str().as_encoded_bytes().to_vec())]);
        set_head(&mut props, a, 10);
        set_head(&mut props, b, 11);
        let prior_receipt = receipt(&old_request, a, b, &props, &prior.old.evidence, &active).unwrap();
        props.insert(HANDOFF.to_vec(), prior_receipt.clone());
        successor::retain(&active, &archive, b).unwrap();
        let mut updated = props.clone();
        set_head(&mut updated, c, 12);
        let owner = vec![3; 80];
        updated.insert(VERIFIED.to_vec(), owner.clone());
        successor::record(&props, &mut updated, b, &active, &archive).unwrap();
        prior.verify_chain(&current, &updated, &old_request).unwrap();
        drop(prior.install_successor(&live, c).unwrap());
        current.stop_conflict(c, ManifestV1 { expires_ms: 19, ..c }).unwrap();
        let mut request = super::super::tests::request(&root, d);
        request.sha256 = "cc".repeat(32);
        request.adopt = Some(Adoption { archive: second_dir.clone(), record_sha256: request.sha256.clone() });
        current.corrected = Some((Release { digest: d.digest().unwrap(), ..current.release }, fs::File::open(&live).unwrap()));
        current.review = Some(request.clone());
        updated.insert(PROTECTED.to_vec(), 8u64.to_le_bytes().to_vec());
        let intact = updated.clone();
        assert!(current.pending_handoff(&updated).is_err());
        assert!(current.save_prior(&mut updated).is_err());
        assert_eq!(updated, intact);
        current.history.push(prior);
        assert!(!current.pending_handoff(&updated).unwrap());
        let staged = stage_files(&second_dir, d).unwrap();
        current.save_prior(&mut updated).unwrap();
        assert!(!updated.contains_key(successor::CONTINUITY));
        let new_receipt = receipt(&request, c, d, &updated, &active, &staged).unwrap();
        updated.insert(HANDOFF.to_vec(), new_receipt);
        set_head(&mut updated, d, 13);
        let verify = |stopped: &Guard| {
            let (view, _) = project(&updated, 2, None, c, &owner, 13).unwrap();
            assert_eq!(view.get(HANDOFF), Some(&prior_receipt));
            stopped.bind_stopped_time(&view).unwrap();
            stopped.check_predecessor_time(8).unwrap();
            assert!(stopped.check_predecessor_time(time(&updated, PROTECTED).unwrap()).is_err());
            assert_eq!(current.history[0].verify_link(stopped, &view, &old_request).unwrap(), (vec![2; 80], 11));
            current.history[0].confirm_adoption_header(9).unwrap();
            assert!(current.history[0].confirm_adoption_header(8).is_err());
        };
        verify(&current);
        interrupted::check_pending(&request, c, d, &updated, &active, &active, d.expires_ms, 14).unwrap();
        let moved = second_dir.join("original");
        fs::rename(&active, &moved).unwrap();
        let mut stopped = local(&moved);
        stopped.manifest = c;
        stopped.corrected =
            Some((Release { digest: d.digest().unwrap(), ..stopped.release }, fs::File::open(moved.join(companion::OWNER)).unwrap()));
        verify(&stopped);
        interrupted::check_pending(&request, c, d, &updated, &moved, &active, d.expires_ms, 14).unwrap();
        install(&active, &second_dir, &staged, true, |original, issuer| {
            if issuer == staged {
                interrupted::check_pending(&request, c, d, &updated, original, &active, d.expires_ms, 14)?;
            }
            assert_eq!(updated[HANDOFF], receipt(&request, c, d, &updated, original, issuer)?);
            Ok(())
        })
        .unwrap();
        verify(&stopped);
        assert_eq!(read(&live).unwrap(), d);
        assert_eq!(updated[HANDOFF], receipt(&request, c, d, &updated, &moved, &active).unwrap());
        let mut altered = updated.clone();
        altered.remove(&key(2));
        assert_ne!(altered[HANDOFF], receipt(&request, c, d, &altered, &moved, &active).unwrap());
        assert!(stopped.permit().is_err());
    }
}
