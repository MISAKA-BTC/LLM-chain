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
            and same(e["index"], index) and same(model["selectedAllocationEpoch"], index) and same(e["startDaa"], base)
            and same(view["nextAllocationEpochDaa"], base+SPAN) and same(model["nextAllocationBoundaryDaa"], base+SPAN)
            and gate.uint(e["accruedSompi"]), "inconsistent allocation clock or incomplete list")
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
    reward = e["accruedSompi"]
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
        require(same(selected["epoch"], index) and same(selected["epochStartDaa"], base)
                and selected["weight"] == row["weight"]
                and same(selected["availableSompi"], available), "inconsistent model reward room")
        held = selected["availableBlockUnits"]
        units = row["availableBlockUnits"]
        if not total:
            require(held is units is None, "unexpected model cap during bootstrap")
        else:
            prior = share(ordinary((cp["daa"]-base+1)*UNIT, SPAN*UNIT, dedicated), numerator, total)
            require(gate.uint(held) and held <= prior, "wrong selected block room")
            if rolling:
                require(units is None, "quoted across allocation boundary")
            else:
                increase = share(ordinary((cp["nowDaa"]-base+1)*UNIT, SPAN*UNIT, dedicated), numerator, total)-prior
                # When the selected room is zero, the exact outstanding reserve is not exposed.
                require(gate.uint(units) and held <= units <= held+increase
                        and (not held or units == held+increase), "wrong candidate block room")
    mode = "rollPending" if rolling else "bootstrap" if not total else "funded"
    earliest = None if units is None else lead_room_lower_bound(base, cp["nowDaa"], numerator, total, units, dedicated=dedicated)
    result = dict(mode=mode, leadRoomLowerBoundDaa=earliest, selectedWeightSum=e["sumA"], selectedRewardRoomSompi=available,
                selectedEpoch=index, accruedSompi=e["accruedSompi"], reservedSompi=row["reservedSompi"] if row else None,
                candidateBlockUnits=units, oneLeadBlockFits=None if units is None else (usable or units >= UNIT))
    if pool is not None:
        result.update(firstLeadUsable=usable, ordinaryLeadLowerBoundDaa=earliest)
        if usable:
            require(units is not None and numerator > 0, "held first Lead without active allocation")
            result["leadRoomLowerBoundDaa"] = cp["nowDaa"]
    return result


def exec_reward_room(identity, room, view):
    """Judge only ordinary model reward already accrued at the selected parent."""
    # RC3's consensus identity is also used by the archived legacy-roll audit.
    from testnet12_first_lead_history import RC3

    if not all(same(identity.get(k), value) for k, value in RC3.items()):
        return dict(status="unknownProfile", requiredSompi=None, selectedModelRewardFits=None)
    required = 444_562_014_000  # RC3: PostFinal cap and 250‰ export liability floor coincide.
    if view.get("firstLeadPool") is not None:
        # The archived RC3 identity never has the first-Lead overlay.
        status = "inconsistentProfile"
    elif room["mode"] == "rollPending":
        status = "epochRollPending"
    elif room["mode"] == "bootstrap":
        status = "bootstrap"
    elif any(r["model"] == c.CLASS and r["epoch"] != view["epoch"]["index"] for r in view["models"]):
        status = "staleModelRow"
    else:
        return dict(status="selectedModelReward", requiredSompi=required,
                    selectedModelRewardFits=room["selectedRewardRoomSompi"] >= required)
    return dict(status=status, requiredSompi=required, selectedModelRewardFits=None)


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
    return dict(room=room, execRewardRoom=exec_reward_room(who, room, view), bondWindow=budget,
                allocationViewSha256=capital.model_digest(view), bondBudgetViewSha256=capital.model_digest(bond),
                operator=facts["bondOperatorId"], collateralSompi=facts["bondCollateral"],
                producerFloorShortfallSompi=facts["bondProducerFloorShortfall"],
                committedSompi=amount(facts["bondCommitted"]), claimExposureSompi=amount(facts["bondClaimExposure"]),
                producerDaa=facts["daaScore"], producerHold=reason, miningAuthorized=model["miningAuthorized"],
                jobVerified=False, workerVerified=False, signingAuthorized=False)
