//! Derived indexes in the SAME block delta as OPEN. No separate persisted
//! cache or flush. The cash index spans models, POSITION is model-local.
//! Spending authority remains the accepted UTXO or debited wallet balance.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1 as Route;

const PREFIX: &[u8] = b"MOE3/batch/v1/i/";
pub(super) const ACCOUNT: &[u8] = b"MOE3/batch/v1/i/a";
const TOTAL: &[u8] = b"MOE3/batch/v1/i/n";
type Row = (u64, u64, u128);
pub(super) type Changes = BTreeMap<Vec<u8>, Row>;
fn market(model: Hash64) -> Vec<u8> {
    [PREFIX, b"m", model.as_byte_slice()].concat()
}
fn price(model: Hash64, tick: u32) -> Vec<u8> {
    [PREFIX, b"p", model.as_byte_slice(), &tick.to_be_bytes()].concat()
}
fn account(model: Hash64, owner: Hash64) -> Vec<u8> {
    [ACCOUNT, model.as_byte_slice(), owner.as_byte_slice()].concat()
}
fn cash(owner: Hash64) -> Vec<u8> {
    [PREFIX, b"c", owner.as_byte_slice()].concat()
}

pub(super) fn recognizes(key: &[u8]) -> bool {
    key.strip_prefix(PREFIX).is_some_and(|v| {
        matches!((v.first().copied(), v.len()), (Some(b'n'), 1) | (Some(b'm' | b'c'), 65) | (Some(b'p'), 69) | (Some(b'a'), 129))
    })
}
pub(super) fn count(state: &PalwChainStateV2) -> usize {
    state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, TOTAL.to_vec()))).map_or(0, |raw| {
        borsh::from_slice::<Row>(raw).ok().and_then(|r| usize::try_from(r.0).ok()).unwrap_or(PALW_V2_MAX_PENDING_PAYOUTS + 1)
    })
}

pub(super) fn balances(state: &PalwChainStateV2, model: Hash64, owner: Hash64) -> Result<(u128, u128), PalwStateV2Error> {
    let funds: Row = state.position_value(&cash(owner))?;
    let tokens: Row = state.position_value(&account(model, owner))?;
    Ok((funds.2, tokens.2))
}

fn rows(route: &Route) -> impl Iterator<Item = (&Vec<u8>, &Vec<u8>)> {
    route
        .aux
        .range((TABLE, PREFIX.to_vec())..)
        .take_while(|((t, k), _)| *t == TABLE && k.starts_with(PREFIX))
        .map(|((_, k), v)| (k, v))
}

// Every order touches four distinct index namespaces and only a bid
// touches cash. Keep the edits local until the last checked operation;
// allocating a second tree per fill or expired order is unnecessary.
type Edit = (Vec<u8>, Row);
struct Patch {
    common: [Edit; 4],
    funds: Option<Edit>,
}
impl Patch {
    fn merge(self, rows: &mut Changes) {
        rows.extend(self.common.into_iter().chain(self.funds));
    }
}

fn modify(
    mut read: impl FnMut(&(u8, Vec<u8>)) -> Result<Row, PalwStateV2Error>,
    profile: Profile,
    row: Pending,
    add: bool,
) -> Result<Option<Patch>, PalwStateV2Error> {
    let ((model, owner, _, buy), (tick, lots, _, _), (_, registered)) = row;
    let assets = limit(row).reservation(profile.rules()).map_err(|_| DeltaMismatch("invalid indexed reservation"))?;
    let (b, s) = if buy { (lots, 0) } else { (0, lots) };
    let mut change = |k: Vec<u8>, d: Row| -> Result<Edit, PalwStateV2Error> {
        let key = (TABLE, k);
        let (a, b, c) = read(&key)?;
        let err = || DeltaMismatch("auction index overflow or missing reservation");
        let v = if add {
            (a.checked_add(d.0).ok_or_else(err)?, b.checked_add(d.1).ok_or_else(err)?, c.checked_add(d.2).ok_or_else(err)?)
        } else {
            (a.checked_sub(d.0).ok_or_else(err)?, b.checked_sub(d.1).ok_or_else(err)?, c.checked_sub(d.2).ok_or_else(err)?)
        };
        Ok((key.1, v))
    };
    let total = change(TOTAL.to_vec(), (1, 0, 0))?;
    // Split totals by creator contract to forbid a mid-round policy change.
    let volume = change(market(model), if registered { (lots, 0, 0) } else { (0, lots, 0) })?;
    let holdings = change(account(model, owner), (b, s, assets.atoms))?;
    let (n, m, a) = (total.1, volume.1, holdings.1);
    if n.0 > u64::from(profile.max_orders)
        || m.0.max(m.1) > profile.max_lots
        || m.0.min(m.1) > 0
        || (a.0.min(a.1) > 0 && (profile.listing.is_none() || row.0.2 != super::venue::CONTINUOUS))
    {
        return Ok(None);
    }
    let level = change(price(model, tick), (b, s, 0))?;
    let funds = if buy { Some(change(cash(owner), (0, 0, u128::from(assets.sompi)))?) } else { None };
    Ok(Some(Patch { common: [total, volume, holdings, level], funds }))
}

