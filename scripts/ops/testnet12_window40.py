"""Offline sender and pruning refusal measurements. Pass the parent of window40.

The detailed journal window overlaps both cumulative counters. One journal
record is not necessarily one connection, client or failed bootstrap.
"""
import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
from statistics import median

from palw_holder_metrics import describe, number
from testnet12_audit_fixtures import read_pinned, require
from testnet12_resume_observations import PEERS, digest

PINS = {
    "prune.json": "6f88682e336984637a6098521e64436a2c42af298c789e848756f9013fe3f8c0",
    "pressure.json": "25654fe79851247c8340b0f8d06be5f2379e85321e6673afd6c0b022461938b0",
}
START = "2026-12-15 21:35:00 UTC"
PRIOR_END = "2026-12-15 22:09:19 UTC"
END = "2026-12-16 00:00:00 UTC"
REQUEST = 7_491_124_906
LOGICAL_LIMIT = 8_779_016_596


def load(root):
    prune, pressure = (read_pinned(root / "window40" / name, pin) for name, pin in PINS.items())
    prior = read_pinned(root / "gaps28/journal.json", "04882cade4c4b9949de4ce4674cb77be276a2f85ea2b381e0d24168e1c31dbd8")
    for label in PEERS:
        row = prior[label]
        require(row["unit"] == prune[label]["unit"] and row["pid"] == prune[label]["version"]["instance"][0]
                and row["end"] == PRIOR_END
                and row["summary"].get("proof", {}).get("n", 0) == pressure[label]["prior"],
                "different prior observation")
    return prune, pressure


def utc(ts):
    return datetime.fromtimestamp(ts, timezone.utc).isoformat(timespec="microseconds").replace("+00:00", "Z")


def summary(series):
    values = list(series)
    if not values:
        return {}
    # Same nearest-rank p95 as the holder samples. The audit median averages
    # the two middle values for even populations.
    ranks = describe(values)
    return dict(min=values[0], median=median(values), p95=ranks["p95"], max=ranks["maximum"])


def refusal(ts, requested, available):
    require(type(requested) is int and type(available) is int and 0 <= available < requested, "not a byte refusal")
    return dict(utc=utc(ts), requestedBytes=requested, availableBytes=available, missingBytes=requested - available)


def extremes(rows):
    if not rows:
        return {}
    return dict(records=len(rows), firstUtc=rows[0]["utc"], lastUtc=rows[-1]["utc"],
                smallest=min(rows, key=lambda r: r["missingBytes"]),
                largest=max(rows, key=lambda r: r["missingBytes"]))


