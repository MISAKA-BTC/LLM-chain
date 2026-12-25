"""Read-only Testnet12 listing diagnostics, before any BFT vote or paid Job.

Report only existing worker capital. A virtual MOE3 reserve never backs an
EXEC quote. No prediction of future income, signatures or service capacity.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import json
from pathlib import Path

from testnet12_first_lead import check_allocation, rc3_allocation_view, same
from testnet12_first_lead_history import RC3
from testnet12_mad2_first_preflight import document
from testnet12_mad2_follow import model_digest, model_status
from testnet12_mad2_producer import EXEC_MAX_PRICES, EXEC_PRICE, _exec_pool, exec_reward_room, share, weight
from testnet12_paid_producer import _pin, _view
from testnet12_public_fence_preflight import digest64, require, uint, validate_model_ids


def service_observation(cp, committee):
    """Blue and DAA bounds on the selected generation are independent."""
    require(committee["kind"] == "palwTb1Committee" and same(committee["version"], 1)
            and committee["network"] == "testnet-12" and committee["selectedTip"] == cp["block"]
            and same(committee["nowDaa"], cp["daa"]) and same(committee["selectedTipBlueScore"], cp["blue"]),
            "different TB1 selected point")
    recovery, current = committee["initialRecovery"], committee.get("currentGeneration")
    if current is None:
        return dict(status="initialRecoveryMissing" if recovery["state"] == "absent" else "generationUnavailable")
    require(current["signingAuthorized"] is False, "unexpected signing indication")
    if current["stage"] == "HistoryUnavailable" or "execWindow" not in current:
        return dict(status="windowUnavailable")
    window = current["execWindow"]
    freeze, release, block = window["freezeBlue"], window["releaseFromDaa"], window["jointReadyBlock"]
    require(recovery["state"] == "authorized" and recovery["profile"] == "commonBondDuties"
            and digest64(current["assignment"]) and uint(current["generation"])
            and uint(current["keysRegistered"]) and current["keysRegistered"] <= 4
            and uint(freeze) and uint(release) and min(freeze, release) > 0
            and (block is None or digest64(block)), "inconsistent TB1 service window")
    if cp["blue"] >= freeze or cp["nowDaa"] >= release:
        status = "execWindowClosed"
    elif current["keysRegistered"] < 4:
        status = "dutyKeysMissing"
    elif block is None and cp["blue"] + 1 >= freeze:
        # This RPC reports post-state at the selected tip. Even a one-Blue
        # child would already be at the close, too late for joint PREPARED.
        # A larger gap alone cannot prove a matching candidate will exist.
        status = "noJointReadyBeforeExecClose"
    elif block is None:
        status = "waitingForJointReady"
    else:
        status = "jointReadyObserved"
    return dict(status=status, assignment=current["assignment"], generation=current["generation"],
                keysRegistered=current["keysRegistered"], freezeBlue=freeze, releaseFromDaa=release, jointReadyBlock=block)


def _proposal_state(peer, cp, status, plan):
    """Bind preparation to the exact opening, including a YES awaiting registration."""
    row = _view(peer, "mad2-admission", plan["model"])
    data = row["model"]
    proposal = data.get("latestProposal")
    deadline = plan["deadlineExclusiveDaa"]
    require(row["selectedBlock"] == cp["block"] and same(row["selectedDaa"], cp["daa"])
            and same(row["nowDaa"], cp["nowDaa"]) and model_digest(data) == status["modelViewSha256"]
            and isinstance(proposal, dict) and proposal.get("anchor") == plan["anchor"]
            and same(proposal.get("deadlineExclusive"), deadline)
            and same(proposal.get("generation"), 1)
            and data.get("latestProposalConflictingQuorums") is None,
            "first EXEC plan differs from the selected MAD2 proposal")
    if proposal.get("state") == "BFT_APPROVED":
        # The live approval pointer is installed only with the market.
        decision = data.get("latestDecision")
        require(isinstance(decision, dict) and decision.get("yes") is True
                and digest64(decision.get("block")) and decision["block"] == proposal.get("decisionBlock")
                and decision.get("anchor") == plan["anchor"], "missing first EXEC approval")
        opening = decision.get("opening")
        state = "awaitingRegistration"
    else:
        require(proposal.get("decisionBlock") is None and data.get("latestDecision") is None
                and status["effectiveAdmissionYes"] is None, "unexpected first EXEC decision")
        if cp["nowDaa"] >= deadline and proposal.get("state") == "EXPIRED_UNDECIDED":
            return "proposalWindowClosed"
        require(proposal.get("state") == "VOTING", "first EXEC proposal is not pending")
        opening = data.get("pendingAdmissionOpening")
        state = "pendingProposal"
    require(isinstance(opening, dict) and same(opening.get("generation"), proposal["generation"]),
            "first EXEC plan differs from the selected generation")
    return state if cp["nowDaa"] < deadline else "proposalWindowClosed"


def _rc3_ordinary_exec(model, room, funds, view):
    """After allocation validation, invert the *reward* share at fixed reserves.

    RC3 reserves no Lead units for EXEC. A difference in global accrual is
    neither a time estimate nor spendable money. Never project into a roll.
    """
    fits = funds["selectedModelRewardFits"]
    out = dict(status=funds["status"], selectedRewardFits=fits, requiredBlockUnits=0,
               selectedShortfallSompi=None, additionalEpochAccrualSompi=None,
               nextEpochDaa=view["nextAllocationEpochDaa"])
    if fits is None:
        return out
    out["selectedShortfallSompi"] = max(0, EXEC_PRICE - room["selectedRewardRoomSompi"])
    row = next((r for r in view["models"] if r["model"] == model), None)
    if row is None or not (n := weight(row["weight"])):
        out["status"] = "noCurrentWeight"
        return out
    total = weight(room["selectedWeightSum"])
    target = EXEC_PRICE + row["reservedSompi"]
    # Gross share, including reserves hidden by saturating subtraction at zero.
    needed = (target * total + n - 1) // n
    if needed >= 1 << 64 or share(needed, n, total) < target:
        out["status"] = "unreachableAtFixedWeights"
        return out
    out["additionalEpochAccrualSompi"] = max(0, needed - room["accruedSompi"])
    return out


def diagnose(who, profile, cp, models, view, committee):
    service = service_observation(cp, committee)
    view = rc3_allocation_view(profile, cp, view)
    pool = view.get("firstExecPool")
    details = {}
    candidates = []
    for model, status in sorted(models.items()):
        room = check_allocation(cp, status, view, class_id=model)
        funds = exec_reward_room(who, room, view, class_id=model, expected_profile=profile)
        grant = room.get("firstExec")
        if pool is not None:
            require("firstExecBudgetReady" in funds, "unknown first EXEC profile")
        # A previous listing, expired grant, reapproval or legacy migration
        # cannot be treated as a fresh listing by this diagnostic.
        if grant is not None:
            state = grant["status"]
        elif status["marketExists"] or (status["effectiveAdmissionYes"] is not None and room.get("firstExecPlan") is None):
            state = "existingDecisionOrMarket"
        elif (status["commonAdmissionActive"] is not True or status["marketMigrationPending"]
              or status["stopped"] or status["burnPaused"] or status["authorized"]):
            state = "notNewOpening"
        else:
            state = status["planStatus"] if room.get("firstExecPlan") is not None else "prospectiveOpening"
            candidates.append(model)
        details[model] = dict(state=state, miningAuthorized=status["miningAuthorized"],
                              firstExecBudgetReady=funds.get("firstExecBudgetReady"),
                              modelViewSha256=status["modelViewSha256"])
        if same(profile, RC3) and pool is None and view.get("firstLeadPool") is None:
            # Listing blockers concern the dedicated pool, not ordinary paid work.
            details[model]["rc3OrdinaryExec"] = _rc3_ordinary_exec(model, room, funds, view)
        if pool is not None and model in candidates:
            plan = room["firstExecPlan"]
            credited = plan["fundedSompi"] if plan and cp["nowDaa"] < plan["deadlineExclusiveDaa"] else 0
            details[model].update(planned=plan, shortfallBeforeStandbySompi=EXEC_PRICE-credited)
    blockers = []
    if service["status"] != "jointReadyObserved":
        blockers.append(service["status"])
    standby = shortage = remaining_cap = remaining_slots = None
    waiting, competing = [], []
    if pool is None:
        blockers.append("firstExecNotActive")
    else:
        standby = pool["standbySompi"]
        held = sum(r["status"] in ("waitingForJointReady", "funding") for r in pool["models"])
        remaining_slots = max(0, EXEC_MAX_PRICES - len(pool["planned"]) - held)
        # Refunds restore ordinary room, never the current epoch's carve limit.
        remaining_cap = EXEC_MAX_PRICES * EXEC_PRICE - pool["deductedSompi"] - pool["refundedSompi"]
        waiting = sorted(r["model"] for r in pool["models"]
                         if r["status"] in ("queued", "funding", "waitingForJointReady"))
        if view["allocationRollPending"]:
            blockers.append("epochRollPending")
        if waiting:
            blockers.append("earlierReservationsNeedReview")
        if candidates:
            if sum(details[m]["planned"] is None for m in candidates) > remaining_slots:
                blockers.append("insufficientProposalSlots")
            # This is a lower bound for this batch alone. Do not equate
            # headroom under the cap with realized worker funds.
            need = sum(details[m]["shortfallBeforeStandbySompi"] for m in candidates)
            shortage = max(0, need - standby)
            if any(details[m]["state"] == "proposalWindowClosed" for m in candidates):
                blockers.append("proposalWindowClosed")
            competing = [p["model"] for p in pool["planned"] if p["model"] not in candidates
                         and cp["nowDaa"] < p["deadlineExclusiveDaa"] and p["fundedSompi"] < EXEC_PRICE]
            if need and competing:
                blockers.append("otherPendingProposalsNeedReview")
            if shortage:
                blockers.append("insufficientStandby")
            if shortage > remaining_cap:
                blockers.append("batchExceedsRemainingEpochCap")
    if not candidates:
        blockers.append("noNewOpening")
    return dict(point=cp, models=details, service=service, standbySompi=standby, quoteSompi=EXEC_PRICE,
                prospectiveModels=candidates, standbyShortfallSompi=shortage, earlierModels=waiting,
                competingPlannedModels=competing, remainingProposalSlots=remaining_slots,
                remainingEpochCarveLimitSompi=remaining_cap, lifetimeNonUseConfirmed=False,
                blockers=blockers, diagnosticOnly=True, fundsCommitted=False, jobVerified=False,
                signingAuthorized=False, activationAllowed=False, admissionAuthorized=False,
                requiresRecheck=["selectedOpening", "signedQuote", "fundingBond", "feeInputs",
                                 "prepared", "materialCapacity", "verificationCapacity"])


def observe(clients, expected, models):
    validate_model_ids(models)
    require(len(clients) == len(expected) == 4 and len({p["peer"] for p in expected}) == 4,
            "expected four independent pins")
    profile = {k: expected[0][k] for k in RC3}
    require(profile["genesis"] == RC3["genesis"] and all(all(p[k] == profile[k] for k in profile) for p in expected),
            "different Testnet12 profiles")

    def read(peer, pin):
        start = _pin(peer, profile)
        who, cp, parents = start
        require(same(who, pin), "peer or import changed")
        statuses = {}
        authority = None
        for model in sorted(models):
            current, statuses[model] = model_status(peer, model, cp, cp["virtualDaa"])
            require(current is not None and (authority is None or same(authority, current)), "inconsistent MAD2 authority")
            authority = current
        budget = _view(peer, "model-allocation", "")
        if budget.get("firstExecPool") is not None:
            _, _, plans = _exec_pool(budget)
            for model, status in statuses.items():
                if model in plans:
                    status["planStatus"] = _proposal_state(peer, cp, status, plans[model])
        committee = _view(peer, "tb1-committee", "")
        return start, dict(authority=authority, parents=sorted(parents), models=statuses,
                           budget=budget, committee=committee, point=cp)

    with ThreadPoolExecutor(4) as workers:
        rows = list(workers.map(read, clients, expected))
        ends = list(workers.map(lambda p: _pin(p, profile), clients))
    require(all(same(a, b[0]) for a, b in zip(ends, rows)), "tip, parents or import changed")
    first = rows[0][1]
    require(all(same(s, first) for _, s in rows), "different listing observations")
    return dict(diagnose(expected[0], profile, first["point"], first["models"], first["budget"], first["committee"]),
                profile=profile, matchingPeers=4)


def main():
    from testnet12_public_fence_observe import WsRpc
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ports", type=int, nargs=4, required=True)
    parser.add_argument("--pins", type=Path, required=True)
    parser.add_argument("--model-id", action="append", required=True)
    args = parser.parse_args()
    expected = document(args.pins.read_bytes())["peers"]
    with ExitStack() as stack:
        clients = [stack.enter_context(closing(WsRpc(port=p, timeout=120))) for p in args.ports]
        print(json.dumps(observe(clients, expected, args.model_id), indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