pub(super) fn plan(state: &PalwChainStateV2, p: Profile, row: Pending, add: bool) -> Result<Option<Changes>, PalwStateV2Error> {
    let mut changes = Changes::new();
    Ok(stage(state, p, &mut changes, row, add)?.then_some(changes))
}

/// Apply the same checks as a single reservation to a private overlay. A
/// zero row shadows the ledger until commit, including cross-market cash.
fn stage(state: &PalwChainStateV2, p: Profile, changes: &mut Changes, row: Pending, add: bool) -> Result<bool, PalwStateV2Error> {
    let Some(patch) = modify(
        |key| match changes.get(&key.1) {
            Some(row) => Ok(*row),
            None => state.position_row(key),
        },
        p,
        row,
        add,
    )?
    else {
        return Ok(false);
    };
    patch.merge(changes);
    Ok(true)
}

/// Compute both legs in a private overlay. Preserve every old index on refusal.
pub(super) fn replace(state: &PalwChainStateV2, p: Profile, old: Pending, new: Pending) -> Result<Option<Changes>, PalwStateV2Error> {
    let mut changes = plan(state, p, old, false)?.ok_or(DeltaMismatch("missing replacement reservation"))?;
    Ok(stage(state, p, &mut changes, new, true)?.then_some(changes))
}

/// RFC-0016 §11.6/§11.8. Follow the exact retirement or maker order,
/// removing each original hold before reserving its remainder. Only after
/// that can a taker occupy a retired slot. Neither proceeds nor fee legs
/// are netted against these holds. Journal each touched index once.
pub(super) fn plan_execution(
    state: &PalwChainStateV2,
    p: Profile,
    retiring: impl IntoIterator<Item = (Pending, u64)>,
    taker: Option<Pending>,
) -> Result<Changes, PalwStateV2Error> {
    let mut changes = Changes::new();
    for (mut old, left) in retiring {
        if left >= old.1.1 || !stage(state, p, &mut changes, old, false)? {
            return Err(DeltaMismatch("invalid retiring order reservation"));
        }
        if left != 0 {
            old.1.1 = left;
            if !stage(state, p, &mut changes, old, true)? {
                return Err(DeltaMismatch("invalid continuous maker residual"));
            }
        }
    }
    if let Some(row) = taker
        && !stage(state, p, &mut changes, row, true)?
    {
        return Err(DeltaMismatch("invalid continuous taker residual"));
    }
    Ok(changes)
}

