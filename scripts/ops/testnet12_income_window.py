"""Reconcile the initial T12 1.7B owner's held budget with legacy Panel legs.

Read-only, scoped to the pre-recovery snapshot. A later settlement must be
tracked with its actual queue and coinbase receipt, never inferred here.
"""
from hashlib import blake2b
from collections import Counter
import json
from pathlib import Path
import sys

from smol_admission_carriers import REGISTRANT_BOND
from testnet12_mad2_capacity import amount
from testnet12_mad2_handoff import same
from testnet12_public_fence_preflight import digest64, require, uint, unique_object


def panel_id(root):
    """palw_bond_budget_fold_v1::native_income_id_v1, kind 1."""
    require(digest64(root), "bad Panel root")
    tx, index = REGISTRANT_BOND.split(":")
    raw = bytes.fromhex(root+tx) + int(index).to_bytes(4, "little") + b"\x01"
    return blake2b(raw, key=b"misaka-palw/bond-budget/native-income/v1").hexdigest()


def original_clocks(audit, detail):
    """Later, independent public claim detail. Compare immutable identities and original terms only."""
    cp, docs = detail["cp"], detail["raw"]
    voids = {panel_id(r["id"]): r for r in audit["claims"] if r["phase"].startswith("Voided {")}
    closed = [r["view"] for r in audit["rows"] if r["view"]["row"]["live"] is False]
    require(set(docs) == {voids[v["claimId"]]["id"] for v in closed}
            and cp["daa"] >= audit["daa"] and audit["windowDaa"] == 720, "wrong original clocks")
    reasons, offsets = Counter(), set()
    for entry in closed:
        claim = voids[entry["claimId"]]
        reply = docs[claim["id"]]
        doc = json.loads(reply["viewJson"], object_pairs_hook=unique_object)
        row, clocks = doc["claim"], doc["courtClocks"]
        reason = row["voidReason"]
        require(reply["available"] is reply["found"] is True
                and doc["tipBlock"] == cp["block"] and doc["tipDaa"] == cp["daa"]
                and reply["nowDaa"] == doc["nowDaa"] == cp["nowDaa"]
                and row["claimId"] == claim["id"] and row["classId"] == claim["class"]
                and row["phase"] == "voided" and claim["phase"].endswith("reason: "+reason+" }")
                and clocks["acceptedDaa"] == claim["accepted"] and uint(clocks["traceRetentionDaa"])
                and clocks["traceRetentionDaa"] + audit["windowDaa"] == entry["row"]["reuseNotBefore"],
                "wrong claim identity, void reason or original release")
        reasons[reason] += 1
        offsets.add(clocks["traceRetentionDaa"] - claim["accepted"])
    return dict(detailDaa=cp["daa"], detailBlock=cp["block"], voidReasons=dict(reasons),
                originalRetentionDaa=sorted(offsets), windowDaa=audit["windowDaa"])


def award_clock(audit, native):
    """Only the pinned public v4 capture, before a new licence or profile change."""
    proof = audit["awardAudit"]
    expected = dict(evaluatedAtDaa=native["nextDaa"], settledAnchors=native["settledAnchors"],
                    requiredDepth=native["secondClockDepth"], halted=True,
                    v4FinalTicksThisClockUnderCurrentRules=False,
                    currentHold="FOW1 export awaits settled-anchor maturity", recheckAtAward=True)
    last, window = proof["lastRetainedAnchorDaa"], proof["windowCourt"]
    require(same(proof["immediateAwardClock"], expected) and native["halted"] is True
            and proof["deferredAwardConfigured"] is proof["maturitySweepAtCandidate"] is False
            and uint(last) and window == 3000 and native["nextDaa"] >= last + 2*window
            and uint(proof["latestBoundDaa"]) and proof["latestBoundDaa"] <= native["nextDaa"]
            and proof["liveSompi"] == native["liveSompi"]
            and proof["pastBothBoundsAndHalted"] == proof["liveRows"] == native["liveRows"] > 0,
            "immediate award clock or full legacy vesting differs from the captured state")
    # The marker period is bounded to 2..16 by check_marker_clock. No period
    # can fit the signed service or inclusion bounds of this exact profile.
    errors = {str(i): "signed Court stages cannot fit their shared marker windows" for i in range(2, 17)}
    span = 2 * proof["mergeSetBound"]
    delay = proof["supplierDelay"]
    require(same(proof["calendarErrors"], errors) and span == 360 and delay == 1
            and proof["inclusion"] == 32 < span and proof["serviceDaa"] == 2 < span + delay,
            "unexpected shared Court calendar")
    return dict(clock=expected, lastRetainedAnchorDaa=last, haltThresholdDaa=last + 2*window,
                pastBothBoundsAndHalted=proof["pastBothBoundsAndHalted"], latestBoundDaa=proof["latestBoundDaa"],
                rejectedCalendarPeriods=len(errors), minimumInclusionDaa=span, minimumServiceDaa=span+delay,
                inclusionDaa=proof["inclusion"], serviceDaa=proof["serviceDaa"],
                deferredAwardConfigured=False, maturitySweepAtCandidate=False)


