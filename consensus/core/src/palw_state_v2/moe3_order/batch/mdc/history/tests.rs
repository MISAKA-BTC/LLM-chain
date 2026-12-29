use super::*;
use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
use crate::palw_model_market_v1::moe3::mdc24::{HORIZON, TICK};
use misaka_palw_kernel::rows::LedgerScalarsV1;
fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn src(n: u64) -> Source {
    Source { id: h(n), ticket: h(n + 10), work: h(n + 20), recipient: h(n + 30) }
}
fn trial() -> Trial {
    Trial { base_30_days: BASE_30_DAYS, supply_limit: 26, max_events: 0, maturity_daa: 2 }
}
fn profile() -> Profile {
    Profile {
        activation_daa: 10,
        max_step_ms: TICK,
        lot_atoms: 1,
        max_tick: 150,
        max_orders: 8,
        max_lots: 50,
        listing: None,
        mdc: Some(trial()),
    }
}
fn run(listing: bool, f: impl FnOnce(&mut TransitionBuilder<'_>)) {
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route =
        Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, LedgerScalarsV1 { daa: 7, burned: 0 }));
    let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
    let extras = PalwTransitionExtrasV1 {
        batch_protected_before: Some(13),
        batch_auction: Some(Profile {
            listing: listing.then_some(venue::Policy { low: 95, reference: 100, high: 105, max_matches: 4 }),
            ..profile()
        }),
        ..Default::default()
    };
    let mut b = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
    f(&mut b)
}

#[test]
fn mdc24_authenticated_cut_debt_replay_and_exact_clock() {
    let cut = WINDOW + 1;
    let opening = Opening {
        cut_ms: cut,
        covered_from_ms: 1,
        issued_before_window: 10,
        issued_total: 17,
        reserved_window: 9,
        outstanding: 9,
        sources: 2,
    };
    let rows = [
        PriorSource { source: src(1), amount: 7, reserved_ms: 1, status: PriorStatus::Issued { at_ms: 2 } },
        PriorSource { source: src(2), amount: 9, reserved_ms: 3, status: PriorStatus::Pending { deadline_ms: cut + 1 } },
    ];
    let retired = [(src(3), 10)];
    let m = Manifest { network: h(1), parent: h(2), parent_root: h(3), profile: profile(), opening, rows: &rows, retired: &retired };
    let digest = m.digest().unwrap();
    assert!(Book::authenticate(Manifest { rows: &rows[..1], ..m }, digest).is_err());
    assert!(Book::authenticate(Manifest { parent_root: h(4), ..m }, digest).is_err());
    let missing = Manifest { opening: Opening { covered_from_ms: 2, ..opening }, ..m };
    assert!(Book::authenticate(missing, missing.digest().unwrap()).is_err());
    let incomplete = Manifest { retired: &[], ..m };
    assert!(Book::authenticate(incomplete, incomplete.digest().unwrap()).is_err());
    let blank = Manifest { network: Hash64::default(), ..m };
    assert!(Book::authenticate(blank, blank.digest().unwrap()).is_err());
    let book = Book::authenticate(m, digest).unwrap();
    assert_eq!(book.opening_id(h(1), h(2), h(3), 10).unwrap(), digest);
    for (network, parent, root, at) in [(4, 2, 3, 10), (1, 4, 3, 10), (1, 2, 4, 10), (1, 2, 3, 11)] {
        assert!(book.opening_id(h(network), h(parent), h(root), at).is_err());
    }
    assert!(book.check_anchor(h(2), h(3), Profile { max_step_ms: TICK - 1, ..profile() }, cut).is_err());
    assert!(book.check_anchor(h(2), h(4), profile(), cut).is_err());
    assert!(book.check_anchor(h(2), h(3), profile(), cut + 1).is_err());
    let empty = View::from(&trial().open().unwrap());
    run(false, |b| {
        let before = b.state.state_root();
        b.write_kernel_row_encoded_v1(TABLE, CUT, Some(&book.anchor())).unwrap();
        assert!(b.state.mdc_trial().is_err());
        let mut restored = route(&b.state).unwrap().clone();
        assert!(book.checked_clock(&restored).is_err());
        for (start, end, p, valid) in [
            (cut, cut + 1, profile(), true),
            (cut - 1, cut, profile(), false),
            (cut, cut - 1, profile(), false),
            (cut, cut + 1, Profile { max_step_ms: TICK - 1, ..profile() }, false),
        ] {
            restored.aux.insert((TABLE, CLOCK.to_vec()), borsh::to_vec(&(start, end, p)).unwrap());
            assert_eq!(book.checked_clock(&restored).is_ok(), valid);
        }
        let opening = book.view(route(&b.state).unwrap(), 0, empty).unwrap();
        assert_eq!((opening.balances(), opening.windows(), opening.available()), ((9, 17), (9, 7), 0));
        assert!(book.debit(b, 0, empty, src(4), 1, h(4), false).is_err());
        assert!(book.debit(b, 1, empty, src(2), 8, h(2), true).is_err());
        assert!(book.debit(b, 1, empty, src(2), 9, h(77), true).is_err());
        assert!(book.debit(b, 1, empty, Source { recipient: h(77), ..src(2) }, 9, h(2), true).is_err());
        assert!(book.debit(b, 2, empty, src(2), 9, h(2), true).is_err());
        assert!(book.debit(b, 1, empty, src(2), 9, h(2), true).unwrap());
        assert!(book.debit(b, 1, empty, src(2), 9, h(2), true).is_err());
        let verify = |s: &PalwChainStateV2| {
            let r = route(s).unwrap();
            restore_book(r, &book, cut, cut + 1, profile()).unwrap();
            let paid = book.view(r, 1, empty).unwrap();
            assert_eq!((paid.balances(), paid.windows(), paid.credit()), ((0, 26), (9, 9), (0, 0, 0, 0)));
            assert_eq!(book.view(r, WINDOW + 1, empty).unwrap().windows(), (0, 0));
            assert!(restore_book(r, &book, cut, cut, profile()).is_err());
        };
        verify(&b.state);
        let after = b.state.state_root();
        let journal: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&b.entries).unwrap()).unwrap();
        for e in journal.iter().rev() {
            apply_delta_entry(&mut b.state, e, true).unwrap();
        }
        assert_eq!(b.state.state_root(), before);
        let expired = book.view(route(&b.state).unwrap(), 2, empty).unwrap();
        assert_eq!((expired.available(), expired.windows()), (9, (0, 0)));
        assert!(book.debit(b, 2, empty, src(3), 1, h(3), false).is_err());
        assert!(!book.debit(b, 2, empty, src(4), 9, h(4), false).unwrap());
        for e in &journal {
            apply_delta_entry(&mut b.state, e, false).unwrap();
        }
        assert_eq!(b.state.state_root(), after);
        verify(&b.state);
        b.state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, CUT.to_vec()));
        assert!(restore_book(route(&b.state).unwrap(), &book, cut, cut + 1, profile()).is_err());
    })
}

