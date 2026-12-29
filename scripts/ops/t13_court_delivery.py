#!/usr/bin/env python3
"""Read-only R67/R74 join over a single isolated session. No node or DB access.

Set MISAKA_T13_COURT_READBACK_CLAIM to the same retained claim on the
provider and both receivers before ordinary restore/IBD. Keep unedited logs
and JSON under their lowercase SHA256 in DIR. Run this file with DIR INDEX_SHA.
INDEX is a JSON object mapping each role below and 'plan' to one file digest.
The separately retained session plan pins genesis/profile/claim/job/offer,
child, providerTip, providerRead (served/cold), pruningStart (the actual
pre-GC2 import point, null for body-only catch-up), checkpoint,
deliveryJob (template/ordinal), inventory (shared BLAKE2b-256) and
bounds (jobTokens, evidenceBytes, sourceBodyBytes, maxPositionTiles, split
with cases, witnessBytes, chunkBytes, minFeePerPart; latestFilingDaa from
the original service placement). Use actual profile limits.

* served, pruned, archival, prunedRestart, archivalRestart: provider,
  one Pruned replay, archival body sync and both subsequent cold start logs.
* warmPruned, warmArchival, coldPruned, coldArchival: misaka palw gc2-sync
  --json, each Pruned using --compare-archival with the same-cut Archival file.
* warmCourt, prunedCourt, archivalCourt: getPalwCourtState JSON at that cut.
* interrupted, resumed: palw-evidence delivery-job-usage JOB FILE... at
  failure and after the delivery window; collected: delivery-collect PERIODS FILE...

Use original exports, never edit counters or replay a shortened contract.
A join covers retained evidence only. It cannot certify provider independence,
dispute correctness, physical release, a public deployment or payment.
"""
import argparse
import json
import re
from collections import Counter
from testnet12_ibd_trace import proof_receipt
from t13_market_measurements import EvidenceFiles, decode, require, sha, text, uint

MARK = "T13_COURT_READBACK "
ROOTS = ("network", "genesis", "profile", "tip", "secureHead", "confirmedHead",
         "certifiedIndex", "effectiveOrder", "virtualBinding", "palw", "utxo", "evm")
LIMITS = ("jobTokens", "evidenceBytes", "sourceBodyBytes", "maxPositionTiles")
LOGS = ("served", "pruned", "archival", "prunedRestart", "archivalRestart")
SNAPS = ("warmPruned", "warmArchival", "coldPruned", "coldArchival")
COURT = ("warmCourt", "prunedCourt", "archivalCourt")


def identity(value, zero=False):
    require(re.fullmatch("[a-f0-9]{128}", text(value)) and (zero or value != "0" * 128), "identity")
    return value


def same(left, right):
    # JSON true must not compare equal to counter 1.
    return json.dumps(left, sort_keys=True) == json.dumps(right, sort_keys=True)


def sample(log, stage, tip=None):
    rows = []
    for number, line in enumerate(log.splitlines()):
        if MARK not in line:
            continue
        record = decode(line.split(MARK, 1)[1])
        if record.pop("stage") == stage and (tip is None or record["tip"] == tip):
            rows.append((number, record))
    require(rows and all(same(row, rows[0][1]) for _, row in rows), "ambiguous readback")
    return rows[0]


def publication(doc, archival):
    pub = doc["publication"]
    require(uint(doc["version"]) == 1 and pub["profileFault"] is False and doc["archival"] is archival and doc["phase"] == "published" and doc["resume"] == "none"
            and doc["creditPublicationPending"] is False and doc["target"] is None
            and doc["holdReason"] is None and doc["materialRecovery"]["held"] is False
            and uint(doc["materialRecovery"]["missingOnPage"]) == 0 and doc["materialRecovery"]["reason"] is None
            and doc["checkpoint"]["audited"] is True and doc["checkpoint"]["profile"] == pub["profile"]
            and doc["stable"] is True and doc["anticoneSynced"] is True
            and doc["utxosStarted"] is False and doc["utxosImported"] is False, "publication held")
    uint(pub["generation"], True)
    daa = uint(doc["virtualDaa"])
    if not archival:
        cmp = doc["comparison"]
        require(cmp["result"] == "equal" and cmp["differentFields"] == []
                and cmp["archivalTip"] == pub["tip"] and uint(cmp["archivalVirtualDaa"]) == daa, "comparison")
    return daa, {key: identity(pub[key], key == "evm") for key in ROOTS}