def reconcile(audit, readers, detail):
    require(len(readers) == audit["copies"] and len(readers) in (3, 4), "wrong observation count")
    readers = [dict(item, vest=dict(item["vest"], native={
        k:v for k,v in item["vest"]["native"].items() if k != "measuredMsPerDaa"
    })) for item in readers]
    raw = readers[0]
    require(all(same(raw, row) for row in readers), "different vesting readers")
    cp, reply, bond = raw["cp"], raw["vest"], raw["bond"]
    n = reply["native"]
    require(reply["available"] is n["available"] is n["rcorePlusActive"] is n["bondKnown"] is True
            and cp["block"] == audit["block"] == audit["carriage"]["parent"]
            and reply["stateRoot"] == audit["carriage"]["root"] and n["tipDaa"] == cp["daa"] == audit["daa"]
            and n["nextDaa"] == cp["nowDaa"] == bond["nowDaa"] and same(bond, audit["owner"])
            and n["bond"] == bond["bond"] == REGISTRANT_BOND and n["claimId"] == n["payoutAddress"] == ""
            and n["nextAfter"] == reply["execNextAfter"] == "" and reply["execRows"] == []
            and reply["execRowsTotal"] == 0 and n["rowsTotal"] == len(n["rows"]) > 0, "wrong owner or carriage")
    require(n["halted"] is True and n["secondClockDepth"] == 30 and n["secondClockEscapedDepth"] is None
            and n["payeeHoldsCollateral"] is False and n["lockLiveRows"] == 0 and not n["nextBlockMoves"]
            and n["nextBlockStopped"] == "not_latched" and n["latchedRows"] == 0
            and amount(n["createdSompi"]) == amount(n["liveSompi"])+amount(n["movedSompi"])+amount(n["burnedSompi"]),
            "changed chain maturity or totals")
    require(audit["withdrawalWindow"] is audit["heldAfterReleaseOnly"] is bond["withdrawalHeld"] is True
            and audit["withdrawalLiability"] is False and bond["openClaims"] == 0
            and bond["latestReleaseDaa"] == (1 << 64)-1 and not audit["queues"], "different withdrawal holds")
    seats = {}
    for row in n["rows"]:
        key = panel_id(row["claimId"])
        leg, = row["legs"]
        require(key not in seats and leg["kind"] == "seat" and leg["payeeBond"] == REGISTRANT_BOND
                and uint(leg["sompi"]) and leg["sompi"] == row["legsSompi"] > 0
                and row["stage"] == "maturing" and row["maturedAt"] is None and row["daaClockMet"] is True
                and row["daSessionOpen"] is row["lockLive"] is row["matureNow"] is row["inNextBlock"] is False
                and row["etaEstimated"] is True and row["expiryDaa"] == row["finalDaa"]+3000
                and row["secondClockBoundDaa"] == row["expiryDaa"]+6000 <= n["nextDaa"]
                and row["licencesNeeded"] == n["secondClockDepth"]
                and row["licencesSinceFinal"] == n["settledAnchors"]-row["settledAtFinal"] >= 0,
                "different Panel maturity or payee")
        seats[key] = row
    voids = {panel_id(r["id"]):r for r in audit["claims"] if r["phase"].startswith("Voided {")}
    total = live = face = 0
    seen, dates = set(), []
    for entry in audit["rows"]:
        view = entry["view"]
        key, row = view["claimId"], view["row"]
        value = row["reserved"]["rewardSompi"]
        require(view["nowDaa"] == cp["nowDaa"] and key not in seen and entry["releaseIndexed"] is True
                and row["inWindow"] is True and row["open"] is False and row["bond"] == REGISTRANT_BOND
                and row["origin"] == "NativeIncome" and row["consumed"]["rewardSompi"] == 0
                and uint(value) and value > 0, "unmatched budget row")
        seen.add(key)
        total += value
        if row["live"] is True:
            require(key in seats and key not in voids and value >= seats[key]["legsSompi"]
                    and row["acceptedDaa"] <= seats[key]["finalDaa"] and row["reuseNotBefore"] <= cp["daa"],
                    "missing or mismatched vesting leg")
            live += value
            face += seats[key]["legsSompi"]
        else:
            require(row["live"] is False and key in voids and key not in seats
                    and row["reuseNotBefore"] > cp["daa"], "unmatched closed Panel reservation")
            dates.append(row["reuseNotBefore"])
    require(dates and seats.keys() <= seen and total == bond["window"]["rewardSompi"] == audit["windowAfterReleaseOnly"]
            and face == amount(n["maturingSompi"]) == amount(reply["queryOutstandingSompi"]), "wrong income or window sum")
    return dict(**original_clocks(audit, detail), awardAudit=award_clock(audit, n),
                block=cp["block"], daa=cp["daa"], stateRoot=reply["stateRoot"], copies=len(readers),
                livePanelRows=len(seats), liveReservedSompi=live, vestingSompi=face,
                reserveAboveVestingSompi=live-face, voidedPanelRows=len(dates), voidedReservedSompi=total-live,
                voidedReuseRange=[min(dates),max(dates)], windowSompi=total, chainRows=n["liveRows"],
                chainLiveSompi=amount(n["liveSompi"]), settledAnchors=n["settledAnchors"],
                classIds=sorted({r["classId"] for r in seats.values()}), halted=True, paidVerified=False)


if __name__ == "__main__":
    def load(file):
        return json.loads(Path(file).read_bytes(), object_pairs_hook=unique_object)
    print(json.dumps(reconcile(*map(load, sys.argv[1:])), sort_keys=True))