#[test]
fn mdc24_auction_and_clob_require_protection_and_maturity_before_next_tick() {
    run(true, |b| {
        let t = trial();
        let mut ids = vec![];
        for (n, period, daa, burn) in [(10, 39, 12, 450), (11, venue::CONTINUOUS, 12, 450), (12, venue::CONTINUOUS, 13, 900)] {
            let id = receipt_id(h(n), h(7), period, h(8));
            let receipt: Receipt = ((h(n), h(7), period, h(8)), (100, 1, 0, burn, 50), h(9));
            b.write_kernel_row_encoded_v1(TABLE, &index(CLOSE, id), Some(&receipt)).unwrap();
            enqueue(b, t, daa, id, burn).unwrap();
            ids.push(id);
        }
        mature(b, t, TICK - 1, 13).unwrap();
        let snapshot = |s: &PalwChainStateV2, now| rolling::load(route(s).unwrap(), t, now).unwrap().1;
        assert_eq!(snapshot(&b.state, TICK - 1).credit().0, 0);
        mature(b, t, TICK, 15).unwrap();
        let ledger = snapshot(&b.state, TICK);
        assert_eq!((ledger.credit(), ledger.extra()), ((720, 0, 0, 0), 0));
        assert_eq!(rows(route(&b.state).unwrap(), PENDING).count(), 1);
        assert!(enqueue(b, t, 12, ids[0], 450).is_err());
        mature(b, t, TICK, 16).unwrap();
        assert_eq!(snapshot(&b.state, 2 * TICK).extra(), 1);
        assert_eq!(snapshot(&b.state, (HORIZON + 2) * TICK).credit(), (720, 0, 720, 0));
        let r = b.state.kernel_route.as_mut().unwrap();
        r.aux.insert((TABLE, index(venue::HEIGHT, ids[2])), borsh::to_vec(&12u64).unwrap());
        assert!(mature(b, t, 2 * TICK, 17).is_err());
    })
}

