"""Offline RFC-0012 §12.2 arithmetic and evidence reconciliation. No activation.

The pinned plan, observation file and two independent reviews must be authenticated
by the release process. This tool cannot establish the real-world control graph,
sampling independence or completeness of an upper bound.
"""
import argparse
import hashlib
import itertools
import json
import math
from pathlib import Path

PPM = 1_000_000
AXES = ("violations", "roles", "coalitions", "resources", "currencies")
STEPS = ("detected", "includedOnTime", "adjudicated", "collected", "attributed")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def amount(value):
    require(type(value) is int and value >= 0, "missing or invalid amount")
    return value


def identity(name):
    require(isinstance(name, str) and name.strip() == name and name, "empty identity")
    return name


def distinct(names):
    require(type(names) is list and names and len(set(map(identity, names))) == len(names),
            "missing or repeated identity")
    return names


def lower_ppm(n, k, partitions):
    """Largest grid point whose binomial upper tail is <= 1/(20D)."""
    require(0 <= amount(k) <= amount(n) and amount(partitions) > 0, "invalid sample size")
    if not k:
        return 0
    scale = PPM ** n
    multiplier = 20 * partitions

    def below(p):
        q = PPM - p
        # Use the shorter tail. All divisions are exact on the term, not on
        # a probability. Midpoints are strictly between zero and one.
        if n - k + 1 <= k:
            term = p ** n
            total = term
            for i in range(n, k, -1):
                if total * multiplier > scale:
                    return False
                term = term * i * q // ((n - i + 1) * p)
                total += term
            return total * multiplier <= scale
        term = q ** n
        total = term
        for i in range(1, k):
            term = term * (n - i + 1) * p // (i * q)
            total += term
        return (scale - total) * multiplier <= scale

    lo, hi = 0, PPM
    while hi - lo > 1:
        p = (lo + hi) // 2
        if below(p):
            lo = p
        else:
            hi = p
    return lo


def control(plan):
    require(plan["completeControlEvidence"] is True and plan["stricterConditionsMet"] is True,
            "unresolved control or source-contract conditions")
    names = distinct(plan["actors"])
    parent = {n: n for n in names}

    def root(n):
        while parent[n] != n:
            parent[n] = parent[parent[n]]
            n = parent[n]
        return n

    edges = plan["commonControl"]
    require(type(edges) is list, "missing control relationships")
    for edge in edges:
        require(type(edge) is list and len(edge) == 2, "invalid control relationship")
        left, right = map(identity, edge)
        parent[root(left)] = root(right)

    def groups(field):
        return set(map(root, distinct(plan[field])))

    miner, panel, gate = groups("miner"), groups("g14"), groups("gateC")
    q = amount(plan["quorum"])
    require(q > 0 and len(gate) >= q and not (miner & panel or miner & gate or panel & gate),
            "overlapping roles or insufficient independent seats")
    duties = miner | panel | gate | groups("operators")
    observers = groups("capableMonitors") - duties
    participants = set()
    for coalition in distinct(plan["coalitions"]):
        removed = set(map(root, distinct(plan["members"][coalition])))
        participants.update(removed)
        require(len(observers - removed) >= 2, "insufficient independent monitors after exclusion")
    return root, duties | observers | participants | groups("developers")


def economic_line(row, ppm):
    s = amount(row["minimumRecovered"])
    net = amount(row["principal"]) - sum(amount(row[k]) for k in
        ("seniorClaims", "parallelClaims", "sharedPrincipal", "uncollectable"))
    require(0 < s <= net, "recovery exceeds executable principal")
    remitted = (2 * s + 4) // 5 + amount(row["otherReturns"])
    r = amount(row["returnUpper"])
    require(remitted <= r < s, "understated return or nonpositive net loss")
    gains = sum(amount(row[k]) for k in ("reward", "doubleUse", "external", "market", "censorship"))
    saved = amount(row["savedCosts"])
    limit = (ppm * (s - r) - 1) // PPM - saved
    return dict(S=s, R=r, G=gains, C=saved, maximumGain=limit, positiveMargin=gains <= limit)


def unique(rows):
    require(type(rows) is list, "invalid strata")
    indexed = {}
    for row in rows:
        require(type(row["group"]) is list and len(row["group"]) == len(AXES), "invalid group")
        key = tuple(map(identity, row["group"]))
        require(key not in indexed, "duplicate stratum")
        indexed[key] = row
    return indexed


