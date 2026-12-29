use super::*;
use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
use crate::palw_model_market_v1::moe3::mdc24::WINDOW_TICKS;
use misaka_palw_kernel::rows::LedgerScalarsV1;

fn run(test: impl for<'a> FnOnce(&mut TransitionBuilder<'a>, Trial, &'a [PalwTransitionExtrasV1])) {
    let id = Hash64::from_u64_word;
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route =
        Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(1), id(2)), None, LedgerScalarsV1 { daa: 7, burned: 0 }));
    let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, id(1), 4, 1000, 100, 1000, 0).unwrap();
    // The final clearing matures at DAA 12 + 16 * 3. Never borrow its
    // later protection boundary for an earlier simulated block.
    let views: Vec<_> = (0..=12 + 16 * 3)
        .map(|daa| PalwTransitionExtrasV1 { batch_protected_before: Some(daa), ..Default::default() })
        .collect();
    let mut b = TransitionBuilder::new(&state, &params, false, false, false, false, &views[0]);
    let trial = Trial { base_7_days: WINDOW_TICKS * 100, supply_limit: u64::MAX, max_events: 0, maturity_daa: 2 };
    test(&mut b, trial, &views);
}

fn mature_selected<'a>(
    views: &'a [PalwTransitionExtrasV1],
    b: &mut TransitionBuilder<'a>,
    trial: Trial,
    now: u64,
    daa: u64,
) -> Checked<()> {
    b.extras = &views[daa as usize];
    super::super::mature(b, trial, now, daa)
}

fn award(b: &mut TransitionBuilder<'_>, trial: Trial, now: u64, i: u64, amount: u64) -> Checked<()> {
    let id = Hash64::from_u64_word;
    let claim = id(90_000 + i);
    let receipt = AwardReceipt {
        source: id(i),
        block: id(i + 10000),
        work: id(i + 20000),
        model: id(10),
        reservation: id(i + 30000),
        miner: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(7), 0)),
        coinbase: amount,
        purchase: amount - amount / 5 - 2 * (amount / 20),
        lp_cash: amount / 5,
        panel: amount / 20,
        bft: amount / 20,
        bft_authority: id(10),
        bft_paid: false,
        deadline: 55,
        market_terminal: None,
        unallocated_cash: 0,
        gross_atoms: 0,
        lp_atoms: 0,
        miner_atoms: 0,
    };
    let recipient = blake2b_512_keyed(b"MISAKA/mdc/miner/v1", &borsh::to_vec(&receipt.miner).unwrap());
    issue(b, trial, now, ((receipt.source, receipt.work, receipt.reservation, recipient), (receipt.model, amount, amount)))?;
    b.write_kernel_row_encoded_v1(TABLE, &row(b'r', claim.as_byte_slice()), Some(&receipt))?;
    b.write_kernel_row_encoded_v1(TABLE, &row(b's', receipt.source.as_byte_slice()), Some(&claim))?;
    b.write_kernel_row_encoded_v1(TABLE, &row(b'w', receipt.work.as_byte_slice()), Some(&claim))
}

#[test]
fn source_index_survives_old_event_limit_trim_reorg_and_same_clock() {
    run(|b, t, _| {
        for i in 0..4200 {
            award(b, t, i / 2 * TICK, i + 1, 50).unwrap();
        }
        let r = route(&b.state).unwrap();
        restore(r, t, WINDOW - 1).unwrap();
        assert_eq!(rows(r, TIME).count(), 2100);
        assert_eq!(load(r, t, WINDOW - 1).unwrap().1.windows().1, 210000);
        assert_eq!(load(r, t, WINDOW).unwrap().1.windows().1, 209900);
        let before = b.state.state_root();
        let n = b.entries.len();
        award(b, t, 2 * WINDOW, 4400, 75).unwrap();
        assert!(award(b, t, 2 * WINDOW, 4401, 26).is_err());
        assert!(award(b, t, 2 * WINDOW, 1, 1).is_err());
        let r = route(&b.state).unwrap();
        restore(r, t, 2 * WINDOW).unwrap();
        assert_eq!(rows(r, TIME).count(), 2097);
        assert_eq!(load(r, t, 2 * WINDOW).unwrap().1.windows(), (75, 75));
        let after = b.state.state_root();
        let journal: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&b.entries[n..]).unwrap()).unwrap();
        for e in journal.iter().rev() {
            apply_delta_entry(&mut b.state, e, true).unwrap();
        }
        assert_eq!(b.state.state_root(), before);
        for e in &journal {
            apply_delta_entry(&mut b.state, e, false).unwrap();
        }
        assert_eq!(b.state.state_root(), after);
        let r = b.state.kernel_route.as_mut().unwrap();
        r.aux.remove(&(TABLE, numbered(TIME, 4 * TICK))).unwrap();
        assert!(restore(r, t, 2 * WINDOW).is_err());
    });
}