#[test]
fn mdc24_ibd_carriage_preserves_credit_and_rejects_unapproved_opening() {
    run(false, |b| {
        let p = profile();
        let trial = p.mdc.unwrap();
        let id = receipt_id(h(7), h(8), 0, h(9));
        let receipt: Receipt = ((h(7), h(8), 0, h(9)), (100, 1, 0, 900, 30), h(10));
        b.write_kernel_row_encoded_v1(TABLE, &index(CLOSE, id), Some(&receipt)).unwrap();
        enqueue(b, trial, 10, id, 900).unwrap();
        mature(b, trial, PERIOD_MS, 13).unwrap();
        let clock: Clock = (1, 1 + PERIOD_MS + TICK, p);
        b.write_kernel_row_encoded_v1(TABLE, CLOCK, Some(&clock)).unwrap();
        let root = b.state.state_root();
        let bytes = borsh::to_vec(&PalwStateCarriageV2::from_state(&b.state)).unwrap();
        let carried: PalwStateCarriageV2 = borsh::from_slice(&bytes).unwrap();
        let restored = carried.into_state(b.params, Some(root)).unwrap();
        assert_eq!(restored.mdc_trial().unwrap(), b.state.mdc_trial().unwrap());
        assert_eq!(restored.mdc_trial().unwrap().unwrap().extra(), 1);
        let mut corrupt = PalwStateCarriageV2::from_state(&restored);
        corrupt.kernel_route.as_mut().unwrap().aux.insert((TABLE, CUT.to_vec()), borsh::to_vec(&(h(1), h(2), h(3))).unwrap());
        assert!(corrupt.into_state(b.params, None).is_err());
        let mut missing = PalwStateCarriageV2::from_state(&restored);
        missing.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, index(CLOSE, id)));
        assert!(missing.into_state(b.params, None).is_err());
    })
}

#[test]
fn mdc24_partial_ticks_cannot_exceed_either_rolling_cap() {
    let cap = 35_000_000 * 100_000_000;
    let profile = Budget { base_30_days: BASE_30_DAYS, supply_limit: u64::MAX, max_records: 32 };
    let mut l = Ledger::genesis(profile).unwrap();
    l.advance(TICK - 1).unwrap();
    l.credit_burn(BurnId { transaction: h(55), leg: 0 }, u64::MAX).unwrap();
    l.advance(TICK).unwrap();
    assert_eq!(l.available(), 5 * l.base());
    for (reserved, issued) in [(cap - 1, 0), (0, cap - 1)] {
        let view = View::from(&l).with_predecessor(profile, 0, cap, reserved, issued).unwrap();
        assert_eq!(view.available(), 1);
    }
    let a = l.available();
    l.reserve(src(1), a, a, TICK, &[(h(12), 1)]).unwrap();
    l.issue(src(1)).unwrap();
    assert!(View::from(&l).with_predecessor(profile, 0, cap, cap - a + 1, 0).is_err());
    assert!(View::from(&l).with_predecessor(profile, 0, cap, 0, cap - a + 1).is_err());
    l.advance((HORIZON + 1) * TICK).unwrap();
    let (generated, used, expired, _) = l.credit();
    assert_eq!(used + expired, generated);
    assert_eq!(l.extra(), 0);
}