def transport(logs, plan, docs):
    cuts = [publication(docs[k], k.endswith("Archival")) for k in SNAPS]
    require(len(set(logs.values())) == len(LOGS) and cuts.count(cuts[0]) == len(cuts), "mixed views")
    _, pub = cuts[0]
    # Active GC2 ledgers cannot be replaced with a downloaded pruning
    # point. A proof, when used, imports only the pinned predecessor or
    # earlier. The Original must then arrive through ordinary body sync.
    require(all(identity(docs[k]["checkpoint"]["block"]) == plan["checkpoint"] for k in SNAPS), "checkpoint")
    require(plan["providerRead"] in ("cold", "served"), "unverified provider")
    _, provider = sample(logs["served"], plan["providerRead"], identity(plan["providerTip"]))
    pruned = logs["pruned"]
    peer = None
    if plan["pruningStart"] is not None:
        point = identity(plan["pruningStart"])
        proof_receipt(pruned)
        start = "Starting IBD with headers proof with peer "
        peer = text(pruned.split(start, 1)[1].splitlines()[0])
        before, matched, pruned = pruned.partition(f"completed successfully from {peer}. Committed staging consensus.")
        require(matched and "imported PALW state and validated class material for pruning point " + point in before,
                "predecessor was not imported")
    else:
        require("Starting IBD with headers proof" not in pruned, "unexpected import")
    cold = [sample(logs[k], "cold")[1] for k in LOGS[-2:]]
    require(same(*cold) and same(provider["contract"], cold[0]["contract"]), "changed selected contract")
    row, c = cold[0], provider["contract"]
    for r in (row, provider):
        require(uint(r["schema"]) == 1 and r["profile"] == pub["profile"] == plan["profile"]
                and r["genesis"] == pub["genesis"] == plan["genesis"], "wrong profile")
        identity(r["tip"])
        identity(r["palw"])
    require(row["tip"] == pub["tip"] and row["palw"] == pub["palw"]
            and uint(c["accepted"]) <= uint(provider["daa"]) <= uint(row["daa"])
            and (row["tip"] != provider["tip"] or same(row, provider)), "selected point")
    require(row["daa"] <= cuts[0][0] and isinstance(row["status"]["refutation"], bool)
            and row["status"]["outcome"] in ("Pending", "Unverified", "ReplayVerified", "Refuted"), "missing outcome")
    uint(c["slot"])
    require(c["accepted"] <= uint(c["hardUntil"]) < uint(c["deadline"]) <= uint(c["materialUntil"])
            and uint(c["liabilityUntil"]) >= c["deadline"] - 1, "original window")
    for k in ("claim", "job", "offer"):
        require(identity(c[k]) == plan[k], "other job")
    for k in ("origin", "close", "registration", "reservation", "workKey"):
        identity(c[k])
    require(len(c["roots"]) == len(c["counts"]) == 4, "four roots")
    for root, count in zip(c["roots"], c["counts"]):
        identity(root)
        uint(count, True)
    for log, expected in ((logs["archival"], None), (pruned, peer)):
        bodies = re.finditer(r"IBD: [1-9]\d* missing block bodies to sync from peer (.+?) "
                             r"\(header sync complete; first ([0-9a-f]{128}) DAA (\d+), last ([0-9a-f]{128}) DAA (\d+)\)", log)
        require("Committed staging consensus." not in log and any(
            (expected is None or expected == m[1]) and int(m[3]) <= c["accepted"] <= int(m[5])
            and f"IBD with peer {m[1]} completed successfully" in log[m.end():] for m in bodies), "body interval")
    return row


