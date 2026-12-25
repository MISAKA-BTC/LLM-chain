"""T12 1.7B registrant after assignment. Read-only, never authorizes a Job or Claim."""
from math import isqrt
import re

from testnet12_mad2_assignment import c, capital, gate, require, same
from testnet12_mad2_capacity import amount

UNIT = 1_000_000
UNKNOWN_RELEASE = (1 << 64) - 1

# Fixed Testnet12 allocation policy, checked against the active view at each read.
START, SPAN, SEASONING = 18400, 720, 1


def epoch(daa):
    require(gate.uint(daa) and daa >= START, "outside T12 allocation policy")
    return (daa-START)//SPAN


def weight(text):
    require(isinstance(text, str) and re.fullmatch(r"0|[1-9][0-9]{0,154}", text)
            and int(text) < 2**512, "invalid allocation weight")
    return int(text)


def share(accrued, numerator, denominator):
    product = accrued * numerator
    return product // denominator if denominator and product < 2**512 else 0


FIRST_FROM = 33520
FIRST_PRICE = 320_084_650_080
EXEC_PRICE = 444_562_014_000  # RFC-0012 §3.5, T12 PostFinal ceiling and liability floor.
EXEC_EPOCHS = 2
EXEC_MAX_PRICES = 7


def ordinary(gross, total, dedicated):
    return min(gross, total) * (total - dedicated) // total


def lead_room_lower_bound(base, now, numerator, denominator, units, *, dedicated=0):
    """First possible full lead within this epoch, never a permit or an ETA.

    Zero visible units can hide excess reservations. Use the smallest reserve
    consistent with the read and recheck on the actual parent before signing.
    """
    require(all(gate.uint(x) for x in (base, now, units)) and base <= now < base + SPAN
            and 0 <= numerator <= denominator and 0 < denominator < 2**512,
            "invalid lead block window")
    require(dedicated in (0, UNIT), "unexpected dedicated allowance")
    total = SPAN * UNIT
    accrued = share(ordinary((now - base + 1) * UNIT, total, dedicated), numerator, denominator)
    require(units <= accrued, "lead room exceeds accrued opportunity")
    if not numerator:
        return None
    required = accrued - units + UNIT
    net = (required * denominator + numerator - 1) // numerator
    gross = (net * total + total - dedicated - 1) // (total - dedicated)
    ticks = (gross + UNIT - 1) // UNIT
    candidate = max(now, base + ticks - 1)
    if candidate >= base + SPAN or share(ordinary((candidate - base + 1) * UNIT, total, dedicated), numerator, denominator) < required:
        return None
    return candidate


def _exec_pool(view):
    """Check the full model-allocation reply, including listings without a weight row."""
    return _check_exec_pool(view, first_epoch=epoch(FIRST_FROM))