#[test]
fn old_clearing_cannot_reenter_after_expiry_and_backpressure_is_released() {
    run(|b, t, views| {
        let h = Hash64::from_u64_word;
        let mut first = None;
        for p in 0..17u64 {
            for i in 0..MAX_PENDING {
                let model = h(u64::from(i) + 1);
                let id = receipt_id(h(p), model, p, h(42));
                first.get_or_insert(id);
                let receipt: Receipt = ((h(p), model, p, h(42)), (1, 1, 0, 7, 0), h(60));
                b.write_kernel_row_encoded_v1(TABLE, &index(CLOSE, id), Some(&receipt)).unwrap();
                enqueue(b, t, 10 + p * 3, id, 7).unwrap();
            }
            let now = (p + 1) * PERIOD_MS;
            mature_selected(views, b, t, now, 11 + p * 3).unwrap();
            assert!(!room(route(&b.state).unwrap(), 1).unwrap());
            mature_selected(views, b, t, now, 12 + p * 3).unwrap();
            assert!(room(route(&b.state).unwrap(), MAX_PENDING as usize).unwrap());
        }
        let r = route(&b.state).unwrap();
        restore(r, t, WINDOW).unwrap();
        let (_, l) = load(r, t, WINDOW).unwrap();
        assert_eq!(l.credit(), (24371, 0, 24371, 1));
        assert!(enqueue(b, t, 100, first.unwrap(), 7).is_err());
        assert!(super::super::restore(route(&b.state).unwrap(), None).is_err());
    });
}

#[test]
fn mdc24_import_rejects_old_tick_overdraft_even_with_balanced_prefixes() {
    run(|b, t, _| {
        award(b, t, 0, 1, 100).unwrap();
        award(b, t, TICK, 2, 100).unwrap();
        award(b, t, 2 * TICK, 3, 100).unwrap();
        let r = b.state.kernel_route.as_mut().unwrap();
        restore(r, t, 2 * TICK).unwrap();
        // Keep total issuance, ownership, the current tick and all TIME spans
        // consistent while doubling the allowance of the first tick.
        let key = (TABLE, numbered(SPLIT, 200));
        let mut split: Split = decode_row(r.aux.get(&key).unwrap()).unwrap();
        split.0 = TICK - 1;
        r.aux.insert(key, borsh::to_vec(&split).unwrap());
        let span = r.aux.remove(&(TABLE, numbered(TIME, TICK))).unwrap();
        r.aux.insert((TABLE, numbered(TIME, TICK - 1)), span);
        assert!(restore(r, t, 2 * TICK).is_err());
    });
}

