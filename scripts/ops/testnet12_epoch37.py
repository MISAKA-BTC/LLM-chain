"""Check pinned public Wallet forward observations and TB1 probes, offline only."""
import argparse
import json
from pathlib import Path

from testnet12_audit_fixtures import require
from testnet12_epoch36 import bundle
from testnet12_resume_observations import PEERS, digest

MANIFEST = "4cacdeb7924c70e83457f1d21520abfecf1978e9268dcc227a8d927d38d47a26"
UNAVAILABLE = "{'code': 0, 'message': 'TB1 selected ledger unavailable at requested tip', 'data': None}"
REGISTERED = 30143


def load(root):
    return bundle(root / "epoch37/inputs.sha256", MANIFEST, 12)


def wallet(data):
    origin = data["origin.json"]
    require(origin.keys() == PEERS.keys(), "missing origin peer")
    ref = origin["a"]
    outputs = []
    for name, score, amount in (("origin", 30142, 692854), ("accepted", 30143, 650914)):
        block = ref[name]
        header, verbose, tx = block["header"], block["verboseData"], block["transactions"][0]
        ident = tx["verboseData"]["transactionId"]
        output = tx["outputs"][0]
        require(all(peer[name]["header"] == header and peer[name]["transactions"][0] == tx
                    and peer[name]["verboseData"]["isChainBlock"] is True
                    and peer[name]["verboseData"]["transactionIds"][0] == ident for peer in origin.values()),
                "peer coinbase mismatch")
        require(header["daaScore"] == score and verbose["hash"] == header["hash"] == tx["verboseData"]["blockHash"]
                and tx["subnetworkId"] == "01" + "00" * 19 and digest(ident) and output["value"] == amount,
                "wrong coinbase origin")
        outputs.append([ident, 0, amount, REGISTERED, True])
    script = ref["origin"]["transactions"][0]["outputs"][0]["scriptPublicKey"]
    require(ref["accepted"]["verboseData"]["selectedParentHash"] == ref["origin"]["header"]["hash"]
            and script.startswith("0000") and script == ref["accepted"]["transactions"][0]["outputs"][0]["scriptPublicKey"]
            and outputs[0][0] != outputs[1][0], "unrelated outputs")

    # Only the first outpoint was queried directly. Both appear in the SDK boundary reports.
    direct = dict(amount=outputs[0][2], blockDaaScore=REGISTERED, isCoinbase=True, outpoint=outputs[0][0] + ":0",
                  present=True, scriptHex=script[4:], scriptVersion=0)
    tips = {}
    for age in range(498, 503):
        fleet = data["first37.json" if age == 498 else f"age{age}.json"]
        require(fleet.keys() == PEERS.keys(), "missing UTXO peer")
        tip = tips[age] = fleet["a"]["first"][0]
        for peer in fleet.values():
            view = peer["u"]
            require(digest(tip) and peer["first"] == peer["last"] and peer["idx"] is True
                    and peer["first"][:2] == [tip, REGISTERED + age] == [view["sink"], view["virtualDaa"]]
                    and view["available"] is True and view["outpoints"] == [direct], "wrong registration or UTXO view")
    total = sum(row[2] for row in outputs)
    delta = [0, total, -total]
    short, full = (data[f"at{i}-verified.json"] for i in (500, 501))
    rows = full["matched"]
    require(rows.keys() == {"499", "500", "501"} and short["matched"] == {k: rows[k] for k in ("499", "500")}
            and short["replay"] == "at500" and full["replay"] == "at501"
            and short["amountDelta"] == full["amountDelta"] == delta, "inconsistent SDK reports")
    for age in (499, 500, 501):
        row = rows[str(age)]
        require(row["tip"] == tips[age] and row["age"] == age and row["score"] == REGISTERED + age
                and row["exact"] is True and row["match"] is True and digest(row["child"])
                and row["boundary"] == [out + [age] for out in outputs], "wrong boundary outputs")
        moved = int(age >= 500)
        amounts = [114607569298949, 4285619530 + moved * total, 76755542 - moved * total]
        require(row["amounts"] == amounts and row["counts"] == [8654, 87 + 2 * moved, 101 - 2 * moved]
                and row["sdk"] == amounts[:2] + [0] and row["mature"] == []
                and row["pending"] == [[outputs[0][0], 0, str(outputs[0][2]), str(REGISTERED), True]] * moved,
                "wrong SDK classification or double credit")
    return dict(registeredDaa=REGISTERED, boundaryOutputs=2, directlyQueriedOutputs=1,
                pendingDeltaSompi=total, additionalAt501=0, publicRollbackVerified=False)


