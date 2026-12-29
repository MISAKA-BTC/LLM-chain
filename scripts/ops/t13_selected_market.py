"""Read-only same-host T13 recorder and verifier. No release decision.

Capture: t13_selected_market.py capture PLAN SHA256 --port PORT > NEW.jsonl
Report:  t13_selected_market.py report PLAN SHA256 --capture NEW.jsonl --log producer.log --log cli.log

Pin one JSON plan per run before capture. Fields: session, genesis, params,
profile, network, scheduleId (consensus schedule), samples, intervalMs,
maxGapMs, slots [{generation, round, slot}, ...] (contiguous, controls too),
orders [{tx, model, owner, buy}, ...]. Use isolated ordinary wallet probes,
one order per position, before first submit through first balance observation.
Use complete local MISAKA_TX09_GENERATED=1 producer and CLI stderr logs from
one host/boot. Do not pool host clocks. Times here are upper observations
at RPC completion, never internal execution time, maturity or settlement.
"""
import argparse
import json
from pathlib import Path
import re
import sys
import time

from t13_market_measurements import decode, digest, percentile, require, sha, text, uint

CAPACITY = "moe3-market-capacity-v1"
ORDER = "moe3-order-settlement-v1"
NS = 1_000_000
DIMS = ("suffixBlocks", "orders", "cashFlows", "deltaBytes", "changedKeys",
        "diskBytes", "peakAccountBucket", "peakModelBucket")


def identity(value):
    require(re.fullmatch("[0-9a-f]{128}", text(value)) and int(value, 16), "invalid selected identity")
    return value


def decimal(value, bits=64):
    require(re.fullmatch(r"0|[1-9][0-9]{0,38}", text(value)) and int(value) < 1 << bits, "invalid quantity")
    return int(value)


def validate(plan):
    text(plan["session"])
    text(plan["network"])
    for key in ("genesis", "profile"):
        identity(plan[key])
    for key in ("params", "scheduleId"):
        require(int(sha(plan[key]), 16), "missing network parameter")
    require(2 <= uint(plan["samples"]) <= 100_000 and
            uint(plan["intervalMs"], True) <= uint(plan["maxGapMs"], True), "unbounded sampler")
    slots = plan["slots"]
    require(type(slots) is list and 1 <= len(slots) <= 4096, "invalid slot plan")
    for i, coord in enumerate(slots):
        uint(coord["round"])
        uint(coord["generation"])
        require(uint(coord["slot"]) == slots[0]["slot"] + i, "slot gap or duplicate")
    orders = plan["orders"]
    require(type(orders) is list and 1 <= len(orders) <= 32 and
            len({identity(o["tx"]) for o in orders}) == len(orders) and
            len({(identity(o["model"]), identity(o["owner"])) for o in orders}) == len(orders)
            and all(type(o["buy"]) is bool for o in orders), "ambiguous ordinary-wallet probe")


def read_point(rpc, source, plan):
    started = time.monotonic_ns()
    stamp, tip, genesis, params = source.read_generation(rpc)
    require((genesis, params) == (plan["genesis"], plan["params"]) and rpc.call("getServerInfo")["isSynced"] is True,
            "unsynchronized or foreign observer")
    node = rpc.call("getInfo")["p2pId"]
    daa = source.unsigned(source.block_read(rpc, tip)["header"]["daaScore"])

    def view(kind, key):
        reply = rpc.call("getPalwFenceSchedule", dict(view=kind, key=key))
        require(reply["available"] is True and reply["found"] is True and
                uint(reply["nowDaa"]) == daa, "missing market publication")
        return decode(reply["viewJson"])

    capacity = view(CAPACITY, tip)
    probes = {}
    for order in plan["orders"]:
        tx, model, owner = order["tx"], order["model"], order["owner"]
        key = f"{tip}/{tx}"
        obs = view(ORDER, key)
        order_ns = time.monotonic_ns()
        pos = rpc.call("getMoe3Position", dict(parent=tip, model=model, owner=owner,
                                              spender=owner, bondTxid="", bondIndex=0))
        balance_ns = time.monotonic_ns()
        require(obs == view(ORDER, key), "order changed during read")
        probes[tx] = dict(order=obs, orderNs=order_ns, position=pos, balanceNs=balance_ns)
    response = rpc.call("getMetrics", source.METRICS)
    metrics = {k: response["processMetrics"][k] for k in ("residentSetSize", "diskIoReadBytes", "diskIoWriteBytes")}
    metrics["storageSizeBytes"] = response["storageMetrics"]["storageSizeBytes"]
    require(capacity == view(CAPACITY, tip) and source.read_generation(rpc)[0] == stamp
            and rpc.call("getInfo")["p2pId"] == node, "publication changed during observation")
    return dict(startNs=started, endNs=time.monotonic_ns(), tip=tip, daa=daa, node=node, epoch=stamp[5],
                capacity=capacity, probes=probes, metrics=metrics)