#[test]
fn mdc24_confirmed_credit_replays_each_slice_after_full_expiry() {
    run(|b, t, views| {
        let h = Hash64::from_u64_word;
        let id = receipt_id(h(11), h(12), 0, h(13));
        let receipt: Receipt = ((h(11), h(12), 0, h(13)), (10, 2, 0, 900, 9), h(14));
        b.write_kernel_row_encoded_v1(TABLE, &index(CLOSE, id), Some(&receipt)).unwrap();
        enqueue(b, t, 10, id, 900).unwrap();
        let profile = Profile {
            activation_daa: 10,
            max_step_ms: TICK,
            max_orders: 8,
            max_lots: 50,
            lot_atoms: 1,
            max_tick: 150,
            mdc: Some(t),
            listing: None,
        };
        let clock: Clock = (0, PERIOD_MS, profile);
        b.write_kernel_row_encoded_v1(TABLE, CLOCK, Some(&clock)).unwrap();
        let pending = route(&b.state).unwrap();
        credits::check_selected_daa(pending, 10, 10).unwrap();
        assert!(credits::check_selected_daa(pending, 10, 9).is_err());
        assert!(credits::check_selected_daa(pending, 11, 12).is_err());
        let before = b.state.state_root();
        let start = b.entries.len();
        // Exercise the migration writer separately, leaving the network
        // approval unset for the ordinary fresh-devnet fold.
        let key = [b"MOE3/mdc24/confirmed/v1/".as_slice(), &900u128.to_be_bytes()].concat();
        let raw = {
            let mut stage = TransitionBuilder::new(&b.state, b.params, false, false, false, false, b.extras);
            let mut equal = TransitionBuilder::new(&b.state, b.params, false, false, false, false, b.extras);
            credits::record(&mut equal, PERIOD_MS, 12, 12, 0, &[(0, id, 900)]).unwrap();
            assert!(credits::record(&mut stage, PERIOD_MS, 12, 13, 0, &[(0, id, 900)]).is_err());
            assert!(credits::record(&mut stage, PERIOD_MS, 11, 11, 0, &[(0, id, 900)]).is_err());
            credits::record(&mut stage, PERIOD_MS, 12, 11, 0, &[(0, id, 900)]).unwrap();
            route(&stage.state).unwrap().aux[&(TABLE, key.clone())].clone()
        };
        mature_selected(views, b, t, PERIOD_MS, 12).unwrap();
        b.write_kernel_row(TABLE, key.clone(), Some(raw)).unwrap();
        assert!(award(b, t, PERIOD_MS, 1, 101).is_err());
        award(b, t, PERIOD_MS + TICK, 2, 101).unwrap();
        award(b, t, PERIOD_MS + (HORIZON + 1) * TICK, 3, 100).unwrap();
        let r = route(&b.state).unwrap();
        let saved = head(r).unwrap();
        assert_eq!((saved.0.generated, saved.0.consumed, saved.0.expired), (720, 1, 719));
        assert!(saved.0.generations.is_empty());
        credits::audit(r, t, &saved).unwrap();
        credits::check_selected_daa(r, 10, 12).unwrap();
        assert!(credits::check_selected_daa(r, 10, 11).is_err());
        for changed in [
            (PERIOD_MS + TICK, 12u64, 11u64, vec![(10u64, id)]),
            (PERIOD_MS, 11, 11, vec![(10, id)]),
            (PERIOD_MS, 12, 10, vec![(10, id)]),
            (PERIOD_MS, 12, 13, vec![(10, id)]),
            (PERIOD_MS, 12, 11, vec![(9, id)]),
            (PERIOD_MS, 12, 11, vec![(10, id), (10, id)]),
        ] {
            let mut bad = r.clone();
            bad.aux.insert((TABLE, key.clone()), borsh::to_vec(&changed).unwrap());
            assert!(credits::audit(&bad, t, &saved).is_err());
        }
        let mut missing = r.clone();
        missing.aux.remove(&(TABLE, key));
        assert!(credits::audit(&missing, t, &saved).is_err());
        let mut wrong = r.clone();
        let split_key = (TABLE, numbered(SPLIT, 101));
        let mut split: Split = decode_row(&wrong.aux[&split_key]).unwrap();
        split.3[0].0 -= 1;
        wrong.aux.insert(split_key, borsh::to_vec(&split).unwrap());
        assert!(credits::audit(&wrong, t, &saved).is_err());
        let after = b.state.state_root();
        let journal: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&b.entries[start..]).unwrap()).unwrap();
        for e in journal.iter().rev() {
            apply_delta_entry(&mut b.state, e, true).unwrap();
        }
        assert_eq!(b.state.state_root(), before);
        for e in &journal {
            apply_delta_entry(&mut b.state, e, false).unwrap();
        }
        assert_eq!(b.state.state_root(), after);
        credits::audit(route(&b.state).unwrap(), t, &saved).unwrap();
        credits::check_selected_daa(route(&b.state).unwrap(), 10, 12).unwrap();
    });
}

