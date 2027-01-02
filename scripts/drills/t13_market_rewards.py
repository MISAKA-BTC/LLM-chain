"""Read-only T13 paid Devnet market and minimal-v2 reward checkpoints.

Run before, open, settled in one isolated run. This checks selected receipts,
not process autonomy, timing, or irreversible finality. See docs/devnet/t13-market-rewards.md.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import hashlib
import json
from pathlib import Path
import sys

from misaka_wrpc_json import PaidPeerRpc
from paid_model_admission_fleet import BASE, expected_ids, inspect_fleet, observer_ports, admission_pin
from palw_fleet_pin import selected
from protected_claim_observation import hash64, require
from testnet_rfc_qualification import check_issuance

HERE = Path(__file__).resolve().parent
sys.path.append(str(HERE.parent / "ops"))
sys.path.append(str(HERE / "isolated-resident-controller" / "acceptance"))
import t13_order_watch as orders
import observe_successor_four as resident

STAGES = ("before", "open", "settled")
CLAIM = "minimal-resident-claim-v1"
SCHEMA = "t13-market-rewards-v1"
amount = orders.amount


def subjects(plan, stage):
    models = plan["models"]
    expected_ids([BASE, *models], initial=plan.get("genesisModels"))
    hash64(plan["genesis"])
    hash64(plan["minimalActivation"])
    fields = ["buyer", "seller"]
    if stage != "before":
        fields += ["sell", "cancel"]
    if stage == "settled":
        fields += ["buy", "claim", "successor"]
    seen = set()
    for row in models.values():
        require(set(row) == set(fields), "wrong subjects for this checkpoint")
        require(hash64(row["buyer"]) != hash64(row["seller"]), "self trade")
        for key in fields[2:]:
            value = hash64(row[key])
            require(value not in seen, "reused order or claim")
            seen.add(value)
    return models


def market(stage, model, spec, wallets, book, previous):
    buyer, seller = wallets["buyer"], wallets["seller"]
    if stage == "before":
        return dict(wallets=wallets)
    for side, row in book.items():
        owner = "seller" if side == "sell" else "buyer"
        require(row["owner"] == spec[owner] and row["model"] == model and row["buy"] is (side != "sell")
                and row["orderId"] == spec[side] and amount(row["walletAtoms"], 128) == wallets[owner],
                "wrong owner, market, order or wallet")
        require(amount(row["burnSompi"]) == amount(row["grossSompi"]) // 20
                and amount(row["creatorSompi"]) == 0, "wrong burn-only fee schedule")
        if row["filledLots"] == "0":
            require(row["singleFill"] is None, "unfilled order has a trade")
    sell, cancel = book["sell"], book["cancel"]
    require(all(r["lotAtoms"] == sell["lotAtoms"] for r in book.values())
            and amount(cancel["tick"]) < amount(sell["tick"]) and not amount(cancel["filledLots"])
            and not amount(cancel["grossSompi"]), "invalid non-crossing cancellation")
    lots, lot = amount(sell["lots"]), amount(sell["lotAtoms"], 128)
    moved = lots * lot
    if stage == "open":
        require(all(r["status"] == "resting" and not amount(r["grossSompi"]) for r in book.values())
                and amount(sell["heldAtoms"], 128) == moved and amount(cancel["heldSompi"]) > 0
                and buyer == previous["wallets"]["buyer"] and seller + moved == previous["wallets"]["seller"],
                "missing reservation or incorrect wallet debit")
        return dict(wallets=wallets, book=book)
    for side in ("sell", "cancel"):
        require(all(book[side][k] == previous["book"][side][k] for k in ("tick", "lots", "lotAtoms", "orderId")),
                "resting order changed")
    buy = book["buy"]
    cost = lots * amount(sell["tick"]) * 100
    require(sell["status"] == buy["status"] == "filled" and amount(buy["lots"]) == lots
            and amount(buy["tick"]) >= amount(sell["tick"]) and amount(buy["grossSompi"]) == cost
            and amount(sell["grossSompi"]) == cost - amount(buy["burnSompi"]),
            "maker price or seller gross differs")
    require(cancel["status"] == "cancelled" and cancel["releasedSompi"] == previous["book"]["cancel"]["heldSompi"]
            and buyer == previous["wallets"]["buyer"] + moved and seller == previous["wallets"]["seller"],
            "cancel refund or POSITION transfer differs")
    net = amount(sell["grossSompi"]) - amount(sell["burnSompi"])
    fill = sell["singleFill"]
    require(isinstance(fill, dict) and fill == buy["singleFill"] == dict(
        block=hash64(fill["block"]), maker=spec["sell"], taker=spec["buy"], tick=sell["tick"],
        lots=sell["lots"], costSompi=str(cost), sellerNetSompi=str(net), burnSompi=str(cost-net),
        creatorSompi="0"), "missing or different maker/taker receipt")
    return dict(wallets=wallets, book=book, transferredAtoms=str(moved), sellerNetSompi=str(net))


def issued_legs(state, award, model):
    """Immutable Minimal v2 accounting, independent of a later market fill or expiry."""
    claim = hash64(state["claim"])
    check_issuance(state, claim)
    proof = state["retainedSourceConfirmation"]
    require(all(int(row["weightLittleEndianHex"], 16) for row in proof["confirmations"]),
            "zero confirming Work")
    offer, nominal = state["offer"], state["nominalReward"]
    issuance = state["actualIssuance"]
    quote, fee = issuance["quote"], state["feeFinalization"]
    reserved, c, unused = (amount(nominal[k + "Sompi"]) for k in ("reserved", "reward", "unconsumed"))
    require(reserved == amount(offer["reservedRewardSompi"]) == c + unused and c > 0
            and offer["class"] == model and state["expiredUnissuedRight"] is None,
            "wrong class, reservation, or expired entitlement")
    panel, lp = c // 20, c // 5
    paid = amount(fee["paidServiceSompi"])
    refund = min(panel, paid)
    unissued = panel - refund
    issued = c - unissued
    expected = dict(version=2, claim=claim, offer=hash64(offer["id"]), payer=hash64(offer["feePayer"]),
                    fee_finalization=hash64(fee["id"]), nominal_sompi=c, panel_budget_sompi=panel,
                    paid_service_sompi=paid, reimbursement_sompi=refund, unissued_sompi=unissued, issued_sompi=issued)
    require(quote == expected and all(type(quote[k]) is type(v) for k, v in expected.items()),
            "minimal v2 reimbursement or issuance differs")
    require(award["claim"] == claim and not award.get("deferredCustody")
            and award["minimalReviewSettlement"] == dict(version=2, offer=quote["offer"], payer=quote["payer"],
                feeFinalization=fee["id"], nominalSompi=str(c), actualIssuedSompi=str(issued), panelBudgetSompi=str(panel),
                paidServiceSompi=str(paid), payerReimbursementSompi=str(refund), unissuedSompi=str(unissued)),
            "award does not settle this minimal claim")
    receipt = award["receipt"]
    require(receipt["model"] == model and receipt["workConsumed"] is True
            and all(hash64(receipt[k]) == issuance[k] for k in ("block", "work", "source", "reservation")),
            "wrong award source, class, Work or reservation")
    purchase = c - 2 * panel - lp
    require([amount(receipt[k + "Sompi"]) for k in ("coinbase", "panel", "bft", "lp", "purchase")]
            == [c, panel, panel, lp, purchase], "nominal legs differ")
    return dict(issued=issued, unissued=unissued, unused=unused, refund=refund, bft=panel, purchase=purchase, lp=lp)


def settlement(state, award, model):
    legs = issued_legs(state, award, model)
    receipt = award["receipt"]
    issuance = state["actualIssuance"]
    purchase, lp, panel, refund = (legs[k] for k in ("purchase", "lp", "bft", "refund"))
    require(award["marketBurn"] is None and amount(receipt["unallocatedSompi"]) == 0,
            "market allocation burned or unallocated")
    gross, pool, miner = (amount(receipt[k + "Atoms"], 128) for k in ("gross", "lp", "miner"))
    require(purchase and pool == gross * lp // purchase and min(miner, pool) > 0 and gross == pool + miner,
            "POSITION award split differs")
    # This acceptance scenario requires a funded BFT payout. A held leg
    # remains a liability, even after its deadline.
    require(receipt["bftPaid"] is True and receipt["bftHeldSompi"] == "0" and panel > 0,
            "BFT payout still held or missing")
    funding, service, reserve = (award[k] for k in ("fundingOutput", "serviceFunding", "marketReserveFunding"))
    require(funding["sourcePolicy"] == "market-expiry-burn-v2" and service["applied"] is True
            and service["awardBlock"] == issuance["block"] and amount(service["amountSompi"]) == refund + panel
            and reserve["applied"] is True and reserve["marketFillBlock"] == hash64(receipt["marketTerminal"])
            and amount(reserve["reserveSompi"]) == purchase + lp, "missing or incorrect settlement debit")
    value = amount(funding["outputSompi"])
    source = funding
    for debit, key in ((service, "amountSompi"), (reserve, "reserveSompi")):
        require(hash64(source["transactionId"]) == debit["sourceTransactionId"]
                and source["index"] == debit["sourceIndex"], "funding outpoint changed")
        value -= amount(debit[key])
        source = debit["remainder"]
        require((source is None and value == 0) or
                (isinstance(source, dict) and value > 0 and amount(source["sompi"]) == value),
                "funding remainder differs")
    return dict(issuedSompi=str(legs["issued"]), unissuedSompi=str(legs["unissued"]), unusedReservationSompi=str(legs["unused"]),
                reimbursementSompi=str(refund), minerAtoms=str(miner), lpAtoms=str(pool))


def read_status(peer, view, key, kind, point):
    reply = peer.call("getPalwFenceSchedule", dict(view=view, key=key))
    require(reply["available"] is True and reply["found"] is True and reply["nowDaa"] == point["nowDaa"],
            "status unavailable or candidate clock changed")
    doc = json.loads(reply["viewJson"], object_pairs_hook=orders.unique)
    require(doc["version"] == 1 and doc["kind"] == kind and doc["selectedBlock"] == point["block"],
            "wrong selected status")
    return doc


def read_model(peer, node, ctx, model, spec, previous):
    stage, point, network = ctx
    tip = point["block"]
    wallets, book, roots = {}, {}, set()
    for side in ("buyer", "seller"):
        owner = spec[side]
        doc = read_status(peer, "moe3-wallet", f"{model}/{owner}", "palwMoe3Wallet", point)
        require(doc["model"] == model and doc["payer"] == owner and doc["marketExists"] is True,
                "wallet does not belong to this market")
        wallets[side] = amount(doc["atoms"], 128)
    for side in ("sell", "cancel", "buy"):
        if side not in spec:
            continue
        order = spec[side]
        reply = peer.call("getPalwFenceSchedule", dict(view=orders.VIEW, key=f"{tip}/{order}"))
        doc = orders.decode(reply, node, tip, order)
        require(doc["found"] and amount(doc["selectedBlue"]) == point["blue"]
                and amount(doc["selectedDaa"]) == point["daa"], "order unavailable at current checkpoint")
        roots.add(doc["nativePostStateRoot"])
        book[side] = doc["state"]
    result = market(stage, model, spec, wallets, book, previous)
    if stage == "settled":
        trade = selected(peer, book["buy"]["singleFill"]["block"])
        require(point["openBlue"] < trade["blue"] <= point["blue"], "trade outside observation window")
        result["trade"] = trade
        for key in ("claim", "successor"):
            claim = spec[key]
            reply = peer.call("getPalwFenceSchedule", dict(view=CLAIM, key=f"{tip}/{claim}"))
            doc = resident.checked_view(reply, CLAIM, tip, {"network": network})
            require(amount(doc["importEpoch"]) == node["importEpoch"] and amount(doc["selectedBlue"]) == point["blue"]
                    and amount(doc["selectedDaa"]) == point["daa"] and doc["found"], "claim not at current checkpoint")
            roots.add(doc["nativePostStateRoot"])
            state = resident.checked_claim(doc["state"], claim, amount(doc["rateClockAbsoluteMs"]))
            require(state["offer"]["class"] == state["original"]["model"] == model
                    and 0 < amount(state["original"]["ccu"]) <= amount(state["original"]["jobMaximumCcu"]),
                    "wrong model or invalid compute charge")
            result[key] = state
        award = read_status(peer, "moe3-award", spec["claim"], "palwMoe3Award", point)
        roots.add(hash64(award["root"]))
        require(award.get("receipt") and award.get("marketReserveFunding") and award.get("serviceFunding")
                and result["claim"].get("actualIssuance"), "award or applied debits pending")
        result["economics"] = settlement(result["claim"], award, model)
        result["award"] = award
        fill = selected(peer, award["receipt"]["marketTerminal"])
        issued = selected(peer, award["receipt"]["block"])
        next_job = result["successor"]["offer"]["accepted"]
        successor = selected(peer, next_job["block"])
        start = result["claim"]["offer"]["accepted"]
        original_job = selected(peer, start["block"])
        require(point["startBlue"] < original_job["blue"] == amount(start["blue"]) <= issued["blue"]
                and amount(start["daa"]) == original_job["daa"], "pre-existing or mismatched original Job")
        require(issued["blue"] <= fill["blue"] < successor["blue"] <= point["blue"]
                and amount(next_job["blue"]) == successor["blue"] and amount(next_job["daa"]) == successor["daa"]
                and issued["daa"] == int(result["claim"]["retainedSourceConfirmation"]["issuanceDaa"]),
                "successor Job must follow settlement on the selected branch")
        result["timeline"] = [original_job, issued, fill, successor]
    if stage != "before":
        require(len(roots) == 1, "market and claim post-state roots differ")
        result["root"] = roots.pop()
    return result


def check_distinct(rows):
    for field in ("job", "id", "rewardReservation", "work", "reservation"):
        ids = [hash64(row[key]["original" if field in ("work", "reservation") else "offer"][field])
               for row in rows.values() for key in ("claim", "successor")]
        require(len(ids) == len(set(ids)), f"repeated {field} across Jobs")
    inputs = [(r["award"]["fundingOutput"]["transactionId"], r["award"]["fundingOutput"]["index"])
              for r in rows.values()]
    require(len(set(inputs)) == len(inputs), "award funding source reused")


def read_file(path):
    raw = path.read_bytes()
    return json.loads(raw, object_pairs_hook=orders.unique), hashlib.sha256(raw).hexdigest()


def link(stage, previous, plan, manifest_digest, nodes, point):
    require(previous["schema"] == SCHEMA and previous["stage"] == STAGES[STAGES.index(stage) - 1]
            and previous["manifest"] == manifest_digest and previous["nodes"] == nodes
            and previous["point"]["blue"] < point["blue"], "checkpoint order, profile or process changed")
    old = previous["plan"]
    require(old["genesis"] == plan["genesis"] and old["minimalActivation"] == plan["minimalActivation"]
            and old["models"].keys() == plan["models"].keys(), "different run or model list")
    for model, spec in subjects(old, previous["stage"]).items():
        require(all(plan["models"][model][k] == v for k, v in spec.items()), "checkpoint subjects changed")


def pin(peers, tip, manifest):
    require(len(peers) in (4, 8), "expected four or eight observers")
    with ThreadPoolExecutor(max_workers=len(peers)) as pool:
        return admission_pin(peers, tip, manifest, pool.map)


def collect(peers, manifest, digest, plan, stage, previous, prior_digest):
    models = subjects(plan, stage)
    require(plan["genesis"] == manifest["genesis"] and manifest["network"] == "devnet-1"
            and plan.get("genesisModels") == manifest.get("genesisModels"), "wrong Devnet")
    tip = hash64(peers[0].call("getBlockDagInfo")["sink"])
    fleet = inspect_fleet(peers, tip, [BASE, *models], manifest)
    require(fleet["complete"], "BASE registration or paid admissions missing")
    before = fleet["identity"]
    cp = before["checkpoint"]
    nodes = [{k: row[k] for k in ("peer", "importEpoch")} for row in before["nodes"]]
    network = {k: cp[k] for k in ("genesis", "params", "schedule")}
    network["minimalActivation"] = plan["minimalActivation"]
    point = dict(fleet["point"], blue=cp["blue"])
    if stage != "before":
        link(stage, previous, plan, digest, nodes, point)

    point["startBlue"] = previous["point"]["startBlue"] if previous else point["blue"]
    if stage == "settled":
        point["openBlue"] = previous["point"]["blue"]

    def replica(pair):
        peer, node = pair
        if previous:
            prior = selected(peer, previous["point"]["block"])
            require(prior["blue"] == previous["point"]["blue"] and prior["daa"] == previous["point"]["daa"],
                    "previous selected checkpoint lost")
        return {model: read_model(peer, node, (stage, point, network), model, spec,
                                  previous and previous["rows"][model]) for model, spec in models.items()}

    with ThreadPoolExecutor(max_workers=len(peers)) as pool:
        readings = list(pool.map(replica, zip(peers, before["nodes"], strict=True)))
    after = pin(peers, tip, manifest)
    require(before["checkpoint"] == after["checkpoint"] and before["nodes"] == after["nodes"],
            "checkpoint changed during inspection")
    rows = readings[0]
    require(len(readings) == len(peers) and all(json.dumps(r, sort_keys=True) == json.dumps(rows, sort_keys=True)
                                       for r in readings[1:]), "market replicas disagree")
    require(len({row.get("root") for row in rows.values()}) == 1, "cross-model root mismatch")
    if stage == "settled":
        check_distinct(rows)
    return dict(schema=SCHEMA, stage=stage, manifest=digest, previousSha256=prior_digest, plan=plan,
                point=point, nodes=nodes, admission=fleet, rows=rows, unattended="not_checked",
                scope="selected_receipts_only", orderSettlement="provisional")


def local_fleet(directory, *, eight=False):
    local, _ = read_file(directory / "local-nodes.json")
    manifest, _ = read_file(directory / "manifest-summary.json")
    network, wire, expected, _ = local["profile"]
    require(network == manifest["network"] == "devnet-1" and expected == manifest["manifestSha256"]
            and hashlib.sha256(Path(wire).read_bytes()).hexdigest() == expected, "wrong paid genesis manifest")
    ports = observer_ports(local["node"], eight=eight)
    return manifest, expected, ports


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--eight", action="store_true", help="require all eight isolated archival peers")
    parser.add_argument("stage", choices=STAGES)
    parser.add_argument("plan", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--previous", type=Path)
    parser.add_argument("--previous-sha256")
    args = parser.parse_args()
    previous, digest = None, None
    if args.stage != "before":
        require(args.previous and args.previous_sha256, "previous checkpoint and digest required")
        previous, digest = read_file(args.previous)
        require(digest == args.previous_sha256, "previous checkpoint digest differs")
    else:
        require(not args.previous and not args.previous_sha256, "unexpected prior checkpoint")
    plan, _ = read_file(args.plan)
    manifest, expected, ports = local_fleet(args.directory, eight=args.eight)
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(PaidPeerRpc("127.0.0.1", port, timeout=10))) for port in ports]
        report = collect(peers, manifest, expected, plan, args.stage, previous, digest)
    data = (json.dumps(report, sort_keys=True, indent=2) + "\n").encode()
    with args.output.open("xb") as stream:
        stream.write(data)
    print(json.dumps(dict(stage=args.stage, models=len(report["rows"]), sha256=hashlib.sha256(data).hexdigest(),
                          unattended=report["unattended"])))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, KeyError, TypeError, AttributeError, IndexError) as exc:
        sys.exit(f"NOT VERIFIED: {exc}")
