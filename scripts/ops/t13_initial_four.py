"""Compare four cold G1 observations at a common selected tip, offline.

Usage: t13_initial_four.py OFFER --observer PLAN SAMPLES [--observer PLAN SAMPLES ...]
Use the JSONL streams from t13_resident_latency with the original cold prefixes.
The result describes native RPC agreement, not a live finality or payment audit.
"""
import argparse
import hashlib
import json
from itertools import chain
from pathlib import Path

import t13_resident_latency as latency
from t13_resident_latency import amount, hash64, require, unique


def checked_pair(plan, frames, offer):
    stream = iter(frames)
    first = next(stream, None)
    require(first and first.get("initialPrefix") is True, "missing cold observer prefix")
    summary, path, latest = latency.replay(plan, chain((first,), stream))
    origin = latency.initial_origin(plan)
    require(origin and plan["leaseVersion"] == 3, "cold G1 observations required")
    stage = latency.G1_ORIGINS[origin[0]]
    matches = [r for r in summary["rows"] if r["offer"] == offer]
    require(len(matches) == 1, "one requested offer required")
    row = matches[0]
    r = row["receipts"]
    require("panel" in r and "exec" in r, "both selected certificates required")
    cycles, claims, root = latency.decode(latest, latency.subjects(plan))
    cycle = cycles[row["lease"], row["sequence"]]
    claim = claims[r["claim"]]
    lease, ready, execution = cycle["lease"], cycle["ready"], cycle["exec"]
    original, candidates, job = claim["original"], claim["candidateSet"], claim["offer"]
    require(lease["leaseVersion"] == 3 and amount(lease["roleEpoch"]) == 1
            and amount(lease["firstSequence"]) <= row["sequence"] < amount(lease["endSequenceExclusive"])
            and cycle["preparation"]["version"] == 3, "wrong initial lease or sequence")
    require(len(lease["operationalKeys"]) == 4 and len(set(map(hash64, lease["operationalKeys"]))) == 4,
            "missing or repeated G1 seat")
    require(cycle["queue"]["offers"] == [offer] and len(execution["slots"]) == 1
            and amount(job["phase"]["slot"]) == 0 and job["originalFeeReleased"] is False
            and amount(job["reservedRewardSompi"]) > 0, "missing single funded EXEC consumer")
    payment = hash64(job["originalFeePaid"])
    require(claim["ownerWorkAdmissionPending"] is False and claim["failedReview"] is None
            and claim["workFaultId"] is None and original["model"] == job["class"]
            and original["accepted"]["block"] == original["block"] and latency.unsigned(candidates["count"]) > 0,
            "wrong paid Original or frozen candidates")
    hash64(candidates["id"])
    hash64(original["work"])
    require(len(ready["rounds"]) == 2, "joint Ready pair required")
    start = amount(cycle["cycleStartMs"])
    certs = sorted(cycle["certificates"], key=lambda c: c["purposeIndex"])
    require([c["purposeIndex"] for c in certs] == [0, 1], "one certificate per purpose required")
    by_block = {key: i for i, key in enumerate(path)}

    def index(block):
        require(hash64(block) in by_block, "event outside selected path")
        return by_block[block]

    def point(p):
        i = index(p["block"])
        require(all(amount(p[k]) == path[p["block"]][0][k] for k in ("daa", "blue")), "event score mismatch")
        return i

    for cert, lo, hi in zip(certs, (0, 240_000), (30_000, 270_000)):
        require(start + lo <= amount(cert["accepted"]["clockMs"]) <= start + hi,
                "certificate outside its native publication window")
        hash64(cert["releaseRoot"])
        require(index(cert["close"]) < point(cert["accepted"])
                and hash64(cert["parent"]) == path[cert["accepted"]["block"]][0]["parent"],
                "certificate before its freeze or wrong selected parent")
    require(index(r["jointReady"]) < index(r["job"]) <= point(execution["accepted"])
            < index(r["exec"]) <= point(original["accepted"]) <= point(candidates["frozenAt"])
            < index(certs[1]["close"]) < index(r["panel"]), "wrong selected consumer order")
    require(amount(execution["clockMs"]) < start, "EXEC freeze must precede release")
    if "approval" in r:
        approval = claim["dualApproval"]
        require(approval["operators"][0] == hash64(original["minerOperator"]), "G14 producer mismatch")
        hash64(approval["operators"][1])
        hash64(approval["approvalIds"][0])
        hash64(approval["id"])
    if "final" in r:
        hash64(claim["nativeFinal"]["id"])
    # Ignore different prefix lengths and sample times. Match every selected
    # edge from this G1 start, including the parent-state and UTXO commitments.
    history = hashlib.sha256()
    for block, (edge, _) in path.items():
        if by_block[block] >= index(r[stage]):
            hash64(edge["palwCommitment"])
            hash64(edge["utxoCommitment"])
            history.update(json.dumps(edge, sort_keys=True, separators=(",", ":")).encode() + b"\n")
    # Compare full selected payloads, including the retained lease, all
    # retained certificate commitments and any later Final at the checkpoint.
    digest = hashlib.sha256(json.dumps([cycle, claim], sort_keys=True, separators=(",", ":"),
                                      allow_nan=False).encode()).hexdigest()
    common = dict(run=plan["run"], cohort=summary["cohort"], genesis=plan["pin"]["genesis"],
                  params=plan["pin"]["params"], schedule=plan["pin"]["schedule"],
                  selected=path[summary["through"]][0], root=hash64(root), payloadSha256=digest,
                  historySha256=history.hexdigest(),
                  lease=row["lease"], assignment=hash64(lease["roleAssignment"]),
                  sequence=row["sequence"], ready=hash64(ready["id"]), offer=offer, job=hash64(row["job"]),
                  claim=r["claim"], payment=payment, candidateSet=hash64(candidates["id"]),
                  execRound=r["execRound"], panelRound=r["panelRound"], exec=r["exec"], panel=r["panel"],
                  final=r.get("final"), startMs=start, certificateOffsetsMs=[
                      amount(c["accepted"]["clockMs"]) - start for c in certs])
    common[stage] = r[stage]
    local = dict(pin=plan["pin"], clockDomain=plan["clockDomain"], observedNs=row["observedNs"],
                 absentTipSamples=row["absentTipSamples"], seconds=row["seconds"],
                 selectedProgress=row["selectedProgress"], withdrawals=summary["withdrawals"])
    return common, local


def compare(offer, observers):
    common, rows, peers = None, [], set()
    for plan, frames in observers:
        peer = plan["pin"]["peer"]
        require(peer not in peers, "duplicate observer")
        peers.add(peer)
        current, local = checked_pair(plan, frames, hash64(offer))
        require(common is None or current == common, "different run or selected G1 checkpoint")
        common = current
        rows.append(local)
    require(len(peers) == 4, "exactly four observers required")
    return dict(scope="cold-g1-selected-rpc", common=common, observers=rows,
                fourPeerAgreement=True, nativeFinalObserved=common["final"] is not None,
                naturalAward=None, settlement=None, unattended=None)


def sources(pairs):
    for plan, samples in pairs:
        with samples.open() as stream:
            yield json.loads(plan.read_bytes(), object_pairs_hook=unique), (
                json.loads(line, object_pairs_hook=unique) for line in stream)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("offer")
    parser.add_argument("--observer", nargs=2, type=Path, action="append", required=True, metavar=("PLAN", "SAMPLES"))
    args = parser.parse_args()
    print(json.dumps(compare(args.offer, sources(args.observer)), sort_keys=True, allow_nan=False))