def tb1(data):
    probes, initial, end = (data[name + ".json"] for name in ("tb1", "events-initial", "end"))
    require(probes.keys() == initial.keys() == end.keys() == PEERS.keys(), "missing TB1 peer")
    pool, old = probes["a"]["current"], probes["a"]["prior"]
    current = data["at501-verified.json"]["matched"]["499"]["child"]
    seats = pool["seats"]
    require(digest(old) and old.startswith("5dd35624") and current.startswith("b65c6d27")
            and pool["point"] == current and pool["commonRolesActive"] is True and pool["exposureSompi"] == 20165333013
            and len(seats) == len({s["operator"] for s in seats}) == len({(s["transactionId"], s["index"]) for s in seats}) == 24
            and all(digest(s["operator"]) and digest(s["transactionId"]) for s in seats), "wrong TB1 cohort")
    stable = changed = 0
    retries = {}
    for label, unit in PEERS.items():
        probe = probes[label]
        require(probe["prior"] == old and probe["old"] == {"err": UNAVAILABLE}
                and probe["before"] == probe["after"] == current and probe["current"] == pool,
                "stale or divergent TB1 response")
        summary = end[label]
        events, files = summary["events"], summary["files"]
        require(events[:len(initial[label])] == initial[label] and events[0]["unit"] == unit
                and events[0]["kind"] == "start" and events[-1]["kind"] == "ended"
                and summary["status"] == "MainPID=0\nResult=success\nActiveState=inactive\n"
                and all(a["t"] < b["t"] for a, b in zip(events, events[1:])), "incomplete monitor history")
        seen, points = set(), set()
        for i, event in enumerate(events[1:-1], 1):
            if event["kind"] == "probe_failed":
                # The failure lacks a selected hash. A subsequent stable capture is a new observation.
                following = events[i + 1]
                require(label not in retries and event["rc"] == 1 and event["err"].strip().endswith("ValueError: " + UNAVAILABLE)
                        and following["kind"] == "capture" and following["stable"] is True
                        and following["score"] == event["daa"] + 1
                        and following["point"] == data["at501-verified.json"]["matched"][str(following["score"] - REGISTERED)]["child"],
                        "missing fresh observation after WouldBlock")
                retries[label] = event["daa"]
                continue
            require(event["kind"] == "capture" and event["file"] in files and event["file"] not in seen
                    and files[event["file"]][2] is event["stable"] and type(event["stable"]) is bool
                    and digest(event["point"]) and digest(event["sha"], 64), "invalid capture")
            seen.add(event["file"])
            if event["stable"]:
                stable += 1
                points.add((event["point"], event["score"]))
            else:
                changed += 1
        require(seen == files.keys() and {(old, 30640), (current, 30642)} <= points, "unmatched selected points")
    require((stable, changed, retries) == (38, 4, {"c": 30641, "d": 30643}), "wrong monitor totals")
    return dict(stable=stable, changed=changed, failed=len(retries), subsequentStable=len(retries),
                priorRejected=4, currentSeats=24, initialCauseKnown=False, fundingRechecked=False, dutySelectionVerified=False)


def reconcile(data):
    return dict(wallet=wallet(data), tb1=tb1(data))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="parent of epoch37")
    print(json.dumps(reconcile(load(parser.parse_args().root)), sort_keys=True))
