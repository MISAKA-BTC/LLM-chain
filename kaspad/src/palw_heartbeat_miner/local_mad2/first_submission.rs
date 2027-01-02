//! One local intent for the one-time public T12 enrollment. This cannot be
//! inferred from the last mined child: a later packet can overwrite that
//! pointer and a side branch can still contribute accepted transactions.
//! A record is not proof of delivery. Preserve it for selected-chain, input
//! and owner-consent reconciliation even if the node never saw the child.
use super::{LocalMad2, Publication};
use kaspa_consensus_core::{Hash64, config::params::Params, hashing::tx::hash, palw_tb1::mad2_authority, tx::TransactionOutpoint};
use serde::Serialize;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

const FILE: &str = "testnet12-mad2-first-submit.json";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Enrollment {
    stage_id: Hash64,
    reviewed_parent: Hash64,
    parent: Hash64,
    deadline_exclusive: u64,
    marker: Hash64,
    transaction_ids: [Hash64; 2],
    transaction_hashes: [Hash64; 2],
    fee_inputs: [TransactionOutpoint; 2],
}

impl Enrollment {
    pub(super) fn for_packet(params: &Params, daa: u64, packet: &LocalMad2) -> io::Result<Option<Self>> {
        let Some(stage) = params.palw_mad2_first.filter(|s| daa >= s.activation_daa) else { return Ok(None) };
        if !packet
            .transactions
            .iter()
            .any(|t| t.payload.starts_with(mad2_authority::TAG) || t.payload.starts_with(mad2_authority::BOND_CONSENT_TAG))
        {
            return Ok(None);
        }
        let invalid = || io::Error::other("first enrollment requires the reviewed, funded pair at its original boundary");
        let [register, consent] = packet.transactions.as_slice() else { return Err(invalid()) };
        if params.palw_t12_model_authority.is_some_and(|f| daa >= f.activation_daa)
            || !stage.accepts(daa)
            || stage.end() != Some(packet.deadline)
            || stage.genesis != params.genesis.hash
            || packet.parent == Hash64::default()
            || packet.reviewed_parent == Hash64::default()
            || !register.payload.starts_with(mad2_authority::TAG)
            || !consent.payload.starts_with(mad2_authority::BOND_CONSENT_TAG)
            || register.inputs.len() != 1
            || consent.inputs.len() != 1
            || register.inputs[0].previous_outpoint == consent.inputs[0].previous_outpoint
        {
            return Err(invalid());
        }
        Ok(Some(Self {
            stage_id: stage.id()?,
            reviewed_parent: packet.reviewed_parent,
            parent: packet.parent,
            deadline_exclusive: packet.deadline,
            marker: packet.commitment,
            transaction_ids: [register.id(), consent.id()],
            transaction_hashes: [hash(register), hash(consent)],
            fee_inputs: [register.inputs[0].previous_outpoint, consent.inputs[0].previous_outpoint],
        }))
    }

    // An older pointer can name another parent whose transactions later
    // merge. Even a partial write or a dangling link needs reconciliation.
    // Never open an unknown pointer here (it may not be a regular file).
    pub(super) fn available(&self, path: &Path) -> io::Result<()> {
        require_absent(&path.with_file_name(FILE))?;
        require_absent(&path.with_extension("submitted-child"))?;
        require_absent(&path.with_extension("submitted-child.tmp"))
    }
}

fn require_absent(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::other("existing first enrollment evidence; reconcile before submission")),
    }
}

impl Publication {
    pub(in crate::palw_heartbeat_miner) fn is_first(&self) -> bool {
        self.first.is_some()
    }

