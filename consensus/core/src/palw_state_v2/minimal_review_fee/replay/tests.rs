use super::*;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn at(n: u64) -> PalwBlockContextV2 {
    PalwBlockContextV2 { block: h(n), daa_score: n, blue_score: n, subsidy: 0 }
}

fn account() -> FeeAccount {
    let input = TransactionOutpoint::new(h(1), 3);
    FeeAccount {
        offer: h(2),
        lease: h(3),
        accepted: at(4),
        payer: h(5),
        original_input: input,
        initial_amount: 90,
        head: input,
        remaining: 90,
        service_paid: 0,
        transaction_fees: 0,
        sequence: 0,
        claim: ClaimSlot::default(),
        paid: PaidIndex::default(),
        released: ReleaseSlot::default(),
    }
}

fn row<T: BorshSerialize>(key: Vec<u8>, old: Option<&T>, new: Option<&T>) -> PalwDeltaEntryV2 {
    PalwDeltaEntryV2::KernelRouteRow {
        table: TABLE,
        key,
        old: old.map(|v| borsh::to_vec(v).unwrap()),
        new: new.map(|v| borsh::to_vec(v).unwrap()),
    }
}

#[test]
fn review_reserve_requires_both_original_role_slots_and_unchanged_cutoff() {
    let a = account();
    let initial = finalization::initial(&a, 10);
    let mut entries = vec![
        row(key(ACCOUNT, a.offer), None, Some(&a)),
        row(key(ACTIVE, a.offer), None, Some(&a.lease)),
        row(lock_key(a.head), None, Some(&a.offer)),
    ];
    for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
        entries.push(row(payment_key(a.offer, role), None, Some(&PaymentSlot::new(a.offer, a.lease, role))));
    }
    entries.push(row(key(FINAL, a.offer), None, Some(&initial)));
    entries.push(award::journal_entry(a.offer, a.lease, h(20), 3, None));
    for end in 1..entries.len() {
        assert!(check_fee_entries(a.accepted, &entries[..end]).is_err());
    }
    check_fee_entries(a.accepted, &entries).unwrap();
    entries.swap(3, 4);
    assert!(check_fee_entries(a.accepted, &entries).is_err());
    let mut bound = a.clone();
    bound.claim.value = Some(h(6));
    let bind = |bound: &FeeAccount| check_fee_entries(at(5), &[row(key(ACCOUNT, a.offer), Some(&a), Some(bound))]);
    bind(&bound).unwrap();
    bound.remaining -= 1;
    assert!(bind(&bound).is_err());
    let mut seal = initial.clone();
    seal.point = at(11);
    seal.finalized = true;
    seal.payment_root = h(12);
    let finalize =
        |seal: &MinimalReviewFeeFinalizationV1| check_fee_entries(at(11), &[row(key(FINAL, a.offer), Some(&initial), Some(seal))]);
    finalize(&seal).unwrap();
    seal.cutoff_daa += 1;
    assert!(finalize(&seal).is_err());
}

fn transfer(a: &FeeAccount) -> PaymentSlot {
    let mut slot = PaymentSlot::new(a.offer, a.lease, ReviewRoleV1::GateC);
    slot.paid = true;
    slot.payment.accepted = at(10);
    slot.payment.opening = payment::FeeOpening {
        instruction: MinimalReviewFeeInstructionV1 {
            version: 2,
            offer: a.offer,
            claim: a.claim.value.unwrap(),
            allocation: h(7),
            role: slot.role,
            position: 0,
            sequence: 0,
        },
        lease: a.lease,
        source: at(9),
        source_index: 1,
        transaction: h(11),
        transaction_hash: h(12),
        entry_hash: h(13),
        input: a.head,
        input_amount: a.remaining,
        payer: a.payer,
        recipient: h(14),
        service_sompi: 7,
        transaction_fee_sompi: 2,
        change: TransactionOutpoint::new(h(11), 1),
        change_amount: 81,
    };
    slot
}

