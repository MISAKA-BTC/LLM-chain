use super::*;
use crate::palw_tb1::common_role::promotion;

fn owner() -> [u8; MLDSA87_PUBKEY_LEN] {
    [26; MLDSA87_PUBKEY_LEN]
}

/// Synthetic selected index. Actual ROLE signatures and selection are
/// covered separately. Canonical operator order differs from acceptance.
fn history() -> Roster {
    let mut r = Roster::new(scope(false), Some(scope(true))).unwrap();
    for i in 1..=7 {
        let lane = usize::from(i > 5);
        let app = candidate(r.scope(lane).unwrap(), i);
        let mut row = saved(app);
        row.accepted = position(17 - i);
        row.receipt = id(800 + i);
        row.owner = channel_commitment(&owner());
        r.rows[lane].push(row);
    }
    r.rows[1][1].withdrawn = Some((position(17), id(888)));
    r.validate_history().unwrap();
    r
}

fn reject(r: &Roster) {
    assert!(r.validate_history().is_err());
    assert!(borsh::from_slice::<Roster>(&borsh::to_vec(r).unwrap()).is_err());
}

#[test]
fn selected_index_has_canonical_order_bounded_framing_and_a_full_withdrawal_reserve() {
    let roster = history();
    let raw = borsh::to_vec(&roster).unwrap();
    let reopened: Roster = borsh::from_slice(&raw).unwrap();
    assert_eq!(borsh::to_vec(&reopened).unwrap(), raw);
    let len = borsh::object_length(&roster.scopes).unwrap();
    let row = borsh::object_length(&roster.rows[1][1]).unwrap();
    assert_eq!(roster.history_reservation().unwrap(), len + 8 + 16 * row);
    assert!(roster.history_reservation().unwrap() <= MAX_HISTORY_BYTES);
    for count in [9u32, u32::MAX] {
        let mut malformed = raw[..len + 4].to_vec();
        malformed[len..len + 4].copy_from_slice(&count.to_le_bytes());
        assert!(borsh::from_slice::<Roster>(&malformed).is_err_and(|e| e.kind() == io::ErrorKind::InvalidData));
    }
    let mut oversize = scope(false);
    oversize.terms.max_candidates = u32::MAX;
    assert!(Roster::new(oversize, Some(scope(true))).is_err());
    assert!(borsh::from_slice::<Roster>(&raw[..raw.len() - 1]).is_err());
    let mut trailing = raw;
    trailing.push(0);
    assert!(borsh::from_slice::<Roster>(&trailing).is_err());
}

#[test]
fn restore_rejects_conflicting_clocks_receipts_and_reassigned_funds() {
    for case in 0..22 {
        let mut r = history();
        let first = r.rows[0][0].clone();
        let app = first.application;
        match case {
            0 => r.rows[0].swap(0, 1),
            1 => r.rows[0][1].application.participant.operator = app.participant.operator,
            2 => r.rows[0][1].application.participant.bond = app.participant.bond,
            3 => r.rows[1][0].application.keys[1] = app.keys[2],
            4 => r.rows[1][0].application.mandate.join.input = app.mandate.registration.input,
            5 => r.rows[0][0].application.mandate.registration.input = r.rows[1][0].application.participant.bond.0,
            6 => r.rows[0][0].accepted = position(20),
            7 => r.rows[1][1].withdrawn = Some((position(20), id(999))),
            8 => r.rows[1][1].withdrawn = Some((position(10), id(999))),
            9 => r.rows[1][1].withdrawn = Some((position(17), first.receipt)),
            10 => r.rows[1][1].receipt = first.receipt,
            11 => r.rows[0][0].accepted = position(14),
            12 => r.rows[0][0].accepted.daa = 11,
            13 => r.rows[0][0].accepted.blue = 30,
            14 => r.rows[0][0].charged = app.mandate.join.cap + 1,
            15 => r.rows[0][0].application.mandate.total_cap -= 1,
            16 => r.rows[0][0].owner = app.keys[0],
            17 => r.rows[1][0].application.scope = app.scope,
            18 => r.scopes[0].as_mut().unwrap().policy = id(2000),
            19 => r.scopes[1].as_mut().unwrap().generation += 1,
            20 => r.scopes[0] = None,
            _ => r.rows[0][0].application.keys[1] = app.keys[3],
        }
        reject(&r);
    }
}

