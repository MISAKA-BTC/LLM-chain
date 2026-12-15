"""Offline T12-MINER-002 / T12-OBS-012 cross-check. Pass the resume31 directory.

Only the fleet and merge records are keyed by submitted block. The state list
has no such keys. Its ordering is the audit's convention, not a verified join.
"""
import argparse
from collections import Counter
import json
import math
from pathlib import Path
import re

from testnet12_audit_fixtures import read_pinned, require

INPUTS = {
    "signed.json": "45b152605500696e91def2a2f56ac64001c9748c6e8cf9d6cdafcbe4daed172b",
    "fleet.json": "4f715c3eb77e65f8001437c191854d681a1f4353283889da4dc95387679d7515",
    "red.json": "c724442351b4bd71a9c4380612008df6b6a5a29c75d3ef5baff266dff083c6f0",
    "verified-claims.json": "88f7dad5c50336c66a8490c6749f85f7df4fa4af3cd0c6d8218e7c6abe7362aa",
    "reasons.json": "a0a923e22c9a796b4e0ceebf1b459d547808d3b64c5a6f0742bc9f2f0aa11916",
}
PEERS = dict(a="kaspad-t12", b="misaka-t12-seat5", c="misaka-t12-node0", d="misaka-t12-seat7")
COUNT = 29


def digest(value, width=128):
    return isinstance(value, str) and len(value) == width and bool(re.fullmatch("[0-9a-f]+", value))


def rows_by_block(report, width):
    rows = report["rows"]
    require(len(rows) == COUNT and all(isinstance(r, list) and len(r) == width and digest(r[0]) for r in rows),
            "missing or malformed candidate rows")
    result = {r[0]: r for r in rows}
    require(len(result) == COUNT, "duplicate candidate")
    return result


def submissions(signed):
    candidates = rows_by_block(signed, 8)
    for _, claim, daa, model, bond, anchor, ticket, kind in candidates.values():
        require(digest(claim) and type(daa) is int and kind == "REAL", "invalid REAL submission")
        require(digest(model) and isinstance(bond, str) and re.fullmatch("[0-9a-f]{128}:0", bond), "invalid model or bond")
        require(digest(anchor) and isinstance(ticket, str) and re.fullmatch("0|[1-9][0-9]{0,38}", ticket) and int(ticket) < 2**128,
                "invalid ticket record")
    for index, size in [(1, COUNT), (2, COUNT), (3, 1), (4, 1), (5, COUNT), (6, COUNT)]:
        require(len({r[index] for r in candidates.values()}) == size, "submission identity mismatch")
    scores = [r[2] for r in candidates.values()]
    require(scores == sorted(scores) and (scores[0], scores[-1]) == (30545, 30615), "wrong submission window")
    return candidates


def observations(candidates, fleet, red):
    require(fleet.keys() == red.keys() == PEERS.keys(), "four distinct peer reports required")
    reference = {}
    reads = Counter()
    for label, unit in PEERS.items():
        peer, merges = fleet[label], red[label]
        require(peer["node"] == merges["unit"] == unit, "peer identity mismatch")
        for status in (peer["first"], peer["last"]):
            require(status["networkId"] == "testnet-12" and status["serverVersion"] == "1.1.0"
                    and status["isSynced"] is True, "different peer profile")
        seen, colors = rows_by_block(peer, 10), rows_by_block(merges, 8)
        require(seen.keys() == colors.keys() == candidates.keys(), "candidate coverage mismatch")
        for block, signed in candidates.items():
            row, merge = seen[block], colors[block]
            require(row[:3] == signed[:3] and type(row[2]) is int and row[5] == signed[7], "candidate or Claim mismatch")
            require(digest(row[3], 64) and row[4] is False and row[6] is True and row[7] is False,
                    "missing block, different chain status or changed Claim lookup")
            require(type(row[8]) is int and row[8] in (30619, 30620) and digest(row[9]), "unexpected observation")
            reads[row[8]] += 1
            require(digest(merge[1]) and digest(merge[2], 64) and type(merge[7]) is int and signed[2] < merge[7] <= row[8],
                    "invalid merge destination")
            require(all(v is True for v in merge[3:6]) and merge[6] is False, "selected merge is not exclusively Red")
            # Peer queries straddle two DAAs. Compare the other fields by block, never by row number.
            facts = (row[:8], row[9], merge)
            require(reference.setdefault(block, facts) == facts, "peer disagreement")
    destinations = {facts[2][1] for facts in reference.values()}
    claims = {row[1] for row in candidates.values()}
    require(len(destinations | claims | candidates.keys()) == 3 * COUNT, "duplicate or confused merge destination")
    require(reads == {30619: 32, 30620: 84}, "different Claim read coverage")
    return reference, reads


