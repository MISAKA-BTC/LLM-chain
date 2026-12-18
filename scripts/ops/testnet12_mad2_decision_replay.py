"""Cross-check the isolated MAD2 ledger output. No network, signing or dispatch."""

from copy import deepcopy
from pathlib import Path
import json

from testnet12_mad2_assignment_follow import assignment_state
from testnet12_mad2_capital import market_ready, terms
from testnet12_mad2_decision import check_receipt
from testnet12_mad2_follow import model_status
from testnet12_mad2_payments import canonical, document, gate, require
from testnet12_mad2_producer import allocation, c, same, UNIT


class Captured:
    def __init__(self, data):
        self.data = data

    def call(self, method, params):
        require(method == "getPalwFenceSchedule" and params == dict(view="mad2-admission", key=c.CLASS),
                "unexpected offline call")
        return dict(viewJson=canonical(self.data).decode(), nowDaa=self.data["nowDaa"], available=True, found=True)


def selected(view, yes, expected):
    daa = view["selectedDaa"]
    require(gate.uint(daa) and gate.digest64(view["selectedBlock"]) and view["nowDaa"] == daa+1,
            "different simulated clock")
    cp = dict(block=view["selectedBlock"], daa=daa, nowDaa=daa+1, virtualDaa=daa+1)
    authority, status = model_status(Captured(view), c.CLASS, cp, daa+1)
    require(authority and same(view["model"]["latestDecision"], expected)
            and status["authorized"] is status["miningAuthorized"] is status["marketExists"] is yes
            and market_ready(status) is yes and not status["marketMigrationPending"]
            and status["effectiveAdmissionYes"] is (True if yes else None), "unexpected model rights")
    point = dict(activation=32101, tip=cp["block"], daa=daa, virtual=daa+1, authority=authority,
                 registration=authority["block"])
    check_receipt(point, status, view, dict(deadlineExclusive=36197, generation=1),
                  dict(anchor=expected["anchor"], decisionMarker=expected["marker"], yes=yes))
    return cp, status


def review(data):
    require(data["sourceRootUnchanged"] is True and data["publicRosterUsedForSigning"] is False
            and data["coldUndoRedoPerBranch"] == 5 and len(data["cases"]) == 2, "wrong isolated scope")
    outcomes = []
    term = terms()
    for yes, case in zip((False, True), data["cases"], strict=True):
        require(case["yes"] is case["market"] is case["authorized"] is yes
                and same([case[k] for k in ("seats", "ballots", "retainedSignatures", "deadlineExclusive",
                                            "evidenceUntil", "decisionDaa", "firstChildDaa")],
                         [4, 3, 3, 36197, 36261, 32125, 32126]), "wrong isolated result")
        view = case["status"]
        decision = view["model"]["latestDecision"]
        require(gate.digest64(decision["anchor"]) and gate.digest64(decision["marker"]), "invalid receipt key")
        cp, _ = selected(view, yes, decision)
        require(cp["daa"] == case["firstChildDaa"] and gate.digest64(case["stateRoot"]), "wrong decision child")
        outcomes.append(dict(yes=yes, market=market_ready(view["model"]), stateRoot=case["stateRoot"],
                             decisionState=view["model"]["latestProposal"]["state"]))
        if not yes:
            require(case["capital"] is None, "unexpected assignment for NO")
            continue
        projection = case["capital"]
        require(same([projection[k] for k in ("assignmentSompi", "assignmentDaa", "promotionDaa", "emptySteps")],
                     [term["assignmentSompi"], 32128, 33520, 1393]), "changed assignment window")
        holder = projection["observations"][0]["capital"]["bond"]
        require(holder.endswith(":0") and gate.digest64(holder[:-2]) and holder != c.REGISTRANT_BOND,
                "unexpected capital holder")
        summary = []
        for daa, row in zip((32128, 32799, 32800, 33519, 33520, 33521), projection["observations"], strict=True):
            require(same(row["admission"]["authority"], view["authority"]), "changed test committee")
            cp, status = selected(row["admission"], yes, decision)
            require(cp["daa"] == row["daa"] == daa, "wrong allocation point")
            account = row["capital"]
            vector = [dict(model=c.CLASS, amountSompi=term["assignmentSompi"])]
            due = daa >= 33520
            require(account["tipBlock"] == cp["block"] and account["nowDaa"] == cp["nowDaa"]
                    and account["bond"] == holder and account["bondActive"] is account["assigned"] is True
                    and same([account[k] for k in ("sequence", "pendingSinceEpoch", "pendingPromotionEpoch",
                                                   "pendingPromotionDaa", "pending", "effective")],
                             [1, 19, None, None, None, vector] if due else [1, 19, 21, 33520, vector, []]),
                    "different test assignment")
            # A test holder is not the public container registrant.
            try:
                assignment_state(cp, account, row["admission"]["model"], dict(acceptingDaa=32128), term)
            except ValueError as error:
                require(str(error) == "wrong selected assignment clock or owner", "unexpected owner refusal")
            else:
                raise ValueError("test bond passed registrant gate")
            room = allocation(cp, status, row["allocation"])
            rolling = daa in (32799, 33519)
            require(row["bootstrap"] is (not due) and row["budgetOnlyLeadCheck"] is True
                    and room["mode"] == ("rollPending" if rolling else "funded" if due else "bootstrap")
                    and same(row["selectedRoom"], (daa-33519)*UNIT if due else None)
                    and same(room["candidateBlockUnits"], (daa-33518)*UNIT if due else None),
                    "wrong allocation or lead margin")
            summary.append(dict(daa=daa, effective=due, selectedRoom=row["selectedRoom"], **room))
    require(data["cases"][0]["status"]["authority"] != data["cases"][1]["status"]["authority"],
            "test committees reused")
    return dict(outcomes=outcomes, allocation=summary, publicOwnerAccepted=False, jobVerified=False)


def self_check(data):
    # Mutate only captured responses. Never contact a node or invoke a signer.
    tests = [
        (("publicRosterUsedForSigning",), True),
        (("cases", 0, "market"), True),
        (("cases", 1, "retainedSignatures"), 2),
        (("cases", 1, "capital", "assignmentSompi"), 0),
    ]
    rows = ("cases", 1, "capital", "observations")
    for suffix, value in [
        ((0, "admission", "authority"), data["cases"][0]["status"]["authority"]),
        ((1, "capital", "bond"), "77"*64+":0"),
        ((2, "capital", "pendingPromotionDaa"), 32800),
        ((3, "allocation", "allocationRollPending"), False),
        ((4, "selectedRoom"), 0),
        ((5, "allocation", "models", 0, "capitalSompi"), "0"),
    ]:
        tests.append((rows+suffix, value))
    for path, value in tests:
        changed = deepcopy(data)
        item = changed
        for key in path[:-1]:
            item = item[key]
        item[path[-1]] = value
        try:
            review(changed)
        except ValueError:
            continue
        raise ValueError(f"accepted invalid response at {path}")
    return len(tests)


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", type=Path)
    parser.add_argument("--self-check", action="store_true")
    args = parser.parse_args()
    capture = document(args.capture.read_bytes())
    result = review(capture)
    if args.self_check:
        result["rejectedMutations"] = self_check(capture)
    print(json.dumps(result, indent=2, sort_keys=True))
