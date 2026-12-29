#!/usr/bin/env python3
"""Offline RFC-0018 §11.1.1 measurement reconciliation. Never activates a profile."""
import argparse
import hashlib
import json
import os
import stat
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


class EvidenceFiles:
    """Read a frozen local evidence export, never follow an input URL or launch anything."""
    def __init__(self, directory):
        require(directory is not None, "missing raw evidence directory")
        self.directory = Path(directory)
        self.checked = set()

    def read(self, name, parsed=False, *, binary=False, max_bytes=None):
        key = sha(name)
        if key in self.checked and not parsed and not binary and max_bytes is None:
            return
        path = self.directory / key
        require(stat.S_ISREG(path.lstat().st_mode), f"nonregular evidence {key}")
        flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
        actual, data = hashlib.sha256(), bytearray()
        with os.fdopen(os.open(path, flags), "rb") as source:
            start = os.fstat(source.fileno())
            require(stat.S_ISREG(start.st_mode) and start.st_size > 0, f"empty evidence {key}")
            if max_bytes is not None:
                require(start.st_size <= max_bytes, "oversized evidence")
            read_size = 1 << 20 if max_bytes is None else min(1 << 20, max_bytes + 1)
            consumed = 0
            for chunk in iter(lambda: source.read(read_size), b""):
                consumed += len(chunk)
                require(max_bytes is None or consumed <= max_bytes, "oversized evidence")
                actual.update(chunk)
                if parsed or binary:
                    data.extend(chunk)
            end = path.lstat()
            require(os.path.samestat(start, end) and start.st_mtime_ns == end.st_mtime_ns and
                    start.st_size == end.st_size and actual.hexdigest() == key, f"changed evidence {key}")
        self.checked.add(key)
        if binary:
            return bytes(data)
        if parsed:
            return decode(data)

    def plan(self, plan):
        for key in ("candidateSha256", "contractSha256", "methodSha256"):
            self.read(plan[key])
        self.read(plan["standard"]["dbSha256"])
        for spec in plan["conditions"].values():
            for key in ("workloadSha256", "historySha256", "blockingConditionSha256", "capacityAnalysisSha256"):
                if key in spec:
                    self.read(spec[key])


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
        uint(spec["sampleCount"], True)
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
    for key in ("openedDaa", "historySha256", "historyBlocks", "fulfilments"):
        require(cases["pruned"][key] == cases["archival"][key], "IBD comparison needs the same selected history")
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
    io = ops = starts = 0
    require(type(replay["segments"]) is list and replay["segments"], "missing restore segments")
    for i, segment in enumerate(replay["segments"]):
        require(uint(segment["ordinal"]) == i and text(segment["generation"]) == text(replay["generation"]),
                "split or reordered restore generation")
        io += uint(segment["readBytes"]) + uint(segment["writtenBytes"])
        work = counts(segment["ops"], OPS)
        if not i:
            require(work["historyStarts"] > 0, "missing history start")
        starts += work["historyStarts"]
        ops += sum(work.values())
    require(0 < io == peak["max_io_bytes"] and ops == peak["max_replay_ops"], "replay totals reset")
    # read_market_window_v1 charges a history start and one archive
    # operation for each retained block, even an empty block.
    require(ops - starts >= peak["max_blocks"], "replay omits retained blocks")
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


