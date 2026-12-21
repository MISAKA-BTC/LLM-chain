"""Prepare the unsigned Testnet12 first-Lead profile from an agreed seven-model snapshot.

Call with four separately pinned RPC observations. This does not sign, install,
or reinterpret an allocation. The native fold checks its own selected history.
"""
from testnet12_public_fence_preflight import digest64, require, uint, validate_model_ids
from testnet12_mad2_handoff import same
from testnet12_mad2_producer import FIRST_FROM, SPAN, allocation as check_allocation, epoch


def pending_census(observations, roster, predecessor):
    """Validate a pending epoch-20 observation without conferring a Fence."""

    validate_model_ids(roster)
    require(len(roster) == 7 and len(observations) == 4, "expected seven models and four peers")
    peers = [who for who, _ in observations]
    snap = observations[0][1]
    require(len({p["peer"] for p in peers}) == 4 and all(
        p["peer"] and uint(p["importEpoch"]) and all(p[k] == predecessor[k] for k in ("genesis", "params", "schedule"))
        for p in peers) and all(same(s, snap) for _, s in observations), "different predecessor, peers or snapshots")
    cp = snap["point"]
    daa = cp["daa"]
    require(uint(daa) and uint(cp["blue"]) and digest64(cp["block"]) and FIRST_FROM-SPAN <= daa < FIRST_FROM,
            "not a pending allocation epoch")
    require(set(snap["models"]) == set(roster) and snap["budget"]["tipBlock"] == cp["block"]
            and snap["budget"]["epoch"]["index"] == epoch(daa)
            and snap["budget"]["nextAllocationEpochDaa"] == FIRST_FROM, "different allocation or model roster")
    budget = snap["budget"]
    require(budget.get("firstLeadPool") is budget.get("firstExecPool") is None
            and all(r["model"] in roster for r in budget["models"]),
            "unexpected prior grant or unknown allocation model")
    for model, status in snap["models"].items():
        check_allocation(cp, status, budget, class_id=model)
    a = snap["allocation"]
    require(a["tipBlock"] == cp["block"] and a["assigned"] is True and a["bondActive"] is True and a["effective"] == []
            and same(a["sequence"], 1) and a["pendingSinceEpoch"] == 19 and a["pendingPromotionEpoch"] == 21
            and a["pendingPromotionDaa"] == FIRST_FROM and a["pending"], "no matching first pending assignment")
    eligible = {k for k, m in snap["models"].items() if m["marketExists"] and m["effectiveAdmissionYes"] is True}
    rows = snap["opening"]
    require(len(rows) == len(eligible) and {r["model"] for r in rows} == eligible, "missing or duplicate opening evidence")
    seen = {}
    scores = {}
    for row in rows:
        blue, block = row["blue"], row["block"]
        require(digest64(block) and uint(blue) and 0 < blue <= cp["blue"] and uint(row["daa"]) and row["daa"] <= daa
                and same(row["generation"], 1) and isinstance(row["tags"], list) and "4d41443251433033" in row["tags"]
                and scores.setdefault(blue, row["daa"]) == row["daa"]
                and seen.setdefault(blue, block) == block, "inconsistent opening receipt")
    require(len(set(seen.values())) == len(seen), "duplicated opening block")
    ordered = [scores[b] for b in sorted(scores)]
    require(ordered == sorted(ordered), "opening DAA regressed on selected history")
    require(len({part["model"] for part in a["pending"]}) == len(a["pending"]),
            "duplicate model in pending assignment")
    for part in a["pending"]:
        model = part["model"]
        require(model in eligible and snap["models"][model]["miningAuthorized"] is True
                and snap["models"][model]["selectedEpochAllocation"] is None
                and uint(part["amountSompi"]) and part["amountSompi"] > 0, "unverified pending model")
    return daa, seen


def candidate(observations, roster, predecessor):
    daa, seen = pending_census(observations, roster, predecessor)
    require(daa + 100 < FIRST_FROM, "no normal Fence before initial allocation")
    return dict(prior_params=predecessor["params"], prior_schedule=predecessor["schedule"],
                genesis=predecessor["genesis"], activation_daa=daa+100,
                openings=[[blue, seen[blue]] for blue in sorted(seen)]+[None]*(7-len(seen)))


