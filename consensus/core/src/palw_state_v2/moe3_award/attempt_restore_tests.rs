use super::*;
use crate::{
    config::params::palw_t12_shipped_params,
    palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::gc2_original_receipt::{self as gc2, tests as original},
};

fn restore(route: &PalwKernelRouteStateV1) -> std::io::Result<PalwKernelRouteStateV1> {
    borsh::from_slice(&borsh::to_vec(route)?)
}

#[test]
fn mdc24_gc2_issuance_restores_only_its_full_width_attempt_across_reorg() {
    let h = Hash64::from_u64_word;
    let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default());
    let manifest = original::forfeiture_manifest_fixture();
    let claim = original::install_forfeiture_source(&mut route, &manifest, h(7), 3, h(81), h(31), h(5), 30);
    let source = gc2::read_source(&route, claim).unwrap().unwrap();
    let label = crate::palw_gc2::container_attempt_label(source.subject.attempt);
    let reference = Moe2AwardReference { claim, attempt: label, close: h(7), slot: 3, reservation: h(81) };
    let award = AwardReceipt {
        source: h(51),
        block: h(52),
        work: source.subject.work_key,
        model: h(54),
        reservation: reference.reservation,
        miner: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(56), 0)),
        coinbase: 100,
        purchase: 70,
        lp_cash: 20,
        panel: 5,
        bft: 5,
        bft_authority: h(57),
        bft_paid: false,
        deadline: source.deadline,
        market_terminal: Some(h(52)),
        unallocated_cash: 90,
        gross_atoms: 0,
        lp_atoms: 0,
        miner_atoms: 0,
    };
    let funding = IssuedFunding {
        outpoint: crate::tx::TransactionOutpoint::new(h(58), 0),
        output_value: 103,
        attempt: label,
        source_daa: 35,
        expiry_close_slot: None,
    };

    // A legacy award can independently own the identical 32-byte label.
    let legacy = h(60);
    let old = AwardReceipt { source: h(61), block: h(62), work: h(63), reservation: h(64), ..award.clone() };
    let alias = (TABLE, row(b'a', &label));
    route.aux.insert((TABLE, row(b'r', legacy.as_byte_slice())), borsh::to_vec(&old).unwrap());
    for key in [row(b's', old.source.as_byte_slice()), row(b'w', old.work.as_byte_slice()), alias.1.clone()] {
        route.aux.insert((TABLE, key), borsh::to_vec(&legacy).unwrap());
    }
    assert_eq!(restore(&route).unwrap(), route);
    let mut parent = PalwChainStateV2::genesis();
    parent.kernel_route = Some(route);
    let params = palw_t12_shipped_params();
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("v2") };
    let extras = PalwTransitionExtrasV1::default();
    let mut b = TransitionBuilder::new(&parent, &bundle.state, false, false, false, false, &extras);
    let binding = row(b'U', claim.as_byte_slice());
    b.write_kernel_row_encoded_v1(TABLE, &binding, Some(&funding)).unwrap();
    b.write_kernel_row_encoded_v1(TABLE, &row(b'G', award.reservation.as_byte_slice()), Some(&(claim, award.deadline))).unwrap();
    b.write_kernel_row_encoded_v1(TABLE, &row(b'r', claim.as_byte_slice()), Some(&award)).unwrap();
    for key in [row(b's', award.source.as_byte_slice()), row(b'w', award.work.as_byte_slice()), funding_owner_key(funding.outpoint)] {
        b.write_kernel_row_encoded_v1(TABLE, &key, Some(&claim)).unwrap();
    }
    assert!(gc2::retain_attempt_consumption(&mut b, reference, award.work).unwrap());
    let journal: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&b.entries).unwrap()).unwrap();
    let selected = restore(b.state.kernel_route.as_ref().unwrap()).unwrap();
    assert_eq!(b.state.kernel_route.as_ref(), Some(&selected));
    let rows = selected.rows_page_v1(None, usize::MAX);
    assert!(rows.next.is_none());
    let served = PalwKernelRouteStateV1::from_served_rows_v1(
        &borsh::to_vec(&selected.header).unwrap(),
        rows.rows,
        &selected.ledger_root(),
        &selected.aux_root(),
    )
    .unwrap();
    assert_eq!(served, selected);
    let inventory = b.state.mdc24_legacy_awards().unwrap();
    assert_eq!(inventory.len(), 2);
    assert_eq!(inventory.iter().map(|a| a.issued_sompi).sum::<u64>(), 200);
    for entry in journal.iter().rev() {
        apply_delta_entry(&mut b.state, entry, true).unwrap();
    }
    assert_eq!(b.state.kernel_route, parent.kernel_route);
    for entry in &journal {
        apply_delta_entry(&mut b.state, entry, false).unwrap();
    }
    assert_eq!(restore(b.state.kernel_route.as_ref().unwrap()).unwrap(), selected);

    let consumed = (TABLE, [gc2::CONSUMED_ATTEMPT, source.subject.attempt.as_byte_slice()].concat());
    let mut gc2_only = selected.clone();
    gc2_only.aux.remove(&alias).unwrap();
    for key in [row(b'r', legacy.as_byte_slice()), row(b's', old.source.as_byte_slice()), row(b'w', old.work.as_byte_slice())] {
        gc2_only.aux.remove(&(TABLE, key)).unwrap();
    }
    assert_eq!(restore(&gc2_only).unwrap(), gc2_only);
    gc2_only.aux.remove(&consumed).unwrap();
    gc2_only.aux.insert(alias.clone(), borsh::to_vec(&claim).unwrap());
    assert!(restore(&gc2_only).is_err()); // no downgrade to the legacy label
    let mut bad = selected.clone();
    bad.aux.remove(&consumed).unwrap();
    assert!(restore(&bad).is_err());
    bad.aux.insert(consumed, borsh::to_vec(&(claim, old.work)).unwrap());
    assert!(restore(&bad).is_err());
    let mut bad = selected.clone();
    bad.aux.remove(&alias).unwrap();
    assert!(restore(&bad).is_err());
    let mut bad = selected.clone();
    let mut other = label;
    other[0] ^= 1;
    bad.aux.insert((TABLE, row(b'a', &other)), borsh::to_vec(&claim).unwrap());
    assert!(restore(&bad).is_err());
    let mut bad = selected;
    bad.aux.insert((TABLE, binding), borsh::to_vec(&IssuedFunding { attempt: other, ..funding }).unwrap());
    assert!(restore(&bad).is_err());
}


