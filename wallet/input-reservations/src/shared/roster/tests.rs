use super::*;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn group(index: usize, tag: u64) -> io::Result<RequiredHold> {
    resident_hold(h(1), h(2), index, h(tag), &[(TransactionOutpoint::new(h(3), index as u32), h(100 + index as u64), h(4))])
}

fn resident(home: &Path, path: &Path, book: Hash64, slot: u8, root: &Path, groups: &[u64]) -> io::Result<bool> {
    enroll_with_residents(
        home,
        path,
        book,
        slot,
        &[],
        &[],
        |_| Ok(vec![]),
        |_, _| Ok(vec![]),
        &[root.into()],
        |dirs| {
            assert_eq!(dirs, &[root.canonicalize()?]);
            Ok(vec![ResidentInventory {
                root: dirs[0].clone(),
                genesis: h(1),
                policy: h(2),
                groups: groups.iter().enumerate().map(|(i, &n)| group(i, n)).collect::<io::Result<Vec<_>>>()?,
            }])
        },
    )
}

#[test]
fn standalone_registration_fences_scan_and_allows_only_the_frozen_prefix() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let [a, b, r, book] = ["a", "b", "r", "book"].map(|s| tmp.path().join(s));
    let id = initialize(&book, 2)?.book;
    private(&r)?;
    let guard = resident_guard(&a, &r)?;
    assert_eq!(resident_status(&a)?, ResidentStatus::Standalone);
    assert!(resident(&a, &book, id, 0, &r, &[5]).is_err());
    drop(guard);
    assert!(enroll(&a, &book, id, 0, |_| Ok(vec![])).is_err());
    assert!(!resident(&a, &book, id, 0, &r, &[5])?);
    assert_eq!(resident_status(&a)?, ResidentStatus::Joining);
    assert!(resident_guard(&a, &r).is_err());
    assert!(Membership::open(&a).is_err());
    assert!(!resident(&a, &book, id, 0, &r, &[5])?);
    assert!(resident(&a, &book, id, 0, &r, &[]).is_err());
    assert!(resident(&a, &book, id, 0, &r, &[5, 6]).is_err());
    assert!(enroll(&b, &book, id, 1, |_| Ok(vec![]))?);
    assert_eq!(resident_status(&a)?, ResidentStatus::Ready);
    let m = Membership::open(&a)?.unwrap();
    m.check_resident_target(&r, h(1), h(2))?;
    m.check_resident(&r, h(1), h(2), &[group(0, 5)?])?;
    assert!(m.check_resident(&r, h(1), h(2), &[]).is_err());
    assert!(m.check_resident(&r, h(1), h(2), &[group(0, 7)?]).is_err());
    assert!(m.check_resident_target(&r, h(1), h(9)).is_err());
    assert!(m.check_resident_target(&b, h(1), h(2)).is_err());
    let key = input_key(h(1), TransactionOutpoint::new(h(3), 0))?.as_bytes();
    assert!(occupied(&b, &key)?);
    assert!(prepare(&b, [9; 64], &[key], Mode::Fresh).is_err());
    assert!(resident(&a, &book, id, 0, &r, &[5, 6]).is_err());
    m.hold(&group(1, 6)?, false)?;
    m.check_resident(&r, h(1), h(2), &[group(0, 5)?, group(1, 6)?])?;
    assert!(resident(&a, &book, id, 0, &r, &[5, 6])?);
    fs::remove_file(book.join(name(&key)))?;
    assert!(resident(&a, &book, id, 0, &r, &[5, 6]).is_err());
    assert!(!book.join(name(&key)).exists());
    Ok(())
}

#[test]
fn failed_scan_leaves_legacy_payer_writable_and_only_a_successful_scan_freezes_directories() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let [a, b, r, s, book] = ["a", "b", "r", "s", "book"].map(|s| tmp.path().join(s));
    let id = initialize(&book, 2)?.book;
    private(&r)?;
    private(&s)?;
    let start = |root: &Path| {
        enroll_with_residents(
            &a,
            &book,
            id,
            0,
            &[],
            &[],
            |_| Ok(vec![]),
            |_, _| Ok(vec![]),
            &[root.into()],
            |_| {
                assert!(resident_guard(&a, root).is_err());
                Err(ErrorKind::Interrupted.into())
            },
        )
    };
    assert_eq!(start(&r).unwrap_err().kind(), ErrorKind::Interrupted);
    assert_eq!(resident_status(&a)?, ResidentStatus::Standalone);
    assert!(!a.join(PIN).exists());
    assert!(!book.join("joining-0").exists());
    assert!(!book.join(BARRIER).exists());
    drop(resident_guard(&a, &r)?);
    // A later interruption after a successful resident scan must preserve
    // the complete original plan and disallow new standalone writes.
    let interrupted = enroll_with_residents(
        &a,
        &book,
        id,
        0,
        &[],
        &[],
        |_| Err(ErrorKind::Interrupted.into()),
        |_, _| Ok(vec![]),
        std::slice::from_ref(&r),
        |_| Ok(vec![ResidentInventory { root: r.clone(), genesis: h(1), policy: h(2), groups: vec![] }]),
    );
    assert_eq!(interrupted.unwrap_err().kind(), ErrorKind::Interrupted);
    assert!(resident_guard(&a, &r).is_err());
    assert!(book.join(BARRIER).exists());
    assert!(resident(&a, &book, id, 0, &s, &[]).is_err());
    assert!(!resident(&a, &book, id, 0, &r, &[])?);
    assert!(resident(&b, &book, id, 1, &s, &[]).is_err());
    assert!(member(&book, 1)?.is_none());
    assert_eq!(resident_status(&b)?, ResidentStatus::Standalone);
    assert!(Membership::open(&a).is_err());
    Ok(())
}

