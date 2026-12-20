"""Synthetic RFC-0016 §11.7 observation comparison. Offline and deterministic.

Compare the same decision with a periodic aggregate and the aggregate freshly
reconstructed from already public orders. No predictions of the cutoff, order
reordering, latency advantages, external contracts or future orders.
"""
import json

from auction_round import allocate, price_grid

# One-atom lots, registered creator, reserve price exactly tick 100.
POOL = (9_400_000, 0, 0, 1000, 2000, 0, 3000)
LOW, HIGH, UNIT = 95, 105, 94
DECIDE = 741_000
ARMS = ((1, 0), (30_000, 0), (30_000, 3), (10_000, 3))


def arrivals(number):
    seed = 1220 + number
    def take(n):
        nonlocal seed
        seed = (6364136223846793005*seed + 1442695040888963407) % (1 << 64)
        return (seed >> 24) % n
    for i in range(1+number%9):
        # Late and thin books. Distinct owners; no cancels after lock.
        when = 600_000 + take(141_000) if i % 3 else 720_001 + take(20_999)
        yield when, str(i), dict(owner=str(i), buy=bool(i%2), tick=LOW+take(HIGH-LOW+1), lots=1+take(10))


def indication(orders):
    return price_grid(orders, POOL, 1, HIGH, UNIT, LOW, allow_empty=True)[0] or None


def replay(number, interval, minimum):
    history = list(arrivals(number))
    live = {i:o for at,i,o in history if at <= DECIDE}
    seen = {i:o for at,i,o in history if at <= DECIDE//interval*interval}
    quote = indication(seen) if len(seen) >= minimum else None
    # A buyer who only follows a positive visible indication. Apply precisely
    # the same rule to each alternative. Reprice with the new order included.
    if quote is None or quote > 103:
        return quote, 0, 0, 0
    live["new"] = dict(owner="new", buy=True, tick=quote, lots=4)
    if indication(live) is None:
        return quote, 1, 0, 0
    price, crossed, pool = price_grid(live, POOL, 1, HIGH, UNIT, LOW)
    filled = allocate(live, True, price, crossed+max(pool, 0)).get("new", 0)
    return quote, 1, filled, filled*price*100


def compare():
    rows = {}
    for interval, minimum in ARMS:
        runs = [replay(i, interval, minimum) for i in range(120)]
        if interval == 1:
            public = runs
        buys = sum(r[1] for r in runs)
        lots = sum(r[2] for r in runs)
        paid = sum(r[3] for r in runs)
        rows[f"{interval}ms-min{minimum}"] = dict(
            different_indication=sum(r[0]!=p[0] for r,p in zip(runs,public)),
            submitted=buys, filled_lots=lots, paid_sompi=paid,
            public_minus_display_sompi={str(mark):sum((p[2]-r[2])*mark-p[3]+r[3]
                                                   for r,p in zip(runs,public)) for mark in (9800,10400)})
    return dict(scope="isolated counterfactual mark-to-market totals, excluding transport and inventory costs",
                histories=120, seed=1220, decision_ms=DECIDE, rows=rows)


if __name__ == "__main__":
    print(json.dumps(compare(), sort_keys=True, indent=2))