    pub(in crate::palw_heartbeat_miner) fn record_child(&self, path: &Path, parent: Hash64, child: Hash64) -> io::Result<()> {
        if let Some(guard) = &self.relay {
            guard.reserve(parent, child)?;
        }
        if !self.is_first() {
            return super::super::submitted_child::write(path, parent.as_bytes(), child.as_bytes());
        }
        self.reserve_first(path, parent, child)?;
        // Preserve the durable intent even if another writer left evidence
        // between the availability check and the directory flush.
        write_first_pointer(path, parent, child)
    }

    pub(super) fn reserve_first(&self, path: &Path, parent: Hash64, child: Hash64) -> io::Result<()> {
        let Some(enrollment) = &self.first else { return Ok(()) };
        if enrollment.parent != parent || child == parent || child == Hash64::default() {
            return Err(io::Error::other("wrong first enrollment parent or child"));
        }
        enrollment.available(path)?;
        let record = path.with_file_name(FILE);
        let dir = record.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        let receipt = serde_json::json!({
            "version":1, "enrollment":enrollment, "child":child, "importEpoch":self.epoch,
            "packetBlake2b":self.digest.to_hex().as_str(),
        });
        serde_json::to_writer(&mut tmp, &receipt)?;
        tmp.write_all(b"\n")?;
        tmp.as_file().sync_all()?;
        // No replacing another publication after both observed an empty path.
        tmp.persist_noclobber(&record).map_err(|e| e.error)?;
        fs::File::open(dir)?.sync_all()
    }
}