#[test]
fn mdc_replay_pairs_confirmed_burn_with_the_exact_pending_removals_and_first_head() {
    run(|b, t, views| {
        let h = Hash64::from_u64_word;
        let p = Profile {
            activation_daa: 10,
            max_step_ms: TICK,
            max_orders: 8,
            max_lots: 50,
            lot_atoms: 1,
            max_tick: 150,
            mdc: Some(t),
            listing: None,
        };
        let now = PERIOD_MS;
        b.write_kernel_row_encoded_v1(TABLE, CLOCK, Some(&(0u64, now, p))).unwrap();
        let mut ordered = Vec::new();
        // Neither model supplies a whole 720-credit grant on its own. The
        // shared carry joins the two remainders in the same generation.
        for (model, burn) in [(h(31), 1u64), (h(32), 899)] {
            let id = receipt_id(h(11), model, 0, h(13));
            let receipt: Receipt = ((h(11), model, 0, h(13)), (10, 2, 0, burn, 9), h(14));
            b.write_kernel_row_encoded_v1(TABLE, &index(CLOSE, id), Some(&receipt)).unwrap();
            enqueue(b, t, 10, id, burn).unwrap();
            ordered.push((0, id, burn));
        }
        ordered.sort_unstable();
        let before = b.state.state_root();
        let start = b.entries.len();
        let key = [b"MOE3/mdc24/confirmed/v1/".as_slice(), &900u128.to_be_bytes()].concat();
        let raw = {
            let mut stage = TransitionBuilder::new(&b.state, b.params, false, false, false, false, b.extras);
            credits::record(&mut stage, now, 12, 11, 0, &ordered).unwrap();
            route(&stage.state).unwrap().aux[&(TABLE, key.clone())].clone()
        };
        // Keep the synthetic pin out of the production approval table.
        mature_selected(views, b, t, now, 12).unwrap();
        b.write_kernel_row(TABLE, key.clone(), Some(raw)).unwrap();
        let confirmed = b.entries.len() - 1 - start;
        award(b, t, now, 1, 80).unwrap();
        let after = b.state.state_root();
        let journal: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&b.entries[start..]).unwrap()).unwrap();
        let check = |s: &PalwChainStateV2, rows: &[PalwDeltaEntryV2]| credits::check_edge(route(s).unwrap(), p, 12, now, rows);
        check(&b.state, &journal).unwrap();
        let r = route(&b.state).unwrap();
        assert_eq!(load(r, t, now).unwrap().1.credit(), (720, 0, 0, 0));
        assert_eq!(load(r, t, now + TICK - 1).unwrap().1.extra(), 0);
        assert_eq!(load(r, t, now + TICK).unwrap().1.extra(), 1);
        assert!(credits::check_edge(r, p, 13, now, &journal).is_err());
        assert!(credits::check_edge(r, p, 12, now + 1, &journal).is_err());
        let mut missing = journal.clone();
        missing.remove(confirmed);
        assert!(check(&b.state, &missing).is_err());
        let mut doubled = journal.clone();
        doubled.push(journal[confirmed].clone());
        assert!(check(&b.state, &doubled).is_err());
        let mut partial = journal.clone();
        partial.remove(0);
        assert!(check(&b.state, &partial).is_err());
        let mut wrong = journal.clone();
        let PalwDeltaEntryV2::KernelRouteRow { new, .. } = &mut wrong[confirmed] else { unreachable!() };
        *new = Some(borsh::to_vec(&(now, 12u64, 10u64, vec![(10u64, ordered[0].1), (10u64, ordered[1].1)])).unwrap());
        assert!(check(&b.state, &wrong).is_err());
        for e in journal.iter().rev() {
            apply_delta_entry(&mut b.state, e, true).unwrap();
        }
        assert_eq!(b.state.state_root(), before);
        for e in &journal {
            apply_delta_entry(&mut b.state, e, false).unwrap();
        }
        check(&b.state, &journal).unwrap();
        assert_eq!(b.state.state_root(), after);
    });
}

