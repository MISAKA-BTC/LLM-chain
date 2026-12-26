#!/usr/bin/env python3
"""Offline RFC-0016 §11.8 sensitivity analysis on a retained four-peer CLOB image.

A hypothetical eligible, funded seller with sufficient fee allowance faces
the entire unchanged visible book. No transaction, promise of inclusion or
inference about future demand. Internal purchase and sale are alternatives.
"""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path

from auction_four import retained_stage
from auction_round import POOL
from auction_stage import amount, matches_fees
from protected_claim_observation import consensus_params_id, hash64, require, unsigned


def internal(pool, purchase, lp):
    # B=D+J, A=J. Use the actual allocated model legs, not nominal percentages.
    require(0 < unsigned(lp, 128) and 3*lp <= unsigned(purchase, 128), "bad allocated legs")
    virtual, real, seed, inventory, holders, retired, issued = pool
    require(0 < virtual+real and real >= seed and 1 <= inventory
            and inventory+holders+retired == issued, "bad MOE3 pool")
    reserve = unsigned(virtual+real, 128)
    quantity = purchase*inventory // unsigned(reserve+purchase, 128)
    returned = quantity*lp // purchase
    require(0 < returned < quantity, "internal purchase dust")
    unsigned(reserve+purchase+lp, 128)
    return dict(budgetSompi=purchase, boughtAtoms=quantity, lpAtoms=returned,
                finalHolderAtoms=holders+quantity-returned,
                minerAtoms=quantity-returned, finalInventoryAtoms=inventory-quantity+returned,
                finalRealSompi=real+purchase+lp)


def estimate(orders, rules, registered, seller, lots, floor, cap, quote):
    max_tick = unsigned(rules["maxTick"], 32)
    max_orders = unsigned(rules["maxOrders"], 32)
    max_lots = unsigned(rules["maxLots"])
    lot = amount(rules["lotAtoms"])
    require(lot and 0 < unsigned(lots) <= max_lots and 0 < unsigned(floor, 32) <= max_tick
            and 0 < unsigned(cap, 32) <= max_orders and type(registered) is bool, "bad depth inputs")
    unsigned(max_lots*max_tick*100)
    unsigned(max_lots*lot, 128)
    live = [r for r in orders if r["remainingLots"]]
    volume = sum(r["remainingLots"] for r in live)
    require(len(live) <= max_orders and volume <= max_lots, "overfull initial book")
    left, consumed, spent, own, refused = lots, 0, 0, False, None
    fills = []
    bids = sorted((r for r in live if r["buy"]), key=lambda r: (-r["tick"], r["priority"]))
    for bid in bids:
        if not left or bid["tick"] < floor:
            break
        if seller == bid["owner"]:
            own = True
            break
        if len(fills) == cap:
            refused = "match-limit"
            break
        n = min(left, bid["remainingLots"])
        spent += n * bid["tick"] * 100
        left -= n
        consumed += int(n == bid["remainingLots"])
        fills.append(dict(tick=bid["tick"], priority=bid["priority"], lots=n))
    if not refused and left and not own and (len(live)-consumed >= max_orders or volume - (lots-left) + left > max_lots):
        refused = "book-capacity"
    if refused:
        # submit() stages all maker edits, including the first cap fills.
        left, spent, fills = lots, 0, []
    gross = spent - spent//20 - (spent//100 if registered else 0)
    burn = spent//20 + gross//20
    creator = spent//100 + gross//100 if registered else 0
    net = spent-burn-creator
    atoms = (lots-left)*lot

    def gap(value):
        # Signed basis points relative to B/q, truncated toward zero.
        if not atoms:
            return None
        denom = quote["budgetSompi"]*atoms
        delta = value*quote["boughtAtoms"]-denom
        return (1 if delta >= 0 else -1)*(abs(delta)*10_000//denom)

    return dict(outcome=refused or ("self-match-prevented" if own else "resting" if left else "filled"),
                fills=fills, soldLots=lots-left, restingLots=0 if refused or own else left,
                unreservedLots=left if refused or own else 0, buyerSompi=spent, sellerSompi=net,
                burnSompi=burn, creatorSompi=creator, buyerGapBps=gap(spent), sellerGapBps=gap(net))


def analyze(image, *, genesis, params, model, seller, lots, floor, cap, registered, purchase, lp):
    hash64(seller)
    require(image["stage"] == "continuous", "need a continuous snapshot")
    require(len(image["observations"]) == 4, "need all peers")
    ids = list(image["observations"][0]["order"]["auction"]["orders"])
    for key in ids:
        hash64(key)
    row = retained_stage(image, hash64(genesis), consensus_params_id(params), hash64(model), ids)
    view = row["market"]["auction"]
    snap = row["order"]["auction"]
    require(type(registered) is bool and type(snap.get("burnOnly", False)) is bool, "invalid market contract")
    legacy_fee = registered and not snap.get("burnOnly", False)
    orders = [o for o in snap["orders"].values() if o["status"] != "closed"]
    rules = snap["rules"]
    require(len(ids) <= unsigned(rules["maxOrders"], 32), "too many named orders")
    require(0 < unsigned(lots) <= unsigned(rules["maxLots"]), "invalid requested lots")
    levels = Counter()
    for o in orders:
        require(matches_fees(o, legacy_fee) and o["tick"] <= rules["maxTick"] and o["lots"] <= rules["maxLots"],
                "creator or rule mismatch")
        if o["remainingLots"]:
            require(unsigned(o["expiresMs"]) >= view["elapsedMs"] and
                    unsigned(o["deadlineDaa"]) >= unsigned(row["order"]["daa"]), "expired maker")
            levels[o["buy"], o["tick"]] += o["remainingLots"]
    require(levels == {(v["buy"], v["tick"]): v["lots"] for v in view["levels"]},
            "name every live maker on both sides")
    require(set(row["position"]) == {o["owner"] for o in snap["orders"].values()}, "unexpected owners")
    pools = {tuple(amount(position[k]) for k in POOL) for position in row["position"].values()}
    require(len(pools) == 1, "inconsistent pools")
    pool = pools.pop()
    require(sum(r["remainingLots"] for r in orders if not r["buy"])*amount(rules["lotAtoms"])
            + lots*amount(rules["lotAtoms"]) <= pool[4], "insufficient total holder supply")
    quote = internal(pool, purchase, lp)
    return dict(scope="hypothetical sale at unchanged visible depth, no execution or settlement",
                genesis=genesis, params=params, model=model, parent=row["order"]["selected"],
                root=row["order"]["root"], committedBy=row["order"]["committedBy"],
                seller=seller, lots=lots, limitTick=floor, maxMatches=cap, registered=registered,
                lotAtoms=rules["lotAtoms"], pool=dict(zip(POOL, pool)), lpSompi=lp, internal=quote,
                sale=estimate(orders, rules, legacy_fee, seller, lots, floor, cap, quote))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("capture", type=Path)
    for name in ("genesis", "params", "model", "seller"):
        p.add_argument("--"+name, required=True)
    for name in ("lots", "floor", "cap", "purchase", "lp"):
        p.add_argument("--"+name, required=True, type=int)
    p.add_argument("--registered", action=argparse.BooleanOptionalAction, required=True)
    args = vars(p.parse_args())
    raw = args.pop("capture").read_bytes()
    report = analyze(json.loads(raw), **args)
    report["captureSha256"] = hashlib.sha256(raw).hexdigest()
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