def check_states(candidates, reference, verified):
    states, roots, costs = verified["states"], verified["roots"], verified["cost"]
    require(verified["count"] == COUNT and len(states) == len(costs) == 2 * COUNT, "missing state observations")
    require(all(digest(s) for s in states) and all(type(c) in (int, float) and math.isfinite(c) and c >= 0 for c in costs),
            "invalid state observation")
    require(set(roots) == {"alg", "target", "registry", "aux", "claims"} and all(map(digest, roots.values())),
            "missing reported component roots")
    identifiers = set(candidates) | {row[1] for row in candidates.values()} | {r[2][1] for r in reference.values()}
    require(len(set(states)) == 31 and set(states).isdisjoint(identifiers), "unexpected state identities")
    # Compare only the equality pattern of the 29 adjacent pairs. These are
    # opaque reported digests; the five inputs contain no Claim membership paths.
    gaps = []
    prior = None
    for i, (block, row) in enumerate(candidates.items()):
        before, after = states[2*i:2*i+2]
        require(before != after, "collapsed state pair")
        if prior is not None:
            require((prior == row[2]) == (states[2*i-1] == before), "inconsistent state ordering")
            if prior != row[2]:
                gaps.append([prior, row[2]])
        prior = reference[block][2][7]
    require(gaps == [[30595, 30599]] and prior == 30618, "different positional gaps")
    return dict(reported=len(states), distinct=len(set(states)), pairsByPosition=COUNT, adjacentMatches=COUNT-1-len(gaps),
                gapsDaa=gaps, blockKeyed=False, componentRootSetsReported=1, rootsRecomputed=False,
                claimAbsenceIndependentlyVerified=False)


def check_logs(candidates, reasons):
    data = reasons["data"]
    require(data.keys() == candidates.keys() and digest(reasons["sha"], 64), "wrong log coverage")
    counts = Counter()
    for events in data.values():
        require(events and set(events) <= {"Accepted block", "merged blue"}, "unexpected log categories")
        for key, event in events.items():
            require(len(event) == 4 and type(event[0]) is int and event[0] == 1 and event[1] == event[2]
                    and type(event[3]) is int and event[3] == int(key == "merged blue"), "changed log count or marker")
            counts[key] += 1
    require(counts == {"Accepted block": 28, "merged blue": 28}, "changed log coverage")
    return dict(acceptedBlock=counts["Accepted block"], mergedBlue=counts["merged blue"],
                both=sum(len(x) == 2 for x in data.values()), supplementIncluded=False,
                frozenForAllVerified=False, sameEvaluationParentVerified=False)


def check(signed, fleet, red, verified, reasons):
    candidates = submissions(signed)
    reference, reads = observations(candidates, fleet, red)
    return dict(realSubmissions=len(candidates), candidateDaa=[30545, 30615], peers=len(fleet),
                observedOnAllPeers=len(reference), selectedRed=len(reference), claimLookupsNotFoundByDaa=dict(reads),
                states=check_states(candidates, reference, verified), logs=check_logs(candidates, reasons),
                signaturesIndependentlyVerified=False, ticketsIndependentlyVerified=False,
                evaluationParent="unknown", authorizationAtStartAndSubmission="unknown", redCause="unknown",
                authorizedPositiveControlVerified=False, qualification=False)


def inspect(root):
    return check(*(read_pinned(root / name, pin) for name, pin in INPUTS.items()))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(inspect(parser.parse_args().root), sort_keys=True))