def samples(condition, spec, run, trace, env):
    """A maximum on each axis separately is not a simultaneous witness."""
    series = trace["samples"]
    require(type(series) is list and len(series) == spec["sampleCount"], "missing resource samples")
    last, maxima, attained = -1, dict.fromkeys(AXES, 0), False
    host_keys = ("peers", "services", "ioBytesPerSecond")
    host = dict.fromkeys(host_keys, 0)
    # A busy miner somewhere in this arm is not evidence of overlap.
    # atNs and [start, visible) use the same trial-local monotonic clock.
    intervals = sorted((start, visible) for operation in OPERATIONS
                       for start, _, visible, _, _ in run["events"][operation])
    cursor = until = 0
    peak_witness = set()
    for i, point in enumerate(series):
        at = uint(point["atNs"])
        require(at > last and uint(point["ordinal"]) == i, "sample order or gap")
        last = at
        measured = counts(point["axes"], AXES)
        for k, n in measured.items():
            maxima[k] = max(maxima[k], n)
        for unit, capacity in (("ram", "ramBytes"), ("disk", "diskBytes")):
            parts = counts(point[unit], COMPONENTS)
            other = counts(point[unit+"Other"], ("node", "materials", "court", "tb1", "mining"))
            amount = sum(parts.values())
            require(amount == measured["max_"+unit+"_bytes"] and amount + sum(other.values()) <= env[capacity],
                    "unreconciled concurrent host capacity")
            if parts == run[unit] and other == run[unit+"Other"]:
                peak_witness.add(unit)
        for key in host_keys:
            host[key] = max(host[key], uint(point[key]))
        while cursor < len(intervals) and intervals[cursor][0] <= at:
            until = max(until, intervals[cursor][1])
            cursor += 1
        active = names(point["active"], True)
        if at >= until or "palw" not in active:
            continue
        if condition == "simultaneousPeak":
            attained |= all(measured[k] >= n for k, n in spec["simultaneous"].items())
        elif condition == "ibdGcSnapshotPalw":
            attained |= {"ibd", "gc", "snapshot"} <= active and all(
                point["ram"][k] + point["disk"][k] > 0 for k in ("ibd", "snapshot"))
        elif condition == "dualBranch":
            attained |= all(point["ram"][k] + point["disk"][k] > 0 for k in ("oldBranch", "newBranch"))
        else:
            attained = True
    require(maxima == run["peaks"] and all(host[k] == run[k] for k in host) and
            peak_witness == {"ram", "disk"}, "sample peaks differ from report")
    require(attained, "no simultaneous sample for required market and PALW load")
    return len(series)


