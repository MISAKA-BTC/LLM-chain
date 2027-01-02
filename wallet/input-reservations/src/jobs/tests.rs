use super::*;
use crate::shared::{Membership, ResidentInventory, enroll_with_residents, initialize, resident_hold};

fn h(x: u64) -> Hash64 {
    Hash64::from_u64_word(x)
}
fn p(index: u32) -> TransactionOutpoint {
    TransactionOutpoint::new(h(9), index)
}

#[test]
fn one_owner_wins_but_an_independent_job_and_other_genesis_continue() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().join("a");
    let mut ledger = Ledger::open(&home, h(1))?;
    let key = input_key(h(1), p(1))?.as_bytes();
    assert!(Ledger::open(&home, h(1)).is_err());
    ledger.reserve(h(2), b"A", &[(p(1), h(6))])?;
    assert!(!ledger.rows()[0].committed);
    assert!(prepare(&home, [6; 64], &[key], Mode::Fresh).is_err());
    assert!(!busy(&home, h(1), p(1), h(6))?);
    ledger.rollback(h(2))?;
    assert!(ledger.rows().is_empty());
    ledger.reserve(h(2), b"A", &[(p(1), h(6))])?;
    drop(ledger);
    let mut ledger = Ledger::open(&home, h(1))?;
    assert!(ledger.rows().is_empty());
    ledger.reserve(h(2), b"A", &[(p(1), h(6))])?;
    ledger.commit(h(2))?;
    assert!(ledger.rollback(h(2)).is_err());
    assert!(occupied(&home, &key)?);
    assert!(prepare(&home, [6; 64], &[key], Mode::Fresh).is_err());
    assert!(ledger.reserve(h(3), b"B", &[(p(1), h(7)), (p(2), h(8))]).is_err());
    assert!(!occupied(&home, &input_key(h(1), p(2))?.as_bytes())?);
    ledger.reserve(h(4), b"C", &[(p(2), h(8))])?;
    ledger.commit(h(4))?;
    drop(ledger);
    let mut other = Ledger::open(&home, h(5))?;
    assert!(other.rows().is_empty());
    other.reserve(h(2), b"other", &[(p(1), h(8))])?;
    other.commit(h(2))?;
    drop(other);
    let mut resumed = Ledger::open(&home, h(1))?;
    assert_eq!(resumed.rows().len(), 2);
    resumed.reserve(h(2), b"A", &[(p(1), h(6))])?;
    resumed.commit(h(2))?;
    assert!(resumed.reserve(h(2), b"changed", &[(p(1), h(6))]).is_err());
    resumed.reserve(h(5), b"legacy", &[])?;
    resumed.commit(h(5))
}

#[test]
fn standalone_wallet_and_source_handoff_replay_the_exact_image_only() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().join("a");
    let mut ledger = Ledger::open(&home, h(1))?;
    let key = input_key(h(1), p(3))?.as_bytes();
    prepare(&home, [8; 64], &[key], Mode::Fresh)?.commit()?;
    assert!(ledger.reserve(h(8), b"lost", &[(p(3), h(3))]).is_err());
    ledger.pin_source(h(2), p(1), h(5))?;
    ledger.pin_source(h(2), p(1), h(5))?;
    assert!(ledger.pin_source(h(2), p(1), h(6)).is_err());
    assert!(ledger.reserve(h(7), b"cannot repurpose", &[(p(1), h(5))]).is_err());
    assert!(ledger.pin_inputs_with(h(3), &[(p(1), h(6))], || panic!("foreign image")).is_err());
    assert!(ledger.pin_inputs_with(h(3), &[(p(1), h(5))], || Err(ErrorKind::Interrupted.into())).is_err());
    drop(ledger);
    let mut resumed = Ledger::open(&home, h(1))?;
    let mut stages = 0;
    for _ in 0..2 {
        resumed.pin_inputs_with(h(3), &[(p(1), h(5))], || {
            stages += 1;
            Ok(())
        })?;
    }
    assert_eq!(stages, 2);
    assert!(resumed.pin_inputs_with(h(4), &[(p(1), h(5))], || panic!("new owner")).is_err());
    assert!(busy(&home, h(1), p(1), h(6))?);
    assert!(!busy(&home, h(1), p(1), h(5))?);
    assert!(resumed.rows().is_empty());
    Ok(())
}