#[test]
fn mdc24_import_checks_mixed_debt_between_new_awards_after_window_retirement() {
    let cap = 35_000_000 * 100_000_000;
    let cut = WINDOW + 1;
    let profile = Profile { mdc: Some(Trial { supply_limit: cap + 1, ..trial() }), ..profile() };
    let prior = [
        PriorSource { source: src(1), reserved_ms: 1, amount: cap - 2, status: PriorStatus::Issued { at_ms: 4 } },
        PriorSource { source: src(2), reserved_ms: 1, amount: 2, status: PriorStatus::Pending { deadline_ms: cut + 4 } },
    ];
    let opening = Opening {
        cut_ms: cut,
        covered_from_ms: 1,
        issued_before_window: 0,
        issued_total: cap - 2,
        reserved_window: 0,
        outstanding: 2,
        sources: 2,
    };
    let m = Manifest { network: h(1), parent: h(2), parent_root: h(3), profile, opening, rows: &prior, retired: &[] };
    let book = Book::authenticate(m, m.digest().unwrap()).unwrap();
    run(false, |b| {
        let route = route(&b.state).unwrap();
        let mut unpaid = replay::Replay::new(&book, route).unwrap();
        let mut all_fresh = |_: u64, n: u64| Ok(n);
        unpaid.advance(4, 1, &mut all_fresh).unwrap();
        assert!(unpaid.check(4, 2, 2).is_err());
        unpaid.advance(5, 1, &mut all_fresh).unwrap();
        unpaid.check(5, 2, 2).unwrap();
        for ms in [2u64, 3] {
            // The first issue leaves at elapsed 3. A simultaneous legacy
            // payment fits then, but at elapsed 2 it exceeds the limit by 1.
            let mut payment = TransitionBuilder::new(&b.state, b.params, false, false, false, false, b.extras);
            book.deadlines.pay(&mut payment, ms, 4, h(2), 2, h(2), true).unwrap();
            let paid = super::route(&payment.state).unwrap();
            debt::audit(&book, paid, WINDOW + 5).unwrap();
            let mut mixed = replay::Replay::new(&book, paid).unwrap();
            mixed.advance(1, 0, &mut all_fresh).unwrap();
            mixed.check(1, 1, 1).unwrap();
            let end = WINDOW + 5;
            let empty = View::from(&book.trial.open().unwrap());
            assert_eq!(book.view(paid, end, empty).unwrap().windows(), (0, 0));
            assert_eq!(mixed.advance(end, 1, &mut all_fresh).is_ok(), ms == 3);
        }
    });
}

#[test]
fn mdc24_debt_index_outlives_clearing_capacity_and_reorg() {
    let cut = WINDOW;
    let rows: Vec<_> = (1..=513u64)
        .map(|n| PriorSource { source: src(n), reserved_ms: 0, amount: n, status: PriorStatus::Pending { deadline_ms: cut + n % 13 } })
        .collect();
    let total = 513 * 514 / 2;
    let p = Profile { mdc: Some(Trial { supply_limit: total, ..trial() }), ..profile() };
    let m = Manifest {
        network: h(1),
        parent: h(2),
        parent_root: h(3),
        profile: p,
        opening: Opening {
            cut_ms: cut,
            covered_from_ms: 0,
            issued_before_window: 0,
            issued_total: 0,
            reserved_window: 0,
            outstanding: total,
            sources: 513,
        },
        rows: &rows,
        retired: &[],
    };
    let digest = m.digest().unwrap();
    let encoded = borsh::to_vec(&(604_800_000u64, 3_500_000_000_000_000u64, &m)).unwrap();
    assert_eq!(digest, blake2b_512_keyed(b"MISAKA/mdc24/selected-history/v3", &encoded));
    let previous = blake2b_512_keyed(b"MISAKA/mdc24/selected-history/v2", &borsh::to_vec(&m).unwrap());
    assert!(Book::authenticate(m, previous).is_err());
    let book = Book::authenticate(m, digest).unwrap();
    let empty = View::from(&book.trial.open().unwrap());
    run(false, |b| {
        let before = b.state.state_root();
        b.write_kernel_row_encoded_v1(TABLE, CUT, Some(&book.anchor())).unwrap();
        let mut paid = 0u64;
        for n in (1..=513u64).rev().filter(|n| n % 2 == 1) {
            let checkpoint = b.entries.len();
            assert!(book.debit(b, 0, empty, src(n), n, h(n), true).unwrap());
            assert!(b.entries.len() - checkpoint <= 34);
            paid += n;
        }
        assert!(book.debit(b, 0, empty, src(513), 513, h(513), true).is_err());
        assert!(book.debit(b, 1, empty, src(26), 26, h(26), true).is_err());
        assert!(book.debit(b, 1, empty, src(14), 14, h(14), true).unwrap());
        let verify = |s: &PalwChainStateV2| {
            let r = route(s).unwrap();
            restore_book(r, &book, cut, cut + WINDOW + 1, p).unwrap();
            let issued = paid + 14;
            for at in [1, 2, 7, 12, 13, WINDOW, WINDOW + 1] {
                let due: u64 = (1..=513u64).filter(|n| n % 2 == 0 && *n != 14 && n % 13 >= at).sum();
                let view = book.view(r, at, empty).unwrap();
                assert_eq!(view.balances(), (due, issued));
                assert_eq!(
                    view.windows(),
                    (
                        0,
                        if at < WINDOW {
                            issued
                        } else if at == WINDOW {
                            14
                        } else {
                            0
                        }
                    )
                );
                assert_eq!(view.available(), total - due - issued);
            }
            for prefix in [b"MOE3/mdc24/prior-order/v1/".as_slice(), b"MOE3/mdc24/prior-maturity/v1/", PAID] {
                let mut bad = r.clone();
                let key = bad.aux.keys().find(|(t, k)| *t == TABLE && k.starts_with(prefix)).unwrap().clone();
                bad.aux.remove(&key);
                assert!(restore_book(&bad, &book, cut, cut + WINDOW + 1, p).is_err());
            }
        };
        verify(&b.state);
        let after = b.state.state_root();
        let journal: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&b.entries).unwrap()).unwrap();
        for entry in journal.iter().rev() {
            apply_delta_entry(&mut b.state, entry, true).unwrap();
        }
        assert_eq!(b.state.state_root(), before);
        assert_eq!(book.view(route(&b.state).unwrap(), 0, empty).unwrap().balances(), (total, 0));
        for entry in &journal {
            apply_delta_entry(&mut b.state, entry, false).unwrap();
        }
        assert_eq!(b.state.state_root(), after);
        verify(&b.state);
    });
}