def court(row, docs, bounds):
    c, status = row["contract"], row["status"]
    require(c["courtV3"] is False, "dedicated progress cannot use paid split")
    p = c["split"]
    for k in (*LIMITS, "split"):
        require(same(c[k], bounds[k]), "not pinned maximum")
    for k in LIMITS:
        uint(c[k], True)
    for k in ("cases", "witnessBytes", "chunkBytes", "minFeePerPart"):
        uint(p[k], True)
    first = docs[COURT[0]]["winnerCourtContract"]
    for name in COURT:
        d = docs[name]
        require(d["kind"] == "palwCourtState" and d["claimId"] == c["claim"] and d["selectedBlock"] == row["tip"]
                and same(first, d["winnerCourtContract"]), "warm/cold mismatch")
    require(first["originalBlock"] == c["origin"] and first["closeBlock"] == c["close"]
            and first["registrationKey"] == c["registration"] and first["serviceReadError"] is None
            and uint(first["originalDeadlineExclusive"]) == c["deadline"], "different registration")
    clock = first["appliedClock"]
    require(uint(clock["noticeUntilInclusive"]) == uint(status["noticeUntil"]), "notice")
    for a, b in (("acceptedDaa", "accepted"), ("hardUntilInclusive", "hardUntil"), ("materialUntilInclusive", "materialUntil"),
                 ("liabilityUntilInclusive", "liabilityUntil"), ("reservedEvidenceBytes", "evidenceBytes"),
                 ("sourceBodyBytes", "sourceBodyBytes"), ("maxPositionTiles", "maxPositionTiles")):
        require(uint(clock[a]) == uint(c[b]), "deadline or reserve")
    for a, b in (("cases_per_claim", "cases"), ("witness_bytes", "witnessBytes"),
                 ("chunk_bytes", "chunkBytes"), ("min_fee_per_part", "minFeePerPart")):
        require(uint(first["paidSplitFilingPolicy"][a]) == p[b], "split policy")
    usage = first["paidSplitFilingUsage"]
    work = usage["protectedRemainder"]
    used, opened, unused = [uint(work[k]) for k in ("used", "open", "unused")]
    require(uint(usage["contractReservedBytes"], True) >= p["witnessBytes"] and 0 < used <= p["cases"] and opened <= used and unused + used == p["cases"]
            and status["splitOpen"] is (opened > 0) and uint(usage["openSlots"]) == opened
            and uint(usage["lifetimeSlotsUsed"]) == used and uint(usage["remainingSlots"]) == unused, "split slots")
    left = uint(work["openFragmentsLeft"])
    allowance = unused * ((p["witnessBytes"] + p["chunkBytes"] - 1) // p["chunkBytes"])
    require((left > 0) == (opened > 0) and uint(work["unusedFragmentAllowance"]) == allowance
            and uint(work["reservedFragmentTurnsLeft"]) == allowance + left
            and uint(work["reservedDecisionTurnsLeft"]) == opened + unused, "split allowance")
    completed = uint(work["maximumCompleted"], True)
    total = uint(work["maximumCases"], True)
    accepted = uint(work["maximumAcceptedBytes"], True)
    width = p["witnessBytes"]
    require(completed <= total <= used and completed * width <= accepted <= total * width
            and uint(work["maximumLastDaa"]) == uint(bounds["latestFilingDaa"]) <= row["daa"]
            and amount(work["maximumFinalFeesSompi"]) >= ((width + p["chunkBytes"] - 1) // p["chunkBytes"])
            * (p["minFeePerPart"] + 1), "maximum last part not observed")
    return {"maximumLastBlock": identity(work["maximumFinalBlock"]), "maximumCompleted": completed,
            "lastMaximumFeesSompi": work["maximumFinalFeesSompi"], "paidCases": used, "openCases": opened, "remainingParts": left, "retainedBytes": uint(work["retainedBodyBytes"]),
            "refutationObserved": status["refutation"] is True, "outcome": status["outcome"]}


def amount(value):
    require(re.fullmatch("0|[1-9][0-9]{0,38}", text(value)) and int(value) < 1 << 128, "byte counter")
    return int(value)


def indexed(doc, job):
    items = [r for r in doc["rows"] if r["duty"]["job"] == job]
    rows = {uint(r["index"]): r for r in items}
    require(rows and len(rows) == len(items), "duplicate row")
    return rows


def reservation(row):
    p = row["reservation"]
    used, left = uint(row["charged_attempts"]), uint(row["remaining_attempts"])
    attempts = uint(p["attempts"], True)
    size = uint(p["canonical_bytes"], True) + uint(p["framing_and_openings"])
    require(used + left == attempts and uint(row["unknown"]) == 0
            and used == uint(row["successful_calls"]) + uint(row["failed_attempts"])
            and amount(row["reserved_bytes"]) == size * used
            and amount(p["wire_allowance_bytes"]) == size * attempts, "reservation mismatch")
    require(uint(p["release_ms"]) < uint(p["end_ms"]) == uint(p["deadline_ms"]) - uint(p["tail_ms"]), "window")
    if used:
        require(p["release_ms"] <= uint(row["first_ms"]) <= uint(row["last_ms"]) < p["end_ms"], "late call")
    return used, left, size * attempts, size * used


def cumulative(row):
    layers = {}
    calls = failures = 0
    for measure in row["observed"]:
        layer = text(measure["layer"])
        require(layer in ("directory_object", "http1_stream", "curl_request_and_response", "archive_stream"), "layer")
        samples, failed = uint(measure["samples"], True), uint(measure["failed"])
        require(layer not in layers and uint(measure["incomplete"]) == 0 and uint(measure["above_plan"]) == 0 and failed <= samples, "sample")
        calls += samples
        failures += failed
        counts = tuple(amount(measure[k]) for k in
                       ("forward_bytes", "reverse_bytes", "repeat_forward_bytes", "repeat_reverse_bytes"))
        require(counts[2] <= counts[0] and counts[3] <= counts[1], "retry bytes")
        layers[layer] = (samples, failed, *counts)
    require((calls, failures) == (row["charged_attempts"], row["failed_attempts"]), "missing samples")
    return layers


def binding(r, c, plan, roles):
    duty = r["duty"]
    resident = r.get("resident")
    if resident is None:
        return None
    require(resident["genesis"] == plan["genesis"] and resident["offer"] == c["offer"]
            and identity(resident["child"]) == plan["child"] and resident["job"] == duty["job"]
            and resident["payment_confirmed"] is None, "native duty")
    sha(resident["binding"])
    span, lane = uint(resident["span"], True), uint(resident["lane"])
    s = resident["subject"]
    if lane == 2**32 - 1:
        require(s is None and duty["role"] == "producer", "producer")
        roles["producer"] = None
    else:
        require(identity(s["original"]) == c["claim"] and identity(s["work_key"]) == c["workKey"]
                and same(s["roots"], c["roots"]) and same(s["counts"], c["counts"]), "other original")
        if lane == 2**32 - 2:
            require(s["allocation"] is None and duty["role"] == "owner", "owner")
        else:
            require(lane < 2 * span and duty["role"] == f"review/{lane}", "reader")
            key = "g14" if lane < span else "gateC"
            roles.setdefault(key, set()).add(identity(s["allocation"]))
    return span


def axis_totals(closed):
    # Recompute endpoint and link traffic from ALL rows, including unrelated
    # work sharing the period. Projection to physical hosts must conserve both
    # totals and retry traffic on every measurement layer.
    expected = Counter()
    for r in closed["rows"]:
        for layer, (_, _, sent, received, repeated, returned) in cumulative(r).items():
            for k, site, size, retry in [("out", r["from"], sent, repeated), ("in", r["to"], sent, repeated),
                                         ("in", r["from"], received, returned), ("out", r["to"], received, returned),
                                         *(("link", x, sent+received, repeated+returned) for x in r["links"])]:
                expected[layer, k, site, False] += size
                expected[layer, k, site, True] += retry

    def physical(values):
        totals = Counter()
        for (layer, kind, name, retry), value in values.items():
            totals[layer, kind, name if kind == "link" else "", retry] += value
        return dict(totals)

    for key in ("axes", "physical_axes"):
        observed = {}
        for a in closed[key]:
            ((kind, name),) = a["axis"].items()
            for flag, size in enumerate(("bytes", "repeat_bytes")):
                axis = (text(a["layer"]), kind, text(name), bool(flag))
                require(axis not in observed, "repeated axis")
                observed[axis] = amount(a[size])
        require(observed == dict(expected) if key == "axes" else physical(observed) == physical(expected),
                "meter projection")


def delivery(c, plan, docs):
    job = text(plan["deliveryJob"])
    before, after, closed = (docs[k] for k in ("interrupted", "resumed", "collected"))
    for doc in (before, after, closed):
        require(sha(doc["inventory_blake2b_256"]) == plan["inventory"]
                and doc["outside_transfer_window"] is False
                and all(uint(doc[key]) == 0 for key in ("unknown_attempts", "incomplete_samples", "above_plan"))
                and doc["payment_confirmed"] is None and doc["availability_confirmed"] is False
                and doc["retry_authorized"] is False, "missing delivery observation")
    require(before["job"] == after["job"] == job and before["windows_closed"] is False
            and after["windows_closed"] is True and closed["incomplete"] is False
            and uint(closed["missing_periods"]) == 0 and closed["physical_axes"], "unclosed sample")
    old, new, all_rows = [indexed(doc, job) for doc in (before, after, closed)]
    require(old.keys() == new.keys() == all_rows.keys(), "missing site row")
    totals = ("attempts_charged", "attempts_unused", "wire_allowance_bytes", "charged_wire_allowance_bytes")
    for rows, doc in ((old, before), (new, after)):
        values = [sum(v) for v in zip(*(reservation(r) for r in rows.values()))]
        require(values == [(uint if i < 2 else amount)(doc[k]) for i, k in enumerate(totals)], "wrong totals")
    spans, kinds, roles, sites = set(), set(), {}, set()
    retries = 0
    retry_axes = set()
    actual = {}
    for index, r in new.items():
        previous, final = old[index], all_rows[index]
        duty = r["duty"]
        site = text(duty["site"])
        sites.add(site)
        kinds.add(text(duty["kind"]))
        t0, t1 = [uint(doc["at_unix_ms_by_site"][site]) for doc in (before, after)]
        require(t0 < t1 and uint(r["last_ms"]) <= t1 and t1 >= r["reservation"]["deadline_ms"], "stale snapshot")
        frozen = lambda d: {k: v for k, v in d.items() if k != "window_open_at_sample"}
        require(same(frozen(previous["reservation"]), frozen(r["reservation"])) and same(previous["duty"], duty)
                and sha(previous["binding"]) == sha(r["binding"]) and r["successful_calls"] > 0, "replaced plan")
        if previous["charged_attempts"] > 0:
            require(previous["last_ms"] <= t0 and previous["first_ms"] == r["first_ms"]
                    and previous["last_ms"] <= r["last_ms"] and same(previous.get("resident"), r.get("resident")),
                    "replaced counters")
        for k in ("binding", "job", "from", "to", "links", "charged_attempts", "remaining_attempts",
                  "successful_calls", "failed_attempts", "observed", "first_ms", "last_ms", "reserved_bytes"):
            require(same(final[k], r[k]), "collection mismatch")
        require(same(final.get("resident"), r.get("resident"))
                and all(same(duty[k], final["duty"][k]) for k in ("job", "site", "role", "kind", "offset")), "role mismatch")
        first, last = cumulative(previous), cumulative(r)
        for layer, seq in first.items():
            require(layer in last and all(b >= a for a, b in zip(seq, last[layer]))
                    and last[layer][0] - last[layer][1] >= seq[0] - seq[1], "reset")
        for layer, (_, _, sent, received, repeated, returned) in last.items():
            dest = actual.setdefault(layer, [0, 0, 0, 0])
            for i, size in enumerate((sent, received, repeated, returned)):
                dest[i] += size
        span = binding(r, c, plan, roles)
        if span is not None:
            spans.add(span)
        if previous["failed_attempts"] and not previous["successful_calls"] and r["last_ms"] >= t0 and span is not None:
            # Match a measured retry on the same layer and path. Period-level
            # downtime is a separate observation, never evidence of causality.
            for layer in first:
                if last[layer][0] > last[layer][1] and sum(last[layer][4:]) > sum(first[layer][4:]):
                    retry_axes.update((layer, k, text(v)) for k, v in
                                      [("out", r["from"]), ("in", r["to"]), *(("link", x) for x in r["links"])])
            retries += 1
    require(retries and len(spans) == 1 and len(sites) >= 2 and "producer" in roles
            and roles.get("g14") and roles.get("gateC") and not roles["g14"].intersection(roles["gateC"]),
            "unobserved retries or review roles")
    require(kinds == {"trace", "original", "container", "archive", "artifact"}, "material set")
    axis_totals(closed)
    periods = set()
    stopped = False
    for axis in closed["axes"]:
        p = axis["period"]
        require(same(p["axis"], axis["axis"]) and p["layer"] == axis["layer"]
                and uint(p["lost_units"]) <= uint(p["attempted_units"], True), "period")
        periods.add((uint(p["start_ms"]), uint(p["end_ms"])))
        require(uint(p["stopped_ms"]) <= p["end_ms"] - p["start_ms"], "invalid stop interval")
        if p["stopped_ms"]:
            stopped |= any((p["layer"], k, v) in retry_axes for k, v in p["axis"].items())
    require(len(periods) == 1 and stopped, "no stop interval")
    start, end = periods.pop()
    require(all((uint(a["start_ms"]), uint(a["end_ms"])) == (start, end)
                for a in closed["physical_axes"]), "changed physical window")
    for axis in closed["axes"] + closed["physical_axes"]:
        require(start < end and amount(axis["bytes"]) * 8000 // (end - start) == amount(axis["observed_interval_bps"])
                and amount(axis["repeat_bytes"]) <= amount(axis["bytes"]), "physical samples")
    return {**dict(zip(totals, values)), "retryRows": retries, "materials": len(kinds), "sites": len(sites),
            "measuredByLayer": {k: dict(zip(("forward", "reverse", "retryForward", "retryReverse"), v))
                                for k, v in actual.items()}}


def reconcile(logs, docs):
    plan = docs["plan"]
    row = transport(logs, plan, docs)
    observed = court(row, docs, plan["bounds"])
    traffic = delivery(row["contract"], plan, docs)
    return {"scope": "retainedReadbacksOnly", "status": "joined", "claim": plan["claim"], "tip": row["tip"],
            "court": observed, "delivery": traffic, "paymentConfirmed": None, "independentAudit": None,
            "disputePending": observed["openCases"] > 0 or observed["outcome"] == "Pending",
            "providerIndependenceConfirmed": None, "simultaneousCompetitionConfirmed": None}


def check(directory, index):
    files = EvidenceFiles(directory)
    refs = files.read(index, parsed=True, max_bytes=65536)
    logs = {k: files.read(refs[k], binary=True, max_bytes=256 << 20).decode() for k in LOGS}
    docs = {k: files.read(refs[k], parsed=True, max_bytes=64 << 20)
            for k in (*SNAPS, *COURT, "plan", "interrupted", "resumed", "collected")}
    return reconcile(logs, docs)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("directory")
    parser.add_argument("index")
    args = parser.parse_args()
    try:
        result = check(args.directory, args.index)
    except (OSError, KeyError, ValueError, TypeError, IndexError, AttributeError, OverflowError, RecursionError):
        # Never echo file contents, paths, user values or peer addresses.
        print('{"status":"hold","reason":"missing_or_inconsistent_observation"}')
        raise SystemExit(2)
    print(json.dumps(result, sort_keys=True))