def capture(plan, pinned, port):
    # Reuse the loopback reader and retained allocation parser only. No
    # previous-chain observations or thresholds enter this measurement.
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "drills"))
    import testnet12_tx_observations as source
    rpc = source.WsRpc(port=port)
    try:
        for i in range(plan["samples"]):
            if i:
                time.sleep(plan["intervalMs"]/1000)
            current = read_point(rpc, source, plan)
            if not i:
                start = current["tip"]
            print(json.dumps(dict(plan=pinned, ordinal=i, point=current), allow_nan=False), flush=True)
        # Read retained debits after timing. Ensure the full sampled execution
        # path is still selected, even if the sink advanced while reading.
        slots = source.retained_assignments(rpc, current, plan["slots"], retain_point=True)
        history = source.history(rpc, current["tip"], start, 4096, capture=True, retain_edges=True)
        stamp, sink, genesis, params = source.read_generation(rpc)
        require((stamp[5], genesis, params, rpc.call("getInfo")["p2pId"]) ==
                (current["epoch"], plan["genesis"], plan["params"], current["node"]), "changed observer")
        source.history(rpc, sink, current["tip"], 4096)
        print(json.dumps(dict(plan=pinned, slots=slots, history=history)), flush=True)
    finally:
        rpc.close()


def logs(lines):
    """Never replace first send by a later retry. Preserve repeated candidates."""
    submitted, generated = {}, []
    for line in lines:
        require("TX09_CLOCK_UNAVAILABLE" not in line, "missing host clock")
        if "TX09_BATCH_ORDER " in line:
            row = decode(line.split("TX09_BATCH_ORDER ", 1)[1])
            tx, ns = identity(row["tx"]), uint(row["submittedNs"], True)
            submitted[tx] = min(ns, submitted.get(tx, ns))
        elif "TX09_GENERATED " in line:
            event = decode(line.split("TX09_GENERATED ", 1)[1])
            if event["kind"] in ("execTx", "slice", "palw"):
                generated.append(event)
    return submitted, generated