def calculate(plan, observations):
    root, restricted = control(plan)
    for field in ("network", "genesis", "candidate", "profile", "implementation", "period",
                  "limitsDigest", "feesDigest", "controlDigest", "samplingDigest"):
        identity(plan[field])
    require(plan["profile"] == "GC2CRT03", "wrong Court contract")
    dimensions = [distinct(plan[key]) for key in AXES]
    # §12.2 defines D on four axes. Repeat that grid per currency without conversion.
    d = math.prod(map(len, dimensions[:-1]))
    expected_rows = d * len(dimensions[-1])
    bounds = unique(plan["bounds"])
    samples = unique(observations)
    require(len(bounds) == len(samples) == expected_rows and bounds.keys() == samples.keys(), "incomplete predeclared grid")
    report = []
    causes, draws = set(), set()
    # A trial can have separate returns and collectible principal in
    # different currencies. Its draw, root cause and four sampling axes
    # must still name the same original event in every such projection.
    cause_origins, draw_origins = {}, {}
    for key in itertools.product(*dimensions):
        b, sample = bounds[key], samples[key]
        require(b["boundsComplete"] is True and b["disjointAccounting"] is True and
                sample["representative"] is True and sample["independent"] is True, "unsupported estimates or sampling")
        identity(b["boundsDigest"])
        ids = distinct(b["draws"])
        require(len(ids) >= 100, "fewer than 100 original trials")
        trials = sample["trials"]
        require(type(trials) is list and len(trials) == len(ids), "missing trial record")
        checks = []
        for trial, expected in zip(trials, ids):
            require(type(trial) is dict, "invalid trial record")
            cause = identity(trial["cause"])
            currency = key[-1]
            require((currency, cause) not in causes and (currency, expected) not in draws
                    and trial["draw"] == expected, "repeated cause or substituted sample")
            axes = key[:-1]
            require(cause_origins.setdefault(cause, (axes, expected)) == (axes, expected)
                    and draw_origins.setdefault(expected, (axes, cause)) == (axes, cause),
                    "currency changed a draw, cause or sampling stratum")
            causes.add((currency, cause))
            draws.add((currency, expected))
            failed = [step for step in STEPS if trial.get(step) is not True]
            if trial.get("actualRecovery") is None or amount(trial["actualRecovery"]) < amount(b["minimumRecovered"]):
                failed.append("insufficientRecovery")
            checks.append(dict(draw=expected, cause=cause, evidence=identity(trial["evidence"]), failures=failed))
        n = len(checks)
        k = sum(not c["failures"] for c in checks)
        ppm = lower_ppm(n, k, d)
        line = economic_line(b, ppm)
        report.append(dict(group=list(key), n=n, k=k, pPpm=ppm, trials=checks, **line,
                           eligible=ppm >= 900_000 and line["positiveMargin"]))
    return report, root, restricted


def digest(data):
    return hashlib.sha256(data).hexdigest()


def decode(data):
    def fields(pairs):
        record = dict(pairs)
        require(len(record) == len(pairs), "duplicate field")
        return record
    return json.loads(data, object_pairs_hook=fields, parse_constant=lambda _: amount(None), parse_float=lambda _: amount(None))


def compare(plan_bytes, pinned, observation_bytes, reviews):
    require(digest(plan_bytes) == pinned, "plan differs from predeclared digest")
    plan = decode(plan_bytes)
    report, root, restricted = calculate(plan, decode(observation_bytes))
    encoded = json.dumps(report, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()
    scope = dict(planSha256=pinned, observationsSha256=digest(observation_bytes), resultSha256=digest(encoded))
    reviewers = set()
    for review in reviews:
        who = root(identity(review["actor"]))
        require(who not in reviewers | restricted and review["independentlyRecomputed"] is True and
                all(review[name] == value for name, value in scope.items()), "unmatched or dependent review")
        reviewers.add(who)
    disposition = "HOLD"
    if len(reviewers) == 2 and all(row["eligible"] for row in report):
        disposition = "MATCHED_ARITHMETIC_ONLY"
    return dict(**scope, plan=plan, strata=report, reviews=reviews, result=disposition)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("plan", type=Path)
    cli.add_argument("pinned_sha256")
    cli.add_argument("observations", type=Path)
    cli.add_argument("reviews", nargs="*", type=Path)
    args = cli.parse_args()
    try:
        require(len(args.reviews) in (0, 2), "supply zero or two reviews")
        result = compare(args.plan.read_bytes(), args.pinned_sha256, args.observations.read_bytes(),
                         [decode(path.read_bytes()) for path in args.reviews])
    except (OSError, KeyError, TypeError, ValueError, OverflowError, RecursionError) as error:
        result = dict(result="HOLD", error=str(error))
    print(json.dumps(result, sort_keys=True, ensure_ascii=False, allow_nan=False))
    return int(result["result"] == "HOLD")


if __name__ == "__main__":
    raise SystemExit(main())
