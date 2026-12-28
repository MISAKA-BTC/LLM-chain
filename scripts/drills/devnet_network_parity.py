"""Compare three isolated, network-specific replays for D11. Read-only.

Only checks recorded evidence. Never signs, activates, or substitutes for
review of the raw traces and the other release requirements.
"""
import hashlib
import json
from pathlib import Path
import re

from devnet_tb1_handover import review as review_handover
from devnet_verification import audit, evidence_digest, require, text, unique

NETWORKS = ("devnet", "testnet", "mainnet")
FIELDS = ("history", "input", "accepted", "reason", "reservations", "deadlines", "assetDelta")


def canonical(value):
    # Python equality alone would compare True, 1 and 1.0 as equal.
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)


def digest(value, size=64):
    return isinstance(value, str) and re.fullmatch("[0-9a-f]{%d}" % size, value) and int(value, 16) != 0


def compare(path, index, expected_commit):
    path = path.resolve(strict=True)
    root = path.parent
    require(digest(expected_commit, 40), "expected a full commit")
    ledger = json.loads(path.read_bytes(), object_pairs_hook=unique)
    report = audit(path, close=True)
    require(report["allReportedPass"], "not all 46 cases passed")
    require(re.search(r"(?<![0-9A-Za-z])"+expected_commit+r"(?![0-9A-Za-z])", ledger["profile"]),
            "candidate absent from profile")
    case = next(row for row in ledger["cases"] if row["id"] == "D11")
    pins = {e["path"]: e["sha256"] for e in case["evidence"]}
    used = set()

    def linked(name):
        require(text(name) and name in pins, "missing D11 artifact")
        artifact = (root/name).resolve(strict=True)
        require(artifact not in used and evidence_digest(root, name) == pins[name], "repeated or changed D11 artifact")
        used.add(artifact)
        raw = artifact.read_bytes()
        require(hashlib.sha256(raw).hexdigest() == pins[name], "changed D11 input")
        doc = json.loads(raw, object_pairs_hook=unique)
        require(type(doc) is dict and doc["session"] == ledger["session"] and doc["commit"] == expected_commit,
                "different session or source")
        return doc

    manifest = linked(index)
    require(manifest["kind"] == "networkParityV1" and set(manifest["traces"]) == set(NETWORKS), "missing profile")
    baseline = None
    origins = set()
    binaries = {}
    summary = {}
    for network in NETWORKS:
        trace = linked(manifest["traces"][network])
        require(trace["network"] == network and trace["kind"] == "isolatedReplayV1", "incorrect replay profile")
        require(trace["ordinary"] is True and trace["accelerated"] is False and trace["manualOverride"] is False,
                "diagnostic-only path or clock")
        require(digest(trace["genesis"], 128) and trace["genesis"] not in origins, "missing or reused genesis")
        origins.add(trace["genesis"])
        require(digest(trace["binarySha256"]) and text(trace["platform"]) and type(trace["features"]) is list
                and all(text(f) for f in trace["features"]), "missing build identity")
        target = trace["platform"], tuple(sorted(trace["features"]))
        require(binaries.setdefault(target, trace["binarySha256"]) == trace["binarySha256"],
                "same build target used different binaries")
        require(digest(trace["params"]) and digest(trace["schedule"]), "missing configuration")
        events = trace["events"]
        require(type(events) is list and events, "empty replay")
        values = []
        results = set()
        for i, event in enumerate(events):
            require(type(event) is dict and type(event["ordinal"]) is int and event["ordinal"] == i, "event order")
            require(digest(event["history"]) and digest(event["input"]), "missing normalized history or input")
            require(type(event["accepted"]) is bool and (event["reason"] is None if event["accepted"] else text(event["reason"])),
                    "invalid admission or reason")
            results.add(event["accepted"])
            for name in ("reservations", "deadlines", "assetDelta"):
                changes = event[name]
                require(type(changes) is dict and all(text(k) and type(v) is int and (v >= 0 or name == "assetDelta")
                                                      for k, v in changes.items()), "invalid "+name)
            values.append({k: canonical(event[k]) for k in FIELDS})
        require(results == {False, True}, "both acceptance and rejection required")
        for field in ("reservations", "deadlines", "assetDelta"):
            require(any(e["accepted"] and any(e[field].values()) for e in events), "unexercised "+field)
        if baseline is None:
            baseline = values
        require(len(baseline) == len(values), network+" event count")
        for i, (a, b) in enumerate(zip(baseline, values)):
            for field in FIELDS:
                require(a[field] == b[field], f"{network} event {i} differs in {field}")
        summary[network] = {k:trace[k] for k in ("params", "schedule", "genesis", "platform", "binarySha256", "features")}
    require(text(manifest.get("handover")), "missing D11 successor evidence")
    def bound_handover(name):
        doc = linked(name)
        require(all(doc[k] == summary["devnet"][k] for k in ("binarySha256", "params", "genesis", "schedule")),
                "different handover profile")
        return doc

    handover = review_handover(bound_handover(manifest["handover"]), bound_handover)
    return dict(session=ledger["session"], commit=expected_commit, cases=report["count"], profiles=summary, handover=handover,
                comparedEvents=len(baseline), requiresEvidenceReview=True, activationAuthorized=False)


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("result", type=Path)
    parser.add_argument("--index", required=True, help="D11 index relative to the result directory")
    parser.add_argument("--commit", required=True)
    args = parser.parse_args()
    try:
        print(json.dumps(compare(args.result, args.index, args.commit), ensure_ascii=False))
    except (OSError, KeyError, TypeError, ValueError, RuntimeError) as exc:
        parser.error(str(exc))