def per_second(plan, slots, history, events, start, end, observed):
    """Count by actual one-second SCHEDULE slots, not by observer poll."""
    require(slots.keys() == {str(x["slot"]) for x in plan["slots"]}, "missing or additional slot")
    candidates, by_id, duplicates, palw, created = {}, {}, 0, set(), {}
    for event in events:
        ns, block = uint(event["ns"]), identity(event["block"])
        if not start <= ns <= end:
            continue
        if event["kind"] == "palw":
            if block in history and history[block]["algo"] == event["algo"] in (6, 9) and history[block]["blockKind"] == "REAL" and ns <= observed.get(block, 0):
                palw.add(block)
            continue
        slot = uint(event["slot"])
        if str(slot) not in slots:
            continue
        require(event["algo"] == 10 and event["kind"] in ("execTx", "slice"), "unknown EXEC candidate")
        meta = (slot, identity(event["work"]), event["kind"], uint(event["round"]), uint(event["permitIndex"]))
        created[block] = min(ns, created.get(block, ns))
        if block in by_id:
            require(by_id[block] == meta, "same carrier with conflicting origin")
            duplicates += 1
            continue
        candidates.setdefault(slot, []).append(block)
        by_id[block] = meta
    seen, spent, rows, clocks, holds = set(), set(), [], set(), []
    freezes = {}
    require(history, "missing selected suffix")
    final_tip = next(reversed(history))
    for coord in plan["slots"]:
        slot = coord["slot"]
        row = slots[str(slot)]
        require((uint(row["generation"]), uint(row["round"])) == (coord["generation"], coord["round"]), "wrong round")
        state = row["state"]
        require(row.get("point") == final_tip, "retained slot from a different selection")
        ids = tuple(identity(state[k]) for k in ("freezeBlock", "creditSet", "reservation", "allocationPolicy", "scheduleId"))
        frozen = (ids, uint(state["firstSlot"]), uint(state["endSlotExclusive"]))
        ref = (coord["generation"], coord["round"])
        require(freezes.setdefault(ref, frozen) == frozen, "conflicting frozen allocation")
        require(uint(state["firstSlot"]) <= slot < uint(state["endSlotExclusive"]), "slot outside freeze")
        obs = state["observation"]
        mask = text(obs["execMask"])
        require(uint(obs["slotMs"]) == 1000 and re.fullmatch("[0-9a-f]{16}", mask)
                and uint(obs["elapsedMs"]) >= (slot+1)*1000, "not a closed second")
        clocks.add((uint(obs["originMs"]), mask, obs["elapsedMs"]))
        eligible = state["eligible"]
        allowed = bool(int(mask, 16) & (1 << (slot % 64)))
        require(type(eligible) is bool and (not eligible or allowed), "eligibility contradicts mask")
        assignment = state["assignment"]
        actual = obs["consumption"]
        proposed = candidates.get(slot, [])
        lane = None
        if assignment is not None:
            work, purpose = assignment
            identity(work)
            lane = {"Transactions": "execTx", "Slice": "slice"}[purpose]
            require(eligible, "unavailable slot assigned")
            if actual is None:
                holds.append(f"planned slot {slot} not consumed")
        if any(lane is None or by_id[c][1:3] != (work, lane) for c in proposed):
            holds.append(f"generator disagrees with retained allocation at {slot}")
        if actual is not None:
            carrier, accepting = identity(actual["carrier"]), identity(actual["accepting"])
            require(lane and carrier not in seen and work not in spent and accepting in history, "duplicate or unselected debit")
            seen.add(carrier)
            spent.add(work)
            if by_id.get(carrier) != (slot, work, lane, uint(actual["signedRound"]), uint(actual["permitIndex"])):
                holds.append(f"missing matching producer original for {slot}")
            elif created[carrier] > observed.get(accepting, 0):
                holds.append(f"missing or inverted selected observation at {slot}")
        rows.append(dict(slot=slot, allowed=allowed, eligible=eligible, planned=lane, actual=actual,
                         generated=len(proposed), duplicateCandidates=max(len(proposed)-1, 0)))
    require(len(clocks) == 1, "mixed clock readings")
    if not seen or not palw:
        holds.append("missing selected EXEC or concurrent PALW")
    return dict(seconds=rows, planned=sum(r["planned"] is not None for r in rows), accepted=len(seen),
                acceptedTx=sum(r["planned"] == "execTx" and r["actual"] is not None for r in rows),
                repeatedLogEntries=duplicates, duplicateCandidates=sum(r["duplicateCandidates"] for r in rows),
                selectedPalw=len(palw), holds=holds)


def publication(doc, kind, plan, point):
    require(doc["kind"] == kind and uint(doc["version"]) == 1 and doc["tip"] == identity(point["tip"])
            and decimal(doc["daa"]) == uint(point["daa"]) and doc["externalWithdrawalAuthorized"] is False
            and all(doc[key] == plan[name] for key, name in (
                ("genesis", "genesis"), ("network", "network"), ("profileId", "profile"),
                ("consensusParamsId", "params"), ("consensusScheduleId", "scheduleId"))), "mixed publication")


def capacity(plan, point):
    doc = point["capacity"]
    publication(doc, CAPACITY, plan, point)
    require(doc["status"] == "observed", "capacity not observed")
    sample = doc["sample"]
    identity(sample["latestRoot"])
    decimal(sample["generation"])
    axes = {}
    for name in DIMS:
        row = sample[name]
        used = decimal(row["used"])
        require(used + decimal(row["remaining"]) == decimal(row["limit"]) > 0, "invalid suffix capacity")
        axes[name] = used
    proc = point["metrics"]
    for key in ("residentSetSize", "storageSizeBytes", "diskIoReadBytes", "diskIoWriteBytes"):
        axes[key] = uint(proc[key], key in ("residentSetSize", "storageSizeBytes"))
    return axes


