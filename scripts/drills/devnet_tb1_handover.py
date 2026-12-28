"""Check TB1 handover evidence at pinned selected tips. Read only."""
import re
from devnet_verification import require, text


def identity(value):
    return type(value) is str and bool(re.fullmatch("[0-9a-f]{128}", value)) and int(value, 16) != 0


def count(n):
    return type(n) is int and 0 <= n < 2**64


def snapshot(view):
    """Inspect palwTb1Committee RPC output. Do not infer private signing state."""
    current = view["currentGeneration"]
    require(view["kind"] == "palwTb1Committee" and identity(view["selectedTip"])
            and re.fullmatch(r"devnet(?:-[0-9]+)?", view["network"])
            and count(view["nowDaa"]) and count(view["selectedTipBlueScore"]) and current["signingAuthorized"] is False, "invalid selected point")
    profile = current["roleProtection"]
    require(current["candidateIntentRequired"] is True and profile["candidateIntentRequired"] is True
            and profile["fundedControlsActive"] is True and profile["keyIntakeEnabled"] is True
            and count(profile["activationDaa"]) and profile["activationDaa"] <= view["nowDaa"], "inactive protection")
    nxt = current["successor"]
    proof = nxt["keyRegistration"]
    lineage = (view["network"], current["assignment"], current["roleRound"], nxt["assignment"], nxt["resultBlock"])
    require(all(map(identity, lineage[1:])) and lineage[1] != lineage[3] and proof["intentLocked"] is True,
            "missing selected election")
    end = nxt["certificateDeadlineExclusiveDaa"]
    require(count(end) and count(current["roleDeadlineExclusiveDaa"]) and 0 < end <= current["roleDeadlineExclusiveDaa"]
            and proof["certificateDeadlineExclusiveDaa"] == end and count(proof["certificateDeadlineExclusiveDaa"])
            and count(proof["requiredKeys"]) and proof["requiredKeys"] == 4
            and count(proof["requiredPredecessorVotes"]) and proof["requiredPredecessorVotes"] == 3, "invalid authorization terms")
    rows = proof["seats"]
    require(type(rows) is list and len(rows) == 4, "missing seat")
    accepted = {}
    operators, bonds = set(), set()
    for seat, row in enumerate(rows):
        require(count(row["seat"]) and row["seat"] == seat and identity(row["operator"]), "wrong seat")
        outpoint = row["bond"]
        require(identity(outpoint["transactionId"]) and count(outpoint["index"]) and outpoint["index"] < 2**32,
                "invalid elected bond")
        bond = (outpoint["transactionId"], outpoint["index"])
        require(row["operator"] not in operators and bond not in bonds, "reused elected operator or bond")
        operators.add(row["operator"])
        bonds.add(bond)
        if row["state"] == "SelectedAccepted":
            require(identity(row["block"]) and identity(row["commitment"]) and count(row["blueScore"])
                    and row["blueScore"] <= view["selectedTipBlueScore"],
                    "incomplete selected key")
            accepted[seat] = (row["block"], row["commitment"], row["blueScore"])
        else:
            require(row["state"] == "NotSelected" and not {"block","commitment","blueScore"}.intersection(row),
                    "missing receipt cannot establish local signing state")
    missing = sorted(set(range(4)) - accepted.keys())
    require(proof["missingSeats"] == missing and all(count(i) for i in proof["missingSeats"])
            and count(nxt["keysRegistered"]) and nxt["keysRegistered"] == len(accepted), "inconsistent registration count")
    certified = "certificateBlock" in nxt
    expired = not certified and view["nowDaa"] >= end
    require(proof["certificateSelected"] is certified and proof["certificateWindowExpired"] is expired,
            "inconsistent certificate state")
    if certified:
        voters = proof["predecessorVoters"]
        require(not missing and identity(nxt["certificateBlock"]) and identity(nxt["authority"])
                and type(voters) is list and len(voters) == len(set(voters)) == 3 and all(count(i) and i < 4 for i in voters)
                and current["stage"] in ("WaitingForService", "RecheckSuccessorStart", "SuccessorExpired"),
                "invalid predecessor certificate")
    else:
        expected = "CertificateExpired" if expired else ("AwaitingSuccessorKeys" if missing else "AwaitingCertificate")
        require(current["stage"] == expected and "predecessorVoters" not in proof and "authority" not in nxt,
                "uncertified election advanced")
    hold = proof["selectedIntake"]
    short = None
    if hold["state"] == "Protected":
        edge = hold["edge"]
        require(missing and not expired and count(edge) and 2 <= edge <= 5 and count(hold["remainingEdges"])
                and hold["remainingEdges"] == 6-edge, "invalid protected position")
        short = len(missing) > 6-edge
        require(hold["insufficientForPending"] is short, "wrong remaining capacity")
    elif hold["state"] == "Exhausted":
        require(missing and not expired and count(hold["remainingEdges"]) and hold["remainingEdges"] == 0
                and hold["insufficientForPending"] is True, "incorrect exhaustion")
        short = True
    else:
        require(hold == {"state":"NoActiveHold"}, "unknown protected position")
    return dict(lineage=lineage, end=end, accepted=accepted, expired=expired, certified=certified,
                insufficient=short, seats=[(r["operator"], r["bond"]) for r in rows])


