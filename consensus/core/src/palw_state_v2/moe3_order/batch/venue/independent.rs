//! Rebuild disjoint price/FIFO indexes from immutable, already bounded rows.
//! Workers never see the transition builder, balances or payout queues.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

// The v6 trial admits 64 orders across all markets. Keep small batches
// serial while allowing its half-full and full cases to exercise both lanes.
const PARALLEL_ROWS: usize = 32;
static BUSY: AtomicBool = AtomicBool::new(false);
struct Permit;
impl Drop for Permit {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

pub(super) fn rebuild<T: Sync, U: Send>(
    p: Profile,
    inputs: &BTreeMap<Hash64, T>,
    count: usize,
    build: impl Fn(Hash64, &T) -> Option<U> + Sync,
) -> ResultV<BTreeMap<Hash64, U>> {
    let parallel = !cfg!(target_arch = "wasm32")
        && inputs.len() >= 2
        && count >= PARALLEL_ROWS
        && p.index_stack_fits()
        && std::thread::available_parallelism().is_ok_and(|n| n.get() >= 2)
        && BUSY.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok();
    let _permit = parallel.then(|| Permit);
    partition(inputs, parallel, build).ok_or_else(bad)
}

fn partition<T: Sync, U: Send>(
    inputs: &BTreeMap<Hash64, T>,
    parallel: bool,
    build: impl Fn(Hash64, &T) -> Option<U> + Sync,
) -> Option<BTreeMap<Hash64, U>> {
    let run = |skip, step| {
        inputs.iter().skip(skip).step_by(step).map(|(&key, input)| Some((key, build(key, input)?))).collect::<Option<BTreeMap<_, _>>>()
    };
    if !parallel {
        return run(0, 1);
    }
    std::thread::scope(|scope| {
        // One spare worker across all simultaneous block/IBD requests.
        // A host that refuses thread creation takes the same serial path.
        let Ok(other) =
            std::thread::Builder::new().name("market-index".into()).stack_size(resources::INDEX_STACK_BYTES).spawn_scoped(scope, || run(1, 2))
        else {
            return run(0, 1);
        };
        let first = run(0, 2);
        let second = other.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
        let mut result = first?;
        result.extend(second?);
        Some(result)
    })
}

// Called once after priority cancellations, before the first continuous
// limit. Failed speculation is discarded. Validation and matching still
// run in transaction order and may evict any staged book.
pub(super) fn warm(b: &TransitionBuilder<'_>, ctx: &PalwBlockContextV2, p: Profile, orders: &[AcceptedOrder]) -> ResultV<Books> {
    let r = db(&b.state)?;
    let mut targets = BTreeMap::new();
    for order in ordered(orders, control::enabled(r))
        .filter_map(|item| match item.0 {
            AuthenticatedAction::Trade { order, .. } if order.tag() == TAG => internal_order(control::enabled(r),order),
            _ => None,
        })
        .take(p.max_orders as usize)
    {
        if matches!(order.side, Side::Limit { period: CONTINUOUS, .. })
            && !targets.contains_key(&order.model)
            && let Some((_, last)) = read::<State>(r, RUN, order.model)?
            && let Some(who) =
                b.state.moe3_trade_terms(order.model, ctx.daa_score, b.extras.current_protocol_cut, b.extras.moe3_burn_only)
        {
            targets.insert(order.model, (last, who.book_rate()));
        }
    }
    if targets.len() < 2 {
        return Ok(Books::new());
    }
    load_markets(r, p, &targets)
}

pub(super) fn load_markets(r: &Route, p: Profile, targets: &BTreeMap<Hash64, (u64, Creator)>) -> ResultV<Books> {
    let mut groups = BTreeMap::new();
    let mut count = 0;
    for (&model, &(last, who)) in targets {
        let mut orders = Vec::new();
        for entry in expiry::market_orders(r, p, model)? {
            let (id, row) = entry?;
            if creator(r, row)? != who || count >= p.max_orders as usize {
                return Err(bad());
            }
            orders.push((id, continuous::resting(r, id, row)?));
            count += 1;
        }
        groups.insert(model, (orders, last, who));
    }
    rebuild(p, &groups, count, |_, (orders, last, who)| Clob::restore(p.rules(), *who, *last, orders.iter().copied()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fifo_and_rejection_match_serial_across_uneven_shards() {
        let h = Hash64::from_u64_word;
        let rules = Rules { max_orders: 64, max_lots: 100, max_tick: 100, lot_atoms: 1 };
        let mut rows = BTreeMap::new();
        for model in 1..=5 {
            let orders = (1..=model * 4)
                .rev()
                .map(|n| {
                    let order = Limit { owner: h(n), side: Direction::Sell, lots: 1, tick: 50, expires_ms: 900, max_fee: 1000 };
                    (h(n + 100), Resting { order, deadline: 300, priority: n, left: 1, gross: 0 })
                })
                .collect::<Vec<_>>();
            rows.insert(h(model), orders);
        }
        let build = |_, orders: &Vec<_>| Clob::restore(rules, Creator::Genesis, 20, orders.iter().copied()).ok();
        let count = rows.values().map(Vec::len).sum::<usize>();
        assert!((PARALLEL_ROWS..=rules.max_orders as usize).contains(&count));
        let serial = partition(&rows, false, build).unwrap();
        let p = Profile {
            activation_daa: 10, max_step_ms: 500, lot_atoms: 1, max_tick: 100, max_orders: 64, max_lots: 100,
            listing: Some(Policy { low: 15, reference: 20, high: 25, max_matches: 4 }), mdc: None,
        };
        assert!(p.index_stack_fits());
        assert_eq!(serial, rebuild(p, &rows, count, build).unwrap());
        let small = Profile { max_orders: 63, ..p };
        assert!(!small.index_stack_fits());
        assert_eq!(serial, rebuild(small, &rows, count, build).unwrap());
        assert_eq!(serial, partition(&rows, true, build).unwrap());
        rows.get_mut(&h(2)).unwrap()[0].1.priority = 1;
        assert!(partition(&rows, false, build).is_none());
        assert!(partition(&rows, true, build).is_none());
    }
}