fn old(home: &Path, book: &Path, header: Header, slot: u8) -> io::Result<()> {
    private(home)?;
    private(&home.join(PIN))?;
    let pin = Pin {
        path: book.canonicalize()?, header, slot, member: random_id()?,
        wallet_directories: vec![], payout_journals: vec![], resident_digest: None,
    };
    put(&home.join(PIN), "pin.json", &pin)?;
    check_pin(home, true)?;
    put(book, &format!("joining-{slot}"), &pin.member)?;
    put(book, &format!("member-{slot}"), &pin.member)?;
    super::super::ready(&pin, true)?;
    Ok(())
}

#[test]
fn existing_roster_stays_frozen_until_its_last_member_rejoins() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let [a, b, r, book] = ["a", "b", "r", "book"].map(|s| tmp.path().join(s));
    let header = initialize(&book, 2)?;
    private(&r)?;
    old(&a, &book, header, 0)?;
    old(&b, &book, header, 1)?;
    let bytes = fs::read(book.join(ROSTER))?;
    assert_eq!(resident_status(&a)?, ResidentStatus::Legacy);
    let failed = enroll_with_residents(
        &a,
        &book,
        header.book,
        0,
        &[],
        &[],
        |_| Ok(vec![]),
        |_, _| Ok(vec![]),
        std::slice::from_ref(&r),
        |_| Err(ErrorKind::Interrupted.into()),
    );
    assert_eq!(failed.unwrap_err().kind(), ErrorKind::Interrupted);
    assert!(!book.join(BARRIER).exists());
    assert_eq!(resident_status(&b)?, ResidentStatus::Legacy);
    let m = Membership::open(&a)?.unwrap();
    assert!(m.check_resident_target(&r, h(1), h(2)).is_err());
    prepare(&b, [18; 64], &[[19; 64]], Mode::Fresh)?.commit()?;
    assert!(!resident(&a, &book, header.book, 0, &r, &[5])?);
    assert!(occupied(&b, &[19; 64]).is_err());
    assert!(m.occupied(h(19)).is_err());
    assert_eq!(resident_status(&b)?, ResidentStatus::Joining);
    let check = |key| {
        enroll(&b, &book, header.book, 1, |_| {
            Ok(vec![AccountSlot {
                owner: Hash64::from_bytes([18; 64]),
                key: Hash64::from_bytes([key; 64]),
                predates_inventory: true,
            }])
        })
    };
    assert!(check(20).is_err());
    assert!(!book.join(name(&[20; 64])).exists());
    assert!(check(19)?);
    assert_eq!(bytes, fs::read(book.join(ROSTER))?);
    assert!(occupied(&b, &[19; 64])?);
    m.check_resident(&r, h(1), h(2), &[group(0, 5)?])?;
    let prior = tmp.path().join("old-book");
    fs::rename(&book, &prior)?;
    private(&book)?;
    for item in fs::read_dir(&prior)? {
        let item = item?;
        if item.file_type()?.is_file() {
            fs::copy(item.path(), book.join(item.file_name()))?;
        }
    }
    assert!(m.occupied(h(19)).is_err());
    assert!(Membership::open(&a).is_err());
    assert!(resident_status(&a).is_err());
    Ok(())
}

#[test]
fn sixty_four_distinct_actions_share_one_192_key_grant() -> io::Result<()> {
    let mut inputs = (1..=64).map(|i| (TransactionOutpoint::new(h(22), i), h(i as u64), h(44))).collect::<Vec<_>>();
    let group = resident_hold(h(1), h(2), 0, h(5), &inputs)?;
    assert_eq!(group.keys.len(), 192);
    assert!(group.keys.windows(2).all(|p| p[0].as_bytes() < p[1].as_bytes()));
    assert!(resident_hold(h(1), h(2), usize::MAX, h(5), &inputs).is_err());
    inputs.push(inputs[0]);
    assert!(resident_hold(h(1), h(2), 0, h(5), &inputs).is_err());
    inputs.pop();
    inputs[1] = inputs[0];
    assert!(resident_hold(h(1), h(2), 0, h(5), &inputs).is_err());
    Ok(())
}

