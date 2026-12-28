#!/usr/bin/env python3
"""Offline RFC-0018 §11.1.1 measurement reconciliation. Never activates a profile."""
import argparse
import hashlib
import json
from pathlib import Path
import re

PROFILE = "T13-MARKET-1"
LIMITS = dict(max_blocks=43_200, max_orders=131_072, max_cash_flows=131_072,
              max_account_orders=4096, max_model_orders=65_536, max_delta_bytes=4_294_967_296,
              max_changed_keys=8_388_608, max_ram_bytes=134_217_728, max_disk_bytes=17_179_869_184,
              max_io_bytes=34_359_738_368, max_replay_ops=2_147_483_648, max_replay_millis=120_000,
              reserve_bytes_per_order=32_768, reserve_keys_per_order=64)
AXES = {k: n for k, n in LIMITS.items() if k.startswith("max_")}
COMPONENTS = ("oldBranch", "newBranch", "candidates", "peers", "queue", "cache", "workers",
              "journal", "ibd", "snapshot", "compaction", "expansion", "pendingRelease")
OPS = ("historyStarts", "bodies", "transactions", "forward", "undo", "price", "signature", "other")
# Existing MarketCheckpointV1 fields only. Market reservations and external
# effects are compared separately, without inventing new consensus roots.
ROOTS = ("block", "profile", "state", "utxo", "evm", "accounting")
RECOVERY = ("reorg", "interrupted", "pruned", "archival")
SCENARIOS = ("singleMarket", "allClose", "cancelStorm", "maxReorg", "dualBranch",
             "ibdGcSnapshotPalw", "incompressible", "simultaneousPeak", "cacheFlush", *RECOVERY)
OPERATIONS = ("admit", "cancel", "clear")
ARMS = ("solo", "reference", "optimized")
# For the two fixed reservation coefficients the probe varies the actual
# replacement size. It never changes the coefficient in the pinned profile.
PROBES = {f"{axis}/{n}": (axis, n) for axis, cap in LIMITS.items() for n in (cap - 1, cap, cap + 1)}
PROBES.update({f"max_blocks/{n}": ("max_blocks", n) for n in (21_600, 86_400)})
REQUIRED = set(PROBES).union(SCENARIOS)
NS = 1_000_000


def require(ok, message):
    if not ok:
        raise ValueError(message)


def exact(obj, keys):
    require(type(obj) is dict and obj.keys() == set(keys), f"expected fields {sorted(keys)}")
    return obj


def uint(n, positive=False):
    require(type(n) is int and int(positive) <= n < 1 << 64, "missing or invalid unsigned measurement")
    return n


def text(value):
    require(type(value) is str and value and value.strip() == value, "missing identity")
    return value


def sha(value):
    require(re.fullmatch("[0-9a-f]{64}", text(value)), "bad SHA-256")
    return value


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def decode(raw):
    def obj(pairs):
        data = dict(pairs)
        require(len(data) == len(pairs), "duplicate field")
        return data
    return json.loads(raw, object_pairs_hook=obj, parse_float=uint, parse_constant=uint)


def counts(mapping, keys, positive=False):
    return {k: uint(v, positive) for k, v in exact(mapping, keys).items()}


def names(values, allow_empty=False):
    require(type(values) is list and (allow_empty or values), "missing identity list")
    unique = set(map(text, values))
    require(len(unique) == len(values), "duplicate identity")
    return unique


