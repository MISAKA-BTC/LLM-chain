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


def coverage(audit, copies, services):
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
    return dict(block=cp["block"], daa=cp["daa"], copies=len(copies), licensed=counts["receipt_licensed"],
                notCertified=len(final_votes), approvals=sorted(final_votes), threshold=41,
                configuredCarrierCount=len(running), insufficientUnderConfiguration=shortfalls,
                additionalByBondIndex=dict(sorted(positions.items())), executionVerified=False)


if __name__ == "__main__":
    def load(name):
        return json.loads(Path(name).read_bytes(), object_pairs_hook=unique_object)
    print(json.dumps(coverage(*map(load, sys.argv[1:])), sort_keys=True))
