// Selected reader fixtures. Clocks and budgets are synthetic, with no
// release profile or change to the issuance policy.
#[test]
fn ordinary_first_exec_needs_the_whole_opening_window_and_the_original_release() {
    let (mut policy, _) = book();
    policy.window_daa = 16;
    let mut b = Book::new(0, &policy);
    roll(&mut b, 2);
    let mut allocation = palw_model_bond_allocation_estimate_v1();
    allocation.epoch_daa = 720;
    let mirror = PalwBondBudgetMirrorV1 { from_daa: 0, policy, allocation: Some((0, allocation)) };
    let model = h(77);
    prefunded_listing_for_test(&mut b, model, 5);
    mark_used(&mut b, model, 2, &mut vec![]);
    let first = h(80);
    let later = h(20);
    let record = |at| PalwBudgetClaimRowV1 {
        bond: bond(),
        model: Some((model, 2)),
        accepted_daa: at,
        reuse_not_before: at + 16,
        reserved: PalwBudgetVectorV1 { claims: 1, reward_sompi: 5, ..PalwBudgetVectorV1::ZERO },
        consumed: PalwBudgetVectorV1::ZERO,
        open: false,
        in_window: true,
        live: false,
        origin: PalwBudgetOriginV1::FastJobOffer { offer: h(at), source_anchor: h(44), expires_at: at + 1 },
        liability_sompi: 20,
    };
    let read = |b: &Book, opening, tip| {
        let map = selected_debits(b, Some(&model), true);
        map[&model].ordinary(b, &mirror, opening, tip).map(|debit| debit.map(|(key, _)| key))
    };
    b.claims.insert(first, record(1442));
    b.claims.insert(later, record(1443));
    b.releases.extend([(1458, first), (1459, later)]);
    assert!(selected_debits(&b, None, false).is_empty());
    assert_eq!(read(&b, 1441, 1456), Ok(Some(first)));
    assert_eq!(read(&b, 1441, 1457), Err("ordinaryHistoryIncomplete"));
    assert_eq!(read(&b, 1443, 1456), Err("ordinaryReservationUnavailable"));
    let parent = b.clone();
    let mut shifted = parent.clone();
    shifted.header.allocation.as_mut().unwrap().start_daa = 1443;
    assert_eq!(read(&shifted, 1441, 1456), Err("ordinaryReservationUnavailable"));
    shifted.header.allocation.as_mut().unwrap().start_daa = 1439;
    assert_eq!(read(&shifted, 1441, 1456), Err("ordinaryHistoryIncomplete"));
    let old = selected_debits(&parent, Some(&model), true)[&model];
    let mut alternate = parent.clone();
    alternate.claims.get_mut(&first).unwrap().origin = PalwBudgetOriginV1::Rider;
    assert_eq!(old.ordinary(&alternate, &mirror, 1441, 1456), Err("ordinaryReservationUnavailable"));
    b.releases.remove(&(1458, first));
    assert_eq!(read(&b, 1441, 1456), Err("ordinaryReservationUnavailable"));
    b.claims.remove(&first);
    // The later row still exists after the first one ages out.
    assert_eq!(read(&b, 1441, 1458), Err("ordinaryHistoryIncomplete"));
    // Holding a book from a different generation cannot replace a re-read.
    assert_eq!(read(&parent, 1441, 1456), Ok(Some(first)));
    let mut other = parent.clone();
    other.claims.insert(h(11), record(1442));
    assert_eq!(read(&other, 1441, 1456), Err("ordinaryFirstUseUnresolved"));
    other.releases.insert((1458, h(11)));
    let resolve = |b: &Book, limit, rank: &dyn Fn(Hash64) -> Option<(Hash64, u64)>| {
        let map = selected_debits(b, Some(&model), true);
        map[&model]
            .ordinary_ties(b, &mirror, model, 1441, 1456, limit, |(id, _)| rank(id))
            .map(|((key, _), block, blue)| (key, block, blue))
    };
    let by_header = |id| Some(if id == first { (h(99), 25) } else { (h(12), 27) });
    assert_eq!(resolve(&other, 2, &by_header), Ok((first, h(99), 25)));
    let unknown = Err("ordinaryFirstUseUnresolved");
    assert_eq!(resolve(&other, 1, &by_header), unknown);
    assert_eq!(resolve(&other, 2, &|id| (id == first).then_some((id, 25))), unknown);
    assert_eq!(resolve(&other, 2, &|id| Some((id, 25))), unknown);
    assert_eq!(resolve(&other, 2, &|id| Some((h(99), if id == first { 25 } else { 27 }))), unknown);
    let same = |_: Hash64| Some((h(99),25));
    assert_eq!(resolve(&other,2,&same),unknown);
    let mut batch = other.clone();
    let close_row = |slot| PalwBudgetOriginV1::Moe2ExecBound { close:h(99), slot, expires_at:1443 };
    batch.claims.get_mut(&first).unwrap().origin=close_row(1);
    assert_eq!(resolve(&batch,2,&same),unknown);
    batch.claims.get_mut(&h(11)).unwrap().origin=close_row(4);
    assert_eq!(resolve(&batch,2,&same),Ok((first,h(99),25)));
    batch.claims.get_mut(&h(11)).unwrap().origin=close_row(0);
    assert_eq!(resolve(&batch,2,&same),Ok((h(11),h(99),25)));
    batch.claims.get_mut(&h(11)).unwrap().origin=close_row(1);
    assert_eq!(resolve(&batch,2,&same),unknown);
    assert_eq!(resolve(&batch,2,&by_header),unknown);
    other.releases.remove(&(1458, h(11)));
    assert_eq!(resolve(&other, 2, &by_header), Err("ordinaryReservationUnavailable"));
    other.claims.insert(h(11), PalwBudgetClaimRowV1 { origin: PalwBudgetOriginV1::Rider, ..record(1442) });
    assert_eq!(resolve(&other, 2, &by_header), unknown);
    other.claims.insert(h(11), PalwBudgetClaimRowV1 { origin: PalwBudgetOriginV1::Attempt, ..record(1441) });
    assert_eq!(read(&other, 1441, 1456), Err("ordinaryFirstUseUnresolved"));
    other.claims.insert(h(11), PalwBudgetClaimRowV1 { model: Some((model, first_lead::DEDICATED_DEBIT)), ..record(1441) });
    assert_eq!(read(&other, 1441, 1456), Err("dedicatedEvidencePresent"));
    other = parent.clone();
    other.header.created_daa = 1442;
    assert_eq!(read(&other, 1441, 1456), Err("ordinaryHistoryIncomplete"));
    other = parent;
    other.header.policy_digest = h(66);
    assert_eq!(read(&other, 1441, 1456), Err("ordinaryHistoryIncomplete"));
}

#[test]
fn selected_roll_uses_the_configured_span_and_keeps_a_skipped_boundary() {
    let (policy, mut b) = book();
    let mut allocation = palw_model_bond_allocation_estimate_v1();
    allocation.epoch_daa = 720;
    let mut mirror = PalwBondBudgetMirrorV1 { from_daa: 0, policy, allocation: Some((0, allocation)) };
    b.header.allocation.as_mut().unwrap().start_daa = 1443;
    assert!(!observed_roll_matches(&b, &mirror, 1442));
    assert!(observed_roll_matches(&b, &mirror, 1443));
    // A still retained roll is valid history beyond the next boundary.
    assert!(observed_roll_matches(&b, &mirror, 2160));
    mirror.allocation.as_mut().unwrap().1.epoch_daa = 800;
    assert!(!observed_roll_matches(&b, &mirror, 2160));
    mirror.allocation.as_mut().unwrap().1.epoch_daa = 720;
    assert!(observed_roll_matches(&b, &mirror, 2160));
}