def gc_capacity(files, refs, genesis, releases):
    """Compare the ordinary managed archive Plan to its camelCase GcReceipt."""
    plan = files.read(refs["planSha256"], True, max_bytes=65_536)
    done = files.read(refs["receiptSha256"], True, max_bytes=65_536)
    exact(plan, ("version", "genesis", "claim", "inventory_digest", "release_id", "rollback_floor", "copies", "volumes"))
    exact(done, ("version", "genesis", "claim", "inventoryDigest", "releaseId", "rollbackFloor", "selectedStateRoot",
                 "finalizedStateRoot", "removedPaths", "allocatedBytesBefore", "observedFreeBytesIncrease",
                 "retainedGcJournalBytes", "volumes", "physicalGcDone", "completedWallMs"))
    require(uint(plan["version"]) == uint(done["version"]) == 1 and
            plan["genesis"] == done["genesis"] == genesis and done["physicalGcDone"] is True,
            "wrong network or missing physical GC observation")
    for key, target in (("claim", "claim"), ("release_id", "releaseId"), ("inventory_digest", "inventoryDigest"),
                        ("rollback_floor", "rollbackFloor")):
        require(re.fullmatch("[0-9a-f]{128}", text(plan[key])) and plan[key] == done[target], "different GC plan")
    for key in ("selectedStateRoot", "finalizedStateRoot"):
        require(re.fullmatch("[0-9a-f]{128}", text(done[key])) and int(done[key], 16), "missing GC observation root")
    uint(done["completedWallMs"], True)
    sealed = files.read(refs["inventorySha256"], binary=True, max_bytes=4096)
    require(len(sealed) <= 4096 and hashlib.blake2b(sealed).hexdigest() == plan["inventory_digest"],
            "GC inventory differs from release")
    inventory = exact(decode(sealed), ("version", "genesis", "claim", "entries"))
    require(uint(inventory["version"]) == 1 and inventory["genesis"] == genesis and
            inventory["claim"] == plan["claim"] and type(inventory["entries"]) is list and
            1 <= len(inventory["entries"]) <= 3, "GC inventory identity")
    claim = plan["claim"]
    entries, aliases = {}, {}
    for entry in inventory["entries"]:
        exact(entry, ("name", "bytes", "digest", "duty_journal") if "duty_journal" in entry else ("name", "bytes", "digest"))
        name = text(entry["name"])
        require(name in (f"original-{claim}.tiles", f"original-{claim}.jsonl", f"panel-{claim}.jsonl") and
                name not in entries and uint(entry["bytes"], True) and
                re.fullmatch("[0-9a-fA-F]{128}", text(entry["digest"])), "GC inventory entry")
        entries[name] = entry
        if name == f"panel-{claim}.jsonl":
            alias = text(entry["duty_journal"])
            require(re.fullmatch(r"g14-[0-9a-f]{128}\.jsonl", alias), "GC duty alias")
            aliases[alias] = dict(entry, name=alias)
        else:
            require(entry.get("duty_journal") is None, "unexpected GC alias")
    # Padding or object field order may differ without making a new release.
    fingerprint = digest(json.dumps(done, sort_keys=True).encode())
    require(fingerprint not in releases, "GC observation reused")
    copies, volumes = plan["copies"], plan["volumes"]
    require(type(copies) is list and 1 <= len(copies) == uint(done["removedPaths"]) <= 7 and
            type(volumes) is list and type(done["volumes"]) is list and
            1 <= len(volumes) == len(done["volumes"]) <= 2, "missing GC extents")
    locations = {}
    for volume in volumes:
        exact(volume, ("device", "location", "available_before"))
        side = text(volume["location"])
        require(side in ("Hot", "Cold") and side not in locations, "invalid GC volume location")
        locations[side] = uint(volume["device"])
    # One volume covers both directories. With separate devices Hot may be empty.
    if len(volumes) == 1:
        locations = dict.fromkeys(("Hot", "Cold"), volumes[0]["device"])
    unique, contents, paths, logical = {}, {}, set(), 0
    for record in copies:
        exact(record, ("location", "entry", "device", "inode", "allocated_bytes"))
        path = (record["location"], text(record["entry"]["name"]))
        require(path[0] in ("Hot", "Cold") and path not in paths, "repeated GC path")
        expected = entries.get(path[1]) or (aliases.get(path[1]) if path[0] == "Hot" else None)
        require(expected is not None and expected == record["entry"] and uint(record["entry"]["bytes"], True),
                "copy outside sealed GC inventory")
        logical += expected["bytes"]
        paths.add(path)
        inode = uint(record["device"]), uint(record["inode"])
        require(locations[path[0]] == inode[0], "GC copy on wrong volume")
        content = (expected["bytes"], expected["digest"].lower())
        require(contents.setdefault(inode, content) == content, "shared GC inode contents differ")
        size = uint(record["allocated_bytes"])
        require(unique.setdefault(inode, size) == size, "shared allocation differs")
    require(all(("Cold", name) in paths for name in entries), "missing cold archive copy")
    devices, released, overhead = set(), 0, 0
    for before, sample in zip(volumes, done["volumes"]):
        exact(sample, ("device", "availableBefore", "availableAfter", "payloadAllocatedBytes", "observedFreeBytesIncrease",
                       "retainedGcJournalBytes", "physicalGcDone"))
        device = uint(before["device"])
        start = uint(before["available_before"])
        require(device not in devices and device == uint(sample["device"]) and
                start == uint(sample["availableBefore"]), "GC volume changed")
        devices.add(device)
        payload = sum(size for (dev, _), size in unique.items() if device == dev)
        journal = uint(sample["retainedGcJournalBytes"])
        freed = max(0, uint(sample["availableAfter"]) - start)
        require(payload == uint(sample["payloadAllocatedBytes"]) and
                freed == uint(sample["observedFreeBytesIncrease"]) and sample["physicalGcDone"] is True and
                (not payload or (freed > 0 and freed + journal >= payload)), "unconfirmed physical reclamation")
        released += freed
        overhead += journal
    require(devices == set(locations.values()) and
            sum(unique.values()) == uint(done["allocatedBytesBefore"], True) and
            overhead == uint(done["retainedGcJournalBytes"]) and released == uint(done["observedFreeBytesIncrease"]),
            "inconsistent GC totals")
    releases.add(fingerprint)
    return dict(receiptSha256=refs["receiptSha256"], logicalPathBytes=logical, allocatedBytes=done["allocatedBytesBefore"],
                retainedJournalBytes=overhead, observedFreeIncrease=released)


