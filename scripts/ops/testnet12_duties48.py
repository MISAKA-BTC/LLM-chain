"""Reconcile saved legacy duty observations. Supply the parent of duties48 and parent46."""
import argparse
from collections import Counter, defaultdict
import gzip
from hashlib import sha256
import json
from pathlib import Path

from testnet12_audit_fixtures import require
from testnet12_epoch35_fees import digest as fingerprint
import testnet12_parent46_pool as pool
from testnet12_resume_observations import PEERS, digest

MANIFEST = "7d4aaabe2c1ca258edf3c3374533c23c09cede07632ab68b14bc3765fe175b0f"
ONLY = {"24a9f2da", "293fbaf4", "4d6d609f", "54c20c02", "f00d464a", "6d066804"}


def load(root):
    folder = root / "duties48"
    manifest = (folder / "inputs.sha256").read_bytes()
    require(sha256(manifest).hexdigest() == MANIFEST, "changed duties48 manifest")
    data = {}
    for line in manifest.decode().splitlines():
        pin, name = line.split()
        raw = (folder / name).read_bytes()
        require(sha256(raw).hexdigest() == pin, "changed " + name)
        data[name] = json.loads(gzip.decompress(raw) if name.endswith(".gz") else raw)
    require(len(data) == 10, "incomplete duties48")
    data["pool"] = pool.load(root)
    return data


def classify(target, observations):
    """Use the first evaluation at or beyond target in capture order, even across rollback."""
    for score in observations:
        if score >= target:
            return "observed" if score == target else "missed"
    return "unreached"


def check_views(data, ids):
    fleet, stable = data["fleet.json"], data["rechecked.json"]
    rows = data["rechecked.gz"]
    require(fleet.keys() == stable.keys() == PEERS.keys() and len(rows) == len(data["rows.gz"]) == 21, "fleet")
    sink = stable["a"]["first"]
    for host, unit in PEERS.items():
        before, after = fleet[host], stable[host]
        require(before["unit"] == after["unit"] == unit and before["first"] != before["last"]
                and after["first"] == after["last"] == sink and sink[1] == 30674
                and len(before["rows"]) == len(after["rows"]) == 21, "observation points")
    for i, (panel, court, detail) in enumerate(rows):
        cid = ids[i]
        require(panel["claimId"] == court["claimId"] == detail["claim"]["claimId"] == cid
                and (detail["tipBlock"], detail["tipDaa"], detail["nowDaa"], court["nowDaa"])
                == (sink[0], 30674, 30675, 30675), "claim or clock mismatch")
        def hashes(p, c, d):
            return [fingerprint(p), fingerprint({k: v for k, v in c.items() if k != "nowDaa"}),
                    fingerprint({k: v for k, v in d.items() if k not in ("nowDaa", "tipBlock", "tipDaa")})]
        expected = hashes(panel, court, detail)
        require(hashes(*data["rows.gz"][i]) == expected, "changed claim across reads")
        for host in PEERS:
            old = fleet[host]["rows"][i]
            require(old[0] == cid and old[5:] == expected
                    and stable[host]["rows"][i] == [cid, 30674, 30675, 30675, sink[0], *expected], "peer view")
    trial = data["trial.gz"]
    require(trial["stable"] is True and trial["first"] == trial["last"] == sink and len(trial["rows"]) == 1,
            "trial point")
    cid, detail, court = trial["rows"][0]
    require(cid == ids[-1] and all(r["available"] is True and r["found"] is True and r["nowDaa"] == 30675
                                 for r in (detail, court)) and [court["view"], detail["view"]] == rows[-1][1:],
            "trial claim")
    return detail["nowDaa"]


def inventory(material, claims):
    require(material.keys() == PEERS.keys(), "material fleet")
    copies = defaultdict(dict)
    for host, unit in PEERS.items():
        directory = material[host]
        require(directory["unit"] == unit and directory["stable"] is True and directory["targetsStable"] is True
                and directory["dirExists"] == (host != "a"), "unstable inventory")
        for item in directory["kept"]:
            index = item["index"]
            if index >= len(claims):  # Other sampled jobs are outside the claim directory index.
                continue
            require(0 <= index and host not in copies[index] and directory["dirExists"]
                    and item["group"] == ("own" if host == "b" else "foreign")
                    and digest(item["sha256"], 64) and digest(item["sha3"]), "material record")
            copies[index][host] = (item["sha256"], item["sha3"], item["meta"][1])
    for i, claim in enumerate(claims):
        require(sorted(copies[i]) == sorted(claim["files"]) and len(set(copies[i].values())) <= 1,
                "different material or location")
    return copies