#[test]
fn review_debit_and_same_block_release_require_the_exact_intermediate_change() {
    let mut a = account();
    a.claim.value = Some(h(6));
    let slot = transfer(&a);
    let p = slot.payment.accepted;
    let empty = PaymentSlot::new(a.offer, a.lease, slot.role);
    let mut paid = a.clone();
    payment::advance_account(&mut paid, &slot.payment.opening).unwrap();
    assert_eq!((paid.remaining, paid.service_paid, paid.transaction_fees, paid.sequence), (81, 7, 2, 1));
    let mut released = paid.clone();
    released.released.value = Some((p, 1200));
    let mut entries = vec![
        row(lock_key(a.head), Some(&a.offer), None),
        row(lock_key(paid.head), None, Some(&a.offer)),
        row(payment_key(a.offer, slot.role), Some(&empty), Some(&slot)),
        row(key(ACCOUNT, a.offer), Some(&a), Some(&paid)),
        row(lock_key(paid.head), Some(&a.offer), None),
        row(key(ACTIVE, a.offer), Some(&a.lease), None),
        row(key(ACCOUNT, a.offer), Some(&paid), Some(&released)),
    ];
    check_fee_entries(p, &entries).unwrap();
    check_fee_entries(p, &entries[..4]).unwrap();
    for end in [1, 2, 3, 5, 6] {
        assert!(check_fee_entries(p, &entries[..end]).is_err());
    }
    // A fixed-size debit writes no retained-stock rows in between.
    entries.insert(1, row(b"other".to_vec(), None, Some(&a.lease)));
    assert!(check_fee_entries(p, &entries).is_err());
    entries.remove(1);
    // Both forged rows cancel in the final snapshot.
    let substituted = TransactionOutpoint::new(h(11), 0);
    entries[1] = row(lock_key(substituted), None, Some(&a.offer));
    entries[4] = row(lock_key(substituted), Some(&a.offer), None);
    assert!(check_fee_entries(p, &entries).is_err());
    entries[1] = row(lock_key(paid.head), None, Some(&a.offer));
    entries[4] = row(lock_key(paid.head), Some(&a.offer), None);
    released.released.value = Some((at(9), 1200));
    entries[6] = row(key(ACCOUNT, a.offer), Some(&paid), Some(&released));
    assert!(check_fee_entries(p, &entries).is_err());
    entries.truncate(4);
    let mut incorrect = paid.clone();
    incorrect.service_paid -= 1;
    incorrect.transaction_fees += 1;
    entries[3] = row(key(ACCOUNT, a.offer), Some(&a), Some(&incorrect));
    assert!(check_fee_entries(p, &entries).is_err());
    entries[3] = row(key(ACCOUNT, a.offer), Some(&a), Some(&paid));
    entries[2] = row(payment_key(a.offer, slot.role), Some(&slot), Some(&slot));
    assert!(check_fee_entries(p, &entries).is_err());
    let mut foreign = slot.clone();
    foreign.payment.opening.payer = h(40);
    entries[2] = row(payment_key(a.offer, slot.role), Some(&empty), Some(&foreign));
    assert!(check_fee_entries(p, &entries).is_err());
}

#[test]
fn review_award_rekeys_one_prepaid_slot_only_at_its_actual_issuance() {
    let mut remove = award::journal_entry(h(11), h(12), h(13), 3, None);
    if let PalwDeltaEntryV2::KernelRouteRow { old, new, .. } = &mut remove {
        *old = new.take();
    }
    let paid = award::journal_entry(h(11), h(12), h(13), 3, Some(h(10)));
    check_fee_entries(at(10), &[remove.clone(), paid.clone()]).unwrap();
    assert!(check_fee_entries(at(10), std::slice::from_ref(&remove)).is_err());
    assert!(check_fee_entries(at(10), std::slice::from_ref(&paid)).is_err());
    assert!(check_fee_entries(at(10), &[paid.clone(), remove.clone()]).is_err());
    assert!(check_fee_entries(at(11), &[remove.clone(), paid]).is_err());
    for changed in [
        award::journal_entry(h(14), h(12), h(13), 3, Some(h(10))),
        award::journal_entry(h(11), h(14), h(13), 3, Some(h(10))),
        award::journal_entry(h(11), h(12), h(14), 3, Some(h(10))),
        award::journal_entry(h(11), h(12), h(13), 2, Some(h(10))),
        award::journal_entry(h(11), h(12), h(13), 3, Some(h(14))),
        award::journal_entry(h(11), h(12), h(13), 3, None),
    ] {
        assert!(check_fee_entries(at(10), &[remove.clone(), changed]).is_err());
    }
}