fn historical_award() -> AwardReceipt {
    let award = AwardReceipt {
        source: h(51),
        block: h(52),
        work: h(53),
        model: h(54),
        reservation: h(55),
        miner: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(56), 0)),
        coinbase: 7,
        purchase: 6,
        lp_cash: 1,
        panel: 0,
        bft: 0,
        bft_authority: h(57),
        bft_paid: false,
        deadline: 30,
        market_terminal: None,
        unallocated_cash: 0,
        gross_atoms: 0,
        lp_atoms: 0,
        miner_atoms: 0,
    };
    award.check_conservation().unwrap();
    award
}

#[test]
fn mdc24_moe2_settlement_excludes_moe3_owners_at_cut_and_on_debt_replay() {
    use crate::palw_model_market_v1::moe2::{
        Moe2RewardAllocation,
        settlement::{Moe2NativeExecSettlement, Moe2Position, Moe2SettledReward},
    };

    let cut = WINDOW + 1;
    let activation = profile().activation_daa;
    let signed_slot = h(41);
    let ticket = blake2b_512_keyed(b"misaka-palw/private/moe2/native-exec-reservation/v1", signed_slot.as_byte_slice());
    let award = historical_award();
    let issued =
        PriorSource { source: source(&award).unwrap(), amount: 7, reserved_ms: cut, status: PriorStatus::Issued { at_ms: cut } };
    let source = Source { ticket, ..src(1) };
    let claim = source.id;
    let attempt = [7u8; 32];
    // Isolate the cross-ledger checks after each native receipt was decoded.
    for prior_payment in [true, false] {
        let daa_score = if prior_payment { activation - 1 } else { activation };
        let status = if prior_payment { PriorStatus::Issued { at_ms: cut } } else { PriorStatus::Pending { deadline_ms: cut + 1 } };
        let prior = [PriorSource { source, amount: 9, reserved_ms: cut, status }, issued];
        let opening = Opening {
            cut_ms: cut,
            covered_from_ms: 1,
            issued_before_window: 0,
            issued_total: if prior_payment { 16 } else { 7 },
            reserved_window: 16,
            outstanding: if prior_payment { 0 } else { 9 },
            sources: 2,
        };
        let m = Manifest { network: h(1), parent: h(2), parent_root: h(3), profile: profile(), opening, rows: &prior, retired: &[] };
        let book = Book::authenticate(m, m.digest().unwrap()).unwrap();
        run(false, |b| {
            if !prior_payment {
                b.write_kernel_row_encoded_v1(TABLE, CUT, Some(&book.anchor())).unwrap();
                let empty = View::from(&trial().open().unwrap());
                assert!(book.debit(b, 1, empty, source, 9, claim, true).unwrap());
                restore_book(route(&b.state).unwrap(), &book, cut, cut + 1, profile()).unwrap();
                assert!(book.check_moe2(&b.state).is_err());
            }
            let point = PalwBlockContextV2 { block: h(42), daa_score, blue_score: 8, subsidy: 0 };
            let receipt = Moe2NativeExecSettlement {
                claim,
                position: Moe2Position { point, ordinal: 0 },
                model: h(43),
                artifact_root: h(44),
                reservation: ticket,
                signed_slot,
                reward: Moe2SettledReward {
                    allocation: Moe2RewardAllocation { miner: 9, panel_pool: 0, market: None },
                    miner_now: 9,
                    panel_now: 0,
                    vest_until: None,
                },
                permanent_liquidity: None,
            };
            assert!(receipt.has_matching_reservation_key() && receipt.has_consistent_reward());
            b.state.private_moe2_exec_settlements.insert(claim, receipt);
            b.state.private_moe2_settled_reservations.insert(ticket);
            b.state.private_moe2_work_uses.insert(source.work, claim);
            b.state.private_moe2_attempt_uses.insert(attempt, source.work);
            if prior_payment {
                let awards = b.state.mdc24_legacy_awards().unwrap();
                assert_eq!(awards.len(), 1);
                assert!(awards[0].moe2 && awards[0].recipient.is_none());
                assert_eq!((awards[0].id, awards[0].ticket, awards[0].work, awards[0].issued_sompi), (claim, ticket, source.work, 9));
            } else {
                assert!(b.state.mdc24_legacy_awards().is_err()); // already migrated
            }
            book.check_moe2(&b.state).unwrap();

            // An MOE3 source distinct from the MOE2 claim can balance on
            // its own while wrongly crediting the very same claim.
            book.check_previous(route(&b.state).unwrap(), claim, &award).unwrap();
            let other = h(58);
            let owner = borsh::to_vec(&other).unwrap();
            for (key, value) in [
                (row(b'r', claim.as_byte_slice()), borsh::to_vec(&award).unwrap()),
                (row(b'w', source.work.as_byte_slice()), owner.clone()),
                (row(b'G', ticket.as_byte_slice()), borsh::to_vec(&(other, 18u64)).unwrap()),
                (row(b'a', &attempt), owner),
            ] {
                let key = (TABLE, key);
                b.state.kernel_route.as_mut().unwrap().aux.insert(key.clone(), value);
                assert!(book.check_moe2(&b.state).is_err());
                b.state.kernel_route.as_mut().unwrap().aux.remove(&key);
            }
            book.check_moe2(&b.state).unwrap();
            if !prior_payment {
                b.state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, index(PAID, claim)));
                assert!(book.check_moe2(&b.state).is_err());
            }
        });
    }
}

