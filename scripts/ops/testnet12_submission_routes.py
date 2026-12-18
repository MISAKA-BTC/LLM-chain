"""Join the three-peer DAG trace to four local service journals and current executor views.

An RPC/relay log can show a representative for a batch. Only a block+claim
pair emitted by the local producer attributes a submission to that service.
"""
from collections import Counter, defaultdict
from datetime import datetime, timezone
import gzip
from hashlib import sha256
from pathlib import Path
import re
import sys

from testnet12_blue_merges import E, page_data, read, verify
from testnet12_parent46_signatures import attempt_id
from testnet12_public_fence_preflight import IDENTITY, require
from testnet12_registrant_observation import digest
from testnet12_work_refusals import H, WORK

LOCAL = re.compile(r"\[palw-producer\] event work=([a-f0-9]{16}) lane=block stage=SUBMITTED block=" + H + " claim=" + H + "$")
ROUTE = re.compile(r"Accepted (block |[0-9]+ blocks \.\.\.)" + H + r" (via submit block|via relay)$")
MIXED = re.compile(r"Accepted [0-9]+ blocks \.\.\." + H + r", [0-9]+ via relay and [0-9]+ via submit block$")
REFUSAL = re.compile(WORK.pattern.replace("self|blue", "self|blue|genuine-red"))
UNITS = ("node0", "seat7", "seat5", "relay")


def inventory(views):
    require(len(views) == len({v["who"]["peer"] for v in views}) == 3
            and all(v["stable"] is True and v["who"]["peer"]
                    and all(v["who"][k] == x for k, x in IDENTITY.items()) for v in views)
            and max(v["start"] for v in views) <= min(v["end"] for v in views), "unpaired views")
    cp = views[0]["cp"]
    comparable = []
    prior = {}
    retained = set()
    for v in views:
        require(v["cp"] == cp and v["parents"] == views[0]["parents"], "different tips")
        comparable.append([dict(row, facts={k: x for k, x in row["facts"].items()
                                            if k not in ("lockedBondOutpoints", "palwRetentionDir")}) for row in v["data"]])
    require(all(x == comparable[0] for x in comparable), "different facts or inventory")
    holders = {}
    for v in comparable[0]:
        f, inv, a = v["facts"], v["inventory"], v["admission"]
        key, model = v["bond"], v["model"]
        require(f["chainPoint"] == cp["block"] == a["selectedBlock"] and cp["daa"] == a["selectedDaa"]
                and a["nowDaa"] == cp["nowDaa"] and cp["virtualDaa"] == inv["tipDaa"] == f["daaScore"]
                and f["classId"] == model == a["model"]["model"] and inv["role"] == "executor"
                and inv["bond"] == key and f["bondRegisteredPubkey"] == inv["bondPubkey"]
                and all(x is True for x in (inv["available"], inv["bondKnown"], f["available"], f["bondKnown"]))
                and all(x is False for x in (inv["truncated"], inv["vestingOnlyTruncated"], a["authorityEnrolled"],
                                              a["model"]["miningAuthorized"]))
                and "MAD2 authority is not enrolled at the selected parent" in f["notReadyReason"], "unexpected admission")
        require(key not in holders, "duplicate bond")
        holders[key] = v
        prior[key] = {}
        for name in ("claims", "vestingOnlyRows"):
            rows = inv[name]
            require(all(x["executorBond"] == key for x in rows), "wrong executor")
            retained.update(x["claimId"] for x in rows)
            prior[key][name] = dict(Counter(x["phase"] for x in rows))
    require(len(holders) == 3, "missing executor")
    return cp, holders, prior, retained


def validate_periods(trace, cut, stop):
    positions = {row[0]: i for i, row in enumerate(trace)}
    require(cut in positions and stop["block"] in positions
            and positions[cut] < positions[stop["block"]] < len(trace) - 1
            and trace[positions[stop["block"]]][2] == stop["daa"], "missing or inverted period boundary")