#[test]
fn standalone_jobs_move_with_payer_records_and_review_transfers_once() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let [a, b, root, book, second] = ["a", "b", "payer", "book", "review"].map(|s| tmp.path().join(s));
    private(&root)?;
    private(&second)?;
    let id = initialize(&book, 2)?.book;
    let genesis = h(1);
    let mut local = Ledger::open(&a, genesis)?;
    local.reserve(h(2), b"offer", &[(p(1), h(3)), (p(2), Hash64::default()), (p(3), h(6))])?;
    local.commit(h(2))?;
    local.pin_inputs(h(5), &[(p(1), h(3))])?;
    let join = |home: &Path, slot: u8, dir: &Path| {
        enroll_with_residents(home, &book, id, slot, &[], &[], |_| Ok(vec![]), |_, _| Ok(vec![]),
            &[dir.into()], |_| {
                let policy = h(10 + u64::from(slot));
                let groups = if slot == 0 {
                    vec![resident_hold(genesis, policy, 0, h(5), &[(p(1), h(3), h(4))])?]
                } else {
                    vec![]
                };
                Ok(vec![ResidentInventory { root: dir.into(), genesis, policy, groups }])
            })
    };
    assert!(join(&a, 0, &root).is_err());
    drop(local);
    assert!(!join(&a, 0, &root)?);
    assert!(Ledger::open(&a, genesis).is_err());
    assert!(!join(&a, 0, &root)?);
    assert!(join(&b, 1, &second)?);
    let mut ledger = Ledger::open(&b, genesis)?;
    assert!(ledger.shared() && !ledger.rows()[0].local);
    assert!(Ledger::open(&a, genesis).is_err());
    assert!(busy(&b, genesis, p(2), h(7))?);
    assert!(busy(&b, genesis, p(3), h(6))?);
    assert!(!busy(&a, genesis, p(3), h(6))?);
    ledger.bind(h(2), p(2), h(7))?;
    ledger.bind(h(2), p(2), h(7))?;
    assert!(ledger.bind(h(2), p(2), h(8)).is_err());
    assert!(!busy(&b, genesis, p(2), h(7))?);
    assert!(busy(&a, genesis, p(2), h(7))?);
    drop(ledger);
    let grant_points = [(p(2), h(7), h(8))];
    let grant = resident_hold(genesis, h(11), 0, h(12), &grant_points)?;
    let left = Membership::open(&a)?.unwrap();
    let right = Membership::open(&b)?.unwrap();
    assert!(right.commit_resident(&grant, false, || panic!("wrong contract")).is_err());
    assert!(left.commit_resident_for(&grant, false, genesis, h(11), &grant_points, || panic!("wrong member")).is_err());
    assert!(right.commit_resident_for(&grant, false, genesis, h(11), &grant_points, || Ok(()))?);
    assert!(right.commit_resident_for(&grant, true, genesis, h(11), &grant_points, || Ok(()))?);
    assert!(Ledger::open(&a, genesis)?.rows()[0].local);
    Ok(())
}

#[test]
fn unpublished_tail_is_ignored_and_a_lost_or_replaced_log_never_reopens() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().join("a");
    let mut ledger = Ledger::open(&home, h(1))?;
    ledger.reserve(h(2), b"original", &[])?;
    ledger.commit(h(2))?;
    drop(ledger);
    let path = home.join(store::DIR);
    let log = path.join("events");
    let original = log.metadata()?.len();
    let mut file = OpenOptions::new().append(true).open(&log)?;
    file.write_all(b"partial event")?;
    file.sync_all()?;
    drop(file);
    let ledger = Ledger::open(&home, h(1))?;
    assert_eq!(ledger.rows()[0].bytes, b"original");
    assert_eq!(log.metadata()?.len(), original);
    let old = home.join("backup");
    fs::rename(&path, &old)?;
    assert!(ledger.check().is_err());
    assert!(Ledger::open(&home, h(1)).is_err());
    private(&path)?;
    for item in fs::read_dir(&old)? {
        let item = item?;
        fs::copy(item.path(), path.join(item.file_name()))?;
    }
    assert!(Ledger::open(&home, h(1)).is_err());
    Ok(())
}

#[test]
fn head_publication_before_confirmation_is_durable_but_a_stale_head_is_rejected() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().join("a");
    let mut ledger = Ledger::open(&home, h(1))?;
    let confirm = home.join(store::CONFIRMED);
    let head = home.join(store::DIR).join("head");
    let initial = fs::read(&confirm)?;
    ledger.reserve(h(2), b"A", &[(p(1), h(6))])?;
    ledger.commit(h(2))?;
    drop(ledger);
    fs::write(&confirm, &initial)?;
    let resumed = Ledger::open(&home, h(1))?;
    assert_eq!(resumed.rows().len(), 1);
    assert_eq!(fs::read(&confirm)?, fs::read(&head)?);
    drop(resumed);
    fs::write(&head, &initial)?;
    assert!(Ledger::open(&home, h(1)).is_err());
    assert!(prepare(&home, [8; 64], &[input_key(h(1), p(1))?.as_bytes()], Mode::Fresh).is_err());
    Ok(())
}

#[test]
fn migration_conflict_does_not_freeze_an_unjoined_payer() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let [a, b, book] = ["a", "b", "book"].map(|s| tmp.path().join(s));
    let id = initialize(&book, 2)?.book;
    for (home, id) in [(&a, h(2)), (&b, h(3))] {
        let mut writer = Ledger::open(home, h(1))?;
        writer.reserve(id, b"local", &[(p(1), h(6))])?;
        writer.commit(id)?;
    }
    assert!(!shared::enroll(&a, &book, id, 0, |_| Ok(vec![]))?);
    assert!(shared::enroll(&b, &book, id, 1, |_| Ok(vec![])).is_err());
    assert_eq!(shared::resident_status(&b)?, shared::ResidentStatus::Standalone);
    assert_eq!(Ledger::open(&b, h(1))?.rows()[0].owner, h(3));
    Ok(())
}

