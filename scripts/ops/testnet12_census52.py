"""Reconcile saved OPS-010 Claim, Court and Panel views against three heartbeat cuts.

The header commits to the parent state. Historical assignments come from the
separate audit, not the current Panel RPC. The latter does not bind a tip hash.
"""
import argparse
from base64 import b64decode
from collections import Counter, defaultdict
import gzip
from hashlib import sha256
import json
from pathlib import Path
import zlib

from testnet12_audit_fixtures import require
import testnet12_duties48 as duties
from testnet12_epoch35_fees import digest as fingerprint
from testnet12_epoch_observations import le
from testnet12_parent46 import ROOT_OFFSETS, header_bytes, keyed, sized
from testnet12_resume_observations import PEERS

MANIFEST = "4f2dbfc97dafaf52f84fbfbf207ffbf88f4c4d92da22e250042626dc2b2385b5"
METHODS = ("getPalwClaimDetail", "getPalwCourtState", "getPalwPanelAssignments")


def load(root):
    folder = root / "census52"
    manifest = (folder / "replay.sha256").read_bytes()
    require(sha256(manifest).hexdigest() == MANIFEST, "different census manifest")
    data = {}
    for line in manifest.decode().splitlines():
        pin, name = line.split()
        raw = (folder / name).read_bytes()
        require(sha256(raw).hexdigest() == pin, "changed " + name)
        data[name.split(".")[0]] = json.loads(gzip.decompress(raw) if name.endswith(".gz") else raw)
    for peer in PEERS:
        for capture in (data[peer], data["again"][peer]):
            capture["groups"] = json.loads(zlib.decompress(b64decode(capture.pop("encoded"), validate=True)))
    data['waiting'] = duties.load(root)['schedule.json']
    return data


def verify_cuts(data):
    points = data["pins"]["b"]["data"]
    require(len(points) == 3 and [p[2] for p in points] == [30684, 30684, 30685], "heartbeat cuts")
    rows = data["state"]["rows"]
    keys = [bytes(row["key"]).hex() for row in rows]
    require(len(keys) == len(set(keys)) == 83 and all(len(k) == 128 for k in keys), "claim identities")
    body = sized(b"claims") + le(len(rows)) + b"".join(
        sized(bytes(row[k])) for row in rows for k in ("key", "value"))
    root = keyed(b"misaka-palw/state-v2/collection/v1", body)
    require(root.hex() == data["history"]["claims"] and keys == [r[0] for r in data["history"]["duties"]],
            "historical claim inventory")
    offset = ROOT_OFFSETS["claims"]
    for index, name in enumerate(("state", "middle", "second")):
        proof = data[name]
        tip, pin, daa, parent, selected, rows_pin = points[index]
        header, pre = proof["header"], bytes(proof["statePreimage"])
        require(proof["available"] is True and proof["collection"] == "claims" and proof["rows"] == rows
                and pre[:2] == b"\x16\x00" and pre[offset:offset+64] == root
                and keyed(b"misaka-palw/state-v2/state-root/v1", pre).hex() == header["palwStateRoot"]
                and keyed(b"BlockHash64", header_bytes(header, False, heartbeat=True)).hex()
                == tip == header["hash"] == proof["blockHash"] and daa == header["daaScore"]
                and selected is True and parent in header["parentsByLevel"][0]
                and (index == 0 or parent == points[index-1][0])
                and fingerprint(proof) == pin and fingerprint(rows) == rows_pin, "heartbeat or parent state differs")
    for host, unit in PEERS.items():
        pin, initial, repeat = data["pins"][host], data[host], data["again"][host]
        require(pin["data"] == points and pin["unit"] == initial["unit"] == repeat["unit"] == unit
                and (initial["pin"], initial["sha"]) == tuple(points[0][:2])
                and (repeat["pin"], repeat["sha"]) == tuple(points[-1][:2])
                and initial["n"] == repeat["n"] == len(keys)
                and len(initial["groups"]) == 9 and len(repeat["groups"]) == 2, "peer pins or batch count")
    return keys, points


def observations(data):
    keys, points = verify_cuts(data)
    for index in range(9):
        # Initial groups 6 and 7 crossed a tip on at least one peer. Replace
        # those groups for the entire fleet, never just the affected peer.
        repeat = index in (6, 7)
        cut = 2 if repeat else int(index == 8)
        tip, _, daa = points[cut][:3]
        # getBlockDagInfo reports virtual DAA. On the middle cut it is one
        # ahead of the selected header. Only the header defines tipDaa.
        virtual = (30684, 30685, 30685)[cut]
        records = {}
        for host in PEERS:
            capture = data["again"][host] if repeat else data[host]
            first, batch, last = capture["groups"][index-6 if repeat else index]
            require(first[1:] == last[1:] and first[1:3] == [tip, virtual]
                    and [cid for cid, _ in batch] == keys[index*10:index*10+10], "mixed cut or reordered claims")
            views = [[cid, *(row[k][1] for k in METHODS)] for cid, row in batch]
            records[host] = (first[1:], views)
        require(all(record == records["b"] for record in records.values()), "peer views differ")
        for cid, detail, court, panel in records["b"][1]:
            require(all(view["available"] is True and view["found"] is True and view["nowDaa"] == daa+1
                        for view in (detail, court))
                    and panel["available"] is True and panel["truncated"] is False and panel["tipDaa"] == daa,
                    "missing or truncated view")
            doc, case = detail["parsed"], court["parsed"]
            require(doc["tipBlock"] == tip and doc["tipDaa"] == daa and doc["nowDaa"] == case["nowDaa"] == daa+1,
                    "wrong evaluation cut")
            yield cid, doc, case, panel


