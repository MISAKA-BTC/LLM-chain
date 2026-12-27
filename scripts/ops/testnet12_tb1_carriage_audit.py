"""Audit a retained, single-parent eight-node drive to an explicit selected child.

This includes empty steps. The last child confirms its parent but its own
non-coinbase transactions are still pending. No public or timing verdict.
"""
import argparse
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path

from testnet12_public_fence_preflight import require
from testnet12_tb1_first_receipt import path_to_child
from testnet12_tb1_trial_rounds import accepted_records


def unique(items):
    row = dict(items)
    require(len(row) == len(items), "duplicate field")
    return row


def wire_details(row):
    # Local budgeting annotations are absent on wallet/model carriers. The
    # receipt audit authenticates the signed transaction, not these annotations.
    annotations = {"action", "bond", "fee", "width"}
    return {k: v for k, v in row.items() if k not in annotations}


def accepted(body, receipts, parent, child):
    require(body["selected"] == parent and body["inclusion"] ==
            {k: v for k, v in receipts.items() if k != "transactions"}, "different inclusion")
    details = body["details"]
    txs = body["block"]["transactions"]
    require(len(txs) == parent["transactions"] and len(details) == len(txs)-1
            and [tx["verboseData"]["transactionId"] for tx in txs[1:]] ==
            [row["transactionId"] for row in details], "different signed inventory")
    block = body["block"]
    require(block["header"]["parentsByLevel"][0] == parent["parents"]
            and block["verboseData"]["selectedParentHash"] == parent["parent"]
            and block["header"]["powAlgoId"] == parent["algo"], "different parent or algorithm")
    by_id = {row["transactionId"]: wire_details(row) for row in details}
    # accepted_records calls reviewed() to independently recompute each wire and ID.
    return accepted_records(body, receipts, child, lambda tx: by_id[tx["verboseData"]["transactionId"]])


def summarize(rows, batch):
    counts, steps, algorithms = Counter(), Counter(), Counter()
    included = {}
    carriers = []
    first, end = rows[0], rows[-1]
    for parent, child in zip(rows, rows[1:]):
        require(child["parents"] == [parent["sink"]] and child["parent"] == parent["sink"]
                and child["blue"] > parent["blue"] and child["daa"] >= parent["daa"],
                "different selected path")
        steps[child["daa"] - parent["daa"]] += 1
        algorithms[child["algo"]] += 1
        if parent == first or parent["transactions"] == 1:
            continue
        records = batch(parent, child)
        require(len(records) == parent["transactions"] - 1, "missing receipt")
        for tag, row in records:
            tid = row["txid"]
            require(tid not in included, "repeated selected transaction")
            included[tid] = parent["blue"]
            counts[tag] += 1
        carriers.append(dict(included=parent["blue"], accepted=child["blue"],
                             includedDaa=parent["daa"], acceptedDaa=child["daa"],
                             transactions=len(records)))
    return dict(first=first, last=end, steps=len(rows)-1, daaSteps=dict(steps),
                algorithms=dict(algorithms), uniqueAccepted=len(included), tags=dict(counts),
                acceptedTxBlue=included, carriers=carriers, pendingAtTip=end["transactions"]-1)


def selected_drive(root, blue):
    drive = root / "runtime/drive"
    pins = {}

    def read(path):
        raw = path.read_bytes()
        pin = sha256(raw).hexdigest()
        require(pins.setdefault(str(path.relative_to(root)), pin) == pin, "changed observation")
        return json.loads(raw, object_pairs_hook=unique)

    native = read(root / "after.json")
    initial = read(root / "runtime/observer-report.json")
    start = read(drive / "paid-drive-start.json")
    active = read(root / "runtime/active.json")
    require(native["network"] == "devnet-1" and native["build"]["privateIntegrationClock"] is True
            and start["source"] == native["build"]["sourceCommit"]
            and start["manifest"] == native["manifestSha256"] and start["genesis"] == native["genesis"]
            and start["verified"] == active["verified"] == pins["runtime/observer-report.json"]
            and start["active"] == pins["runtime/active.json"]
            and start["initial"] == initial["row"] and len(set(start["peers"])) == len(start["peers"]) == 8
            and len(active["pids"]) == len(set(active["pids"])) == len(initial["epochs"]) == 8
            and initial["peers"] == start["peers"] == active["peers"], "different drive")
    final = read(drive / f"view-{blue}.json")
    end, view = final["row"], final["view"]
    require(end["blue"] == blue > initial["row"]["blue"] and view["network"] == native["network"]
            and view["selectedTip"] == end["sink"] and view["selectedTipBlueScore"] == blue
            and view["nowDaa"] == end["daa"], "different endpoint")
    points = path_to_child(drive, initial["row"], end, read)

    return start, initial, active, points, pins, read


def audit(root, blue):
    drive = root / "runtime/drive"
    start, _, _, points, pins, read = selected_drive(root, blue)
    spent = set()

    def batch(parent, child):
        score = parent["blue"]
        body = read(drive/f"body-{score}.json")
        result = accepted(body, read(drive/f"receipts-{score}.json"), parent, child)
        for row in body["details"]:
            for outpoint in row["inputs"]:
                require(outpoint not in spent, "duplicate selected input")
                spent.add(outpoint)
        return result

    report = summarize([points[key] for key in sorted(points)], batch)
    return dict(report, genesis=start["genesis"], source=start["source"], inputs=pins,
                scope="retained_selected_parents_only", publicMeasurement=False, uniqueInputs=len(spent),
                marketExecution="not_checked", reservationRelease="not_checked")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("--through-blue", type=int, required=True)
    args = parser.parse_args()
    print(json.dumps(audit(args.root, args.through_blue), sort_keys=True))