#[test]
fn charged_registration_is_bound_to_its_original_owner_lane_and_fee_window() {
    let mut r = history();
    let seat = r.rows[0][0].application.participant;
    let (network, round, mandate) = r.registration_authority(0, seat).unwrap();
    assert_eq!((network, round), (scope(false).network, scope(false).round));
    assert_eq!(mandate, r.rows[0][0].application.mandate);
    r.validate_charge(0, seat, &owner(), 20, position(29)).unwrap();
    assert!(r.validate_charge(0, seat, &owner(), 0, position(29)).is_err());
    assert!(r.validate_charge(0, seat, &owner(), 21, position(29)).is_err());
    assert!(r.validate_charge(0, seat, &owner(), 20, position(30)).is_err());
    assert!(r.validate_charge(0, seat, &owner(), 20, position(19)).is_err());
    assert!(r.validate_charge(0, seat, &[9; 2592], 20, position(29)).is_err());
    assert!(r.validate_charge(1, seat, &owner(), 20, position(29)).is_err());
    assert!(r.validate_charge(1, r.rows[1][1].application.participant, &owner(), 20, position(29)).is_err());
    r.rows[0][0].charged = u64::MAX;
    assert!(r.validate_charge(0, seat, &owner(), 20, position(29)).is_err());
}

#[test]
fn reopening_a_cut_binds_the_full_live_subset_keys_original_clock_and_history() {
    let r = history();
    let candidates: Vec<_> = r.rows[0].iter().map(|x| x.application.participant).collect();
    let keys: Vec<_> = r.rows[0].iter().map(|x| x.application.keys).collect();
    let frozen = r.projection(r.scope(0).unwrap(), candidates.clone(), keys.clone(), id(51), id(52), position(20)).unwrap();
    let mut ranked = promotion::Roster {
        round: scope(false).round,
        freeze: id(53),
        ranked: candidates.clone(),
        windows: vec![Window { open: position(21), close: position(25) }],
    };
    ranked.ranked.swap(0, 3);
    let ordered = ranked.ranked_keys(&candidates, &keys).unwrap();
    r.validate_ranking(0, &ranked, &ordered).unwrap();
    r.validate_frozen(0, &ranked, &ordered, id(51), id(52), position(20), frozen.root).unwrap();
    let mut swapped = ordered.clone();
    swapped.swap(0, 2);
    assert!(r.validate_frozen(0, &ranked, &swapped, id(51), id(52), position(20), frozen.root).is_err());
    assert!(r.validate_ranking(1, &ranked, &ordered).is_err());
    let reopen = |seats: &[CommonRoleSeat], block, root, at| r.reopen_frozen(0, seats, block, root, at, frozen.root);
    assert!(reopen(&candidates, id(51), id(52), position(20)).is_ok());
    assert!(reopen(&candidates, id(50), id(52), position(20)).is_err());
    assert!(reopen(&candidates, id(51), id(53), position(20)).is_err());
    assert!(reopen(&candidates, id(51), id(52), position(21)).is_err());
    assert!(reopen(&candidates[..4], id(51), id(52), position(20)).is_err());
    assert!(reopen(&ranked.ranked, id(51), id(52), position(20)).is_err());
    let mut changed = r.clone();
    changed.rows[1][1].withdrawn = None;
    changed.validate_history().unwrap();
    assert!(changed.reopen_frozen(0, &candidates, id(51), id(52), position(20), frozen.root).is_err());
    ranked.round = scope(true).round;
    assert!(r.validate_ranking(0, &ranked, &ordered).is_err());
}