pub(super) fn apply(b: &mut TransitionBuilder<'_>, changes: Changes) -> Result<(), PalwStateV2Error> {
    for (k, v) in changes {
        b.write_kernel_row_encoded_v1(TABLE, &k, (v != (0, 0, 0)).then_some(&v))?;
    }
    Ok(())
}
pub(super) fn rebuild(out: &mut Changes, profile: Profile, row: Pending) -> Result<(), PalwStateV2Error> {
    let patch = modify(|key| Ok(out.get(&key.1).copied().unwrap_or_default()), profile, row, true)?
        .ok_or(DeltaMismatch("conflicting restored reservations"))?;
    patch.merge(out);
    Ok(())
}
pub(super) fn matches(route: &Route, expected: &Changes) -> bool {
    rows(route).map(|(k, v)| (k, borsh::from_slice::<Row>(v).ok())).eq(expected.iter().map(|(k, v)| (k, Some(*v))))
}
pub(super) fn drain(b: &mut TransitionBuilder<'_>, p: Profile) -> Result<(), PalwStateV2Error> {
    let route = b.state.kernel_route.as_ref().ok_or(DeltaMismatch("missing auction journal"))?;
    let max = 4 * p.max_orders as usize + 1;
    let keys: Vec<_> = rows(route).take(max + 1).map(|(k, _)| k.clone()).collect();
    if keys.len() > max {
        return Err(DeltaMismatch("auction index limit"));
    }
    for k in keys {
        b.write_kernel_row(TABLE, k, None)?;
    }
    Ok(())
}

#[test]
fn reservation_patch_checks_in_order_and_never_commits_a_prefix() {
    let p = Profile {
        activation_daa: 10,
        max_step_ms: 10,
        lot_atoms: 3,
        max_tick: 300,
        max_orders: 3,
        max_lots: 30,
        listing: None,
        mdc: None,
    };
    let h = Hash64::from_u64_word;
    let bid: Pending = ((h(1), h(2), 0, true), (5, 2, 1000, PERIOD_MS), (22, true));
    let keys = [TOTAL.to_vec(), market(h(1)), account(h(1), h(2)), price(h(1), 5), cash(h(2))];
    let mut before = Changes::new();
    rebuild(&mut before, p, bid).unwrap();
    assert_eq!(before.len(), keys.len());
    for (i, key) in keys.iter().enumerate() {
        let mut prior = before.clone();
        prior.insert(key.clone(), if i == 4 { (0, 0, u128::MAX) } else { (u64::MAX, 0, 0) });
        let mut rows = prior.clone();
        assert!(rebuild(&mut rows, p, bid).is_err());
        assert_eq!(rows, prior);
        let mut seen = vec![];
        let result = modify(
            |(table, key)| {
                assert_eq!(*table, TABLE);
                seen.push(key.clone());
                Ok(prior[key])
            },
            p,
            bid,
            true,
        );
        assert!(result.is_err());
        assert_eq!(seen, keys[..=i]);
    }
    // A policy rejection precedes reading depth and cash.
    let full = Profile { max_orders: 1, ..p };
    let mut seen = vec![];
    let result = modify(
        |(_, key)| {
            seen.push(key.clone());
            Ok(before[key])
        },
        full,
        bid,
        true,
    );
    assert!(result.unwrap().is_none());
    assert_eq!(seen, keys[..3]);
    let mut ask = bid;
    ask.0.3 = false;
    let mut sells = Changes::new();
    rebuild(&mut sells, p, ask).unwrap();
    assert_eq!(sells.len(), 4);
    assert!(!sells.contains_key(&cash(h(2))));
    assert_eq!(sells[&account(h(1), h(2))], (0, 2, 6));
}

#[test]
fn cross_market_and_cancel_do_not_net_unsettled_income() {
    let p = Profile {
        activation_daa: 10,
        max_step_ms: 10,
        lot_atoms: 3,
        max_tick: 300,
        max_orders: 3,
        max_lots: 30,
        listing: None,
        mdc: None,
    };
    let h = Hash64::from_u64_word;
    let row = |n, buy| ((h(n), h(9), 0, buy), (5, 2, 1000, PERIOD_MS), (22, true));
    let mut index = Changes::new();
    rebuild(&mut index, p, row(1, true)).unwrap();
    rebuild(&mut index, p, row(2, true)).unwrap();
    assert_eq!(index[&cash(h(9))].2, 2000);
    let before = index.clone();
    assert!(rebuild(&mut index, p, row(1, false)).is_err());
    assert_eq!(index, before);
    rebuild(&mut index, p, row(3, false)).unwrap();
    assert_eq!(index[&account(h(3), h(9))].2, 6);
    assert!(rebuild(&mut index, p, row(4, true)).is_err());
    let mut cancel = Changes::new();
    modify(|key| Ok(index[&key.1]), p, row(1, true), false).unwrap().unwrap().merge(&mut cancel);
    assert_eq!(cancel[&cash(h(9))].2, 1000);
    assert_eq!(cancel[&price(h(1), 5)], (0, 0, 0));
}