def peer_window(peer, report, label, seen):
    require(peer["unit"] == PEERS[label] and peer["start"] == START and peer["end"] == END
            and digest(peer["sha"], 64), "wrong journal window or peer")
    start, end = (datetime.strptime(t, "%Y-%m-%d %H:%M:%S UTC").replace(tzinfo=timezone.utc).timestamp()
                  for t in (START, END))
    point = peer["point"]
    require(digest(point["hash"]) and point["daaScore"] == report["daa"] == (6612 if label == "a" else 14269),
            "wrong pruning point")
    transport, process, logical, timestamps = [], [], [], []
    waiting = 0
    last = start
    for ts, kind, hashes, args, journal_id in peer["entries"]:
        require(last <= number(ts) < end and digest(journal_id, 64) and journal_id not in seen,
                "out-of-window, unordered or duplicate journal record")
        seen.add(journal_id)
        last = ts
        if kind == "transport":
            request, available, flag1, flag2 = args
            require(hashes == [] and flag1 is True and flag2 is True, "unexpected transport record")
            transport.append(refusal(ts, request, available))
            timestamps.append(ts)
        elif kind == "waiting":
            require(label == "a" and hashes == args == [], "unexpected waiting record")
            waiting += 1
        else:
            require(label == "a" and hashes == [point["hash"]], "different pruning origin")
            if kind == "native":
                request, available = args
                require(request == REQUEST, "changed process request")
                process.append(refusal(ts, request, available))
            else:
                require(kind == "ram" and args == [1_314_153_348, REQUEST, LOGICAL_LIMIT], "different logical RAM refusal")
                used, request, limit = args
                logical.append(dict(**refusal(ts, request, limit-used), existingBytes=used, limitBytes=limit))

    samples = peer["mem"]
    require(len(samples) == report["memSamples"] and samples, "missing memory samples")
    last = start
    for ts, *fields in samples:
        require(last <= number(ts) < end and len(fields) == 8 and all(type(v) is int and v >= 0 for v in fields),
                "invalid memory sample")
        require(fields[1] == fields[2] + fields[3] == sum(fields[4:]), "memory sample totals disagree")
        if label == "a":
            require(fields[0] == LOGICAL_LIMIT, "wrong logical RAM limit")
        last = ts
    metrics = dict(transport=len(transport), medianDelta=summary(y-x for x, y in zip(timestamps, timestamps[1:])),
                   req=summary(r["requestedBytes"] for r in transport), available=summary(r["availableBytes"] for r in transport),
                   missing=summary(r["missingBytes"] for r in transport), native=summary(r["missingBytes"] for r in process),
                   ram=[r["missingBytes"] for r in logical], reserved=summary(row[5] for row in samples))
    require(all(report[k] == v for k, v in metrics.items()), "refusal timings, amounts or memory summary differ")
    requests = sorted({r["requestedBytes"] for r in transport})
    require(len(transport) == dict(a=265, b=0, c=282, d=290)[label], "unexpected sender count")
    if transport:
        low = 862_356_552 if label == "a" else 3_139_155_858
        require(requests == [low, low + 15] and metrics["available"]["min"] < metrics["available"]["max"],
                "missing request series or available-byte variation")
    if label == "a":
        require(point["hash"].startswith("3e778e5a") and waiting == 285 and len(process) == 283
                and metrics["native"]["min"] == 2_267_384_161 and metrics["ram"] == [26_261_658]
                and logical[0]["utc"] == "2026-12-15T23:27:47.593977Z", "wrong pruning refusal split")
    return dict(unit=peer["unit"], pruningDaa=point["daaScore"], pruningPoint=point["hash"],
                transport=extremes(transport), series=[extremes([r for r in transport if r["requestedBytes"] == size])
                                                       for size in requests],
                processBudget=extremes(process), logicalRam=logical, waitingRecords=waiting,
                memorySamples=len(samples), reservedSamplesBytes=metrics["reserved"])


def inspect(prune, pressure):
    require(prune.keys() == pressure.keys() == PEERS.keys(), "four peers required")
    require(len({p["version"]["instance"][0] for p in prune.values()}) == 4
            and all(len({p["version"][k] for p in prune.values()}) == 1 for k in ("binary", "profile")),
            "mixed public builds or duplicate instances")
    seen = set()
    peers = {k: peer_window(prune[k], pressure[k], k, seen) for k in PEERS}
    prior = sum(r["prior"] for r in pressure.values())
    overall = sum(r["overall"] for r in pressure.values())
    boundary = datetime.strptime(PRIOR_END, "%Y-%m-%d %H:%M:%S UTC").replace(tzinfo=timezone.utc).timestamp()
    for k, r in pressure.items():
        added = sum(ts >= boundary and kind == "transport" for ts, kind, *_ in prune[k]["entries"])
        require(r["overall"] - r["prior"] == added, "inconsistent overlapping counters")
        peers[k]["newTransportRecords"] = added
    require((prior, overall) == (2670, 3333), "inconsistent overlapping counters")
    detailed = sum(p["transport"].get("records", 0) for p in peers.values())
    require(detailed == 837 and peers["c"]["transport"]["largest"]["missingBytes"] == 2_160_518_420,
            "wrong sender total or peak")
    return dict(start=START, end=END, peers=peers, transportRefusalRecords=detailed,
                reportedCumulativeRecords=overall, reportedCumulativeIncrease=overall-prior,
                independentIbdFailures=None, reservationReleaseVerified=False, receiverValidationVerified=False,
                pruningAdvanceVerified=False, emptyDbRecoveryVerified=False, restartVerified=False,
                causalLinkVerified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(inspect(*load(parser.parse_args().root)), sort_keys=True))