#[test]
fn mdc24_offline_replay_matches_selected_award_and_v2_digest_without_activation() {
    use serde_json::json;

    run(false, |b| {
        let cut = WINDOW + 1;
        let award = historical_award();
        let paid = source(&award).unwrap();
        let claim = h(99);
        b.state.last_point = Some(PalwBlockContextV2 { block: h(2), daa_score: 7, blue_score: 8, subsidy: 0 });
        b.write_kernel_row_encoded_v1(TABLE, &row(b'r', claim.as_byte_slice()), Some(&award)).unwrap();
        let root = b.state.state_root();
        let awards = b.state.mdc24_legacy_awards().unwrap();
        assert_eq!(awards.len(), 1);
        let actual = &awards[0];
        assert!(!actual.moe2);
        assert_eq!((actual.id, actual.claim, actual.recipient, actual.issued_sompi), (paid.id, claim, Some(paid.recipient), 7));
        let identity = |s: Source| json!({"id":s.id, "work":s.work, "ticket":s.ticket, "recipient":s.recipient});
        let input = json!({
            "network":h(1), "parent":h(2), "parent_root":root, "profile":profile(),
            "opening":{"cut_ms":cut, "covered_from_ms":1, "issued_before_window":10, "issued_total":17,
                "reserved_window":9, "outstanding":9, "sources":2},
            "sources":[
                {"source":identity(src(3)), "amount":10, "reserved_ms":1, "status":{"Issued":{"at_ms":1}}},
                {"source":identity(paid), "amount":7, "reserved_ms":1, "status":{"Issued":{"at_ms":2}}},
                {"source":identity(src(2)), "amount":9, "reserved_ms":3, "status":{"Pending":{"deadline_ms":cut}}},
            ]
        });
        let decode = |v| serde_json::from_value::<MigrationReplay>(v).unwrap();
        let audit = |v| b.state.mdc24_migration_digest(decode(v));
        let parsed = decode(input.clone());
        let mut rows = [parsed.sources[1], parsed.sources[2]];
        rows.sort_by_key(|r| r.source.id);
        let retired = [(src(3), 10)];
        let m = Manifest {
            network: h(1),
            parent: h(2),
            parent_root: root,
            profile: profile(),
            opening: parsed.opening,
            rows: &rows,
            retired: &retired,
        };
        assert_eq!(audit(input.clone()).unwrap(), m.digest().unwrap());
        let mut reversed = input.clone();
        reversed["sources"].as_array_mut().unwrap().reverse();
        decode(input.clone()).compare_replay(decode(reversed.clone())).unwrap();
        assert_eq!(audit(reversed).unwrap(), m.digest().unwrap());
        // The retired source keeps only its ID and amount in the manifest.
        // Require the original archive times to agree independently too.
        let mut older = input.clone();
        older["sources"][0]["reserved_ms"] = json!(0);
        assert_eq!(audit(older.clone()).unwrap(), m.digest().unwrap());
        assert!(decode(input.clone()).compare_replay(decode(older)).is_err());

        // Neither the retired issue nor the pending debt has an award
        // receipt here. Two replays can agree on the same missing input.
        for index in [0usize, 2] {
            for field in ["id", "work", "ticket", "recipient"] {
                let mut missing = input.clone();
                missing["sources"][index]["source"][field] = json!(Hash64::default());
                decode(missing.clone()).compare_replay(decode(missing.clone())).unwrap();
                assert!(audit(missing).is_err(), "accepted zero {field} for source {index}");
            }
        }

        for field in ["network", "parent", "parent_root"] {
            let mut bad = input.clone();
            bad[field] = json!(h(60));
            assert!(audit(bad).is_err());
        }
        let mut bad = input.clone();
        bad["sources"][1]["source"] = identity(src(4)); // same amounts but no retained award
        assert!(audit(bad).is_err());
        let mut bad = input.clone();
        bad["sources"][1]["source"]["recipient"] = json!(h(61));
        assert!(audit(bad).is_err());
        let mut bad = input.clone();
        bad["sources"][0]["reserved_ms"] = json!(2); // impossible old issue before reservation
        assert!(audit(bad).is_err());
        let mut bad = input.clone();
        bad["sources"][0]["source"]["work"] = json!(paid.work);
        assert!(audit(bad).is_err());
        let mut bad = input.clone();
        bad["opening"]["issued_total"] = json!(16);
        assert!(audit(bad).is_err());
        let mut bad = input.clone();
        bad["profile"]["activation_daa"] = json!(7);
        assert!(audit(bad).is_err());
        let mut unknown = input;
        unknown["opening"]["credit"] = json!(1);
        assert!(serde_json::from_value::<MigrationReplay>(unknown).is_err());
        assert_eq!(b.state.state_root(), root);
        assert!(!migration(h(1), profile()).unwrap());
    });
}