// The prefix includes the complete model ID. Read only occupied ticks
// in this market, even when other markets have thousands of past fills.
pub(super) fn visit_prices(
    state: &PalwChainStateV2,
    model: Hash64,
    rules: Rules,
    mut visit: impl FnMut(u32, u64, u64) -> Result<(), PalwStateV2Error>,
) -> Result<(), PalwStateV2Error> {
    let invalid = || DeltaMismatch("invalid market depth index");
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    let prefix = [PREFIX, b"p", model.as_byte_slice()].concat();
    let mut count = 0;
    let mut total = 0u64;
    for ((table, k), raw) in route.aux.range((TABLE, prefix.clone())..) {
        if *table != TABLE || !k.starts_with(&prefix) {
            break;
        }
        let tick = u32::from_be_bytes(k[prefix.len()..].try_into().map_err(|_| invalid())?);
        let (b, s, reserved): Row = borsh::from_slice(raw).map_err(|_| invalid())?;
        if count >= rules.max_orders as usize || !(1..=rules.max_tick).contains(&tick) || (b | s) == 0 || reserved != 0 {
            return Err(invalid());
        }
        total = total.checked_add(b).and_then(|n| n.checked_add(s)).filter(|&n| n <= rules.max_lots).ok_or_else(invalid)?;
        visit(tick, b, s)?;
        count += 1;
    }
    let (registered, genesis, reserved): Row = state.position_value(&market(model))?;
    if registered.min(genesis) != 0 || registered.max(genesis) != total || reserved != 0 {
        return Err(invalid());
    }
    Ok(())
}

// The aggregate view never supplies makers to execution. Matching and
// checkpoint restore still reconstruct FIFO from authenticated order rows.
pub(super) fn continuous_depth(
    state: &PalwChainStateV2,
    model: Hash64,
    rules: Rules,
) -> Result<BTreeMap<(bool, u32), u64>, PalwStateV2Error> {
    let mut depth = BTreeMap::new();
    let mut ask_seen = false;
    visit_prices(state, model, rules, |tick, buys, sells| {
        // Price keys are big endian. No bid can follow or equal an ask.
        if sells > 0 {
            ask_seen = true;
            depth.insert((false, tick), sells);
        }
        if buys > 0 {
            if ask_seen {
                return Err(DeltaMismatch("crossed continuous depth"));
            }
            depth.insert((true, tick), buys);
        }
        Ok(())
    })?;
    Ok(depth)
}

// Compare both directions. A row absent from the order book is also an error.
pub(super) fn verify_levels(state: &PalwChainStateV2, book: &Book) -> Result<(), PalwStateV2Error> {
    let mismatch = || DeltaMismatch("auction price depth does not match orders");
    let mut expected = book.totals().iter();
    visit_prices(state, book.model, book.rules, |tick, b, s| {
        if expected.next().map(|(&k, &v)| (k, v)) != Some((tick, (b, s))) {
            return Err(mismatch());
        }
        Ok(())
    })?;
    if expected.next().is_some() {
        return Err(mismatch());
    }
    Ok(())
}