def _opening(peer, model, status, point):
    from testnet12_mad2_follow import model_digest
    from testnet12_paid_producer import _view

    row = _view(peer, "mad2-admission", model)
    data = row["model"]
    require(row["selectedBlock"] == point["block"] and row["selectedDaa"] == point["daa"]
            and row["nowDaa"] == point["nowDaa"] and data["model"] == model
            and model_digest(data) == status["modelViewSha256"], "changed admission receipt")
    decision = data["effectiveAdmissionBlock"]
    require(digest64(decision), "missing admission block")
    block = peer.call("getBlock", dict(hash=decision, includeTransactions=True))["block"]
    header, verbose = block["header"], block["verboseData"]
    require(header["hash"] == decision == verbose["hash"] and verbose["isChainBlock"] is True,
            "admission outside selected history")
    return dict(model=model, block=decision, blue=header["blueScore"], daa=header["daaScore"],
                generation=data["effectiveAdmissionOpening"]["generation"],
                tags=[tx["payload"][:16] for tx in block["transactions"][1:]])


def _read_fleet(clients, expected, roster, predecessor):
    """Read four pinned views even when the normal publication window has closed."""
    from concurrent.futures import ThreadPoolExecutor
    from testnet12_mad2_follow import model_status
    from testnet12_paid_producer import _pin, _view
    from smol_admission_carriers import REGISTRANT_BOND

    validate_model_ids(roster)
    require(len(clients) == len(expected) == 4 and len(roster) == 7, "incomplete fleet or roster")

    def read(peer, pin):
        start = _pin(peer, predecessor)
        who, cp, parents = start
        require(same(who, pin), "unexpected peer or import generation")
        allocation = _view(peer, "capital-assignment", REGISTRANT_BOND)
        budget = _view(peer, "model-allocation", "")
        require(all(r["nowDaa"] == cp["nowDaa"] for r in (allocation, budget))
                and allocation["bond"] == REGISTRANT_BOND, "assignment owner or clock changed")
        models, openings = {}, []
        authority = None
        for model in sorted(roster):
            current, status = model_status(peer, model, cp, cp["virtualDaa"])
            require(current is not None and (authority is None or same(authority, current)), "authority changed")
            authority = current
            models[model] = status
            if status["marketExists"] and status["effectiveAdmissionYes"] is True:
                openings.append(_opening(peer, model, status, cp))
        require(same(_pin(peer, predecessor), start), "chain changed during census")
        return who, dict(point=cp, parents=sorted(parents), allocation=allocation, budget=budget,
                         models=models, opening=openings, authority=authority)

    with ThreadPoolExecutor(max_workers=4) as pool:
        observations = list(pool.map(read, clients, expected))
    return observations