def _check_exec_pool(view, *, first_epoch):
    """Validate shared RPC accounting after the caller pins the activation profile."""
    e, pool = view["epoch"], view.get("firstExecPool")
    if pool is None:
        require(all("firstExec" not in r for r in view["models"]), "missing first EXEC pool")
        return e["accruedSompi"], {}, {}
    index = e["index"]
    require(view.get("firstLeadPool") is None and gate.uint(index) and index >= first_epoch
            and gate.uint(e["accruedSompi"])
            and same(pool["epoch"], index) and pool["truncated"] is False
            and isinstance(pool["models"], list) and same(pool["count"], len(pool["models"]))
            and gate.uint(pool["standbySompi"]) and pool["standbySompi"] <= EXEC_PRICE
            and gate.uint(pool["deductedSompi"]) and pool["deductedSompi"] <= e["accruedSompi"]
            and gate.uint(pool.get("refundedSompi"))
            and pool["deductedSompi"] + pool["refundedSompi"] <= EXEC_MAX_PRICES*EXEC_PRICE
            and same(pool["ordinaryAccruedSompi"], e["accruedSompi"] - pool["deductedSompi"]),
            "inconsistent first EXEC pool")
    grants = {}
    for item in pool["models"]:
        model = item["model"]
        status, funded, expiry = item["status"], item["fundedSompi"], item["expiresExclusiveEpoch"]
        ready = item["budgetReady"]
        require(gate.digest64(model) and model not in grants and type(ready) is bool
                and item["requiresSignedQuoteAndServiceChecks"] is True
                and (not ready or (status == "reserved" and not view["allocationRollPending"])),
                "invalid first EXEC identity or readiness")
        if status in ("queued", "used", "expired"):
            require(item["rewardSompi"] is funded is expiry is None, "invalid inactive first EXEC")
        else:
            require(same(item["rewardSompi"], EXEC_PRICE) and gate.uint(funded)
                    and ((status == "funding" and funded < EXEC_PRICE and expiry is None)
                         or (status == "waitingForJointReady" and funded == EXEC_PRICE and expiry is None)
                         or (status == "reserved" and funded == EXEC_PRICE and gate.uint(expiry)
                             and index < expiry <= index + EXEC_EPOCHS and expiry >= first_epoch+EXEC_EPOCHS)),
                    "invalid first EXEC funding or expiry")
        grants[model] = {k: v for k, v in item.items() if k != "model"}
    for row in view["models"]:
        require(same(row.get("firstExec"), grants.get(row["model"])), "inconsistent first EXEC model record")
    planned = pool.get("planned")
    require(isinstance(planned, list) and len(planned) <= EXEC_MAX_PRICES, "missing or oversized first EXEC plan")
    plans, anchors = {}, set()
    previous = ""
    for item in planned:
        require(isinstance(item, dict) and set(item) == {"model", "anchor", "deadlineExclusiveDaa", "fundedSompi"},
                "invalid first EXEC plan fields")
        model, anchor = item["model"], item["anchor"]
        require(gate.digest64(model) and previous < model and model not in grants
                and gate.digest64(anchor) and anchor not in anchors
                and gate.uint(item["deadlineExclusiveDaa"]) and item["deadlineExclusiveDaa"] > 0
                and gate.uint(item["fundedSompi"]) and item["fundedSompi"] <= EXEC_PRICE,
                "invalid or conflicting first EXEC plan")
        plans[model] = item
        previous = model
        anchors.add(anchor)
    # Standby, plans and active reserves may have been funded in a previous epoch.
    # The current deduction is the only amount removed from this epoch.
    return pool["ordinaryAccruedSompi"], grants, plans