#[test]
fn continuous_holds_match_serial_writes_and_replay() {
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
    use misaka_palw_kernel::rows::LedgerScalarsV1;

    let h = Hash64::from_u64_word;
    let p = Profile {
        activation_daa: 10,
        max_step_ms: 10,
        lot_atoms: 3,
        max_tick: 100,
        max_orders: 4,
        max_lots: 30,
        listing: Some(venue::Policy { low: 1, reference: 50, high: 100, max_matches: 4 }),
        mdc: None,
    };
    assert!(p.valid());
    let row = |model, owner, buy, tick, lots| -> Pending {
        ((h(model), h(owner), venue::CONTINUOUS, buy), (tick, lots, 10000, u64::MAX), (70, false))
    };
    let first = row(10, 20, true, 70, 2);
    let second = row(10, 20, true, 70, 3);
    let last = row(10, 21, true, 60, 4);
    let mut other = row(11, 20, true, 50, 1);
    other.0.2 = venue::ROUND_BASE + 39;
    let mut before = Changes::new();
    for order in [first, second, last, other] {
        rebuild(&mut before, p, order).unwrap();
    }
    let mut initial = PalwChainStateV2::genesis();
    let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, LedgerScalarsV1 { daa: 7, burned: 0 });
    for (key, amount) in &before {
        route.aux.insert((TABLE, key.clone()), borsh::to_vec(amount).unwrap());
    }
    initial.kernel_route = Some(route);
    let start = initial.state_root();
    let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
    let extras = PalwTransitionExtrasV1 { batch_auction: Some(p), ..Default::default() };
    let ask = row(10, 22, false, 60, 1);
    // A full global book cannot admit a new slot. A missing later hold
    // must not turn an earlier staged release into spendable funds.
    assert!(plan_execution(&initial, p, [], Some(ask)).is_err());
    assert!(plan_execution(&initial, p, [(first, 0), (last, 0), (last, 0)], None).is_err());
    assert_eq!(initial.state_root(), start);

    // Fully released zero indexes must hide the original ledger during
    // the following addition. Repeating the removal must fail atomically.
    let mut overlay = plan(&initial, p, last, false).unwrap().unwrap();
    assert_eq!(overlay[&cash(h(21))], (0, 0, 0));
    let released = overlay.clone();
    assert!(stage(&initial, p, &mut overlay, last, false).is_err());
    assert_eq!(overlay, released);
    assert!(stage(&initial, p, &mut overlay, last, true).unwrap());
    assert!(overlay.iter().all(|(key, value)| before.get(key) == Some(value)));

    // A simultaneous expiry and final auction close must subtract both
    // bids from the same cash index without touching the survivor.
    let mut boundary = TransitionBuilder::new(&initial, &params, false, false, false, false, &extras);
    let patch = plan_execution(&initial, p, [(first, 0), (second, 0), (other, 0)], None).unwrap();
    apply(&mut boundary, patch).unwrap();
    let mut retained = Changes::new();
    rebuild(&mut retained, p, last).unwrap();
    assert!(matches(boundary.state.kernel_route.as_ref().unwrap(), &retained));

    for (left, residual) in [(2, None), (0, Some(ask))] {
        let makers = [(first, 0), (second, 0), (last, left)];
        let mut serial = TransitionBuilder::new(&initial, &params, false, false, false, false, &extras);
        let mut edit = |order, add| {
            let patch = plan(&serial.state, p, order, add).unwrap().unwrap();
            apply(&mut serial, patch).unwrap();
        };
        for (mut order, remaining) in makers {
            edit(order, false);
            if remaining != 0 {
                order.1.1 = remaining;
                edit(order, true);
            }
        }
        if let Some(order) = residual {
            edit(order, true);
        }
        let mut batch = TransitionBuilder::new(&initial, &params, false, false, false, false, &extras);
        let patch = plan_execution(&initial, p, makers, residual).unwrap();
        let keys = patch.len();
        apply(&mut batch, patch).unwrap();
        assert!(batch.entries.len() <= keys);
        assert!(batch.entries.len() < serial.entries.len());
        assert_eq!(batch.state.state_root(), serial.state.state_root());
        assert_eq!(balances(&batch.state, h(10), h(20)).unwrap(), (5000, 0));
        assert_eq!(balances(&batch.state, h(10), h(21)).unwrap(), (6000 * u128::from(left), 0));
        assert_eq!(balances(&batch.state, h(10), h(22)).unwrap(), (0, if residual.is_some() { 3 } else { 0 }));
        let delta: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&batch.entries).unwrap()).unwrap();
        for entry in delta.iter().rev() {
            apply_delta_entry(&mut batch.state, entry, true).unwrap();
        }
        assert_eq!(batch.state.state_root(), start);
        for entry in &delta {
            apply_delta_entry(&mut batch.state, entry, false).unwrap();
        }
        assert_eq!(batch.state.state_root(), serial.state.state_root());
    }
}