def attempts(blocks, trace, holders, retained):
    route = read(E/"ordinary-deployed-31560.json")
    cut = route["afterBlock"]
    require(cut in {x[0] for x in trace} and blocks[cut]["header"]["daaScore"] == route["afterDaa"], "missing updated point")
    stopped = read(E/"linux-start-286.json")["after3"]
    validate_periods(trace, cut, stopped)
    stop = stopped["block"]
    result, ids = {}, set()
    period = "throughUpdate"
    for parent, child in zip(trace, trace[1:]):
        if parent[0] == cut:
            period = "afterUpdate"
        if parent[0] == stop:
            period = "afterStop"
        for color, suffix in (("blue", "Blues"), ("genuine-red", "Reds")):
            for key in blocks[child[0]]["mergeSet"+suffix+"Hashes"]:
                b = blocks[key]
                raw = bytes(b["header"]["palwCommitment"])
                if not raw:
                    continue
                bond = f"{raw[198:262].hex()}:{int.from_bytes(raw[262:266], 'little')}"
                holder = holders[bond]
                claim = attempt_id(raw[4:3266]).hex()
                require(claim not in ids and key not in result and claim not in retained
                        and raw[270:2862].hex() == holder["facts"]["bondRegisteredPubkey"]
                        and raw[2862:2926].hex() == holder["facts"]["bondOperatorId"]
                        and raw[134:198].hex() == holder["model"], "different key, class, claim or current inventory")
                ids.add(claim)
                result[key] = dict(bond=bond, claim=claim, period=period, model=holder["model"], color=color,
                                   child=child[0], parent=b["selectedParentHash"], childParent=parent[0],
                                   childDaa=child[2], daa=b["header"]["daaScore"])
    return result


def events(lines, records):
    seen = defaultdict(set)
    for line in lines:
        if m := LOCAL.search(line):
            short, k, claim = m.groups()
            if k in records:
                require(claim == records[k]["claim"] and short == claim[:16], "wrong local claim")
                seen[k].add("producer")
        elif m := ROUTE.search(line):
            _, k, route = m.groups()
            if k in records:
                seen[k].add("relay" if route == "via relay" else "submit")
        elif m := MIXED.search(line):
            k, = m.groups()
            if k in records:
                seen[k].add("submit")
        elif m := REFUSAL.search(line):
            kind, origin, k, color, target, parent, daa, model = m.groups()
            if k not in records:
                continue
            r = records[k]
            require(model == r["model"], "refusal class mismatch")
            if kind == "own":
                require((origin, color, target, parent, int(daa)) == ("own-block", "self", k, r["parent"], r["daa"]),
                        "candidate mismatch")
                seen[k].add("ownDenied")
            elif target == r["child"]:
                require((origin, color, parent, int(daa)) == ("merge", r["color"], r["childParent"], r["childDaa"]),
                        "merge mismatch")
                seen[k].add("selectedMergeDenied")
    return seen


def report(folder, history, capture, journals, views):
    known = read(E/"blue-merges-302.json")
    require(verify(folder, history, capture) == known, "changed signed history")
    timing = read(history/"time0.json.gz")
    trace = timing["data"][::-1]
    blocks = page_data(folder/"0", timing["who"], trace)
    live = read(views)
    point, holders, prior, retained = inventory(live)
    records = attempts(blocks, trace, holders, retained)
    require(len(records) == known["signedAttempts"], "missing signed attempts")
    indexes, pins = {}, {}
    for i, name in enumerate(UNITS):
        path = journals/f"journal{i}.txt.gz"
        pins[name] = sha256(path.read_bytes()).hexdigest()
        with gzip.open(path, "rt") as stream:
            indexes[name] = events(stream, records)
    groups = []
    for bond, v in holders.items():
        rows = {k:r for k,r in records.items() if r["bond"] == bond}
        periods = {}
        for period in ("throughUpdate", "afterUpdate", "afterStop"):
            ks = [k for k, r in rows.items() if r["period"] == period]
            if not ks:
                continue
            labels = {k: {n for n, log in indexes.items() if "producer" in log[k]} for k in ks}
            require(all(len(x) <= 1 for x in labels.values()), "multiple producer journals")
            periods[period] = dict(count=len(ks), blue=sum(rows[k]["color"] == "blue" for k in ks),
                                   unassigned=sum(not x for x in labels.values()),
                                   blockClaimSha256=digest(sorted((k,rows[k]["claim"]) for k in ks)),
                                   byNode={n:dict(Counter(evt for k in ks for evt in log[k])) for n,log in indexes.items()},
                                   seenRelay=sum(any("relay" in log[k] for log in indexes.values()) for k in ks),
                                   selectedMergeDenied=sum(any("selectedMergeDenied" in log[k] for log in indexes.values()) for k in ks))
        groups.append(dict(bond=bond, model=v["model"], periods=periods, otherInventory=prior[bond]))
    return dict(point=point, peers=len(live), endUtc=datetime.fromtimestamp(max(v["end"] for v in live)/1e9, timezone.utc).isoformat(),
                journalSha256=pins, viewsSha256=digest(live), signedAttempts=len(records), groups=groups,
                attemptIdsInCurrentInventory=0, authorityEnrolled=False, workSettlementVerified=False)


if __name__ == "__main__":
    import json
    print(json.dumps(report(*map(Path, sys.argv[1:])), sort_keys=True, indent=2))
