//! An interrupted local notice may have only its durable intent. The
//! mounted source may open that commitment, never supply a new one.
use super::*;

pub(super) fn limits(guard: &Guard, params: &Params, native: &dyn ConsensusApi, branch: Hash64) -> io::Result<(u32, u32)> {
    let header = native.get_header(branch).map_err(|e| e.into_history_io_v1())?;
    let profile = params.isolated_gc2_profile_at(header.daa_score).ok_or(io::ErrorKind::Unsupported)?;
    let contract = registration::release(profile, header.daa_score)?.ok_or(io::ErrorKind::Unsupported)?;
    if header.hash != branch
        || kaspa_consensus_core::hashing::header::hash(&header) != branch
        || contract.activation.checkpoint != guard.release.digest
    {
        return Err(invalid("retained notice checkpoint differs"));
    }
    let cap = contract.bounds.maximum(contract.activation.max_notice_bytes)?;
    Ok((cap, profile.manifest().certification.max_certificate_bytes))
}

pub(super) struct Interrupted {
    partial: Option<File>,
    local_branch: Option<Hash64>,
}

impl Interrupted {
    pub(super) fn before_header(path: &Path, issuer: ManifestV1, id: Hash64) -> io::Result<Option<Self>> {
        let stat = match fs::symlink_metadata(path) {
            Ok(m) if m.is_file() => m,
            Ok(_) => return Err(invalid("invalid interrupted notice file")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Some(Self { partial: None, local_branch: None })),
            Err(e) => return Err(e),
        };
        // Do not consult a mounted header if the local one is complete.
        // Parse only the fixed fields, without reading or allocating the body.
        let max = borsh::object_length(&issuer)? as u64 + 4 * 64 + 73 + 4;
        if stat.len() >= max {
            return Ok(None);
        }
        let mut file = File::open(path)?;
        same(&file, path)?;
        if prefix(&mut file, issuer, id, u32::MAX).is_ok() {
            return Ok(None);
        }
        // A partial header can still contain the complete local branch.
        // Never assemble a branch from fragments of two observations.
        let local_branch = if stat.len() >= borsh::object_length(&(issuer, id, Hash64::default()))? as u64 {
            use std::io::Seek;
            file.rewind()?;
            if ManifestV1::deserialize_reader(&mut file)? != issuer || Hash64::deserialize_reader(&mut file)? != id {
                return Err(invalid("interrupted notice has another owner or cause"));
            }
            let branch = Hash64::deserialize_reader(&mut file)?;
            if branch == Hash64::default() {
                return Err(invalid("interrupted notice lacks a local branch"));
            }
            Some(branch)
        } else {
            None
        };
        same(&file, path)?;
        Ok(Some(Self { partial: Some(file), local_branch }))
    }

    // A network frame filter may be ambiguous across release versions.
    // Once we know the old observation, only its own DAA may select the
    // original size and frame contract. Never use an unpinned remote
    // branch to trigger a historical read.
    pub(super) fn read_limits<'a>(
        &self,
        guard: &Guard,
        id: Hash64,
        approval: impl FnOnce() -> io::Result<(&'a str, u64)>,
        historical: impl FnOnce(Hash64) -> io::Result<(u32, u32)>,
        frame: impl FnOnce() -> io::Result<(u32, u32)>,
    ) -> io::Result<(u32, u32)> {
        if let Some(branch) = self.local_branch {
            return historical(branch);
        }
        // Only if one frame contract cannot be selected, reopen the approved
        // record. Never bypass a checkpoint mismatch or invalid bounds.
        let pin = match frame() {
            Err(e) if e.kind() == io::ErrorKind::Unsupported => approval()?,
            result => return result,
        };
        let inbox = guard.inbox.as_ref().ok_or_else(|| unavailable("missing independent notice original"))?;
        inbox.check_mount()?;
        let path = inbox.root.join(format!("notice-{id}"));
        let branch = guard.pinned_notice_branch(id, &path, pin)?;
        inbox.check_mount()?;
        historical(branch)
    }