def observe_first_exec(clients, expected, profile, model, *, registration=None):
    """Read a pinned T12 successor without requiring an ordinary assignment or its journal.

    The optional registration is a CLI jobs[].registrationQuote. Its freeze
    parent is the tip, whose header commits to its selected parent's state.
    Neither a preview nor a reserved budget is evidence of a signed Job.
    """
    from concurrent.futures import ThreadPoolExecutor
    from palw_fleet_pin import selected
    from testnet12_mad2_follow import model_status
    from testnet12_mad2_producer import EXEC_PRICE, exec_reward_room
    from testnet12_paid_producer import _pin, _view

    require(digest64(model) and len(clients) == len(expected) == 4
            and len({p["peer"] for p in expected}) == 4, "incomplete first EXEC fleet or model")

    def read(peer, pin):
        who, cp, parents = _pin(peer, profile)
        require(same(who, pin), "unexpected first EXEC reader")
        authority, status = model_status(peer, model, cp, cp["virtualDaa"])
        require(authority is not None and status["commonAdmissionActive"] is True
                and status["effectiveAdmissionYes"] is status["marketExists"] is True
                and status["authorized"] is status["miningAuthorized"] is True
                and status["stopped"] is status["burnPaused"] is status["marketMigrationPending"] is False
                and status["marketMigrationWaitingClaim"] is None, "unconfirmed model opening or mining authority")
        view = _view(peer, "model-allocation", "")
        room = check_allocation(cp, status, view, class_id=model)
        funds = exec_reward_room(who, room, view, class_id=model, expected_profile=profile)
        require("firstExecBudgetReady" in funds, "missing first EXEC profile or selected pool")
        reading = dict(point=cp, parents=parents, authority=authority, modelStatus=status, budget=view,
                       room=room, execRewardRoom=funds)
        if registration is not None:
            # The CLI quotes the carried book. It cannot advance that book
            # across an allocation roll, even if the tip already rolled.
            parent = selected(peer, cp["parent"])
            require(parent["block"] != cp["block"] and parent["blue"] < cp["blue"]
                    and view["epoch"]["startDaa"] <= parent["daa"] <= cp["daa"],
                    "different first EXEC state parent or allocation epoch")
            reading["stateParent"] = parent
        return reading

    def recheck(peer, pin, data):
        require(same(_pin(peer, profile), (pin, data["point"], data["parents"])), "first EXEC reader changed")

    with ThreadPoolExecutor(max_workers=4) as pool:
        readings = list(pool.map(read, clients, expected))
        list(pool.map(recheck, clients, expected, readings))
    result = readings[0]
    require(all(same(r, result) for r in readings), "different first EXEC observations")
    if registration is not None:
        cp = result["point"]
        require(isinstance(registration, dict) and registration.get("status") == "native-unsigned-admission-quote"
                and isinstance(registration.get("fundingAtParent"), dict), "missing unsigned first EXEC registration quote")
        preview = registration["fundingAtParent"]
        daa, blue = registration.get("candidateDaa"), registration.get("candidateBlue")
        liability = EXEC_PRICE * 4  # T12 export cap 250 per mille.
        require(result["execRewardRoom"]["firstExecBudgetReady"] is True
                and registration.get("freezeParent") == cp["block"]
                and registration.get("point") == preview.get("block") == cp["parent"] and registration["class"] == model
                and registration["ticketQualifiedPanel"] is True and same(registration["signatures"], 0)
                and same(registration.get("privateKeyReads"), 0)
                and registration["fundsCommitted"] is False and preview.get("firstExecDebit") is True
                and uint(blue) and blue > cp["blue"]
                and uint(daa) and daa == cp["virtualDaa"] and same(preview["evaluatedAtDaa"], daa)
                and same(preview["allocationEpoch"], epoch(daa)) and epoch(daa) == epoch(cp["daa"])
                and same(preview["rewardSompi"], EXEC_PRICE) and preview["minimumLiabilitySompi"] == str(liability)
                and uint(preview["bondCollateralSompi"]) and preview["bondCollateralSompi"] >= liability,
                "inconsistent first EXEC registration preview")
    return dict(result, model=model, matchingPeers=4, profile=profile, fundingPreviewMatched=registration is not None,
                jobVerified=False, workerVerified=False, lifetimeNonUseConfirmed=False, signingAuthorized=False)


def observe_fleet(clients, expected, roster, predecessor):
    observations = _read_fleet(clients, expected, roster, predecessor)
    return candidate(observations, roster, predecessor), observations


def observe_legacy_roll(clients, expected, roster, predecessor, before):
    """Only for the unmodified legacy profile. Never returns a deployable rule."""
    after = _read_fleet(clients, expected, roster, predecessor)
    return audit_legacy_roll(before, after, roster, predecessor), after


def rc3_allocation_view(profile, cp, budget):
    """Interpret RC3's displayed duration without modifying the saved reply.

    RC3 computed nextAllocationEpochDaa from the first selected block of
    the epoch. Its separate admission view and the consensus roll use the
    original Fence. Correct only that exact display discrepancy here.
    """
    from testnet12_first_lead_history import RC3
    if (not same(profile, RC3) or budget.get("firstExecPool") is not None
            or budget.get("firstLeadPool") is not None):
        return budget
    from testnet12_mad2_producer import START
    base = START + epoch(cp["daa"]) * SPAN
    opened = budget["epoch"]["startDaa"]
    if (uint(opened) and base < opened <= cp["daa"]
            and same(budget["nextAllocationEpochDaa"], opened + SPAN)):
        return dict(budget, nextAllocationEpochDaa=base + SPAN)
    return budget