def percentile(samples):
    values = sorted(uint(n) for n in samples)
    n = len(values)
    require(n > 0, "missing latency samples")
    return dict(count=n, maximum=values[-1], p95=values[(95*n-1)//100], p99=values[(99*n-1)//100])


def plan_grid(plan):
    require(plan["profile"] == PROFILE and plan["genesisContract"] is True and
            uint(plan["bps"]) == 1 and counts(plan["limits"], LIMITS) == LIMITS, "different market contract")
    for key in ("session", "network", "genesis", "version"):
        text(plan[key])
    for key in ("candidateSha256", "methodSha256", "contractSha256", "standardSha256"):
        sha(plan[key])
    uint(plan["activationDaa"])
    hosts = names(plan["hosts"])
    require(len(hosts) == 4, "four distinct standard machines required")
    env = plan["standard"]
    for key in ("cpu", "storage"):
        text(env[key])
    sha(env["dbSha256"])
    for key in ("ramBytes", "diskBytes", "ioBytesPerSecond", "peerLimit", "serviceLimit"):
        uint(env[key], True)
    require(digest(json.dumps(env, sort_keys=True, separators=(",", ":")).encode()) == plan["standardSha256"],
            "standard hardware digest")
    repeats = uint(plan["repeats"])
    require(repeats >= 3, "at least three repetitions per temperature")
    thresholds = counts(plan["thresholds"], ("p95Ns", "p99Ns", "dbP95Ns", "dbP99Ns",
                        "cpuNs", "rssBytes", "verifications", "dbWriteBytes"), True)
    require(thresholds["p95Ns"] <= 250*NS and thresholds["p99Ns"] <= 500*NS and
            thresholds["p95Ns"] <= thresholds["p99Ns"] and thresholds["dbP95Ns"] <= thresholds["dbP99Ns"]
            and uint(plan["palwLossPpm"]) == 0, "relaxed or missing threshold")
    cases = plan["conditions"]
    require(type(cases) is dict and REQUIRED <= cases.keys(), "missing workload or boundary")
    for label, spec in cases.items():
        text(label)
        sha(spec["historySha256"])
        sha(spec["workloadSha256"])
        counts(spec["counts"], (*OPERATIONS, "palw"), True)
        names(spec["fulfilments"], allow_empty=label not in RECOVERY)
        uint(spec["palwWorkUnits"], True)
        deadlines = spec["palwDeadlinesNs"]
        require(type(deadlines) is list and len(deadlines) == spec["counts"]["palw"]
                and all(uint(n, True) for n in deadlines), "PALW input deadline coverage")
        require(uint(spec["historyBlocks"], True) == uint(spec["historySeconds"], True), "not a 1 BPS history")
        axis, n = PROBES.get(label, (None, None))
        require(uint(spec["openedDaa"]) >= plan["activationDaa"], "market opened before activation")
        if axis == "max_blocks":
            require(spec["historyBlocks"] == n, "wrong block boundary")
        if "blockedBy" in spec:
            require(spec["blockedBy"] in AXES and spec["blockedBy"] != axis, "wrong blocking axis")
            sha(spec["blockingConditionSha256"])
        if label == "simultaneousPeak":
            # The independent capacity analysis declares the attainable point.
            sha(spec["capacityAnalysisSha256"])
            require(all(n <= AXES[k] for k, n in counts(spec["simultaneous"], AXES, True).items()),
                    "simultaneous load outside limits")
    return hosts, repeats, cases


def check_roots(roots):
    for value in exact(roots, ROOTS).values():
        require(re.fullmatch("[0-9a-f]{128}", text(value)), "missing full-width root")
    return roots


def resources(row, env):
    """Roots and sampler evidence are supplied by the recorder, never inferred here."""
    peak = counts(row["peaks"], AXES)
    require(all(peak[k] <= cap for k, cap in AXES.items()), "actual market peak over limit")
    require(0 < uint(row["changedBlocks"]) <= peak["max_blocks"] and
            max(peak[k] for k in ("max_model_orders", "max_account_orders", "max_cash_flows")) <= peak["max_orders"],
            "inconsistent history counts")
    for unit, cap, host in (("ram", "max_ram_bytes", "ramBytes"), ("disk", "max_disk_bytes", "diskBytes")):
        parts = counts(row[unit], COMPONENTS)
        require(0 < sum(parts.values()) == peak[cap], f"unreconciled {unit} peak")
        other = counts(row[unit+"Other"], ("node", "materials", "court", "tb1", "mining"))
        require(sum(other.values()) + peak[cap] <= env[host], f"protected {unit} capacity")
    require(uint(row["ioBytesPerSecond"]) <= env["ioBytesPerSecond"] and
            uint(row["peers"]) <= env["peerLimit"] and uint(row["services"]) <= env["serviceLimit"],
            "host I/O, peer or service limit exceeded")
    replay = row["restore"]
    elapsed = uint(replay["checkedNs"]) - uint(replay["checkpointNs"])
    require(0 < elapsed <= uint(replay["execBudgetNs"], True) and
            (elapsed + NS - 1)//NS == peak["max_replay_millis"], "restore window or EXEC deadline")
    io = ops = 0
    require(type(replay["segments"]) is list and replay["segments"], "missing restore segments")
    for i, segment in enumerate(replay["segments"]):
        require(uint(segment["ordinal"]) == i and text(segment["generation"]) == text(replay["generation"]),
                "split or reordered restore generation")
        io += uint(segment["readBytes"]) + uint(segment["writtenBytes"])
        work = counts(segment["ops"], OPS)
        if not i:
            require(work["historyStarts"] > 0, "missing history start")
        ops += sum(work.values())
    require(0 < io == peak["max_io_bytes"] and ops == peak["max_replay_ops"], "replay totals reset")
    return peak


def probe(label, spec, row, peak):
    offered = counts(row["offered"], AXES)
    axis, target = PROBES.get(label, (None, None))
    if label == "simultaneousPeak":
        require(offered == spec["simultaneous"], "different simultaneous load")
    require(peak["max_blocks"] <= spec["historyBlocks"] and offered["max_blocks"] <= spec["historyBlocks"],
            "peak or proposal beyond input history")
    if axis in AXES:
        require(offered[axis] == target, "missing target value")
    elif axis is not None:
        change = row["replacement"]
        for constant, dimension in (("reserve_bytes_per_order", "max_delta_bytes"),
                                    ("reserve_keys_per_order", "max_changed_keys")):
            v = counts(change[constant], ("before", "reserved", "actual", "after", "outstanding"))
            require(v["reserved"] == v["before"] + LIMITS[constant] and
                    v["after"] == v["before"] + v["actual"] + v["outstanding"] and
                    max(v["reserved"], v["after"]) <= peak[dimension], "candidate replacement counted twice")
            if constant == axis:
                require(v["actual"] == target, "missing replacement boundary")
    excess = {k for k, n in offered.items() if n > AXES[k]}
    stop = row["stop"]
    if not excess:
        require(stop is None and "blockedBy" not in spec and all(peak[k] >= v for k, v in offered.items()),
                "in-range load not exercised")
        return
    require(type(stop) is dict and stop["firstAxis"] in excess and
            names(stop["exceeded"]) == excess, "missing reason for the first refusal")
    first = uint(stop["refusedAt"], True)
    if excess != {axis} or "blockedBy" in spec:
        require(stop["firstAxis"] == spec.get("blockedBy") and
                sha(stop["blockingConditionSha256"]) == spec["blockingConditionSha256"],
                "unplanned blocking condition")
    # A proposed boundary does not authorise spending past any other axis.
    # Distinguish the intended input from the accepted prefix.
    if axis in AXES and offered[axis] <= AXES[axis]:
        require(stop["firstAxis"] != axis, "unexplained early refusal")
    require(first <= spec["historyBlocks"] and uint(stop["retainedThrough"]) == spec["historyBlocks"] and
            uint(stop["recheckedAt"]) >= first and uint(stop["resumedAt"]) >= stop["recheckedAt"],
            "missing protection or early restart")
    if stop["firstAxis"] == "max_blocks":
        require(first == AXES["max_blocks"]+1 and peak["max_blocks"] == AXES["max_blocks"], "wrong first block over limit")
    if target == 86_400 and axis == "max_blocks":
        require(uint(stop["pendingThrough"]) == target and stop["recheckedAt"] >= target, "unresolved history discarded")
    require(check_roots(stop["before"]) == check_roots(stop["after"]) and
            uint(stop["newAccepted"]) == 0 and uint(stop["forcedFinal"]) == 0 and
            uint(stop["dropped"]) == 0 and uint(stop["duplicateEffects"]) == 0, "hold changed prior work")
    counts(stop["progress"], ("control", "mining", "redemption"), True)
    require(all(v <= AXES[k] for k, v in counts(stop["resumeUsage"], AXES).items()), "resume over limits")
    sha(stop["recheckSha256"])


def palw(data, deadlines):
    count = len(deadlines)
    require(type(data["latenciesNs"]) is list and len(data["latenciesNs"]) == count, "PALW sample loss")
    times = percentile(data["latenciesNs"])
    misses = [i for i, (latency, due) in enumerate(zip(data["latenciesNs"], deadlines)) if latency > due]
    return dict(stats=times, units=uint(data["workUnits"], True), intervalNs=uint(data["elapsedNs"], True),
                missedIds=sorted(misses))


def paired(solo, other):
    require(other["units"] == solo["units"] and other["units"]*solo["intervalNs"] >= solo["units"]*other["intervalNs"] and
            other["stats"]["p95"] <= solo["stats"]["p95"] and other["stats"]["p99"] <= solo["stats"]["p99"]
            and set(other["missedIds"]) <= set(solo["missedIds"]), "PALW degraded or additional deadline missed")


def market_latency(events, expected, threshold):
    summary = {}
    db = []
    for op, samples in exact(events, OPERATIONS).items():
        require(type(samples) is list and len(samples) == expected[op], f"missing {op} events")
        durations, propagation, inclusion = [], [], []
        for event in samples:
            require(type(event) is list and len(event) == 5, "invalid timing")
            start, write, visible, wire, wait = map(uint, event)
            require(start <= write <= visible and start < visible, "non-monotonic DB interval")
            durations.append(visible-start)
            db.append(visible-write)
            propagation.append(wire)
            inclusion.append(wait)
        stats = percentile(durations)
        require(stats["p95"] <= threshold["p95Ns"] and stats["p99"] <= threshold["p99Ns"], f"{op} latency")
        summary[op] = dict(processNs=stats, propagationNs=percentile(propagation), inclusionNs=percentile(inclusion))
    summary["dbNs"] = percentile(db)
    require(summary["dbNs"]["p95"] <= threshold["dbP95Ns"] and summary["dbNs"]["p99"] <= threshold["dbP99Ns"],
            "DB latency")
    return summary


def trial(plan, spec, host, condition, row, evidence):
    outcome = {}
    final = None
    for arm in ARMS:
        run = row["arms"][arm]
        raw_hash = sha(run["traceSha256"])
        require(raw_hash not in evidence, "reused trial evidence")
        evidence.add(raw_hash)
        require(run["session"] == plan["session"] and run["arm"] == arm and
                run["temperature"] == row["temperature"] and uint(run["repeat"]) == row["repeat"] and
                run["condition"] == condition and run["methodSha256"] == plan["methodSha256"] and
                run["contractSha256"] == plan["contractSha256"] and
                run["standardSha256"] == plan["standardSha256"] and
                run["candidateSha256"] == plan["candidateSha256"] and
                run["workloadSha256"] == spec["workloadSha256"] and run["host"] == host,
                "different workload, candidate or hardware")
        performance = palw(run["palw"], spec["palwDeadlinesNs"])
        require(performance["units"] == spec["palwWorkUnits"], "PALW work differs from fixed input")
        limits = plan["thresholds"]
        metrics = counts(run["metrics"], ("cpuNs", "rssBytes", "verifications", "dbWriteBytes"))
        require(all(n <= limits[k] for k, n in metrics.items()) and metrics["cpuNs"] and
                0 < metrics["rssBytes"] <= plan["standard"]["ramBytes"], "process thresholds")
        outcome[arm] = dict(traceSha256=raw_hash, metrics=metrics, palw=performance)
        if arm == "solo":
            continue
        paired(outcome["solo"]["palw"], performance)
        require(metrics["dbWriteBytes"] > 0 and metrics["verifications"] > 0, "no durable or verified work")
        require(run["historySha256"] == spec["historySha256"] and
                uint(run["historyBlocks"]) == spec["historyBlocks"], "different input history")
        require(uint(run["expired"]) == uint(run["unexplainedStops"]) == 0, "expiry or unexpected halt")
        backlog = run["backlog"]
        require(type(backlog) is list and len(backlog) == spec["counts"]["clear"] and
                all(uint(n) == 0 for n in backlog), "undrained round or missing backlog record")
        latency = market_latency(run["events"], spec["counts"], limits)
        peak = resources(run, plan["standard"])
        probe(condition, spec, run, peak)
        require(names(run["fulfilments"], True) == names(run["restoredFulfilments"], True) ==
                set(spec["fulfilments"]), "external effects mismatch")
        roots = check_roots(run["roots"])
        require(check_roots(run["restoredRoots"]) == roots, "root or accounting changed on recovery")
        # Reference and optimized include price, allocation, rounding,
        # refunds, asset reservation, index rebuild and individual deltas.
        semantics = dict(roots=roots, resultSha256=sha(run["resultSha256"]),
                         fulfilments=sorted(run["fulfilments"]),
                         rebuiltIndexSha256=sha(run["rebuiltIndexSha256"]),
                         logicalVerifications=uint(run["logicalVerifications"], True))
        if condition in ("maxReorg", "dualBranch", "reorg"):
            previous = check_roots(run["oldRoots"])
            require(previous == check_roots(run["rolledBackRoots"]) and previous["block"] != roots["block"],
                    "previous selected branch was not restored")
            semantics["oldRoots"] = previous
        require(run["indexSha256"] == semantics["rebuiltIndexSha256"], "index differs from order originals")
        require(final is None or semantics == final, "reference and optimized outcomes differ")
        final = semantics
        outcome[arm].update(latency=latency, peaks=peak, changedBlocks=run["changedBlocks"],
                            offered=run["offered"], replacement=run.get("replacement"),
                            ram=run["ram"], disk=run["disk"], restore=run["restore"], stop=run["stop"],
                            ramOther=run["ramOther"], diskOther=run["diskOther"], peers=run["peers"],
                            services=run["services"], ioBytesPerSecond=run["ioBytesPerSecond"],
                            externalCount=len(run["fulfilments"]), backlog=backlog)
    ref, fast = [outcome[a]["latency"]["clear"]["processNs"]["p99"] for a in ("reference", "optimized")]
    require(fast < ref, "optimized closing p99 did not improve")
    return outcome, final


def reconcile(plan_bytes, pinned, lines):
    require(digest(plan_bytes) == sha(pinned), "predeclared plan was changed")
    plan = decode(plan_bytes)
    hosts, repeats, conditions = plan_grid(plan)
    seen, evidence, outcomes, summaries = set(), set(), {}, []
    observations = hashlib.sha256()
    for line_number, raw in enumerate(lines, 1):
        observations.update(raw)
        row = decode(raw)
        key = (text(row["host"]), text(row["condition"]), text(row["temperature"]), uint(row["repeat"]))
        host, label, temperature, repeat = key
        require(key not in seen and host in hosts and label in conditions and
                temperature in ("cold", "warm") and 1 <= repeat <= repeats, f"unknown or duplicate trial {key}")
        seen.add(key)
        require(row["session"] == plan["session"] and row["planSha256"] == pinned, f"mixed sessions {key}")
        exact(row["arms"], ARMS)
        try:
            report, result = trial(plan, conditions[label], host, label, row, evidence)
            require(outcomes.setdefault(label, result) == result, "four-host or repeated outcome mismatch")
        except (KeyError, TypeError, ValueError, OverflowError) as exc:
            raise ValueError(f"line {line_number}, trial {key}: {exc}") from exc
        summaries.append(dict(host=host, condition=label, temperature=temperature, repeat=repeat, arms=report))
    # Every member is within the grid and unique. Avoid materialising a
    # Cartesian product from an arbitrary repetition count.
    require(len(seen) == len(hosts)*len(conditions)*2*repeats, "incomplete measurement grid")
    return dict(result="MATCHED_MEASUREMENTS_ONLY", session=plan["session"], profile=PROFILE,
                planSha256=pinned, observationsSha256=observations.hexdigest(),
                trials=summaries, outcomes=outcomes, count=len(summaries))


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("plan", type=Path)
    cli.add_argument("pinned_sha256")
    cli.add_argument("observations", type=Path)
    args = cli.parse_args()
    try:
        with args.observations.open("rb") as observations:
            result = reconcile(args.plan.read_bytes(), args.pinned_sha256, observations)
    except (OSError, KeyError, TypeError, ValueError, OverflowError, RecursionError) as error:
        result = dict(result="HOLD", error=str(error))
    print(json.dumps(result, sort_keys=True, allow_nan=False))
    return int(result["result"] == "HOLD")


if __name__ == "__main__":
    raise SystemExit(main())