#[test]
fn mdc24_import_cannot_retire_debt_ahead_of_selected_carrier() {
    use crate::palw_state_v2::exec_carrier::CURSOR;
    let cut = WINDOW + 1;
    let rows = [PriorSource { source: src(2), amount: 9, reserved_ms: cut, status: PriorStatus::Pending { deadline_ms: cut + 1 } }];
    let opening = Opening {
        cut_ms: cut,
        covered_from_ms: 1,
        issued_before_window: 0,
        issued_total: 0,
        reserved_window: 9,
        outstanding: 9,
        sources: 1,
    };
    let m = Manifest { network: h(1), parent: h(2), parent_root: h(3), profile: profile(), opening, rows: &rows, retired: &[] };
    let book = Book::authenticate(m, m.digest().unwrap()).unwrap();
    let empty = View::from(&trial().open().unwrap());
    run(false, |b| {
        let tip = h(11);
        b.state.last_point = Some(PalwBlockContextV2 { block: tip, daa_score: 11, blue_score: 8, subsidy: 0 });
        b.write_kernel_row_encoded_v1(TABLE, CUT, Some(&book.anchor())).unwrap();
        b.write_kernel_row_encoded_v1(TABLE, CLOCK, Some(&(cut, cut + 1, profile()))).unwrap();
        let check = |s: &PalwChainStateV2| validate_selected(s, route(s).unwrap(), &book);
        assert!(check(&b.state).is_err());
        let cursor = |block: Hash64, time: u64| (2u8, block, 1u64, time, true);
        b.write_kernel_row_encoded_v1(TABLE, CURSOR, Some(&cursor(h(12), cut + 1))).unwrap();
        assert!(check(&b.state).is_err());
        b.write_kernel_row_encoded_v1(TABLE, CURSOR, Some(&cursor(tip, cut + 1))).unwrap();
        check(&b.state).unwrap();
        let before = b.state.state_root();
        let start = b.entries.len();
        assert_eq!(book.view(route(&b.state).unwrap(), 1, empty).unwrap().balances(), (9, 0));

        // The indices alone are still self-consistent after the false expiry.
        b.write_kernel_row_encoded_v1(TABLE, CLOCK, Some(&(cut, cut + 2, profile()))).unwrap();
        restore_book(route(&b.state).unwrap(), &book, cut, cut + 2, profile()).unwrap();
        assert_eq!(book.view(route(&b.state).unwrap(), 2, empty).unwrap().balances(), (0, 0));
        assert!(check(&b.state).is_err());
        // A capped market clock can legitimately lag the accepting carrier.
        b.write_kernel_row_encoded_v1(TABLE, CURSOR, Some(&cursor(tip, cut + 3))).unwrap();
        check(&b.state).unwrap();
        let after = b.state.state_root();
        for e in b.entries[start..].iter().rev() {
            apply_delta_entry(&mut b.state, e, true).unwrap();
        }
        check(&b.state).unwrap();
        assert_eq!(b.state.state_root(), before);
        for e in &b.entries[start..] {
            apply_delta_entry(&mut b.state, e, false).unwrap();
        }
        check(&b.state).unwrap();
        assert_eq!(b.state.state_root(), after);
    });
}

