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

pub(super) struct Interrupted(Option<File>);

impl Interrupted {
    pub(super) fn before_header(path: &Path, issuer: ManifestV1, id: Hash64) -> io::Result<Option<Self>> {
        let stat = match fs::symlink_metadata(path) {
            Ok(m) if m.is_file() => m,
            Ok(_) => return Err(invalid("invalid interrupted notice file")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Some(Self(None))),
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
        same(&file, path)?;
        Ok(Some(Self(Some(file))))
    }

    pub(super) fn reacquire(
        self,
        guard: &Guard,
        id: Hash64,
        cap: u32,
        frame: u32,
        approval: Option<(&str, u64)>,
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
            let len = u32::try_from(body.len()).map_err(|_| invalid("oversized mounted notice original"))?;
            let header = borsh::to_vec(&(guard.manifest, id, branch, position, guard.manifest.roots.liabilities, paid, len))?;
            if let Some((digest, bytes)) = approval {
                if header.len() as u64 + u64::from(len) != bytes {
                    return Err(invalid("mounted notice length differs from independent approval"));
                }
                verify_review_original(digest, guard.manifest, id, branch, position, paid, &body)?;
            }
            guard.restore_notice_suffix(id, self.0.as_ref(), &header, &body, || {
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
            assert!(interrupted().reacquire(&reader, id, 256, 256, None, |_, _, _, _| panic!()).is_err());
            reader.prepare_stopped_reader();
            reader.published.store(true, Ordering::Release);
            for wrong in [original(h(25), h(24)), original(h(23), h(26)), bytes[..bytes.len() - 1].to_vec()] {
                fs::write(&remote, wrong).unwrap();
                assert!(interrupted().reacquire(&reader, id, 256, 256, None, |_, _, _, _| panic!()).is_err());
            }
            fs::write(&remote, &bytes).unwrap();
            let total = bytes.len() as u64;
            for pin in [("wrong", total), (digest.as_str(), total + 1)] {
                assert!(interrupted().reacquire(&reader, id, 256, 256, Some(pin), |_, _, _, _| panic!()).is_err());
            }
            assert!(interrupted().reacquire(&reader, id, 256, 256, None, |_, _, _, _| Err(unavailable("history missing"))).is_err());
            assert!(!final_path.exists() && intent.exists());
            assert_eq!(staging.exists(), short.is_some());
            if let Some(n) = short {
                assert_eq!(fs::read(&staging).unwrap(), &bytes[..n]);
                if n != 0 {
                    fs::write(&staging, vec![0xff; n]).unwrap();
                    assert!(interrupted().reacquire(&reader, id, 256, 256, None, |_, _, _, _| panic!()).is_err());
                    fs::write(&staging, &bytes[..n]).unwrap();
                }
            }
            let approved = short.map(|_| (digest.as_str(), total));
            let observed = interrupted()
                .reacquire(&reader, id, 256, 256, approved, |branch, at, paid, source| {
                    assert_eq!((branch, at, paid, source), (h(23), position, h(24), body));
                    Ok(())
                })
                .unwrap();
            assert_eq!(observed, h(23));
            assert_eq!(fs::read(&final_path).unwrap(), bytes);
            assert!(!intent.exists() && !staging.exists());
            assert!(reader.is_held() && reader.permit().is_err());
            assert_eq!(trust::idle::for_start(&input, release).unwrap(), (prior, true));
        }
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
