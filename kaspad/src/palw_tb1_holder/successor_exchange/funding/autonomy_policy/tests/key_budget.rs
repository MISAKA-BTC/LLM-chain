//! Local policy and journal tests. Use a synthetic verified pool mapping;
//! no ownership approvals, election or network are simulated here.
use super::*;

fn setup(terms: impl FnOnce(&mut AutonomousOperationPolicyV1)) -> (tempfile::TempDir, Config, Policy, Reservation, Reservation) {
    let root = tempfile::tempdir().unwrap();
    let (config, key, mut plan) = fixture();
    plan.maximum_total_fees_sompi = 200;
    terms(&mut plan);
    save(root.path(), &key, &plan);
    let mut policy = Policy::open(root.path(), plan.genesis, plan.fee_plan, &key.verification_key).unwrap().unwrap();
    let join = record(1);
    let mut quote = record(2);
    quote.binding = digest(&[]);
    policy.journal.key_pool = key_pool::Pool::fixture(root.path(), join.action, quote.action, quote.sources[0]);
    (root, config, policy, join, quote)
}

fn replay(root: &Path, policy: &Policy) -> io::Result<Policy> {
    let raw = std::fs::read(root.join(journal::POLICY))?;
    let canonical = std::fs::read(root.join(format!("autonomous-policy-{}", policy.id)))?;
    let mut journal = journal::Journal::new(root, &raw, &canonical)?;
    let _lease = journal.acquire(root)?;
    journal.key_pool = key_pool::Pool::fixture(root, record(1).action, record(2).action, point(2));
    let mut restored = Policy {
        journal,
        continuation: None,
        terms: policy.terms.clone(),
        id: policy.id,
        reservations: BTreeMap::new(),
        reserved_sources: HashMap::new(),
        reserved_fees: 0,
        reserved_input: 0,
        signed_bytes: 0,
        income: Default::default(),
        change: Default::default(),
    };
    restored.restore_reservations(root)?;
    Ok(restored)
}

#[test]
fn join_survives_restart_and_elected_key_converts_exactly_once() {
    let (dir, config, mut p, join, quote) = setup(|terms| {
        terms.maximum_actions = 2;
        terms.maximum_reserved_input_sompi = 2000;
        terms.maximum_signed_bytes = 200;
    });
    let root = dir.path();
    assert!(p.reserve(root, &config, join.clone()).is_err());
    let mut wrong = quote.clone();
    wrong.import_epoch += 1;
    assert!(p.reserve_enrollment(root, &config, join.clone(), Some(wrong)).is_err());
    p.reserve_enrollment(root, &config, join.clone(), Some(quote.clone())).unwrap();
    let mut p = replay(root, &p).unwrap();
    p.reserve_enrollment(root, &config, join, None).unwrap();
    assert_eq!((p.reservations.len(), p.reserved_fees, p.reserved_input, p.signed_bytes), (1, 100, 1000, 100));
    assert_eq!(p.remaining_fees_after(0), 0);
    assert_eq!(p.usage(Some(quote.action)).fees, 100);
    assert!(!p.has_reservation(quote.action));
    assert!(!p.reserved_sources.contains_key(&point(2)));
    assert!(p.reserve(root, &config, quote.clone()).is_err());
    p.check_key_quote(root, &quote).unwrap();
    let mut key = record(2);
    key.admitted_daa += 1;
    key.import_epoch += 1;
    key.selected_tip = Hash64::from_u64_word(10);
    for changed in [
        Reservation { fee_sompi: 99, ..key.clone() },
        Reservation { signed_bytes: 99, ..key.clone() },
        Reservation { input_sompi: 999, ..key.clone() },
        Reservation { sources: vec![point(3)], ..key.clone() },
    ] {
        assert!(p.reserve(root, &config, changed).is_err());
    }
    p.reserve(root, &config, key.clone()).unwrap();
    let mut p = replay(root, &p).unwrap();
    p.reserve(root, &config, key).unwrap();
    assert_eq!(
        (p.reservations.len(), p.usage(None).actions, p.reserved_fees, p.reserved_input, p.signed_bytes),
        (2, 2, 200, 2000, 200)
    );
    assert_eq!(p.usage(Some(quote.action)).fees, 200);
}

#[test]
fn each_lifetime_limit_blocks_competing_payments_and_groups() {
    for which in 0..4 {
        let (dir, config, mut p, join, quote) = setup(|terms| {
            terms.maximum_total_fees_sompi = 400;
            terms.authorized_sources.push(point(4));
            terms.maximum_actions = 4;
            match which {
                0 => terms.maximum_actions = 2,
                1 => terms.maximum_total_fees_sompi = 299,
                2 => terms.maximum_reserved_input_sompi = 2999,
                _ => terms.maximum_signed_bytes = 299,
            }
        });
        let root = dir.path();
        p.reserve_enrollment(root, &config, join, Some(quote)).unwrap();
        assert!(p.reserve(root, &config, record(3)).is_err());
        assert!(p.reserve_group(root, vec![record(3), record(4)]).is_err());
        p.reserve(root, &config, record(2)).unwrap();
    }
}

#[test]
fn group_cannot_consume_last_key_slot_even_when_members_fit_separately() {
    let (dir, config, mut p, join, quote) = setup(|terms| {
        terms.maximum_total_fees_sompi = 400;
        terms.authorized_sources.push(point(4));
    });
    let root = dir.path();
    p.reserve_enrollment(root, &config, join, Some(quote)).unwrap();
    p.check_new(&record(3)).unwrap();
    p.check_new(&record(4)).unwrap();
    assert!(p.reserve_group(root, vec![record(3), record(4)]).is_err());
    p.reserve(root, &config, record(3)).unwrap();
    let file = root.join(format!("autonomous-reservation-{}-0", p.id));
    let mut raw = std::fs::read(&file).unwrap();
    assert!(group::restore(p.id, 1, &raw).is_err());
    for end in 0..raw.len() {
        assert!(group::restore(p.id, 0, &raw[..end]).is_err());
    }
    *raw.last_mut().unwrap() ^= 1;
    assert!(group::restore(p.id, 0, &raw).is_err());
    std::fs::write(file, &raw).unwrap();
    assert!(p.check_key_quote(root, &Reservation { binding: digest(&[]), ..record(2) }).is_err());
    assert!(p.reserve(root, &config, record(2)).is_err());
    assert!(replay(root, &p).is_err());
}

#[test]
fn interrupted_publication_restores_the_whole_hold_but_legacy_rows_stay_single() {
    for legacy in [false, true] {
        let (dir, _, p, join, quote) = setup(|_| {});
        let root = dir.path();
        let bytes = if legacy { borsh::to_vec(&join).unwrap() } else { group::encode_enrollment(p.id, 0, &join, &quote).unwrap() };
        // Stop before the receipt. The complete append alone is chargeable.
        crate::palw_tb1_holder::successor_exchange::retain_once(root, &format!("autonomous-reservation-{}-0", p.id), &bytes).unwrap();
        let restored = replay(root, &p).unwrap();
        assert_eq!(restored.reservations.len(), 1);
        assert_eq!(restored.remaining_fees_after(0), if legacy { 100 } else { 0 });
        assert!(!restored.has_reservation(quote.action));
    }
}