def departures(before, after):
    """Only compare observations of the same election. A fresh draw is a different scope."""
    a, b = map(snapshot, (before, after))
    require(all(a[k] == b[k] for k in ("lineage", "end", "seats")), "different election")
    if before["selectedTip"] == after["selectedTip"]:
        require(a == b and before["nowDaa"] == after["nowDaa"]
                and before["selectedTipBlueScore"] == after["selectedTipBlueScore"]
                and before["currentGeneration"] == after["currentGeneration"], "inconsistent selected tip")
    return [i for i, receipt in a["accepted"].items() if b["accepted"].get(i) != receipt]


def review(index, linked):
    """All inputs are session/commit/digest-checked by the D11 evidence reader."""
    require(index["kind"] == "tb1HandoverV1", "missing handover review")
    scenarios = index["observations"]
    require(set(scenarios) == {"oneKey", "threeKeys", "signedRelay", "startReplica", "congestion"},
            "incomplete TB1 failure coverage")
    for label, path in scenarios.items():
        case = linked(path)
        require(case["scenario"] == label and case["failureObserved"] is True, "different failure case")
        before, after = case["before"], case["after"]
        a, b = map(snapshot, (before, after))
        require(not departures(before, after), "lost selected key")
        require(before["selectedTip"] != after["selectedTip"] and before["nowDaa"] <= after["nowDaa"]
                and not a["expired"], "no observation interval")
        if label in ("oneKey", "threeKeys"):
            require(len(a["accepted"]) == len(b["accepted"]) == (1 if label == "oneKey" else 3)
                    and b["expired"] and count(case["newStarts"]) and case["newStarts"] == 0 and case["obligationsRetained"] is True,
                    "partial election did not stop safely")
        elif label == "signedRelay":
            seat = case["seat"]
            receipt = case["selectedReceipt"]
            require(count(seat) and seat not in a["accepted"] and seat in b["accepted"]
                    and receipt["assignment"] == b["lineage"][3] and count(receipt["seat"]) and receipt["seat"] == seat
                    and receipt["block"] == b["accepted"][seat][0] and receipt["transactionId"] == case["relayedTx"]
                    and after["nowDaa"] < b["end"] and identity(case["originalCommitment"])
                    and b["accepted"][seat][1] == case["originalCommitment"]
                    and case["signedTx"] == case["relayedTx"] and identity(case["signedTx"])
                    and count(case["ownerSignatures"]) and count(case["selectedPayments"])
                    and case["ownerSignatures"] == case["selectedPayments"] == 1, "unmatched relay")
        elif label == "startReplica":
            first, last = (v["currentGeneration"]["successor"] for v in (before, after))
            require(a["certified"] and b["certified"] and first["certificateBlock"] == last["certificateBlock"]
                    and first["authority"] == last["authority"]
                    and first["keyRegistration"]["predecessorVoters"] == last["keyRegistration"]["predecessorVoters"]
                    and all(count(case[k]) for k in ("normalStarts","recoveryStarts"))
                    and case["normalStarts"] + case["recoveryStarts"] == 1, "restart right not consumed once")
            started = case["started"]
            require(started["assignment"] == b["lineage"][3] and identity(started["startBlock"])
                    and started["authority"] == after["currentGeneration"]["successor"]["authority"]
                    and all(case[k] == started["startBlock"] for k in ("reorg", "restart", "ibd")), "wrong restored start")
        else:
            slots = before["currentGeneration"]["successor"]["keyRegistration"]["selectedIntake"]["remainingEdges"]
            require(len(a["accepted"]) == len(b["accepted"]) == 3 and a["insufficient"] is True
                    and b["expired"] and case["lateRejected"] is True
                    and count(case["templateSlots"]) and count(case["validationSlots"])
                    and case["templateSlots"] == case["validationSlots"] == slots, "unverified congestion")
    final = linked(index["final"])
    require(identity(final["claim"]) and final["g14Claim"] == final["claim"] and final["fullReplay"] is True
            and type(final["nodes"]) is dict and len(final["nodes"]) >= 4 and all(map(text, final["nodes"])) and identity(final["block"])
            and all(n["claim"] == final["claim"] and n["block"] == final["block"] for n in final["nodes"].values()),
            "missing same-claim G14 and four Final observations")
    return dict(scenarios=len(scenarios), claim=final["claim"], requiresRawEvidenceReview=True)