def raw_trial(files, plan, row, summary, result, releases):
    condition = row["condition"]
    pending = None
    for arm, run in row["arms"].items():
        trace = files.read(run["traceSha256"], True)
        record = {k: v for k, v in run.items() if k != "traceSha256"}
        require(trace["planSha256"] == row["planSha256"] and
                json.dumps(trace["record"], sort_keys=True) == json.dumps(record, sort_keys=True),
                "raw arm differs from reported trial")
        if arm == "solo":
            continue
        for key in ("resultSha256", "indexSha256", "rebuiltIndexSha256"):
            files.read(run[key])
        if run["stop"] is not None:
            files.read(run["stop"]["recheckSha256"])
        summary[arm]["sampleCount"] = samples(condition, plan["conditions"][condition], run, trace, plan["standard"])
        if condition == "ibdGcSnapshotPalw":
            summary[arm]["gc"] = gc_capacity(files, trace["gc"], plan["genesis"], releases)
        if condition in ("pruned", "archival"):
            recovery = trace["recovery"]
            current = sha(recovery["pendingSha256"])
            require(recovery["mode"] == condition and recovery["generation"] == run["restore"]["generation"]
                    and current == recovery["restoredPendingSha256"] and pending in (None, current),
                    "IBD obligations or generation changed")
            files.read(current)
            pending = current
    if pending:
        result["pendingSha256"] = pending


def reconcile(plan_bytes, pinned, lines, evidence_dir=None):
    require(digest(plan_bytes) == sha(pinned), "predeclared plan was changed")
    plan = decode(plan_bytes)
    hosts, repeats, conditions = plan_grid(plan)
    files = EvidenceFiles(evidence_dir)
    files.plan(plan)
    seen, evidence, outcomes, summaries = set(), set(), {}, []
    releases = set()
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
            raw_trial(files, plan, row, report, result, releases)
            require(outcomes.setdefault(label, result) == result, "four-host or repeated outcome mismatch")
        except (KeyError, TypeError, ValueError, OverflowError) as exc:
            raise ValueError(f"line {line_number}, trial {key}: {exc}") from exc
        summaries.append(dict(host=host, condition=label, temperature=temperature, repeat=repeat, arms=report))
    # Every member is within the grid and unique. Avoid materialising a
    # Cartesian product from an arbitrary repetition count.
    require(len(seen) == len(hosts)*len(conditions)*2*repeats, "incomplete measurement grid")
    require(outcomes["pruned"] == outcomes["archival"], "different Pruned/Archival restored outcomes")
    return dict(verifiedFiles=len(files.checked), result="MATCHED_MEASUREMENTS_ONLY", session=plan["session"], profile=PROFILE,
                planSha256=pinned, observationsSha256=observations.hexdigest(),
                trials=summaries, outcomes=outcomes, count=len(summaries))


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("plan", type=Path)
    cli.add_argument("pinned_sha256")
    cli.add_argument("observations", type=Path)
    cli.add_argument("--evidence", type=Path, help="directory of original files named by lowercase SHA-256")
    args = cli.parse_args()
    try:
        with args.observations.open("rb") as observations:
            result = reconcile(args.plan.read_bytes(), args.pinned_sha256, observations, args.evidence)
    except (OSError, KeyError, TypeError, ValueError, OverflowError, RecursionError, MemoryError) as error:
        result = dict(result="HOLD", error=str(error))
    print(json.dumps(result, sort_keys=True, allow_nan=False))
    return int(result["result"] == "HOLD")


if __name__ == "__main__":
    raise SystemExit(main())