    pub(super) fn reacquire(
        self,
        guard: &Guard,
        id: Hash64,
        (cap, frame): (u32, u32),
        approval: Option<(&str, u64)>,
        local_reference: impl FnOnce(Hash64) -> io::Result<Hash64>,
        replay: impl FnOnce(Hash64, Option<Location>, Hash64, &[u8]) -> io::Result<()>,
    ) -> io::Result<Hash64> {
        if !guard.is_held() || approval.is_none() && !guard.published.load(Ordering::Acquire) {
            return Err(unavailable("notice recovery awaits the verified stopped owner"));
        }
        let inbox = guard.inbox.as_ref().ok_or_else(|| unavailable("missing independent notice original"))?;
        inbox.check_mount()?;
        let path = inbox.root.join(format!("notice-{id}"));
        if !fs::symlink_metadata(&path)?.is_file() {
            return Err(invalid("invalid mounted notice original"));
        }
        let original = File::open(&path)?;
        same(&original, &path)?;
        inbox.with_envelope(guard, id, &path, cap, frame, |body, position, branch, paid| {
            same(&original, &path)?;
            let (branch, paid) = match self.local_branch {
                Some(local) => (local, local_reference(local)?),
                None => (branch, paid),
            };
            let len = u32::try_from(body.len()).map_err(|_| invalid("oversized mounted notice original"))?;
            let header = borsh::to_vec(&(guard.manifest, id, branch, position, guard.manifest.roots.liabilities, paid, len))?;
            if let Some((digest, bytes)) = approval {
                if header.len() as u64 + u64::from(len) != bytes {
                    return Err(invalid("mounted notice length differs from independent approval"));
                }
                verify_review_original(digest, guard.manifest, id, branch, position, paid, &body)?;
            }
            guard.restore_notice_suffix(id, self.partial.as_ref(), &header, &body, || {
                replay(branch, position, paid, &body)?;
                same(&original, &path)?;
                inbox.check_mount()
            })?;
            guard.check_directory()?;
            Ok(branch)
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::model::stores::gc2_bootstrap::trust::{self, tests::local};
    use kaspa_consensus_core::config::gc2_input::sha256_reader;
    use sha2::{Digest, Sha256};

    #[test]
    fn retained_notice_header_preserves_resource_holds_without_retrying_other_failures() {
        use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
        use kaspa_consensus_core::{
            config::params::MAINNET_PARAMS,
            errors::consensus::{ConsensusError, ConsensusResult, HistoryReadV1},
            header::Header,
        };
        struct Blocked(Hash64, HistoryReadV1);
        impl ConsensusApi for Blocked {
            fn get_header(&self, branch: Hash64) -> ConsensusResult<Arc<Header>> {
                assert_eq!(branch, self.0);
                Err(ConsensusError::History(self.1, "retained notice".into()))
            }
        }

        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let g = local(dir.path());
        let branch = Hash64::from_u64_word(2);
        for (reason, hold) in [
            (HistoryReadV1::Memory, Some(Wait::Memory)),
            (HistoryReadV1::Storage, Some(Wait::Storage)),
            (HistoryReadV1::GenerationChanged, None),
            (HistoryReadV1::InvalidData, None),
            (HistoryReadV1::Source, None),
        ] {
            let err = limits(&g, &MAINNET_PARAMS, &Blocked(branch, reason), branch).unwrap_err();
            assert_eq!(Wait::classify(&err), hold);
        }
    }

    #[test]
    fn stopped_reader_reacquires_the_complete_notice_before_its_local_header_survived() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let root = dir.path().canonicalize().unwrap();
        let h = Hash64::from_u64_word;
        let id = h(21);
        let position = Some((h(22), 1u32, 3u32));
        let name = format!("notice-{id}");
        let body = b"G2FAULT3-original".as_slice();
        for short in [None, Some(0usize), Some(64), Some(123)] {
            let base = root.join(format!("{short:?}"));
            let evidence = base.join("local");
            let inbox = base.join("remote");
            fs::create_dir_all(&evidence).unwrap();
            fs::create_dir(&inbox).unwrap();
            let g = local(&evidence);
            g.seal(true).unwrap();
            g.publish_companion().unwrap();
            g.mark_stopped().unwrap();
            let prior = g.manifest;
            let next = ManifestV1 { previous: g.operator, generation: prior.generation + 1, ..prior };
            let release = g.release;
            drop(g);
            let original = |branch: Hash64, paid: Hash64| {
                borsh::to_vec(&(prior, id, branch, position, prior.roots.liabilities, paid, body)).unwrap()
            };
            let bytes = original(h(23), h(24));
            let digest = sha256_reader(bytes.as_slice()).unwrap();
            let intent = evidence.join(format!("pending-v1-{name}"));
            let staging = evidence.join(format!("staging-v1-{name}"));
            let final_path = evidence.join(&name);
            let remote = inbox.join(&name);
            let input = trust::Input {
                manifest: base.join("channel"),
                operator_digest: release.digest,
                evidence: evidence.clone(),
                recovery_review: None,
                recovery_history: Vec::new(),
                notice_archive: Some(inbox.clone()),
            };
            fs::write(&input.manifest, borsh::to_vec(&next).unwrap()).unwrap();
            assert!(trust::idle::for_start(&input, release).is_err());
            if let Some(len) = short {
                fs::write(&staging, &bytes[..len]).unwrap();
            }
            fs::write(&intent, Sha256::new().chain_update(name.as_bytes()).chain_update([0]).chain_update(&bytes).finalize()).unwrap();
            assert_eq!(trust::idle::for_start(&input, release).unwrap(), (prior, true));
            let reader = trust::open_guard(&input, prior, release, None, true, None, Vec::new()).unwrap();
            assert!(reader.retained.next().unwrap().is_none());
            assert_eq!(reader.retained.scan(true).unwrap().unwrap().0, id);
            let interrupted = || Interrupted::before_header(&staging, prior, id).unwrap().unwrap();
            fs::write(&remote, &bytes).unwrap();
            assert!(interrupted().reacquire(&reader, id, (256, 256), None, |_| panic!(), |_, _, _, _| panic!()).is_err());
            reader.prepare_stopped_reader();
            reader.published.store(true, Ordering::Release);
            for wrong in [original(h(25), h(24)), original(h(23), h(26)), bytes[..bytes.len() - 1].to_vec()] {
                fs::write(&remote, wrong).unwrap();
                assert!(interrupted().reacquire(&reader, id, (256, 256), None, |_| panic!(), |_, _, _, _| panic!()).is_err());
            }
            fs::write(&remote, &bytes).unwrap();
            let total = bytes.len() as u64;
            for pin in [("wrong", total), (digest.as_str(), total + 1)] {
                assert!(interrupted().reacquire(&reader, id, (256, 256), Some(pin), |_| panic!(), |_, _, _, _| panic!()).is_err());
            }
            assert!(
                interrupted()
                    .reacquire(&reader, id, (256, 256), None, |_| panic!(), |_, _, _, _| Err(unavailable("history missing")))
                    .is_err()
            );
            assert!(!final_path.exists() && intent.exists());
            assert_eq!(staging.exists(), short.is_some());
            if let Some(n) = short {
                assert_eq!(fs::read(&staging).unwrap(), &bytes[..n]);
                if n != 0 {
                    fs::write(&staging, vec![0xff; n]).unwrap();
                    assert!(interrupted().reacquire(&reader, id, (256, 256), None, |_| panic!(), |_, _, _, _| panic!()).is_err());
                    fs::write(&staging, &bytes[..n]).unwrap();
                }
            }
            let approved = short.map(|_| (digest.as_str(), total));
            let observed = interrupted()
                .reacquire(
                    &reader,
                    id,
                    (256, 256),
                    approved,
                    |_| panic!(),
                    |branch, at, paid, source| {
                        assert_eq!((branch, at, paid, source), (h(23), position, h(24), body));
                        Ok(())
                    },
                )
                .unwrap();
            assert_eq!(observed, h(23));
            assert_eq!(fs::read(&final_path).unwrap(), bytes);
            assert!(!intent.exists() && !staging.exists());
            assert!(reader.is_held() && reader.permit().is_err());
            assert_eq!(trust::idle::for_start(&input, release).unwrap(), (prior, true));
        }
    }

    #[test]
    fn partial_notice_header_reopens_the_saved_branch_and_its_paid_root_with_a_different_hosts_body() {
        let h = Hash64::from_u64_word;
        let (id, branch, paid) = (h(21), h(22), h(23));
        let name = format!("notice-{id}");
        let body = b"G2FAULT3-original".as_slice();
        for position in [Some((h(24), 2u32, 1u32)), None] {
            for keep_length_prefix in [false, true] {
                let dir = kaspa_database::utils::get_kaspa_tempdir();
                let root = dir.path().canonicalize().unwrap();
                let evidence = root.join("local");
                let inbox = root.join("archive");
                fs::create_dir(&evidence).unwrap();
                fs::create_dir(&inbox).unwrap();
                let mut g = local(&evidence);
                g.inbox = Some(Inbox::open(&inbox, &evidence).unwrap());
                g.seal(true).unwrap();
                g.publish_companion().unwrap();
                g.mark_stopped().unwrap();
                g.published.store(true, Ordering::Release);
                let envelope = |at, reference| {
                    borsh::to_vec(&(g.manifest, id, at, position, g.manifest.roots.liabilities, reference, body)).unwrap()
                };
                let bytes = envelope(branch, paid);
                let digest = sha256_reader(bytes.as_slice()).unwrap();
                let approved = keep_length_prefix.then_some((digest.as_str(), bytes.len() as u64));
                let intent = evidence.join(format!("pending-v1-{name}"));
                let staging = evidence.join(format!("staging-v1-{name}"));
                let final_path = evidence.join(&name);
                let remote = inbox.join(&name);
                let n = if keep_length_prefix {
                    bytes.len() - body.len() - 1
                } else {
                    borsh::object_length(&(g.manifest, id, branch)).unwrap()
                };
                fs::write(&intent, Sha256::new().chain_update(name.as_bytes()).chain_update([0]).chain_update(&bytes).finalize())
                    .unwrap();
                fs::write(&staging, &bytes[..n]).unwrap();
                let read = || Interrupted::before_header(&staging, g.manifest, id).unwrap().unwrap();
                assert!(read().reacquire(&g, id, (256, 8), approved, |_| panic!(), |_, _, _, _| panic!()).is_err());
                fs::write(&remote, envelope(h(31), h(32))).unwrap();
                let missing = read()
                    .reacquire(
                        &g,
                        id,
                        (256, 8),
                        approved,
                        |at| {
                            assert_eq!(at, branch);
                            Err(unavailable("await selected payment history"))
                        },
                        |_, _, _, _| panic!(),
                    )
                    .unwrap_err();
                assert_eq!(missing.kind(), io::ErrorKind::WouldBlock);
                assert!(read().reacquire(&g, id, (256, 8), approved, |_| Ok(h(32)), |_, _, _, _| panic!()).is_err());
                assert_eq!(fs::read(&staging).unwrap(), &bytes[..n]);
                assert!(intent.exists() && !final_path.exists());
                let restored = read()
                    .reacquire(
                        &g,
                        id,
                        (256, 8),
                        approved,
                        |at| {
                            assert_eq!(at, branch);
                            Ok(paid)
                        },
                        |at, pos, reference, raw| {
                            assert_eq!((at, pos, reference, raw), (branch, position, paid, body));
                            Ok(())
                        },
                    )
                    .unwrap();
                assert_eq!(restored, branch);
                assert_eq!(fs::read(&final_path).unwrap(), bytes);
                assert!(!staging.exists() && !intent.exists());
                assert!(g.is_held() && g.permit().is_err());
            }
        }
    }

    #[test]
    fn interrupted_notice_selects_historical_limits_only_for_a_local_or_doubly_pinned_branch() {
        let h = Hash64::from_u64_word;
        let (id, branch, paid) = (h(60), h(61), h(62));
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let root = dir.path().canonicalize().unwrap();
        let evidence = root.join("local");
        let archive = root.join("archive");
        fs::create_dir(&evidence).unwrap();
        fs::create_dir(&archive).unwrap();
        let mut guard = local(&evidence);
        guard.inbox = Some(Inbox::open(&archive, &evidence).unwrap());
        guard.seal(true).unwrap();
        guard.publish_companion().unwrap();
        guard.mark_stopped().unwrap();
        let name = format!("notice-{id}");
        let intent = evidence.join(format!("pending-v1-{name}"));
        let stage = evidence.join(format!("staging-v1-{name}"));
        let remote = archive.join(&name);
        let read = || Interrupted::before_header(&stage, guard.manifest, id).unwrap().unwrap();
        let absent = || Err(io::ErrorKind::Unsupported.into());
        let history = |at| {
            assert_eq!(at, branch);
            Ok((20000, 400))
        };
        fs::write(&stage, borsh::to_vec(&(guard.manifest, id, branch)).unwrap()).unwrap();
        assert_eq!(read().read_limits(&guard, id, || panic!(), history, || panic!()).unwrap(), (20000, 400));
        assert!(read().read_limits(&guard, id, || panic!(), |_| Err(unavailable("stale branch")), || panic!()).is_err());
        fs::remove_file(&stage).unwrap();
        let body = [PREFIX.as_slice(), &[9; 16384]].concat();
        let bytes =
            borsh::to_vec(&(guard.manifest, id, branch, None::<Location>, guard.manifest.roots.liabilities, paid, body.as_slice()))
                .unwrap();
        let hash = sha256_reader(bytes.as_slice()).unwrap();
        let approval = || Ok((hash.as_str(), bytes.len() as u64));
        fs::write(&remote, &bytes).unwrap();
        let pin = Sha256::new().chain_update(name.as_bytes()).chain_update([0]).chain_update(&bytes).finalize();
        assert!(read().read_limits(&guard, id, approval, |_| panic!(), absent).is_err());
        fs::write(&intent, [1; 32]).unwrap();
        assert!(read().read_limits(&guard, id, approval, |_| panic!(), absent).is_err());
        fs::write(&intent, &pin).unwrap();
        assert!(read().read_limits(&guard, id, || Err(unavailable("no pin")), |_| panic!(), absent).is_err());
        assert!(read().read_limits(&guard, id, || panic!(), |_| panic!(), || Err(invalid("checkpoint differs"))).is_err());
        assert_eq!(read().read_limits(&guard, id, || panic!(), |_| panic!(), || Ok((3, 4))).unwrap(), (3, 4));
        assert!(read().read_limits(&guard, id, || Ok(("wrong", bytes.len() as u64)), |_| panic!(), absent).is_err());
        let mut changed = bytes.clone();
        *changed.last_mut().unwrap() ^= 1;
        fs::write(&remote, &changed).unwrap();
        assert!(read().read_limits(&guard, id, approval, |_| panic!(), absent).is_err());
        fs::write(&remote, &bytes).unwrap();
        let limits = read().read_limits(&guard, id, approval, history, absent).unwrap();
        assert_eq!(limits, (20000, 400));
        assert!(!stage.exists() && !evidence.join(&name).exists() && intent.exists());
        read()
            .reacquire(
                &guard,
                id,
                limits,
                Some(approval().unwrap()),
                |_| panic!(),
                |at, location, reference, content| {
                    assert_eq!((at, location, reference, content), (branch, None, paid, body.as_slice()));
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(fs::read(evidence.join(name)).unwrap(), bytes);
        assert!(!intent.exists() && guard.is_held() && guard.permit().is_err());
    }

    #[test]
    fn a_complete_local_header_always_selects_the_original_branch_for_a_body_only_retry() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let g = local(dir.path());
        let h = Hash64::from_u64_word;
        let id = h(40);
        let path = g.evidence.join(format!("staging-v1-notice-{id}"));
        for at in [None, Some((h(41), 0u32, 1u32))] {
            let bytes = borsh::to_vec(&(g.manifest, id, h(42), at, g.manifest.roots.liabilities, h(43), 48u32)).unwrap();
            fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
            assert!(Interrupted::before_header(&path, g.manifest, id).unwrap().is_some());
            fs::write(&path, &bytes).unwrap();
            assert!(Interrupted::before_header(&path, g.manifest, id).unwrap().is_none());
        }
    }
}