def audit_legacy_roll(before, after, roster, predecessor):
    """Compare two snapshots. Absence of live reservations cannot establish non-use."""
    from testnet12_mad2_producer import UNIT, share, weight
    pending_census(before, roster, predecessor)
    old = before[0][1]
    require(len(after) == 4 and same([p for p, _ in before], [p for p, _ in after]),
            "peer, import or predecessor changed")
    s = after[0][1]
    require(all(same(r, s) for _, r in after), "different selected roll snapshots")
    cp, budget, a = s["point"], s["budget"], s["allocation"]
    daa = cp["daa"]
    require(uint(daa) and FIRST_FROM <= daa < FIRST_FROM + SPAN
            and digest64(cp["block"]) and cp["block"] != old["point"]["block"]
            and uint(cp["blue"]) and cp["blue"] > old["point"]["blue"],
            "expected a selected legacy epoch 21 block")
    prior = old["allocation"]
    require(a["tipBlock"] == cp["block"] and a["nowDaa"] == cp["nowDaa"]
            and a["bond"] == prior["bond"] and a["assigned"] is True and a["bondActive"] is True
            and same(a["sequence"], 1) and same(a["effective"], prior["pending"])
            and a["pending"] is None and a["pendingPromotionDaa"] is None
            and a["pendingPromotionEpoch"] is None, "changed or unpromoted assignment")
    require(set(s["models"]) == set(roster) and budget.get("firstLeadPool") is budget.get("firstExecPool") is None
            and all(r["model"] in roster for r in budget["models"])
            and same(s["opening"], old["opening"]), "market history or pool changed")
    view = rc3_allocation_view(predecessor, cp, budget)
    for model, status in s["models"].items():
        check_allocation(cp, status, view, class_id=model)
    total = weight(budget["epoch"]["sumA"])
    rows = {r["model"]: r for r in budget["models"] if r["epoch"] == epoch(daa)}
    evidence = []
    for part in prior["pending"]:
        model = part["model"]
        status = s["models"][model]
        require(model in rows and status["miningAuthorized"] is True
                and status["effectiveAdmissionYes"] is True and status["marketExists"] is True,
                "missing allocation or authority")
        row = rows[model]
        value = weight(row["weight"])
        require(value > 0, "zero allocation weight")
        gross = share((daa - budget["epoch"]["startDaa"] + 1) * UNIT, value, total)
        held = status["selectedEpochAllocation"]["availableBlockUnits"]
        evidence.append(dict(model=model, reservedSompi=row["reservedSompi"],
                             blockUnitDeficit=gross-held))
    return dict(beforeBlock=old["point"]["block"], selectedBlock=cp["block"],
                observedDaa=daa, nextEpochDaa=FIRST_FROM+SPAN, evidence=evidence,
                openedDaa=budget["epoch"]["startDaa"], reportedNextEpochDaa=budget["nextAllocationEpochDaa"],
                selectedAncestryConfirmed=False, lifetimeNonUseConfirmed=False,
                migrationAuthorized=False)


def prepare_rc3_overlay(clients, expected, original, profile, release):
    """Build only from a fresh RC3 census. Output is unsigned and not a cutover authorization."""
    from concurrent.futures import ThreadPoolExecutor
    from hashlib import sha256
    from testnet12_mad2_first_preflight import document
    from testnet12_mad2_models import REFERENCE
    from testnet12_mad2_payments import canonical
    from testnet12_paid_producer import _pin
    from testnet12_tb1_rc3 import pins

    predecessor, _ = pins(original, profile, release)
    roster = sorted(row["classId"] for row in document(REFERENCE.read_bytes())["classes"])
    rule, reads = observe_fleet(clients, expected, roster, predecessor)
    prev = document(profile)
    require("palw_first_lead_t12" not in prev, "first Lead already configured")
    raw = canonical(dict(prev, palw_first_lead_t12=rule))
    point = reads[0][1]["point"]
    require(point["nowDaa"] < rule["activation_daa"], "candidate already at Fence")

    # Each reader checked its own tip. Repeat after the slowest reader completed
    # to catch a reorg, restart or parent-set change on an earlier responder.
    def recheck(peer, read):
        who, cp, parents = _pin(peer, predecessor)
        expected_peer, snapshot = read
        require(same(who, expected_peer) and same(cp, snapshot["point"])
                and same(sorted(parents), snapshot["parents"]), "fleet changed after census")

    with ThreadPoolExecutor(max_workers=4) as pool:
        list(pool.map(recheck, clients, reads))
    return raw, dict(observations=reads, rule=rule, profileSha256=sha256(raw).hexdigest(),
                     priorProfileSha256=sha256(profile).hexdigest(), selectedBlock=point["block"],
                     deploymentAuthorized=False, signingAuthorized=False)