def inspect(data):
    history = {row[0]: row for row in data["history"]["duties"]}
    totals, deadlines, seats, summary = Counter(), defaultdict(list), [], []
    for cid, doc, case, panel in observations(data):
        _, phase, producer, prior, terms, hard, reserve = history[cid]
        claim, clock = doc["claim"], doc["courtClocks"]
        require(cid == case["claimId"] == claim["claimId"] and case["claimHeld"] is True
                and claim["phase"] == phase == case["phase"] and claim["executorBond"] == producer
                and clock == case["courtClocks"] and clock["acceptedDaa"] == terms[0]
                and clock["traceRetentionDaa"] == terms[4] and clock["hardDeadlineDaa"] == hard < doc["nowDaa"]
                and clock["reserveHardDeadlineDaa"] == reserve and claim["openCourts"] == case["openCourts"] == 0
                and all(doc[key] == case[key] for key in ("accusationPending", "courtSessions", "daSessions", "dispute"))
                and not case["accusationPending"] and not case["courtSessions"] and not case["daSessions"],
                "different claim, Court or original deadline")
        current, assignments = claim["seats"], panel["assignments"]
        waiting = phase == "receipt_licensed"
        require(doc["awaitsCapacityAudit"] is waiting and len(current) == len(assignments) == int(bool(prior))
                and set(current) <= set(prior) and len(prior) == len(set(prior)), "seat history or audit wait")
        if current:
            assignment = assignments[0]
            seat, = assignment["seats"]
            valid = seat["creditedDaa"] > 0
            require(assignment["claimId"] == cid and assignment["classId"] == claim["classId"]
                    and assignment["fullSeat"] == current[0] == seat["seatId"] and seat["fullSeat"] is True
                    and seat["seatIndex"] == 0 and assignment["selectedPanelSeats"] == 1
                    and assignment["licensedState"] == ("receiptLicensed" if waiting else phase)
                    and valid == waiting and assignment["validReceiptSeats"] == int(valid)
                    and seat["receiptStatus"] == ("valid" if valid else "none")
                    and assignment["coverageMask"] == (seat["mask"] if valid else 0), "Panel receipt mismatch")
            seats.append([cid, phase, claim["boundDaa"], seat["creditedDaa"], assignment["deadlineDaa"],
                          current[0], len(prior)])
            totals["validPanelReceipts"] += int(valid)
        else:
            require(claim["voidReason"] == "BindTimeout" and not prior, "missing stored Panel")
        cert = dict(final="not-certified", voided="withdrawn", receipt_licensed="pending")[phase]
        require(claim["securityCertification"] == cert and claim.get("claimLocalSettlement") is None
                and claim["payoutPendingSompi"] is None, "certification or settlement mismatch")
        totals.update({phase: 1, "historicalSeats": len(prior), "recordedSeats": len(current),
                       "differentSeatCounts": int(len(current) != len(prior))})
        if reserve >= doc["nowDaa"]:
            for point in (reserve-1, reserve, reserve+1):
                deadlines[str(point)].append(cid)
        summary.append(dict(cid=cid, phase=phase, reason=claim["voidReason"], cert=cert, priorSeats=len(prior),
                            shown=current, escrow=claim["escrowedRewardSompi"], reserve=reserve, now=doc["nowDaa"],
                            held=case["claimHeld"], tip=doc["tipBlock"]))
    require(summary == data["result"]["rows"] and seats == data["seats"], "audit summary differs")
    for schedule in (data["schedule"], data["waiting"]):
        for point, ids in schedule.items():
            require(ids and len(ids) == len(set(ids)), "duplicate deadline")
            for cid in ids:
                require((history[cid][1] == "receipt_licensed") == (schedule is data["waiting"]),
                        "wrong deadline group")
    merged = {point: sorted(data["schedule"].get(point, []) + data["waiting"].get(point, []))
              for point in data["schedule"].keys() | data["waiting"].keys()}
    require(merged == {point: sorted(ids) for point, ids in deadlines.items()}, "reservation boundary mismatch")
    status = Counter(duties.classify(int(point), [max(row["now"] for row in summary)]) for point in deadlines)
    return dict(totals, claims=len(summary), peers=len(PEERS), originalCuts=3, rereadClaims=20,
                reserveChecks=sum(map(len, deadlines.values())), evaluationPoints=len(deadlines), boundaryStatus=status,
                firstEvaluation=min(map(int, deadlines)), lastEvaluation=max(map(int, deadlines)),
                auditorReceipts=None, actualSettlement=None, currentProfilePasses=0)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    args = parser.parse_args()
    print(json.dumps(inspect(load(args.root)), sort_keys=True))