fn write_first_pointer(path: &Path, parent: Hash64, child: Hash64) -> io::Result<()> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&parent.as_bytes())?;
    tmp.write_all(&child.as_bytes())?;
    tmp.as_file().sync_all()?;
    require_absent(&path.with_extension("submitted-child.tmp"))?;
    tmp.persist_noclobber(path.with_extension("submitted-child")).map_err(|e| e.error)?;
    fs::File::open(dir)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_heartbeat_miner::submitted_child;

    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }
    fn intent(parent: Hash64) -> Publication {
        let first = Enrollment {
            stage_id: h(1),
            reviewed_parent: h(2),
            parent,
            deadline_exclusive: 9999,
            marker: h(4),
            transaction_ids: [h(5), h(6)],
            transaction_hashes: [h(7), h(8)],
            fee_inputs: [TransactionOutpoint::new(h(9), 0), TransactionOutpoint::new(h(9), 1)],
        };
        Publication { relay: None, path: Default::default(), first: Some(first), epoch: 3, digest: blake2b_simd::blake2b(b"first") }
    }

    // The callback models the result of the native template checks, not
    // consent verification. Exercise the actual file watch, nonce window,
    // cancellation signal and crash journal together without a live node.
    #[tokio::test]
    async fn install_during_empty_grind_never_creates_a_first_submission() {
        use crate::palw_heartbeat_miner::{GrindOutcomeV1, grind_nonce_windows_v1, template_refresh};
        use std::time::{Duration, Instant};
        for solved in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("packet.json");
            let mailbox = template_refresh::Mailboxes::before_read(None, Some(&path)).unwrap();
            let refresh = template_refresh::Refresh::default();
            let signal = refresh.clone();
            let (started, ready) = tokio::sync::oneshot::channel();
            let grind = tokio::task::spawn_blocking(move || {
                let mut first = Some(started);
                grind_nonce_windows_v1(
                    8,
                    4,
                    |window| {
                        assert_eq!(window, 0..4);
                        first.take().unwrap().send(()).unwrap();
                        let deadline = Instant::now() + Duration::from_secs(5);
                        while !signal.requested() {
                            assert!(Instant::now() < deadline);
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        solved.then_some(3)
                    },
                    || false,
                    || signal.requested(),
                )
            });
            ready.await.unwrap();
            let pending = dir.path().join("pending");
            fs::write(&pending, b"first").unwrap();
            fs::rename(pending, &path).unwrap();
            let packet = intent(h(3));
            let installed = mailbox.on_install(|| {
                let valid = packet.first.as_ref().unwrap().available(&path).is_ok()
                    && blake2b_simd::blake2b(&fs::read(&path).unwrap()) == packet.digest;
                std::future::ready(valid)
            });
            let better = template_refresh::on_admission((0, 0), || (0, 0), || async { panic!("no pool activity") });
            let replacement = async {
                tokio::select! { () = better => (), () = installed => () }
            };
            let outcome = refresh.join(grind, true, replacement).await.unwrap();
            assert_eq!(outcome, if solved { GrindOutcomeV1::Found(3) } else { GrindOutcomeV1::Superseded });
            packet.first.as_ref().unwrap().available(&path).unwrap();
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
            // A later ordinary pass still has to reserve the exact parent.
            assert!(packet.reserve_first(&path, h(8), h(20)).is_err());
            packet.reserve_first(&path, h(3), h(20)).unwrap();
            assert!(packet.first.as_ref().unwrap().available(&path).is_err());
            assert!(packet.reserve_first(&path, h(3), h(21)).is_err());
        }
    }

    #[test]
    fn crash_before_child_pointer_and_parent_return_cannot_replace_intent() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("mad2.json");
        let record = tmp.path().join(FILE);
        let first = intent(h(3));
        assert!(first.reserve_first(&path, h(8), h(20)).is_err());
        assert!(first.reserve_first(&path, h(3), h(3)).is_err());
        assert!(!record.exists());
        first.reserve_first(&path, h(3), h(20)).unwrap();
        let original = fs::read(&record).unwrap();
        let receipt: serde_json::Value = serde_json::from_slice(&original).unwrap();
        assert_eq!(receipt["child"], serde_json::json!(h(20)));
        assert_eq!(receipt["importEpoch"], 3);
        assert_eq!(receipt["packetBlake2b"], first.digest.to_hex().as_str());
        assert_eq!(submitted_child::read(&path, h(3).as_bytes()).unwrap(), None);
        assert!(intent(h(3)).reserve_first(&path, h(3), h(21)).is_err());
        submitted_child::write(&path, h(11).as_bytes(), h(22).as_bytes()).unwrap();
        assert!(intent(h(11)).reserve_first(&path, h(11), h(23)).is_err());
        let mut reopened = intent(h(3));
        reopened.epoch += 1;
        reopened.digest = blake2b_simd::blake2b(b"replacement");
        assert!(reopened.reserve_first(&tmp.path().join("new.json"), h(3), h(24)).is_err());
        assert_eq!(fs::read(&record).unwrap(), original);
        reopened.first = None;
        reopened.reserve_first(&path, h(3), h(25)).unwrap();
        assert_eq!(fs::read(&record).unwrap(), original);
    }

    #[test]
    fn pre_upgrade_pointer_holds_without_relying_on_local_body_status() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("mad2.json");
        let first = intent(h(3));
        first.first.as_ref().unwrap().available(&path).unwrap();
        submitted_child::write(&path, h(3).as_bytes(), h(4).as_bytes()).unwrap();
        assert!(first.reserve_first(&path, h(3), h(5)).is_err());
        assert!(!tmp.path().join(FILE).exists());
        fs::write(path.with_extension("submitted-child"), b"incomplete").unwrap();
        assert!(first.reserve_first(&path, h(3), h(5)).is_err());
        assert!(!tmp.path().join(FILE).exists());
    }

    #[test]
    fn different_parent_temporary_or_dangling_pointer_blocks_first_publication() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("mad2.json");
        let first = intent(h(3));
        submitted_child::write(&path, h(2).as_bytes(), h(7).as_bytes()).unwrap();
        assert!(first.record_child(&path, h(3), h(8)).is_err());
        assert_eq!(submitted_child::read(&path, h(2).as_bytes()).unwrap(), Some(h(7).as_bytes()));
        fs::remove_file(path.with_extension("submitted-child")).unwrap();
        let partial = path.with_extension("submitted-child.tmp");
        fs::write(&partial, b"partial").unwrap();
        assert!(first.record_child(&path, h(3), h(8)).is_err());
        assert_eq!(fs::read(&partial).unwrap(), b"partial");
        #[cfg(unix)]
        {
            fs::remove_file(&partial).unwrap();
            let target = tmp.path().join("missing");
            for ext in ["submitted-child", "submitted-child.tmp"] {
                let pointer = path.with_extension(ext);
                std::os::unix::fs::symlink(&target, &pointer).unwrap();
                assert!(first.record_child(&path, h(3), h(8)).is_err());
                assert!(pointer.is_symlink() && !target.exists());
                fs::remove_file(pointer).unwrap();
            }
        }
        assert!(!tmp.path().join(FILE).exists());
    }

    #[test]
    fn child_appearing_during_intent_flush_is_preserved() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("mad2.json");
        let first = intent(h(3));
        first.reserve_first(&path, h(3), h(8)).unwrap();
        let record = fs::read(tmp.path().join(FILE)).unwrap();
        submitted_child::write(&path, h(2).as_bytes(), h(7).as_bytes()).unwrap();
        assert!(write_first_pointer(&path, h(3), h(8)).is_err());
        assert_eq!(submitted_child::read(&path, h(2).as_bytes()).unwrap(), Some(h(7).as_bytes()));
        assert_eq!(fs::read(tmp.path().join(FILE)).unwrap(), record);
    }

    #[test]
    fn first_child_retains_pointer_format_and_ordinary_updates_still_work() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("mad2.json");
        let mut publication = intent(h(3));
        publication.record_child(&path, h(3), h(8)).unwrap();
        assert_eq!(submitted_child::read(&path, h(3).as_bytes()).unwrap(), Some(h(8).as_bytes()));
        assert!(publication.record_child(&path, h(3), h(9)).is_err());
        let ordinary = tmp.path().join("model.json");
        publication.first = None;
        publication.record_child(&ordinary, h(4), h(9)).unwrap();
        publication.record_child(&ordinary, h(5), h(10)).unwrap();
        assert_eq!(submitted_child::read(&ordinary, h(5).as_bytes()).unwrap(), Some(h(10).as_bytes()));
    }

    #[test]
    fn two_publishers_cannot_both_reserve_even_with_distinct_packet_names() {
        let tmp = tempfile::tempdir().unwrap();
        let barrier = std::sync::Barrier::new(2);
        let won = std::thread::scope(|scope| {
            let run = |index| {
                let path = tmp.path().join(format!("packet-{index}.json"));
                let publication = intent(h(3));
                publication.first.as_ref().unwrap().available(&path).unwrap();
                barrier.wait();
                publication.reserve_first(&path, h(3), h(index)).is_ok()
            };
            let a = scope.spawn(move || run(10));
            let b = scope.spawn(move || run(11));
            [a.join().unwrap(), b.join().unwrap()]
        });
        assert_ne!(won[0], won[1]);
        let record: serde_json::Value = serde_json::from_slice(&fs::read(tmp.path().join(FILE)).unwrap()).unwrap();
        assert_eq!(record["child"], serde_json::json!(h(if won[0] { 10 } else { 11 })));
    }

    #[test]
    fn partial_intent_or_dangling_link_is_never_a_fresh_permission() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("mad2.json");
        let record = tmp.path().join(FILE);
        let first = intent(h(3));
        fs::write(&record, b"{").unwrap();
        assert!(first.reserve_first(&path, h(3), h(4)).is_err());
        assert_eq!(fs::read(&record).unwrap(), b"{");
        #[cfg(unix)]
        {
            fs::remove_file(&record).unwrap();
            let target = tmp.path().join("missing");
            std::os::unix::fs::symlink(&target, &record).unwrap();
            assert!(first.reserve_first(&path, h(3), h(4)).is_err());
            assert!(!target.exists());
        }
    }
}