def inspect(data):
    claims = data["report.json"]["claims"]
    ids = [row["id"] for row in claims]
    require(len(ids) == len(set(ids)) == 21 and all(map(digest, ids)), "claim identities")
    now = check_views(data, ids)
    copies = inventory(data["material.json"], claims)
    pool.inspect(data["pool"])
    snapshot = data["pool"]["pool.json"]["a"]
    outputs = {r["outpoint"]: (r["scriptVersion"], r["scriptHex"]) for r in snapshot["reads"]["outpoints"]}
    tx = data["pool"]["pool-check.json"]["sameScript"][0].split(":")[0]
    roles = {f"{tx}:{i}" for i in (5, 7, 0)}
    require(len({snapshot["keys"][r][2] for r in roles}) == 3 and len({outputs[r] for r in roles}) == 1,
            "role keys or bond scripts")
    schedule, deadlines, only = defaultdict(list), set(), set()
    for i, row in enumerate(claims):
        panel, court, detail = data["rechecked.gz"][i]
        claim = detail["claim"]
        phase = row["phase"]
        require(phase == court["phase"] == claim["phase"] and row["awaiting"] == detail["awaitsCapacityAudit"]
                and panel["licensedState"] == {"final": "final", "receipt_licensed": "receiptLicensed"}.get(phase),
                "Panel/Court/Claim phase")
        if phase == "final":
            require(row["awaiting"] is False, "final claim awaiting audit")
            continue
        require(phase == "receipt_licensed" and row["awaiting"] is True and detail["gateCGoverns"] is True
                and court["claimHeld"] is True and claim["securityCertification"] == "pending"
                and row["escrow"] == claim["escrowedRewardSompi"] == 320084650080
                and row["sweep"] == detail["scheduledSweepDaas"] == [], "legacy hold")
        # The third assignment is reported only. The Panel RPC exposes the full replay seat.
        executor, full, auditor = row["roles"]
        require(row["common"] is True and {executor, full, auditor} == roles
                and executor == claim["executorBond"] == f"{tx}:5" and full == panel["fullSeat"]
                and claim["seats"] == [full] and panel["selectedPanelSeats"] == panel["validReceiptSeats"] == 1
                and len(panel["seats"]) == 1 and panel["seats"][0]["seatId"] == full
                and panel["seats"][0]["receiptStatus"] == "valid", "legacy roles")
        require("b" in copies[i] and set(copies[i]) <= {"b", "d" if full.endswith(":7") else "c"}, "copy host")
        if len(copies[i]) == 1:
            only.add(ids[i][:8])
        clock = row["clock"]
        deadline = clock["reserveHardDeadlineDaa"]
        require(clock == court["courtClocks"] == detail["courtClocks"]
                and clock["acceptedDaa"] == claim["acceptedDaa"] and deadline == claim["acceptedDaa"] + 10000,
                "original reserve deadline")
        deadlines.add(deadline)
        for point in (deadline - 1, deadline, deadline + 1):
            schedule[str(point)].append(ids[i])
    require(only == ONLY and len(deadlines) == 13 and len(schedule) == 26
            and sum(map(len, schedule.values())) == 45 and schedule == data["schedule.json"], "coverage or schedule")
    points = sorted(map(int, schedule))
    counts = Counter(classify(point, [now]) for point in points)
    require((points[0], points[-1]) == (31612, 33523) and counts["unreached"] == 26, "evaluation range")
    return dict(legacyAwaiting=15, finalExcluded=6, seat5OnlyInFourDirectories=sorted(only),
                rolesPerClaim=3, keyFingerprints=3, bondScripts=1, poolDaa=snapshot["reads"]["virtualDaa"],
                auditorSource="report.roles", panelPhase="receiptLicensed", courtAndClaimPhase="receipt_licensed",
                deadlines=len(deadlines), points=len(points), trialDaa=now, observed=counts["observed"],
                missed=counts["missed"], unreached=counts["unreached"], liveRecovery=None, independentOperators=None,
                deletionEligibility=None, networkWideAvailability=None, currentProfilePasses=0)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(inspect(load(parser.parse_args().root)), sort_keys=True))
