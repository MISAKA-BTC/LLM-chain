"""Reconcile an ordinary T12 snapshot with non-void legacy lifecycle RPCs.

The service roster is a separate observation of configured bonds. Coverage
is an upper bound, never a claim of independent custody or replay readiness.
"""
from collections import Counter
import json
from pathlib import Path
import sys

from testnet12_income_window import digest64, require, same, uint, unique_object
from testnet12_mad2_seats import OWNERS


def replay_inputs(audit, views, details):
    """Match immutable job data to the native duty loop and the earlier RPC.
    The second detail sample can be later. It must agree on all original terms.
    """
    jobs = audit["legacyDuties"]["jobs"]
    operators = audit["legacyDuties"]["operators"]
    require(audit["legacyDuties"]["replayed"] is False and len(details) == audit["copies"]
            and all(same(row, details[0]) for row in details), "inconsistent detail readers")
    cp, observations = details[0]["cp"], details[0]["views"]
    ids = {key for key, row in views.items() if row["phase"] == "receipt_licensed"}
    require(uint(cp["daa"]) and cp["daa"] >= audit["daa"] and digest64(cp["block"])
            and len(observations) == len(ids) and ids == set(jobs) == {r["claim"]["claimId"] for r in observations},
            "missing legacy duty or duplicate claim")
    tx, = {r["bondTransactionId"] for r in json.loads(OWNERS.read_bytes())["candidates"]}
    require(set(operators) == {tx+":"+str(i) for i in range(8)}
            and all(set(rows) <= ids for rows in operators.values()), "wrong audit operator inventory")
    seats, lags = Counter(), Counter()
    for doc in observations:
        row = doc["claim"]
        key = row["claimId"]
        job, view = jobs[key], views[key]
        require(doc["tipBlock"] == cp["block"] and doc["tipDaa"] == cp["daa"] and doc["nowDaa"] == cp["nowDaa"]
                and doc["awaitsCapacityAudit"] is True and doc["gateCGoverns"] is True
                and job["header"] == row["acceptedBlock"] and job["acceptedDaa"] == row["acceptedDaa"]
                and job["acceptedBlue"] == row["acceptedBlueScore"] and job["licensed"] == row["phaseDaa"] == view["phaseDaa"]
                and job["producer"] == row["executorBond"] == view["bond"] and job["class"] == row["classId"] == view["classId"]
                and job["retainedUntil"] == doc["courtClocks"]["traceRetentionDaa"] >= cp["nowDaa"]
                and row["phase"] == view["phase"] and job["freePrompt"] is row["freePrompt"] is job["heldToFinal"] is False
                and job["prefillDraw"] is True and all(digest64(job[k]) for k in ("header","baseAnchor","execution","trace","output","artifact")),
                "changed original terms or no replay input")
        eligible = {bond for bond, rows in operators.items() if key in rows and rows[key] is True}
        require(eligible == set(view["capacityAudit"]["additionalEligibleBonds"])
                and job["required"] == 2 and len(job["received"]) == len(row["seats"]) == 1
                and {job["received"][0], row["seats"][0]} == {tx+":0", tx+":7"},
                "inconsistent audit turn, Panel seat or first receipt")
        seats[row["seats"][0].split(":")[1]] += 1
        lags[(job["acceptedDaa"]-job["sourceDaa"], job["acceptedBlue"]-job["sourceBlue"])] += 1
    require(len({job["artifact"] for job in jobs.values()}) == 1
            and all(len({job[k] for job in jobs.values()}) == len(ids) for k in ("header", "baseAnchor")),
            "different artifact or repeated original block")
    return dict(detailDaa=cp["daa"], detailBlock=cp["block"], panelSeats=dict(seats),
                distinctHeaders=len(ids), distinctBaseAnchors=len(ids),
                acceptanceOffsets=[dict(daa=d, blue=b, count=n) for (d, b), n in sorted(lags.items())],
                artifact=next(iter(jobs.values()))["artifact"], replayVerified=False)


