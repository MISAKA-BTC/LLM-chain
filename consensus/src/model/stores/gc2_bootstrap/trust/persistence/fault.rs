//! Local protection only. A selected Court receipt already exists in the
//! native ledger. Neither a retained copy nor its absence can set or clear
//! the consensus fault on another selection.
use super::super::{Hash64, Inventory, ManifestV1, Ordering, Read, review::Progress};
use super::{File, Guard, compare, invalid, io, mounted, regular};
use kaspa_consensus_core::palw_state_v2::Gc2FaultReceipt;

pub(in super::super) const FAULT: &str = "selected-fault-v1-";

// A profile has one immutable first fault on each selected history. Use
// its accepting block, not the changing ledger tip, to retain that cause.
pub(in super::super) fn check_fault(pin: ManifestV1, name: &str, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() > 4096 {
        return Err(invalid("oversized retained Court fault"));
    }
    let (manifest, receipt): (ManifestV1, Gc2FaultReceipt) = borsh::from_slice(bytes)?;
    receipt.check_retained_shape()?;
    if manifest != pin
        || receipt.profile() != pin.roots.policy
        || name != format!("{FAULT}{}", receipt.accepting_block())
        || borsh::to_vec(&(manifest, receipt))? != bytes
    {
        return Err(invalid("retained Court fault differs from its stopped issuer or acceptance"));
    }
    Ok(())
}

impl Guard {
    // A reorg may remove the selected receipt before a restart. Preserve
    // the exact observation committed by the stopped issuer's local intent,
    // even if the final link or cleanup did not finish. This does not
    // establish a fault on the new branch or supply a clearance.
    pub(in super::super) fn finish_retained_fault(&self, block: Hash64) -> io::Result<()> {
        if !self.custody_stopped() || self.corrected.is_some() || self.published.load(Ordering::Acquire) {
            return Err(invalid("retained fault save requires the stopped predecessor before publication"));
        }
        self.check_stopped_owner()?;
        let name = format!("{FAULT}{block}");
        let (path, pending) = self.incident_path(&name)?;
        if !pending || !regular(&path)? {
            return Err(super::unavailable("retained Court fault needs its original intent and complete receipt"));
        }
        let source = File::open(&path)?;
        mounted::same(&source, &path)?;
        let mut bytes = Vec::new();
        (&source).take(4097).read_to_end(&mut bytes)?;
        check_fault(self.manifest, &name, &bytes)?;
        mounted::same(&source, &path)?;
        // resume_incident locks and compares the existing intent and
        // rechecks the complete file. Never append to a partial receipt.
        self.resume_incident(&name, &source, &[&bytes])?;
        self.check_stopped_owner()
    }

    // Recheck the physical publication after the factory revalidated
    // the DB owner. An old read cannot complete a different intent or
    // convert a changed selected cut into an additional custody loss.
    pub(in super::super) fn reacquire_selected_fault(
        &self,
        receipt: Gc2FaultReceipt,
        confirm: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        if !self.custody_stopped() || self.corrected.is_some() || self.published.load(Ordering::Acquire) {
            return Err(invalid("fault reacquisition needs the unpublished stopped predecessor"));
        }
        confirm()?;
        self.record_selected_fault(receipt).inspect_err(|_| {
            self.reviewing(Progress::IncompleteOriginal);
            self.custody_loss.store(true, Ordering::Release);
        })?;
        self.reviewing(Progress::ConsensusFault);
        Ok(())
    }

    // The virtual commit has already withdrawn both issuers. This save
    // must not wait for signing or history locks. A failed exclusive review
    // fence leaves the existing custody-loss latch set by the caller.
    pub(in super::super) fn record_selected_fault(&self, receipt: Gc2FaultReceipt) -> io::Result<()> {
        let _inventory = self.incident_inventory(Inventory::Maintenance)?;
        self.check_stopped_owner()?;
        let name = format!("{FAULT}{}", receipt.accepting_block());
        let raw = borsh::to_vec(&(self.manifest, receipt))?;
        check_fault(self.manifest, &name, &raw)?;
        let (path, pending) = self.incident_path(&name)?;
        if !pending && regular(&path)? {
            // A later publication may still carry this same immutable
            // receipt. Recheck it without writing or syncing it again.
            let original = File::open(&path)?;
            mounted::same(&original, &path)?;
            compare(&original, &[&raw], false)?;
            mounted::same(&original, &path)?;
        } else {
            self.persist_stop(&name, &[&raw])?;
        }
        self.check_stopped_owner()
    }
}