#[test]
fn gc2_consumption_rechecks_the_issued_close_and_slot_independently_of_market_rows() {
    let h = Hash64::from_u64_word;
    let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default());
    let manifest = original::forfeiture_manifest_fixture();
    let claim = original::install_forfeiture_source(&mut route, &manifest, h(7), 3, h(81), h(31), h(5), 30);
    let source = gc2::read_source(&route, claim).unwrap().unwrap();
    let work = source.subject.work_key;
    let attempt = crate::palw_gc2::container_attempt_label(source.subject.attempt);
    let reference = Moe2AwardReference { claim, attempt, close: h(7), slot: 3, reservation: h(81) };
    let consumed = [gc2::CONSUMED_ATTEMPT, source.subject.attempt.as_byte_slice()].concat();
    route.aux.insert((TABLE, consumed), borsh::to_vec(&(claim, work)).unwrap());
    route.aux.insert((TABLE, row(b'w', work.as_byte_slice())), borsh::to_vec(&claim).unwrap());
    let issued = IssuedFunding {
        outpoint: crate::tx::TransactionOutpoint::new(h(58), 0), output_value: 103, attempt, source_daa: 35,
        expiry_close_slot: Some((reference.close, reference.slot)),
    };
    let key = (TABLE, row(b'U', claim.as_byte_slice()));
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(route);
    let mut wrong_attempt = attempt;
    wrong_attempt[0] ^= 1;
    for other in [
        IssuedFunding { expiry_close_slot: Some((h(8), 3)), ..issued },
        IssuedFunding { expiry_close_slot: Some((h(7), 4)), ..issued },
        IssuedFunding { attempt: wrong_attempt, ..issued },
    ] {
        state.kernel_route.as_mut().unwrap().aux.insert(key.clone(), borsh::to_vec(&other).unwrap());
        assert!(state.moe3_award_owns_consumption(reference, work).is_err());
    }
    // Undo restores the original binding, including contracts predating the expiry field.
    for good in [issued, IssuedFunding { expiry_close_slot: None, ..issued }] {
        state.kernel_route.as_mut().unwrap().aux.insert(key.clone(), borsh::to_vec(&good).unwrap());
        assert!(state.moe3_award_owns_consumption(reference, work).unwrap());
    }
}
