"""Read-only v6 check of named orders, aggregate market state and selected balances."""
import heapq
import json
import subprocess

from protected_claim_observation import block_read, chain_read, hash64, require, unsigned
from testnet12_tx_observations import read_generation

BASE, CONTINUOUS = 0x4C4D060100000000, 0x4C4D060200000000
SPAN = 900_000


def amount(value):
    require(isinstance(value, str) and value.isascii() and value.isdigit() and
            len(value) <= 39 and str(int(value)) == value, "bad integer string")
    return unsigned(int(value), 128)


def stage_clock(view):
    hash64(view["listingBlock"])
    elapsed = unsigned(view["elapsedMs"])
    opened = unsigned(view["openedMs"])
    index = min(40, elapsed // SPAN)
    require(unsigned(view["settledRounds"]) == index and unsigned(view["switchMs"]) == opened + 40*SPAN
            and view["settlement"] == "provisional", "wrong listing clock")
    if index == 40:
        phase = "continuous"
        code = CONTINUOUS
        levels = {}
        for row in view["levels"]:
            buy, tick = row["buy"], unsigned(row["tick"], 32)
            require(type(buy) is bool and tick and unsigned(row["lots"]) and (buy, tick) not in levels, "bad price level")
            levels[buy, tick] = row["lots"]
        bid = max((k for b, k in levels if b), default=None)
        ask = min((k for b, k in levels if not b), default=None)
        require((bid, ask) == (view["bestBid"], view["bestAsk"]) and
                (not bid or not ask or bid < ask), "crossed or inconsistent top")
    else:
        code = BASE + index
        require(unsigned(view["round"]) == index and unsigned(view["roundNumber"]) == index+1
                and unsigned(view["closeMs"]) == opened + (index+1)*SPAN, "wrong round")
        cutoff = view["cutoffElapsedMs"]
        phase = "open" if elapsed % SPAN < 600_000 else "cancel-locked"
        if cutoff is not None:
            offset = unsigned(cutoff) - index*SPAN
            # Isolated v6 has no approved provider. The first missed draw
            # closes intake. A later slot needs a different adopted contract.
            require(cutoff <= elapsed and offset == 750_000, "invalid v6 cutoff")
            phase = "intake-closed"
        else:
            require(elapsed % SPAN < 750_000, "missing v6 cutoff")
        low, high = (unsigned(x, 32) for x in view["priceBand"])
        tick, quantity = view["indication"]["tick"], unsigned(view["indication"]["lots"])
        require(0 < low <= unsigned(view["referenceTick"]) <= high and
                (low <= unsigned(tick) <= high if quantity else tick is None), "invalid indication")
        require(not {"orders", "levels", "fills"} & view.keys(), "individual orders in aggregate")
    require(view["phase"] == phase and amount(view["signedPeriod"]) == code
            and view["clockAllowsOrders"] is (phase != "intake-closed")
            and view["clockAllowsCancel"] is (phase in ("open", "continuous")), "incorrect phase")
    return index



def matches_fees(row, registered):
    """Replay both fee legs in the seller's execution order, including rounding."""
    seller_gross = 0
    for fill in row["fills"]:
        cost = fill["costSompi"]
        first_burn, first_creator = cost // 20, cost // 100 if registered else 0
        amount_due = cost - first_burn - first_creator
        # A query for the buyer alone may omit earlier fills of this seller.
        # Check possible rounding there. With the seller present we know the
        # exact prior cumulative amount and require the exact fee delta.
        def delta(divisor):
            if row["buy"]:
                return {amount_due // divisor, (amount_due + divisor - 1) // divisor}
            return {(seller_gross + amount_due) // divisor - seller_gross // divisor}
        if (fill["burnSompi"] - first_burn not in delta(20) or
                fill["creatorSompi"] - first_creator not in (delta(100) if registered else {0})):
            return False
        seller_gross += amount_due
    gross = row["grossSompi"]
    return ((row["buy"] or gross == seller_gross) and
            row["burnSompi"] == gross // 20 and row["creatorSompi"] == (gross // 100 if registered else 0))


def check_priority(orders):
    """Only draw inferences supported by named orders and their complete fill lists.

    A live order, or a maker hit by a later known taker, still had
    quantity after the current taker. Cancellation times are not visible.
    """
    active = {True: [], False: []}
    for rank, key, row in sorted((r["priority"], k, r) for k, r in orders.items() if "priority" in r):
        buy = row["buy"]
        opposite = active[not buy]
        # If the last known hit is this taker, it might consume the maker
        # completely. Its execution order is checked in the fill loop below.
        while opposite and opposite[0][2] <= rank:
            heapq.heappop(opposite)
        resting = False
        last_taker = 0
        last_price = None
        last_rank = 0
        previous = None
        block = None
        for fill in row["fills"]:
            if fill["maker"] == key:
                resting = True
                if other := orders.get(fill["taker"]):
                    require(other["priority"] > last_taker, "maker fills out of time order")
                    last_taker = other["priority"]
                continue
            require(not resting, "resting maker became taker again")
            block = block or fill["block"]
            require(block == fill["block"], "taker spans multiple blocks")
            price = fill["tick"] if buy else -fill["tick"]
            require(last_price is None or price >= last_price, "worse price executed first")
            if previous:
                require(previous["status"] == "filled" and previous["fills"][-1]["taker"] == key,
                        "advanced past unfilled maker")
            if price != last_price:
                last_rank = 0
            previous = orders.get(fill["maker"])
            if previous:
                require(previous["priority"] > last_rank, "same-price FIFO violation")
                last_rank = previous["priority"]
            if opposite:
                top, first, _ = opposite[0]
                require(price < top or (price == top and (not previous or last_rank <= first)),
                        "skipped better resting order")
            last_price = price
        if row["remainingLots"] or last_taker:
            if opposite:
                limit = row["tick"] if buy else -row["tick"]
                require(limit < opposite[0][0], "rested across a known maker")
            until = 1 << 64 if row["remainingLots"] else last_taker
            heapq.heappush(active[buy], (-row["tick"] if buy else row["tick"], rank, until))


def check_listing_rows(snap, view, settled, lot):
    """Check named listing rows without assuming a complete closing book."""
    from auction_round import check_reservations, digest, raw
    rules = snap["rules"]
    live = {k:r for k, r in snap["orders"].items() if r["status"] == "open"}
    if live:
        registered = check_reservations(live, rules, snap["openOrders"], snap.get("burnOnly", False))
        low, high = view["priceBand"]
        require(high <= rules["maxTick"] and all(low <= o["tick"] <= high for o in live.values()),
                "outside listing price band")
        for row in live.values():
            unsigned(row["expiresMs"])
            unsigned(row["deadlineDaa"])
        indication = view["indication"]
        expected = indication["tick"] * (94 if registered else 95) if indication["lots"] else None
        price = indication["priceSompi"]
        require((price is None or unsigned(price)) and price == expected and indication["lots"] <= rules["maxLots"],
                "incorrect indicative price or size")

    # A receipt is shared by all orders of a model in a single round.
    # Without the opening limits the refund must at least reconstruct a
    # possible integer bid. The paired replay checks the actual signed limit.
    groups = {}
    for row in snap["orders"].values():
        if row["status"] != "closed":
            continue
        c = row["clearing"]
        period = unsigned(c["period"])
        require(period < settled and c["model"] == view["model"], "unsettled listing")
        if period not in groups:
            hash64(c["fillsRoot"])
            preimage = raw(c["block"]) + raw(c["model"]) + period.to_bytes(8, "big") + raw(c["inputRoot"])
            require(c["receipt"] == digest(b"receipt", preimage), "invalid listing receipt")
            price = unsigned(c["priceSompi"])
            crossed, pool = unsigned(c["crossedLots"]), unsigned(c["poolLots"])
            require(bool(price) == bool(crossed + pool) and 2*crossed + pool <= unsigned(rules["maxLots"]),
                    "invalid clearing volume")
            creator = unsigned(c["creatorSompi"])
            burn = unsigned(c["burnSompi"])
            require(price or not (creator or burn), "fees without trades")
            units = {u for u in ((95,) if snap.get("burnOnly") else (94, 95)) if (u == 94 or not creator) and price % u == 0
                     and price // u <= unsigned(rules["maxTick"], 32)}
            groups[period] = (c, units, [0, 0])
        receipt, units, fills = groups[period]
        require(receipt == c and all(type(c[k]) is type(v) for k, v in receipt.items()), "different receipts for one listing round")
        buy, lots, filled = row["buy"], row["lots"], unsigned(row["filledLots"])
        fills[int(buy)] += filled
        cross = c["crossedLots"]
        require(filled <= lots <= rules["maxLots"] and min(fills) <= cross
                and max(fills) <= cross + c["poolLots"], "too many listing fills")
        cash, atoms = unsigned(row["releasedSompi"]), amount(row["releasedAtoms"])
        if buy:
            require(not atoms, "wrong buyer release asset")
            for unit in tuple(units):
                tick = c["priceSompi"] // unit
                limit, remainder = divmod(cash + filled * tick * 100, lots * 100)
                if remainder or not 0 < limit <= rules["maxTick"] or (filled and limit < tick):
                    units.remove(unit)
        else:
            require(not cash and atoms == (lots - filled)*lot, "wrong listing release")
        require(units, "impossible listing price or refund")


def check_stage(model, ids, order_view, market_view, positions):
    for name in ("selected", "committedBy", "root", "paramsId", "daa"):
        require(order_view[name] == market_view[name], "inconsistent committed "+name)
    for name in ("selected", "committedBy", "root"):
        hash64(order_view[name])
    require(order_view["explicitHeader"] is True and market_view["explicitHeader"] is True, "missing witness")
    snap, view = order_view["auction"], market_view["auction"]
    orders = snap["orders"]
    require(view["model"] == model and set(orders) == set(ids) and len(orders) == len(ids) > 0
            and snap["contract"] == "listing-clob-v1" and snap["period"] is None, "wrong market contract")
    settled = stage_clock(view)
    lot = amount(view["lotAtoms"])
    require(lot == amount(snap["rules"]["lotAtoms"]) > 0
            and unsigned(snap["elapsedMs"]) == view["elapsedMs"] + view["openedMs"], "market epoch mismatch")
    # Before the fee field was introduced neither view carried it. Never
    # accept a partially upgraded pair or equate numeric 0/1 with booleans.
    if "burnOnly" in snap or "burnOnly" in view:
        require(type(snap.get("burnOnly")) is bool and view.get("burnOnly") is snap["burnOnly"],
                "missing or inconsistent book fee schedule")
    fee_classes = {False} if snap.get("burnOnly") else {False, True}
    priorities = set()
    named_wallets = {}
    held_atoms = 0
    supply = None
    unmatched = {}
    levels = {(v["buy"], v["tick"]): v["lots"] for v in view.get("levels", [])}
    for key, row in orders.items():
        hash64(key)
        owner = hash64(row["owner"])
        position = positions[owner]
        require(position["parent"] == order_view["selected"] and position["root"] == order_view["root"]
                and position["model"] == model and position["quantityProfile"] == "MOE3"
                and position["decimals"] == 8, "unbound POSITION")
        require(amount(position["inventoryAtoms"])+amount(position["holderAtoms"])+amount(position["retiredAtoms"])
                == amount(position["issuedAtoms"]) and amount(position["balanceAtoms"]) <= amount(position["holderAtoms"])
                and amount(position["seedFloorSompi"]) <= amount(position["realSompi"]), "bad supply or reserves")
        amount(position["nextNonce"])
        current = tuple(amount(position[k]) for k in ("inventoryAtoms", "holderAtoms", "retiredAtoms",
                                                       "issuedAtoms", "seedFloorSompi", "realSompi"))
        require(supply is None or supply == current, "inconsistent selected market supply")
        supply = current
        named_wallets[owner] = amount(position["balanceAtoms"])
        buy, lots = row["buy"], unsigned(row["lots"])
        require(type(buy) is bool and lots > 0, "bad side or quantity")
        status = row["status"]
        if status == "closed":
            continue
        require(row["model"] == model, "wrong order model")
        if status == "open":
            require(settled < 40 and unsigned(row["period"]) == BASE+settled, "stale opening order")
            if not buy:
                held_atoms += lots * lot
            continue
        require(settled == 40 and status in ("resting", "partial", "filled", "expired", "cancelled", "self-match-prevented")
                and not row.get("fillsTruncated", False) and row["settlement"] == "provisional", "incomplete continuous history")
        tick, filled, left = unsigned(row["tick"]), unsigned(row["filledLots"]), unsigned(row["remainingLots"])
        require(tick > 0 and filled+left <= lots and (left > 0) == (status in ("resting", "partial"))
                and (status != "filled" or filled == lots) and (not left or filled+left == lots), "bad remaining lots")
        priority = unsigned(row["priority"])
        require(priority and priority not in priorities and (status == "filled") == (filled == lots)
                and (not left or (status == "partial") == (filled > 0)), "bad priority or status")
        priorities.add(priority)
        if left:
            levels[buy, tick] = levels.get((buy, tick), 0) - left
            require(levels[buy, tick] >= 0, "named order missing from price level")
        seen = set()
        gross, executed, cost = unsigned(row["grossSompi"]), 0, 0
        for fill in row["fills"]:
            maker, taker = hash64(fill["maker"]), hash64(fill["taker"])
            hash64(fill["block"])
            qty, price = unsigned(fill["lots"]), unsigned(fill["tick"])
            paid = unsigned(fill["costSompi"])
            require(maker != taker and key in (maker, taker) and qty and price and paid == 100*qty*price
                    and (price <= tick if buy else price >= tick) and (maker != key or price == tick)
                    and paid == sum(unsigned(fill[n]) for n in ("sellerNetSompi", "burnSompi", "creatorSompi")), "bad execution")
            other = taker if maker == key else maker
            require(other not in seen, "duplicate execution pair")
            seen.add(other)
            if other in orders:
                require(orders[other]["owner"] != owner and orders[other]["buy"] is not buy and
                        "priority" in orders[other] and
                        unsigned(orders[maker]["priority"]) < unsigned(orders[taker]["priority"]), "inconsistent counterpart")
                # Each side occurs at most once per pair. Compare the complete
                # records as they arrive without rescanning a long maker history.
                pair = maker, taker
                if pair in unmatched:
                    require(unmatched.pop(pair) == fill, "inconsistent counterpart")
                else:
                    unmatched[pair] = fill
            cost += paid
            executed += qty
        held = unsigned(row.get("heldSompi", 0)), amount(row.get("heldAtoms", "0"))
        require(executed == filled and held == ((left*tick*100, 0) if buy else (0, left*lot)), "reservation mismatch")
        held_atoms += held[1]
        cash, atoms = unsigned(row["releasedSompi"]), amount(row["releasedAtoms"])
        if buy:
            require(gross == cost and gross+held[0]+cash == lots*tick*100 and not atoms, "unbalanced buyer")
        else:
            require(not cash and atoms+held[1]+filled*lot == lots*lot
                    and gross in (cost*94//100, cost*95//100), "unbalanced seller")
        unsigned(row["burnSompi"])
        unsigned(row["creatorSompi"])
        fee_classes = {registered for registered in fee_classes if matches_fees(row, registered)}
        require(fee_classes, "inconsistent trading fees or seller proceeds")
    # A named subset is a lower bound. Each spendable wallet is counted
    # once, each open sell reservation separately, never a pending payout.
    require(sum(named_wallets.values()) + held_atoms <= supply[1], "wallets and reserved POSITION exceed holders")
    require(not unmatched, "missing counterpart execution")
    check_listing_rows(snap, view, settled, lot)
    if settled == 40:
        check_priority(orders)


def check_selected_market(reply, market):
    """Bind the provisional RPC answer to the same state once its child commits it."""
    from auction_round import canonical

    def unique(pairs):
        result = dict(pairs)
        require(len(result) == len(pairs), "duplicate listing field")
        return result

    require(reply["available"] is True and reply["found"] is True
            and unsigned(reply["nowDaa"]) == unsigned(market["daa"]), "listing tip unavailable or changed")
    raw = reply["viewJson"]
    require(type(raw) is str and len(raw.encode()) <= 512 * 1024, "invalid listing view size")
    expected = {key: market[key] for key in ("selected", "root", "paramsId", "daa")}
    expected["market"] = market["auction"]
    require(canonical(json.loads(raw, object_pairs_hook=unique)) == canonical(expected),
            "selected listing differs from committed market")


def collect_stage(conn, cmd, args, start, identity, pair, committed_snapshot):
    model = hash64(args.stage_model)
    orders_cmd = [*cmd, "--round"]
    for key in args.order:
        orders_cmd.extend(["--order", hash64(key)])
    old = json.loads(subprocess.check_output(orders_cmd, timeout=60))
    require(old["committedBy"] == start[1] and old["paramsId"] == start[3], "tip changed")
    owners = {hash64(v["owner"]) for v in old["auction"]["orders"].values()}
    positions = {owner: conn.call("getMoe3Position", dict(parent=start[1], model=model, owner=owner,
                  spender=owner, bondTxid="", bondIndex=0)) for owner in owners}
    live_market = conn.call("getPalwFenceSchedule", dict(view="moe3-listing-v1", key=start[1]+"/"+model))
    require(read_generation(conn) == start, "mixed balance or listing generations")
    order = committed_snapshot(conn, start, identity, orders_cmd)
    pin = hash64(order["committedBy"])
    market = json.loads(subprocess.check_output([*cmd, "--model", model, "--commitment-block", pin], timeout=60))
    check_stage(model, args.order, order, market, positions)
    check_selected_market(live_market, market)
    if args.verify_switch or args.verify_listing:
        old = args.opening["observations"][0]["order"]
        path = chain_read(conn, old["selected"], 65536, tip=read_generation(conn)[1], include_transactions=False)
        blocks = path["addedChainBlockHashes"]
        require(blocks[:1] == [old["committedBy"]] and pin in blocks and start[1] in blocks
                and blocks.index(pin) == blocks.index(start[1])+1, "last auction detached")
    header = block_read(conn, pin)["verboseData"]
    require(header["isChainBlock"] is True and header["selectedParentHash"] == start[1]
            and read_generation(conn)[0][3:] == start[0][3:] and conn.call("getInfo")["p2pId"] == identity, "branch or peer changed")
    return dict(peer=identity, ports=pair, genesis=start[2], order=order, position=positions, market=market)

def replay_switch(cmd, opening, closing):
    """Re-read retained v6 market and order rows against the actual committing headers."""
    if opening["stage"] != "listing":
        return
    for image in (opening, closing):
        replay_at_header(cmd, image["observations"][0])


def replay_at_header(cmd, saved):
    from auction_round import canonical
    prefix = cmd[:cmd.index("--round")]
    pin = hash64(saved["order"]["committedBy"])
    model = hash64(saved["market"]["auction"]["model"])
    for key, query in (("order", cmd), ("market", [*prefix, "--model", model])):
        view = json.loads(subprocess.check_output([*query, "--commitment-block", pin], timeout=60))
        require(canonical(view) == canonical(saved[key]), "retained switch differs from authenticated "+key)


def replay_stage(conn, cmd, args, start, identity, pair):
    """Reopen the same committed parent, even if the tip or node identities have advanced."""
    from palw_devnet_spent import pinned_carriage
    from palw_fleet_pin import selected
    row = args.retained
    view = row["order"]
    pin = hash64(view["committedBy"])
    header = selected(conn, pin)
    require(header["parent"] == view["selected"] and start[2:] == (row["genesis"], view["paramsId"]),
            "retained market is not on this selected branch")
    query = [*cmd, "--round"]
    for key in args.order:
        query.extend(["--order", hash64(key)])
    replay_at_header(query, row)
    data = pinned_carriage(conn, pin)
    require(data["parent"] == header["parent"] and data["root"] == view["root"],
            "reconstructed parent differs from market snapshot")
    require(selected(conn, pin) == header and read_generation(conn)[0][3:] == start[0][3:]
            and conn.call("getInfo")["p2pId"] == identity, "selection, import or peer changed during reread")
    return dict(peer=identity, ports=pair, checkpoint=dict(header=header, carriage=data))