#[cfg(test)]
pub(in super::super) fn fault_fixture(pin: ManifestV1, block: u64) -> Gc2FaultReceipt {
    use kaspa_consensus_core::{
        palw_state_v2::gc2_certification::SelectedCertificationReceipt,
        palw_tb1::qf1_terminal_carrier::{Qf1FilingSource, Qf1RefutationReceipt},
    };
    let h = Hash64::from_u64_word;
    let credit = SelectedCertificationReceipt {
        original: h(30),
        attempt: h(31),
        selection: h(32),
        certificate: h(33),
        execution_anchor: h(34),
        weight_le: [1; 64],
    };
    let ruling = Qf1RefutationReceipt {
        case: h(35),
        decision: h(block),
        verdict_marker: [36; 64],
        filing: Qf1FilingSource { transaction: h(37), funding: None },
    };
    let raw = borsh::to_vec(&(1u16, pin.roots.policy, h(38), h(39), credit, h(40), h(block), 41u64, ruling)).unwrap();
    borsh::from_slice(&raw).unwrap()
}

#[cfg(all(test, unix))]
#[test]
fn selected_fault_retains_each_original_through_a_conflict_and_a_later_fault_free_view() {
    use super::super::{Input, fs, idle, tests::local};
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let active = dir.path().canonicalize().unwrap().join("active");
    fs::create_dir(&active).unwrap();
    let g = local(&active);
    let old = g.manifest;
    let first = fault_fixture(old, 71);
    let second = fault_fixture(old, 72);
    let evidence = |receipt: Gc2FaultReceipt| active.join(format!("{FAULT}{}", receipt.accepting_block()));
    let name = format!("{FAULT}{}", first.accepting_block());
    let retained = borsh::to_vec(&(old, first)).unwrap();
    check_fault(old, &name, &retained).unwrap();
    // Keep the filename, accepting block, pin and canonical encoding
    // identical. A different receipt revision or missing work is not valid.
    let offset = borsh::object_length(&old).unwrap();
    let mut wrong_version = retained.clone();
    wrong_version[offset..offset + 2].copy_from_slice(&2u16.to_le_bytes());
    assert!(check_fault(old, &name, &wrong_version).is_err());
    let mut no_work = retained;
    let work = offset + borsh::object_length(&(1u16, first.profile())).unwrap();
    no_work[work..work + first.work().as_byte_slice().len()].fill(0);
    assert!(check_fault(old, &name, &no_work).is_err());
    g.seal(true).unwrap();
    g.publish_companion().unwrap();
    drop(g.veto(Some(first), || panic!()));
    assert!(!evidence(first).exists());
    let signer = g.permit().unwrap();
    drop(g.veto(Some(first), || panic!()).unwrap().withdraw());
    drop(signer);
    assert!(!g.custody_loss.load(super::super::Ordering::Acquire));
    assert_eq!(fs::read(evidence(first)).unwrap(), borsh::to_vec(&(old, first)).unwrap());
    let original = File::open(evidence(first)).unwrap();
    drop(g.veto(Some(first), || panic!()).unwrap().withdraw());
    mounted::same(&original, &evidence(first)).unwrap();

    // Even without a pair, advancing the distribution may only reopen
    // the stopped prior issuer. It must not strand this receipt.
    let target = ManifestV1 { previous: old.digest().unwrap(), generation: old.generation + 1, ..old };
    let input = Input {
        manifest: active.with_file_name("distribution"),
        operator_digest: g.operator,
        evidence: active.clone(),
        recovery_review: None,
        recovery_history: Vec::new(),
        notice_archive: None,
    };
    fs::write(&input.manifest, borsh::to_vec(&target).unwrap()).unwrap();
    assert_eq!(idle::for_start(&input, g.release).unwrap(), (old, true));
    let conflict = ManifestV1 { expires_ms: old.expires_ms + 1, ..old };
    g.stop_conflict(old, conflict).unwrap();
    drop(g.veto(Some(second), || panic!()).unwrap().withdraw());
    assert!(g.veto(None, || panic!()).is_none());
    assert!(g.permit().is_err());
    drop(g);
    let reopened = local(&active);
    assert!(!reopened.healthy(true).unwrap());
    assert_eq!(
        fs::read(active.join(format!("conflicting-manifest-{}", conflict.digest().unwrap()))).unwrap(),
        borsh::to_vec(&(old, conflict)).unwrap()
    );
    for fault in [first, second] {
        assert_eq!(fs::read(evidence(fault)).unwrap(), borsh::to_vec(&(old, fault)).unwrap());
    }
}