#[test]
fn mdc_edge_replays_each_award_source_and_slice_before_accepting_the_same_total() {
    run(|b, trial, _| {
        let p = Profile {
            activation_daa: 10,
            max_step_ms: TICK,
            max_orders: 8,
            max_lots: 50,
            lot_atoms: 1,
            max_tick: 150,
            mdc: Some(trial),
            listing: None,
        };
        award(b, trial, 0, 1, 100).unwrap();
        let start = b.entries.len();
        award(b, trial, TICK, 2, 25).unwrap();
        award(b, trial, TICK, 3, 75).unwrap();
        let r = route(&b.state).unwrap();
        let journal = &b.entries[start..];
        let check = |entries: &[PalwDeltaEntryV2]| credits::check_edge(r, p, 14, TICK, entries);
        check(journal).unwrap();
        let split_at = numbered(SPLIT, 125);
        let split = journal.iter().position(|e| matches!(e,
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, .. } if key == &split_at
        )).unwrap();
        let mut missing = journal.to_vec();
        missing.remove(split);
        assert!(check(&missing).is_err());
        let mut altered = journal.to_vec();
        let PalwDeltaEntryV2::KernelRouteRow { new: Some(raw), .. } = &mut altered[split] else { unreachable!() };
        let mut row: Split = decode_row(raw).unwrap();
        row.2 -= 1;
        row.3.push((0, 1));
        *raw = borsh::to_vec(&row).unwrap();
        assert!(check(&altered).is_err());
        let mut mixed = journal.to_vec();
        let PalwDeltaEntryV2::KernelRouteRow { new: Some(raw), .. } = &mut mixed[split] else { unreachable!() };
        let mut row: Split = decode_row(raw).unwrap();
        let ((_, work, _, _), _) = &mut row.1;
        *work = Hash64::from_u64_word(20_003);
        *raw = borsh::to_vec(&row).unwrap();
        assert!(check(&mixed).is_err());
        check(journal).unwrap();
    });
}

#[test]
fn mdc_edge_checks_time_spans_and_exact_retired_prefix_at_the_open_left_boundary() {
    run(|b, trial, _| {
        let p = Profile {
            activation_daa: 10, max_step_ms: TICK, max_orders: 8, max_lots: 50, lot_atoms: 1, max_tick: 150,
            mdc: Some(trial), listing: None,
        };
        award(b, trial, 0, 1, 100).unwrap();
        award(b, trial, TICK, 2, 75).unwrap();
        let first = b.entries.len();
        award(b, trial, WINDOW, 3, 25).unwrap();
        award(b, trial, WINDOW, 4, 75).unwrap();
        let r = route(&b.state).unwrap();
        let journal = &b.entries[first..];
        let check = |rows: &[PalwDeltaEntryV2]| credits::check_edge(r, p, 14, WINDOW, rows);
        check(journal).unwrap();
        assert_eq!(head(r).unwrap().2, 100);
        let mut forged = journal.to_vec();
        for entry in &mut forged {
            let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, new, .. } = entry else { continue };
            if key == &numbered(TIME, WINDOW) && decode_row::<Span>(new.as_ref().unwrap()).unwrap().1 == 275 {
                *new = Some(borsh::to_vec(&(200u64, 275u64)).unwrap());
            }
        }
        assert!(check(&forged).is_err());
        let mut missing = journal.to_vec();
        missing.retain(|e| !matches!(e, PalwDeltaEntryV2::KernelRouteRow { key, new: None, .. } if key == &numbered(TIME, 0)));
        assert!(check(&missing).is_err());
    });
}