#[test]
fn last_member_checks_earlier_shared_inputs_before_any_client_may_spend() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let [a, b, r, book] = ["a", "b", "r", "book"].map(|s| tmp.path().join(s));
    let id = initialize(&book, 2)?.book;
    private(&r)?;
    assert!(!resident(&a, &book, id, 0, &r, &[5])?);
    let key = input_key(h(1), TransactionOutpoint::new(h(3), 0))?.as_bytes();
    let missing = book.join(name(&key));
    fs::remove_file(&missing)?;
    assert!(enroll(&b, &book, id, 1, |_| Ok(vec![])).is_err());
    assert!(occupied(&a, &key).is_err());
    assert!(occupied(&b, &key).is_err());
    assert!(!missing.exists());
    assert!(!book.join(SEALED).exists());
    let pin: Pin = get(&a.join(PIN).join("pin.json"))?.unwrap();
    let owner = scoped(pin.member, group(0, 5)?.owner.as_bytes());
    fs::hard_link(book.join(format!("{}.held", name(&owner))), missing)?;
    assert!(enroll(&b, &book, id, 1, |_| Ok(vec![]))?);
    assert!(occupied(&b, &key)?);
    fs::remove_file(r.join(format!("resident-shared-inputs-v1-{}", h(2))))?;
    assert!(resident_status(&a).is_err());
    assert!(resident(&a, &book, id, 0, &r, &[5]).is_err());
    Ok(())
}

#[test]
fn pin_or_first_legacy_claim_already_binds_the_initial_resident_scan() -> io::Result<()> {
    for legacy in [false, true] {
        let tmp = tempfile::tempdir()?;
        let [a, b, r, book] = ["a", "b", "r", "book"].map(|s| tmp.path().join(s));
        let header = initialize(&book, 2)?;
        private(&r)?;
        let mut pin: Pin = if legacy {
            old(&a, &book, header, 0)?;
            old(&b, &book, header, 1)?;
            get(&a.join(PIN).join("pin.json"))?.unwrap()
        } else {
            private(&a)?;
            private(&a.join(PIN))?;
            Pin {
                path: book.canonicalize()?, header, slot: 0, member: random_id()?,
                wallet_directories: vec![], payout_journals: vec![], resident_digest: None,
            }
        };
        let dirs = validate_paths(&a, &pin.path, std::slice::from_ref(&r))?;
        let inventory = scan(&a, &pin, &dirs, |_| {
            Ok(vec![ResidentInventory { root: r.clone(), genesis: h(1), policy: h(2), groups: vec![group(0, 5)?] }])
        })?;
        if legacy {
            put(&book, &claim(0), &(pin.member, inventory.digest()?))?;
        } else {
            pin.resident_digest = Some(inventory.digest()?);
            put(&a.join(PIN), "pin.json", &pin)?;
        }
        assert!(!book.join(BARRIER).exists());
        assert!(enroll_with_residents(&a, &book, header.book, 0, &[], &[], |_| Ok(vec![]), |_, _| Ok(vec![]),
            &[], |_| Ok(vec![])).is_err());
        assert!(resident(&a, &book, header.book, 0, &r, &[7]).is_err());
        assert!(!resident(&a, &book, header.book, 0, &r, &[5])?);
        assert!(enroll(&b, &book, header.book, 1, |_| Ok(vec![]))?);
    }
    Ok(())
}

#[test]
fn simultaneous_loss_of_both_item_links_does_not_free_a_sealed_input() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let [a, b, r, book] = ["a", "b", "r", "book"].map(|s| tmp.path().join(s));
    let id = initialize(&book, 2)?.book;
    private(&r)?;
    assert!(!resident(&a, &book, id, 0, &r, &[5])?);
    assert!(enroll(&b, &book, id, 1, |_| Ok(vec![]))?);
    let key = input_key(h(1), TransactionOutpoint::new(h(3), 0))?;
    let label = name(&key.as_bytes());
    fs::remove_file(book.join(&label))?;
    fs::remove_file(book.join(index::DIR).join(&label))?;
    assert!(occupied(&b, &key.as_bytes())?);
    assert!(Membership::open(&b)?.unwrap().resident_busy(key)?);
    for mode in [Mode::Fresh, Mode::LegacyReplay] {
        assert!(prepare(&b, [12; 64], &[key.as_bytes()], mode).is_err());
    }
    assert!(!book.join(label).exists());
    assert!(resident_status(&a).is_err());
    prepare(&b, [13; 64], &[[99; 64]], Mode::Fresh)?.commit()
}