def allocation(cp, model, view, *, class_id=c.CLASS):
    """Compare the selected allocation with the prospective clock. Never extrapolate across a roll."""
    index, next_index = epoch(cp["daa"]), epoch(cp["nowDaa"])
    base = START + index * SPAN
    e = view["epoch"]
    rolling = index != next_index
    require(gate.uint(cp["virtualDaa"]) and cp["nowDaa"] == max(cp["virtualDaa"], cp["daa"]+1) and cp["virtualDaa"] >= cp["daa"]
            and view["kind"] == "palwModelAllocation" and same(view["version"], 1)
            and view["tipBlock"] == cp["block"] and view["nowDaa"] == cp["nowDaa"]
            and view["engine"] is True and view["allocationRollPending"] is rolling
            and view["blockUnitsPerBlock"] == UNIT and view["truncated"] is False
            and same(view["fence"], dict(status="active", fromDaa=START, allocationFromDaa=START,
                                         allocationEpoch=next_index))
            and same(e["index"], index) and same(model["selectedAllocationEpoch"], index)
            and gate.uint(e["startDaa"]) and base <= e["startDaa"] <= cp["daa"]
            and same(view["nextAllocationEpochDaa"], base+SPAN) and same(model["nextAllocationBoundaryDaa"], base+SPAN)
            and gate.uint(e["accruedSompi"]), "inconsistent allocation clock or incomplete list")
    # A selected block may skip the nominal roll. Accrual starts at the
    # actual opening block, but this never extends the Fence-based epoch.
    opened = e["startDaa"]
    rows = view["models"]
    require(isinstance(rows, list) and same(view["modelCount"], len(rows))
            and all(gate.digest64(r["model"]) and gate.uint(r["epoch"]) and r["epoch"] <= index for r in rows)
            and len({r["model"] for r in rows}) == len(rows), "incorrect allocation roster")
    total = weight(e["sumA"])
    current = {r["model"]: r for r in rows if r["epoch"] == index}
    # Common admission rolls V3 with c=1 and alpha=3/2. Mirror PalwAllocationCurveV1::weight
    # including its u128 -> u64 clamp. Every current row contributes to the denominator.
    for r in current.values():
        require(same(r["cPermille"], 1000) and r["coefficientSource"] == "commonAdmissionEpoch",
                "wrong allocation coefficient")
        averaged = min(amount(r.get("capitalSompi")), (1 << 64) - 1)
        require(weight(r["weight"]) == isqrt(averaged**3), "wrong allocation capital weight")
    require(sum(weight(r["weight"]) for r in current.values()) == total, "wrong allocation weight sum")
    pool = view.get("firstLeadPool")
    dedicated = 0
    reward, exec_grants, plans = _exec_pool(view)
    usable = False
    if pool is not None:
        dedicated = UNIT
        reward = max(0, reward - FIRST_PRICE)
        require(base >= FIRST_FROM and same(pool, dict(epoch=index, totalBlockUnits=SPAN*UNIT, firstBlockUnits=UNIT,
                rewardBasis="actualCarveV2", totalRewardSompi=e["accruedSompi"], firstRewardSompi=FIRST_PRICE, ordinaryAccruedSompi=reward)),
                "inconsistent initial Lead pool")
        debits = 0
        for r in current.values():
            grant = r.get("firstLead")
            if grant is None:
                continue
            decision = grant["decision"]
            owner = grant["ownerEpoch"]
            require(decision in ("assigned", "reserved", "ordinary", "expired", "blocks", "reward", "blocksAndReward")
                    and gate.digest64(grant["firstId"]) and gate.uint(grant["marketPosition"])
                    and gate.uint(owner) and epoch(FIRST_FROM) <= owner <= index
                    and grant["expiresExclusive"] == START + (owner+1)*SPAN
                    and grant["rewardSompi"] == FIRST_PRICE
                    and (decision != "reserved" or owner == index)
                    and grant["usable"] is (decision == "reserved" and not rolling and e["accruedSompi"] >= FIRST_PRICE), "invalid first Lead record")
            debits += int(owner == index and decision in ("reserved", "assigned"))
            if r["model"] == class_id:
                usable = grant["usable"]
        require(debits <= 1, "overcommitted first Lead pool")
    else:
        require(all(r.get("firstLead") is None for r in rows), "missing initial Lead pool")
    # model_available returns zero for stale rows. The RPC still exposes
    # their old reserves, which must not be debited against the new epoch.
    for r in rows:
        require(gate.uint(r["reservedSompi"]), "wrong allocation reserve")
        gross = share(reward, weight(r["weight"]), total) if r["epoch"] == index else 0
        require(same(r["availableSompi"], max(0, gross - r["reservedSompi"])),
                "inconsistent allocation reward room")
    selected = model["selectedEpochAllocation"]
    row = current.get(class_id)
    require((row is None) == (selected is None), "missing selected model allocation")
    numerator = available = 0
    units = None if rolling or not total else 0
    if row is not None:
        numerator = weight(row["weight"])
        available = row["availableSompi"]
        require(same(selected["epoch"], index) and same(selected["epochStartDaa"], opened)
                and selected["weight"] == row["weight"]
                and same(selected["availableSompi"], available), "inconsistent model reward room")
        held = selected["availableBlockUnits"]
        units = row["availableBlockUnits"]
        if not total:
            require(held is units is None, "unexpected model cap during bootstrap")
        else:
            prior = share(ordinary((cp["daa"]-opened+1)*UNIT, SPAN*UNIT, dedicated), numerator, total)
            require(gate.uint(held) and held <= prior, "wrong selected block room")
            if rolling:
                require(units is None, "quoted across allocation boundary")
            else:
                increase = share(ordinary((cp["nowDaa"]-opened+1)*UNIT, SPAN*UNIT, dedicated), numerator, total)-prior
                # When the selected room is zero, the exact outstanding reserve is not exposed.
                require(gate.uint(units) and held <= units <= held+increase
                        and (not held or units == held+increase), "wrong candidate block room")
    mode = "rollPending" if rolling else "bootstrap" if not total else "funded"
    earliest = None if units is None else lead_room_lower_bound(opened, cp["nowDaa"], numerator, total, units, dedicated=dedicated)
    if earliest is not None and earliest >= base + SPAN:
        earliest = None
    result = dict(mode=mode, leadRoomLowerBoundDaa=earliest, selectedWeightSum=e["sumA"], selectedRewardRoomSompi=available,
                selectedEpoch=index, accruedSompi=e["accruedSompi"], reservedSompi=row["reservedSompi"] if row else None,
                candidateBlockUnits=units, oneLeadBlockFits=None if units is None else (usable or units >= UNIT))
    if view.get("firstExecPool") is not None:
        plan = plans.get(class_id)
        if plan is not None:
            require(model["marketExists"] is False and model["effectiveAdmissionYes"] is not False
                    and model["authorized"] is model["miningAuthorized"] is False,
                    "first EXEC plan conflicts with an existing opening")
        result.update(firstExecModel=class_id, firstExec=exec_grants.get(class_id), firstExecPlan=plan,
                      ordinaryAccruedSompi=reward)
    if pool is not None:
        result.update(firstLeadUsable=usable, ordinaryLeadLowerBoundDaa=earliest)
        if usable:
            require(units is not None and numerator > 0, "held first Lead without active allocation")
            result["leadRoomLowerBoundDaa"] = cp["nowDaa"]
    return result