def coverage(audit, copies, services, details):
    require(len(copies) == audit["copies"] in (3, 4) and all(same(copies[0], r) for r in copies),
            "different lifecycle observations")
    cp, views = copies[0]["cp"], copies[0]["views"]
    require(cp["block"] == audit["block"] == audit["carriage"]["parent"] and cp["daa"] == audit["daa"]
            and cp["nowDaa"] == audit["awardAudit"]["immediateAwardClock"]["evaluatedAtDaa"],
            "different committed parent")
    claims = {r["id"]: r for r in audit["claims"]}
    ids = {key for key, row in claims.items() if not row["phase"].startswith("Voided {")}
    require(len(claims) == len(audit["claims"]) and len(views) == len(ids)
            and {r["claimId"] for r in views} == ids, "incomplete non-void lifecycle inventory")

    tx, = {r["bondTransactionId"] for r in json.loads(OWNERS.read_bytes())["candidates"]}
    require(digest64(tx) and len(services) == 4, "invalid roster")
    running = set()
    for service in services:
        require(type(service["active"]) is bool, "invalid service observation")
        if not service["active"]:
            continue
        require(service["configFlag"] is False, "configuration file not inspected")
        if service["keyFlag"] is True and service["feeFlag"] is True and service["bond"]:
            running.add(service["bond"])

    counts, final_votes, positions, shortfalls = Counter(), [], Counter(), 0
    for view in views:
        key = view["claimId"]
        native = claims[key]
        require(view["tipBlock"] == cp["block"] and view["nowDaa"] == cp["nowDaa"]
                and view["kind"] == "palwClaimLifecycle" and view["route"] == "chain"
                and view["classId"] == native["class"] and view["voided"] is False
                and view["gateCGoverns"] is True and view["securityCertified"] is False
                and view["verificationRoute"] == "g14ModelPanelOne"
                and uint(view["phaseDaa"]) and native["accepted"] <= view["phaseDaa"] <= cp["daa"],
                "different lifecycle or contract")
        capacity, cert = view["capacityAudit"], view["certification"]
        require(capacity["status"] == "applicable" and capacity["requiredReceipts"] == 2,
                "unknown legacy audit requirement")
        if view["phase"] == "receipt_licensed":
            require(native["phase"] == "ReceiptLicensed { licensed_daa: %d }" % view["phaseDaa"]
                    and view["bond"] == tx+":5" and view["final"] is False
                    and cert is None and view["certificationCode"] == "pending"
                    and capacity["satisfied"] is False and capacity["awaiting"] is True
                    and capacity["auditedAtDaa"] is None and same(capacity["validReceipts"], 1),
                    "unexpected licensed claim")
            eligible = capacity["additionalEligibleBonds"]
            require(len(eligible) == len(set(eligible)) and all(v in {tx+":"+str(i) for i in range(8)}
                    and v != view["bond"] for v in eligible), "invalid additional audit roster")
            positions.update(int(v.split(":")[1]) for v in eligible)
            shortfalls += int(not running.intersection(eligible))
        else:
            require(native["phase"] == "Final { final_daa: %d }" % view["phaseDaa"]
                    and view["phase"] == "final" and view["final"] is True
                    and capacity["validReceipts"] == 2 and capacity["satisfied"] is True
                    and capacity["awaiting"] is False and uint(capacity["auditedAtDaa"])
                    and capacity["auditedAtDaa"] <= view["phaseDaa"] == cert["finalDaa"]
                    and view["certificationCode"] == "not-certified" and cert["outcome"] == "NotCertified"
                    and cert["attempt"] is True and uint(cert["approvals"]) and cert["approvals"] < cert["k"] == 41
                    and cert["deadlineDaa"] < cert["outcomeDaa"] <= cp["daa"], "unexpected legacy Final")
            final_votes.append(cert["approvals"])
        counts[view["phase"]] += 1
    require(counts["receipt_licensed"] and final_votes, "missing legacy cohort")
    inputs = replay_inputs(audit, {row["claimId"]: row for row in views}, details)
    return dict(block=cp["block"], daa=cp["daa"], copies=len(copies), replayInputs=inputs, licensed=counts["receipt_licensed"],
                notCertified=len(final_votes), approvals=sorted(final_votes), threshold=41,
                configuredCarrierCount=len(running), insufficientUnderConfiguration=shortfalls,
                additionalByBondIndex=dict(sorted(positions.items())), executionVerified=False)


if __name__ == "__main__":
    def load(name):
        return json.loads(Path(name).read_bytes(), object_pairs_hook=unique_object)
    print(json.dumps(coverage(*map(load, sys.argv[1:])), sort_keys=True))