#[cfg(all(test, unix))]
#[test]
fn stopped_reopen_reacquires_only_the_selected_fault_matching_the_original_intent() {
    use super::super::{fs, tests::local};
    use super::Pending;
    for partial in [false, true] {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let active = dir.path().canonicalize().unwrap();
        let old = local(&active);
        let pin = old.manifest;
        old.seal(true).unwrap();
        old.publish_companion().unwrap();
        let rejected = ManifestV1 { expires_ms: pin.expires_ms + 1, ..pin };
        old.stop_conflict(pin, rejected).unwrap();
        let receipt = fault_fixture(pin, 81);
        let name = format!("{FAULT}{}", receipt.accepting_block());
        let bytes = borsh::to_vec(&(pin, receipt)).unwrap();
        let pending = Pending::new(&active, &name, &[&bytes]).unwrap();
        drop(pending.begin(&old, false).unwrap());
        if partial {
            fs::write(&pending.data, &bytes[..17]).unwrap();
        }
        drop(old);

        let reopened = local(&active);
        reopened.held.store(true, Ordering::Release);
        reopened.prepare_stopped_reader();
        assert!(reopened.reacquire_selected_fault(receipt, || Err(io::ErrorKind::WouldBlock.into())).is_err());
        assert!(!reopened.custody_loss.load(Ordering::Acquire));
        assert!(!pending.original.exists());
        assert_eq!(pending.data.exists(), partial);
        if partial {
            assert_eq!(fs::read(&pending.data).unwrap(), &bytes[..17]);
        }
        assert_eq!(fs::read(&pending.intent).unwrap(), pending.digest);
        reopened.reacquire_selected_fault(receipt, || Ok(())).unwrap();
        assert_eq!(fs::read(&pending.original).unwrap(), bytes);
        assert!(!pending.intent.exists() && !pending.data.exists());
        assert!(active.join(format!("conflicting-manifest-{}", rejected.digest().unwrap())).exists());
        assert!(!active.join("lost-custody-v1").exists());
        assert!(reopened.is_held());
        assert!(reopened.permit().is_err());
        reopened.published.store(true, Ordering::Release);
        assert!(reopened.reacquire_selected_fault(receipt, || panic!()).is_err());
    }
}

#[cfg(all(test, unix))]
#[test]
fn stopped_reader_finishes_only_complete_retained_faults_after_the_selected_branch_changes() {
    use super::super::{fs, tests::local};
    use super::Pending;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let active = dir.path().canonicalize().unwrap();
    let old = local(&active);
    let pin = old.manifest;
    old.seal(true).unwrap();
    old.publish_companion().unwrap();
    old.mark_stopped().unwrap();
    let stage = |number| {
        let receipt = fault_fixture(pin, number);
        let bytes = borsh::to_vec(&(pin, receipt)).unwrap();
        let name = format!("{FAULT}{}", receipt.accepting_block());
        let row = Pending::new(&active, &name, &[&bytes]).unwrap();
        drop(row.begin(&old, false).unwrap());
        fs::write(&row.data, &bytes).unwrap();
        (row, bytes)
    };
    let (complete, original) = stage(91);
    let held = File::open(&complete.data).unwrap();
    let (linked, full) = stage(92);
    fs::hard_link(&linked.data, &linked.original).unwrap();
    let linked_file = File::open(&linked.original).unwrap();
    let (short, partial) = stage(93);
    fs::write(&short.data, &partial[..17]).unwrap();
    let (changed, changed_bytes) = stage(94);
    fs::write(&changed.intent, [3u8; 32]).unwrap();
    let (missing, without_intent) = stage(95);
    fs::remove_file(&missing.intent).unwrap();
    drop(old);

    // There is no selected receipt callback here. Neither a new view
    // nor a separate cause can replace incomplete evidence.
    let reader = local(&active);
    reader.held.store(true, Ordering::Release);
    let review = reader.incident_inventory(Inventory::Review).unwrap();
    reader.prepare_stopped_reader();
    assert!(complete.intent.exists() && complete.data.exists() && !complete.original.exists());
    assert!(linked.intent.exists() && linked.data.exists() && linked.original.exists());
    drop(review);
    reader.prepare_stopped_reader();
    for (row, file, expected) in [(&complete, held, original), (&linked, linked_file, full)] {
        mounted::same(&file, &row.original).unwrap();
        assert_eq!(fs::read(&row.original).unwrap(), expected);
        assert!(!row.intent.exists() && !row.data.exists());
    }
    assert_eq!(fs::read(&short.intent).unwrap(), short.digest);
    assert_eq!(fs::read(&short.data).unwrap(), &partial[..17]);
    assert_eq!(fs::read(&changed.intent).unwrap(), [3u8; 32]);
    assert_eq!(fs::read(&changed.data).unwrap(), changed_bytes);
    assert_eq!(fs::read(&missing.data).unwrap(), without_intent);
    assert!(!missing.intent.exists());
    assert!(!short.original.exists() && !changed.original.exists() && !missing.original.exists());
    assert!(reader.is_held() && reader.permit().is_err());
    reader.published.store(true, Ordering::Release);
    fs::write(&short.data, &partial).unwrap();
    assert!(reader.finish_retained_fault(Hash64::from_u64_word(93)).is_err());
    assert!(short.intent.exists() && short.data.exists() && !short.original.exists());
}
