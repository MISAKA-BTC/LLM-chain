"""Describe sampled macOS node resources on one eight-peer selected path.

Intervals are consecutive raw samples only. CPU excludes worker processes,
RSS can include shared pages. This cannot qualify B14 or a throughput target.
"""
import argparse
from collections import Counter
import hashlib
import json
import math
from pathlib import Path
import re

from protected_claim_observation import require


COUNTERS = ("diskRead", "diskWrite", "p2pRx", "p2pTx", "mass")


def cpu_seconds(value):
    match = re.fullmatch(r"([0-9]+):([0-5][0-9]\.[0-9]{2})", value)
    require(match is not None, "unknown ps CPU format")
    return int(match[1]) * 60 + float(match[2])


def sample(row, fleet, path):
    nodes = [n for n in row["nodes"] if "issue" not in n]
    if len(nodes) != 8 or {n["pid"] for n in nodes} != set(fleet):
        return "other_fleet"
    nodes.sort(key=lambda n: n["pid"])
    point = nodes[0]
    fields = ("sink", "parent", "state", "utxo", "blue", "daa", "virtual", "timestamp")
    cpu, rss = [], 0
    for node in nodes:
        pid = node["pid"]
        proc = row["processes"].get(str(pid))
        if (node["synced"] is not True or (node["peer"], node["epoch"]) != fleet[pid]
                or not proc or proc["exe"] != "misaka-rfc12-private-node"):
            return "unconfirmed_node"
        if any(node[key] != point[key] for key in fields):
            return "unequal_tips"
        cpu.append(cpu_seconds(proc["time"]))
        require(type(proc["rssKiB"]) is int and proc["rssKiB"] > 0, "invalid RSS")
        rss += proc["rssKiB"]
    selected = path.get(point["sink"])
    if not selected or any(point[k] != selected[k] for k in ("blue", "daa", "parent", "timestamp")):
        return "outside_path"
    extra = None
    if any(key in n for n in nodes for key in (*COUNTERS, "birth", "mempool")):
        require(all(type(n.get(key)) is int and n[key] >= 0 for n in nodes
                    for key in (*COUNTERS, "birth", "mempool")), "missing or invalid metric")
        extra = dict(birth=[n["birth"] for n in nodes],
                     values={k: [n[k] for n in nodes] for k in COUNTERS},
                     mempool=max(n["mempool"] for n in nodes))
    return dict(cpu=cpu, rss=rss, point=point, extra=extra)


def aggregate(rows, fleet, path, genesis):
    require(len(fleet) == len({peer for peer, epoch in fleet.values()}) == 8, "expected eight identities")
    elapsed = cpu = 0.0
    blue = daa = peak = intervals = idle = 0
    previous = stamp = None
    totals = Counter()
    measured_seconds = max_mempool = 0
    excluded = Counter()
    observed = Counter()
    for row in rows:
        require(row["genesis"] == genesis, "foreign sample")
        now = row["monotonic"]
        require(type(now) in (int, float) and math.isfinite(now) and (stamp is None or now > stamp),
                "ambiguous or backwards sample time")
        current = sample(row, fleet, path)
        observed[current if isinstance(current, str) else "matched"] += 1
        if stamp is not None:
            if isinstance(previous, str) or isinstance(current, str):
                excluded["missing_endpoint"] += 1
            elif now - stamp > 22.5:
                excluded["sampling_gap"] += 1
            else:
                a, b = previous["point"], current["point"]
                times = [y-x for x, y in zip(previous["cpu"], current["cpu"], strict=True)]
                old, new = previous["extra"], current["extra"]
                delta = {}
                if old and new:
                    delta = {k: [y-x for x, y in zip(old["values"][k], new["values"][k], strict=True)]
                             for k in COUNTERS}
                if old and new and old["birth"] != new["birth"]:
                    excluded["pid_reused"] += 1
                elif min(times) < 0:
                    excluded["cpu_reset"] += 1
                elif (b["blue"] < a["blue"] or b["daa"] < a["daa"] or
                      (b["blue"] == a["blue"] and b["sink"] != a["sink"])):
                    excluded["branch_change"] += 1
                else:
                    if delta and all(min(v) >= 0 for v in delta.values()):
                        measured_seconds += now - stamp
                        totals.update({k: sum(v) for k, v in delta.items()})
                        max_mempool = max(max_mempool, old["mempool"], new["mempool"])
                    intervals += 1
                    idle += int(b["sink"] == a["sink"])
                    elapsed += now - stamp
                    cpu += sum(times)
                    blue += b["blue"] - a["blue"]
                    daa += b["daa"] - a["daa"]
                    peak = max(peak, previous["rss"], current["rss"])
        previous, stamp = current, now
    return dict(observations=dict(observed), excludedIntervals=dict(excluded), intervals=intervals,
                stationary=idle, coveredSeconds=elapsed, blueAdvance=blue, daaAdvance=daa,
                nodeCpuSeconds=cpu, meanNodeCores=cpu/elapsed if elapsed else None,
                maxCombinedRssKiB=peak or None, ioAndNetwork=(dict(seconds=measured_seconds,
                    nodeTotals=dict(totals), maxMempoolPerNode=max_mempool) if measured_seconds else None),
                comparison="not_checked", privateClock=True)


def report(root, samples, through_blue):
    from testnet12_tb1_carriage_audit import selected_drive, unique

    start, initial, active, points, pins, _ = selected_drive(root, through_blue)
    end = points[through_blue]
    fleet = dict(zip(active["pids"], zip(active["peers"], initial["epochs"], strict=True), strict=True))
    path = {row["sink"]: row for row in points.values()}
    raw = samples.read_bytes()
    require(raw.endswith(b"\n"), "incomplete sample")
    rows = (json.loads(line, object_pairs_hook=unique) for line in raw.splitlines())
    return dict(aggregate(rows, fleet, path, start["genesis"]), genesis=start["genesis"],
                through=end["sink"], sampleBytes=len(raw), sampleSha256=hashlib.sha256(raw).hexdigest(), inputs=pins)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("samples", type=Path)
    parser.add_argument("--through-blue", type=int, required=True)
    args = parser.parse_args()
    print(json.dumps(report(args.root, args.samples, args.through_blue), sort_keys=True))