def position(plan, point, order, probe):
    tx, tip = order["tx"], point["tip"]
    sample = point["capacity"]["sample"]
    doc, pos = probe["order"], probe["position"]
    publication(doc, ORDER, plan, point)
    require(doc["order"] == tx and doc["status"] in ("not-observed", "provisional", "settled")
            and doc["generation"] == sample["generation"], "order missing, changed generation or stopped")
    latest = doc["latest"]
    require(latest["block"] == pos["parent"] == tip and latest["daa"] == doc["daa"]
            and latest["root"] == pos["root"] == sample["latestRoot"]
            and pos["model"] == order["model"] and pos["quantityProfile"] == "MOE3" and uint(pos["decimals"]) == 8
            and pos["settlement"]["profile"] == plan["profile"]
            and pos["settlement"]["safe"] == doc["safe"]
            and doc["safe"]["block"] == sample["checkpoint"]["block"]
            and doc["safe"]["root"] == sample["checkpoint"]["root"]
            and pos["settlement"]["status"] in ("provisional", "settled"), "inconsistent POSITION observation")
    balance = decimal(pos["balanceAtoms"], 128)
    row = latest["row"]
    if row["status"] == "not-found":
        require(doc["status"] == "not-observed", "order status differs")
        return balance, 0, []
    require(doc["status"] != "not-observed" and row["orderId"] == tx and row["model"] == order["model"]
            and row["owner"] == order["owner"] and row["buy"] is order["buy"]
            and row.get("fillsTruncated", False) is False, "order terms or incomplete fill history")
    filled = decimal(row["filledLots"])
    lot = decimal(row["lotAtoms"], 128)
    held = decimal(row["heldAtoms"], 128)
    require(lot and filled <= decimal(row["lots"]) and
            held == (0 if order["buy"] else decimal(row["remainingLots"]) * lot), "unreconciled open sell")
    # The ordinary wallet only exposes released atoms. Reservations alone
    # must not count as sales. Auction clearing has a cumulative leg only.
    fills = []
    if row["status"] == "closed":
        if filled:
            clearing = row["clearing"]
            require(clearing["model"] == order["model"], "foreign auction clearing")
            fills.append((("auction", decimal(clearing["period"]), identity(clearing["block"]), identity(clearing["receipt"])), filled))
    elif row["status"] != "open":
        for fill in row["fills"]:
            pair = (identity(fill["maker"]), identity(fill["taker"]))
            require(tx in pair and pair[0] != pair[1], "unrelated fill")
            key = (identity(fill["block"]), decimal(fill["tradeSequence"]), decimal(fill["tradeIndex"]))
            count = decimal(fill["lots"])
            require(count and (not fills or key[1:] > fills[-1][0][1:3]), "duplicate or reordered fill")
            fills.append((key + pair, count))
    require(filled == sum(n for _, n in fills), "incomplete fill legs")
    return balance + held, filled * lot, fills


