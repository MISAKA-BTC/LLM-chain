//! Local protection only. A selected Court receipt already exists in the
//! native ledger. Neither a retained copy nor its absence can set or clear
//! the consensus fault on another selection.
#[cfg(test)]
use super::super::Hash64;
use super::super::{Inventory, ManifestV1};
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