#[test]
fn mdc24_cut_excludes_activity_after_selected_parent_even_if_totals_agree() {
    use crate::palw_state_v2::exec_carrier::CURSOR;
    let cut = WINDOW + 100;
    run(false, |b| {
        b.state.last_point = Some(PalwBlockContextV2 { block: h(2), daa_score: 7, blue_score: 8, subsidy: 0 });
        let mut at = |clock: u64| {
            let cursor = (2u8, h(2), 0u64, clock, true);
            b.write_kernel_row_encoded_v1(TABLE, CURSOR, Some(&cursor)).unwrap();
            assert_eq!(b.state.selected_rate_clock_ms().unwrap(), Some(clock));
            let root = b.state.state_root();
            let audit = |issued: u64, reserved: u64, old: bool| {
                let opening = Opening {
                    cut_ms: cut,
                    covered_from_ms: 100,
                    issued_before_window: if old { 7 } else { 0 },
                    issued_total: 7,
                    reserved_window: if old { 0 } else { 9 },
                    outstanding: if old { 0 } else { 9 },
                    sources: if old { 0 } else { 2 },
                };
                let mut sources =
                    vec![PriorSource { source: src(1), amount: 7, reserved_ms: 1, status: PriorStatus::Issued { at_ms: issued } }];
                if !old {
                    sources.push(PriorSource {
                        source: src(2),
                        amount: 9,
                        reserved_ms: reserved,
                        status: PriorStatus::Pending { deadline_ms: cut + 1 },
                    });
                }
                b.state.mdc24_migration_digest(MigrationReplay {
                    network: h(1),
                    parent: h(2),
                    parent_root: root,
                    profile: profile(),
                    opening,
                    sources,
                })
            };
            if clock == 99 {
                assert!(audit(99, 0, true).is_ok());
                assert!(audit(100, 0, true).is_err()); // still outside the window
            } else {
                let issued = clock.min(cut);
                assert_eq!(audit(issued, issued, false).is_ok(), clock <= cut);
                if clock < cut {
                    assert!(audit(clock + 1, clock, false).is_err());
                    assert!(audit(clock, clock + 1, false).is_err());
                }
            }
            assert_eq!(b.state.state_root(), root);
        };
        for clock in [99, cut - 1, cut, cut + 1] {
            at(clock);
        }
    });
}