#[test]
fn legacy_import_reserves_only_free_fees_and_never_transfers_an_old_payment() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().join("a");
    let mut book = Ledger::open(&home, h(1))?;
    book.pin_inputs(h(9), &[(p(1), h(11))])?;
    let old = [(p(1), Hash64::default()), (p(2), Hash64::default())];
    book.reserve_legacy(h(2), b"old", &old)?;
    assert!(prepare(&home, [7; 64], &[input_key(h(1), p(2))?.as_bytes()], Mode::Fresh).is_err());
    book.rollback(h(2))?;
    assert!(!occupied(&home, &input_key(h(1), p(2))?.as_bytes())?);
    assert!(occupied(&home, &input_key(h(1), p(1))?.as_bytes())?);
    book.reserve_legacy(h(2), b"old", &old)?;
    book.commit(h(2))?;
    drop(book);
    let mut book = Ledger::open(&home, h(1))?;
    assert!(busy(&home, h(1), p(2), h(12))?);
    book.bind(h(2), p(1), h(11))?;
    assert!(book.bind(h(2), p(1), h(12)).is_err());
    assert!(book.pin_inputs(h(10), &[(p(1), h(11))]).is_err());
    book.bind(h(2), p(2), h(12))?;
    book.pin_inputs(h(10), &[(p(2), h(12))])?;
    book.reserve_legacy(h(2), b"old", &old)?;
    book.commit(h(2))?;
    assert!(book.reserve_legacy(h(2), b"old", &old[1..]).is_err());
    assert!(book.reserve(h(2), b"old", &old[1..]).is_err());
    assert!(book.bind(h(2), p(2), h(13)).is_err());
    assert!(book.bind(h(2), p(3), h(13)).is_err());
    assert_eq!(book.rows().len(), 1);
    Ok(())
}

#[test]
fn legacy_import_checks_physical_holds_and_aborts_on_another_job_or_source() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().join("a");
    let mut book = Ledger::open(&home, h(1))?;
    let key = input_key(h(1), p(1))?.as_bytes();
    prepare(&home, [6; 64], &[key], Mode::Fresh)?.commit()?;
    book.pin_source(h(30), p(2), h(7))?;
    let want = |n| (p(n), Hash64::default());
    assert!(book.reserve_legacy(h(2), b"old", &[want(1), want(3), want(2)]).is_err());
    assert!(!occupied(&home, &input_key(h(1), p(3))?.as_bytes())?);
    book.reserve_legacy(h(2), b"old", &[want(1), want(3)])?;
    book.commit(h(2))?;
    assert!(book.reserve_legacy(h(3), b"other", &[want(3), want(4)]).is_err());
    assert!(!occupied(&home, &input_key(h(1), p(4))?.as_bytes())?);
    book.bind(h(2), p(1), h(8))?;
    assert!(book.pin_inputs(h(10), &[(p(1), h(8))]).is_err());
    fs::remove_file(home.join(name(&key)))?;
    assert!(book.bind(h(2), p(1), h(8)).is_err());
    assert!(book.reserve_legacy(h(3), b"other", &[want(1), want(4)]).is_err());
    Ok(())
}

#[test]
fn funding_preview_counts_tentative_and_committed_claims_without_owner_exemption() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let home = root.path().join("worker");
    let mut ledger = Ledger::open(&home,h(1))?;
    ledger.reserve(h(2),b"pending",&[(p(1),h(6))])?;
    let points = [p(1),p(2),p(1)];
    assert_eq!(ledger.claimed_inputs(&points)?,[true,false,true]);
    ledger.rollback(h(2))?;
    assert_eq!(ledger.claimed_inputs(&points)?,[false;3]);
    ledger.reserve(h(2),b"committed",&[(p(2),h(7))])?;
    ledger.commit(h(2))?;
    drop(ledger);
    assert_eq!(Ledger::open(&home,h(1))?.claimed_inputs(&points)?,[false,true,false]);
    assert_eq!(Ledger::open(&home,h(3))?.claimed_inputs(&points)?,[false;3]);
    Ok(())
}

#[test]
fn supplier_pair_is_exclusive_and_required_after_restart() -> io::Result<()> {
    let tmp=tempfile::tempdir()?;
    let home=tmp.path().join("stock");
    let mut ledger=Ledger::open(&home,h(1))?;
    let points=[1,2,3,4,5].map(|n|(p(n),Hash64::default()));
    ledger.reserve(h(2),b"job",&points)?;
    assert!(ledger.check_committed(h(2),b"job",&points).is_err());
    ledger.commit(h(2))?;
    drop(ledger);
    let mut ledger=Ledger::open(&home,h(1))?;
    ledger.check_committed(h(2),b"job",&points)?;
    assert!(ledger.check_committed(h(2),b"job",&points[..3]).is_err());
    assert!(ledger.check_committed(h(2),b"other",&points).is_err());
    assert!(ledger.reserve(h(3),b"next",&points[3..]).is_err());
    ledger.reserve(h(3),b"next",&[(p(6),Hash64::default())])?;
    Ok(())
}
