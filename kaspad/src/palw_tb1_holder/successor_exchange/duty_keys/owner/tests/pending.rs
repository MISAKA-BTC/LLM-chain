//! Synthetic KEY02 fixture. No real owner secrets, network or wallet.
use super::*;
use OwnerMode::{Local, Separate};

fn pin(root: &Path, i: &Intent, request: &[u8]) {
    let parsed = i.public_request(request).unwrap();
    let name = format!("common-role-keys-{}-{}", i.assignment, i.seat);
    retain_once(root, &name, &parsed.consent.message(parsed.body)).unwrap();
}

#[test]
fn local_restart_uses_the_last_reservation_and_does_not_regenerate_possessions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (params, i, request, packet) = fixture(root);
    fs::remove_file(root.join("owner-mode")).unwrap();
    let open = || Worker::open(root, &params).unwrap().unwrap();
    let mut w = open();
    let prior = Intent { parent_authority: h(301), assignment: h(302), ..i.clone() };
    w.reserve_intent(&prior, 32_101).unwrap();
    let slot = w.reserve_intent(&i, 32_101).unwrap();
    assert_eq!(slot + 1, usize::from(w.terms.maximum_bindings));
    pin(root, &i, &request);
    w.stage_owner(slot, &i, Local, &request).unwrap();
    drop(w);
    let mut restored = open();
    assert!(restored.signing_record(&i, 32_102, false).is_err());
    assert!(restored.signing_record(&i, 33_000, true).is_err());
    assert_eq!(restored.signing_record(&i, 32_102, true).unwrap(), (slot, None));
    assert_eq!(restored.pending_owner(slot, &i, Local).unwrap().unwrap(), request);
    assert!(restored.arm_split(slot, &i).is_err());
    assert_eq!(restored.intents.len(), slot + 1);
    let binding = authenticate(&request, &i, &restored).unwrap();
    restored.begin_owner(slot, &i, Local, &request).unwrap();
    restored.check_owner_request(slot, &i, &binding, &request).unwrap();
    assert!(restored.begin_owner(slot, &i, Local, &request).is_err());
    assert!(open().signing_record(&i, 32_102, true).is_err());
    retain_once(root, &restored.name(slot, "packet"), &packet).unwrap();
    assert_eq!(open().signing_record(&i, 33_000, false).unwrap(), (slot, Some(packet)));
}

#[test]
fn separate_owner_needs_the_exact_original_and_cannot_convert_to_a_worker() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (params, i, request, packet) = fixture(root);
    let open = || Worker::open(root, &params).unwrap().unwrap();
    let mut w = open();
    w.reserve_intent(&i, 32_101).unwrap();
    authenticate(&request, &i, &w).unwrap();
    w.stage_owner(0, &i, Separate, &request).unwrap();
    let resumed = open();
    assert!(original(&resumed, &i, &request).unwrap().is_none());
    assert!(resumed.begin_owner(0, &i, Separate, &request).is_err());
    assert!(resumed.pending_owner(0, &i, Local).is_err());
    assert!(resumed.split_reply(0, &i, true).is_err());
    let mut other = request.clone();
    *other.last_mut().unwrap() ^= 1;
    assert!(original(&resumed, &i, &other).is_err());
    pin(root, &i, &request);
    assert!(open().begin_owner(0, &i, Separate, &other).is_err());
    assert!(open().public_request_record(0).unwrap().is_none());
    open().begin_owner(0, &i, Separate, &request).unwrap();
    assert!(original(&open(), &i, &request).is_err());
    retain_once(root, &w.name(0, "packet"), &packet).unwrap();
    assert_eq!(original(&open(), &i, &request).unwrap(), Some(packet));
}

#[test]
fn restart_rejects_mixed_or_aliased_journals_and_lost_intent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (params, i, request, _) = fixture(root);
    let mut w = Worker::open(root, &params).unwrap().unwrap();
    w.reserve_intent(&i, 32_101).unwrap();
    w.stage_owner(0, &i, Separate, &request).unwrap();
    let rejected = || assert!(Worker::open(root, &params).is_err());
    let path = root.join(w.name(0, "separate-owner-pending"));
    let alias = root.join("duplicate");
    fs::hard_link(&path, &alias).unwrap();
    rejected();
    fs::remove_file(&alias).unwrap();
    for suffix in ["owner-pending", "request", "packet", "worker-split"] {
        let extra = root.join(w.name(0, suffix));
        fs::write(&extra, [1]).unwrap();
        rejected();
        fs::remove_file(extra).unwrap();
    }
    fs::rename(&path, &alias).unwrap();
    symlink(&alias, &path).unwrap();
    rejected();
    fs::remove_file(&path).unwrap();
    fs::rename(alias, path).unwrap();
    fs::remove_file(root.join(w.name(0, "intent"))).unwrap();
    rejected();
}

#[test]
fn owner_mode_change_after_sync_stops_signing_without_reopening_the_slot() {
    for mode in [Local, Separate] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (params, i, request, _) = fixture(root);
        let marker = root.join("owner-mode");
        if mode == Local {
            fs::remove_file(&marker).unwrap();
        }
        let mut worker = Worker::open(root, &params).unwrap().unwrap();
        let binding = authenticate(&request, &i, &worker).unwrap();
        worker.reserve_intent(&i, 32_101).unwrap();
        pin(root, &i, &request);
        worker.stage_owner(0, &i, mode, &request).unwrap();
        worker.begin_owner(0, &i, mode, &request).unwrap();
        let check = || worker.check_started_owner(0, &i, mode, &binding, &request);
        check().unwrap();
        for name in [worker.name(0, "worker-split"), "worker-mode".into()] {
            let flag = root.join(name);
            fs::write(&flag, worker.id().as_byte_slice()).unwrap();
            assert!(check().is_err());
            fs::remove_file(flag).unwrap();
        }
        if mode == Local {
            fs::write(&marker, worker.id().as_byte_slice()).unwrap();
        } else {
            fs::remove_file(&marker).unwrap();
        }
        assert!(check().is_err());
        assert!(worker.pending_mode(0).unwrap().is_none());
        assert_eq!(worker.public_request_record(0).unwrap(), Some(request));
        assert!(worker.check_unsigned_public(&i).is_err());
    }
}