def exec_reward_room(identity, room, view, *, class_id=c.CLASS, expected_profile=None):
    """Separate the first paid reservation from ordinary model and Lead room."""
    # RC3's consensus identity is also used by the archived legacy-roll audit.
    from testnet12_first_lead_history import RC3

    rc3 = all(same(identity.get(k), value) for k, value in RC3.items())
    v4 = view.get("firstExecPool") is not None
    if not rc3:
        if not (v4 and expected_profile and set(expected_profile) == set(RC3)
                and expected_profile["genesis"] == RC3["genesis"] and expected_profile != gate.IDENTITY
                and all(same(identity.get(k), value) for k, value in expected_profile.items())
                and all(re.fullmatch("[0-9a-f]{64}", expected_profile[k]) and int(expected_profile[k], 16)
                        for k in ("params", "schedule"))):
            return dict(status="unknownProfile", requiredSompi=None, selectedModelRewardFits=None)
    required = EXEC_PRICE
    if view.get("firstLeadPool") is not None or (v4 and rc3):
        # The archived RC3 identity never has the first-Lead overlay.
        status = "inconsistentProfile"
    elif room["mode"] == "rollPending":
        status = "epochRollPending"
    elif room["mode"] == "bootstrap":
        status = "bootstrap"
    elif any(r["model"] == class_id and r["epoch"] != view["epoch"]["index"] for r in view["models"]):
        status = "staleModelRow"
    else:
        status = "selectedModelReward"
    ordinary = room["selectedRewardRoomSompi"] >= required if status == "selectedModelReward" else None
    result = dict(status=status, requiredSompi=required, selectedModelRewardFits=ordinary)
    if v4 and not rc3:
        require(room["firstExecModel"] == class_id and same(room["selectedEpoch"], view["epoch"]["index"]),
                "different first EXEC target or epoch")
        grant = room["firstExec"]
        ready = grant is not None and grant["budgetReady"]
        result.update(firstExecBudgetReady=ready, selectedExecRewardFits=True if ready else ordinary,
                      requiresSignedQuoteAndServiceChecks=True)
        if room["firstExecPlan"] is not None:
            # Even a fully funded YES can still be awaiting market registration.
            result.update(firstExecPlan=room["firstExecPlan"], selectedExecRewardFits=False,
                          firstExecBudgetReady=False)
            if room["mode"] != "rollPending":
                result["status"] = ("firstExecPlanned" if view["nowDaa"] < room["firstExecPlan"]["deadlineExclusiveDaa"]
                                    else "firstExecPlanDeadlineReached")
        elif ready:
            result["status"] = "firstExecReserved"
    return result