def summarize(plan, pinned, lines, log_lines):
    validate(plan)
    submitted, events = logs(log_lines)
    rows = iter(lines)
    orders = {o["tx"]: o for o in plan["orders"]}
    previous, first, node, epoch = 0, None, None, None
    baselines, changes, totals = {}, {}, []
    observed, peaks, joint = [], {}, []
    for i in range(plan["samples"]):
        item = decode(next(rows, b"null"))
        require(isinstance(item, dict) and item["plan"] == pinned and uint(item["ordinal"]) == i, "missing or mixed sample")
        point = item["point"]
        start, end = uint(point["startNs"]), uint(point["endNs"])
        if not i:
            first, node, epoch = end, text(point["node"]), uint(point["epoch"])
        require(point["node"] == node and uint(point["epoch"]) == epoch and previous < start <= end
                and end - (previous or start) <= plan["maxGapMs"] * NS, "clock gap or observer change")
        previous = end
        axes = capacity(plan, point)
        for name, amount in axes.items():
            peaks[name] = max(peaks.get(name, 0), amount)
        observed.append((point["tip"], point["daa"], end))
        require(point["probes"].keys() == orders.keys(), "missing probe")
        for tx, order in orders.items():
            probe = point["probes"][tx]
            notification, visible = uint(probe["orderNs"]), uint(probe["balanceNs"])
            require(start <= notification <= visible <= end, "unordered observation")
            wallet, atoms, fills = position(plan, point, order, probe)
            if not i:
                require(probe["order"]["status"] == "not-observed" and first < submitted[tx], "missing pre-submit baseline")
                baselines[tx], changes[tx] = wallet, []
            if probe["order"]["status"] != "not-observed":
                require(submitted[tx] <= notification, "observation predates first submission")
            require(wallet == baselines[tx] + (atoms if order["buy"] else -atoms), "unattributed POSITION change")
            prefix = changes[tx]
            require(fills[:len(prefix)] == prefix, "removed or replaced execution")
            for key, count in fills[len(prefix):]:
                totals.append(dict(tx=tx, buy=order["buy"], fill=key, lots=count, tip=point["tip"],
                                   submitToFillNs=notification-submitted[tx], submitToBalanceNs=visible-submitted[tx],
                                   fillToBalanceReadNs=visible-notification))
            changes[tx] = fills
        joint.append(axes)
    final = decode(next(rows, b"null"))
    require(isinstance(final, dict) and final["plan"] == pinned and next(rows, None) is None, "missing or extra final cut")
    chain = final["history"]
    require(2 <= len(chain) <= 4097, "missing selected suffix")
    path = {identity(b["block"]): b for b in chain}
    require(len(path) == len(chain) and chain[0]["block"] == observed[0][0] and chain[-1]["block"] == observed[-1][0],
            "uncovered history")
    for parent, child in zip(chain, chain[1:]):
        require(child.get("parent") == parent["block"] and uint(child["daa"]) >= uint(parent["daa"]),
                "disconnected selected history")
    heights = {key: i for i, key in enumerate(path)}
    seen = {}
    last = 0
    for tip, daa, ns in observed:
        require(tip in path and heights[tip] >= last and uint(path[tip]["daa"]) == daa, "orphaned or inconsistent observation")
        seen.setdefault(tip, ns)
        last = heights[tip]
    pace = per_second(plan, final["slots"], dict(list(path.items())[1:]), events, first, previous, seen)
    holds = pace.pop("holds")
    for tx, fills in changes.items():
        if not fills:
            holds.append(f"no observed fill for {tx}")
    if not any(r["planned"] == "execTx" and r["actual"] for r in pace["seconds"]):
        holds.append("no selected EXEC_TX")
    if set(seen) != set(path):
        holds.append("missed selected transition")
    for record in totals:
        fill = record["fill"]
        block = fill[2] if fill[0] == "auction" else fill[0]
        require(block in heights and 0 < heights[block] <= heights[record["tip"]], "fill not on sampled branch")
    latency = {key: percentile([r[key] for r in totals]) for key in
               ("submitToFillNs", "submitToBalanceNs", "fillToBalanceReadNs")} if totals else {}
    return dict(result="HOLD" if holds else "OBSERVATIONS_ONLY", reasons=holds, plan=pinned, session=plan["session"],
                node=node, epoch=epoch, pace=pace, fills=totals, latency=latency, sampledMaxima=peaks,
                jointMaximaAtSamples=[i for i, point in enumerate(joint) if point == peaks])


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("mode", choices=["capture", "report"])
    cli.add_argument("plan", type=Path)
    cli.add_argument("sha256")
    cli.add_argument("--port", type=int)
    cli.add_argument("--capture", type=Path)
    cli.add_argument("--log", type=Path, action="append")
    args = cli.parse_args()
    try:
        raw = args.plan.read_bytes()
        require(digest(raw) == sha(args.sha256), "plan changed")
        plan = decode(raw)
        validate(plan)
        if args.mode == "capture":
            require(args.port and 0 < args.port < 65536, "loopback port required")
            capture(plan, args.sha256, args.port)
            return 0
        require(args.capture and args.log, "capture and same-host logs required")

        def lines():
            for path in args.log:
                with path.open(encoding="utf-8") as stream:
                    yield from stream
        with args.capture.open("rb") as stream:
            result = summarize(plan, args.sha256, stream, lines())
    except (OSError, KeyError, TypeError, ValueError, RuntimeError, OverflowError, EOFError, RecursionError) as error:
        result = dict(result="HOLD", reason=str(error))
    print(json.dumps(result, sort_keys=True, allow_nan=False))
    return int(result["result"] == "HOLD")


if __name__ == "__main__":
    raise SystemExit(main())