def bond_window(view, cp, collateral):
    """Per-dimension differences only. Joint limits and per-claim terms still apply."""
    require(view["kind"] == "palwBondBudget" and same(view["version"], 1) and view["engine"] is True
            and view["bond"] == c.REGISTRANT_BOND and same(view["capitalSompi"], collateral)
            and view["nowDaa"] == cp["nowDaa"] and type(view["withdrawalHeld"]) is bool
            and same(view["fence"], dict(status="active", fromDaa=START, allocationFromDaa=START,
                                         allocationEpoch=epoch(cp["nowDaa"]))), "wrong bond budget")

    def vector(doc):
        fields = ("claims", "rewardSompi", "blockUnits", "roundRights")
        require(all(gate.uint(doc[k]) for k in fields), "invalid bond dimension")
        return dict({k: doc[k] for k in fields}, finalWeight=amount(doc["finalWeight"]))

    caps = vector(view["caps"])
    window = view["window"]
    fields = ("openClaims", "latestReleaseDaa", "liabilityHoldUntil", "openLiabilitySompi", "openFinalWeight")
    if window is None:
        require(all(view[k] is None for k in fields), "partial bond window")
        used = dict.fromkeys(caps, 0)
    else:
        used = vector(window)
        require(all(gate.uint(view[k]) for k in fields[:3]), "invalid bond release or open count")
        for key in fields[3:]:
            amount(view[key])
        if (view["openClaims"] or view["liabilityHoldUntil"] > cp["nowDaa"]
                or (any(used.values()) and view["latestReleaseDaa"] > cp["nowDaa"])):
            require(view["withdrawalHeld"], "missing bond withdrawal hold")
    # A pending payment may have no known release DAA. Never present MAX as an ETA.
    release = view["latestReleaseDaa"]
    return dict(used=used, caps=caps, remaining={k: max(0, caps[k]-used[k]) for k in caps},
                withdrawalHeld=view["withdrawalHeld"], openClaims=view["openClaims"],
                releaseUnknown=release == UNKNOWN_RELEASE, latestReleaseDaa=None if release == UNKNOWN_RELEASE else release,
                liabilityHoldUntil=view["liabilityHoldUntil"])


def sample(peer, cp, model, bond_amount, expected_pin=None):
    """Called inside the stable peer/epoch checks of assignment_follow.collect."""
    who, selected, parents = capital._pin(peer, {})
    require(same(selected, cp) and (expected_pin is None or same((who, selected, parents), expected_pin)),
            "different producer checkpoint or reader")
    tx, idx = c.REGISTRANT_BOND.split(":")
    facts = peer.call("getPalwProducerFacts", dict(classId=c.CLASS, withBond=True,
                      bondTransactionId=tx, bondIndex=int(idx)))
    require(facts["available"] is facts["bondKnown"] is True and facts["isBaseClass"] is False
            and facts["chainPoint"] == cp["block"] and facts["daaScore"] == cp["virtualDaa"]
            and facts["classId"] == model["model"] == c.CLASS
            and facts["artifactRoot"] == model["registeredTirInventoryRoot"] == c.INVENTORY
            and model["activeContainerRegistrantBond"] == c.REGISTRANT_BOND
            and same(model["containerBinding"], dict(containerRoot=c.CONTAINER, boundDaa=31891))
            and c.REGISTRANT_BOND in facts["lockedBondOutpoints"] and gate.digest64(facts["bondOperatorId"])
            and gate.uint(facts["bondCollateral"]) and 0 < facts["bondCollateral"] <= bond_amount
            and gate.uint(facts["bondProducerFloorShortfall"]), "different producer, collateral or chain point")
    capital.registrant_key(facts)
    reason = facts["notReadyReason"]
    require(type(model["miningAuthorized"]) is bool and isinstance(reason, str)
            and (reason or facts["bondProducerFloorShortfall"] == 0),
            "inconsistent producer verdict")
    view = capital._view(peer, "model-allocation", "")
    room = allocation(cp, model, view)
    bond = capital._view(peer, "bond-budget", c.REGISTRANT_BOND)
    budget = bond_window(bond, cp, facts["bondCollateral"])
    require(same(capital._pin(peer, {}), (who, selected, parents)), "producer profile or checkpoint changed")
    # Compare complete RPC documents on all four readers. Different debits
    # can produce identical residual room after saturation or rounding.
    profile = {k: expected_pin[0][k] for k in gate.IDENTITY if k in expected_pin[0]} if expected_pin else None
    return dict(room=room, execRewardRoom=exec_reward_room(who, room, view, expected_profile=profile), bondWindow=budget,
                allocationViewSha256=capital.model_digest(view), bondBudgetViewSha256=capital.model_digest(bond),
                operator=facts["bondOperatorId"], collateralSompi=facts["bondCollateral"],
                producerFloorShortfallSompi=facts["bondProducerFloorShortfall"],
                committedSompi=amount(facts["bondCommitted"]), claimExposureSompi=amount(facts["bondClaimExposure"]),
                producerDaa=facts["daaScore"], producerHold=reason, miningAuthorized=model["miningAuthorized"],
                jobVerified=False, workerVerified=False, signingAuthorized=False)
