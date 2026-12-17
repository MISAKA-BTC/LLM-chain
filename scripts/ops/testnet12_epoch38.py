"""Check three pinned public epoch38 reports. Pass their parent directory E.

These samples contain SDK subsets and balance aggregates. They do not contain
raw sibling headers, destination scripts, individual/batch RPC reads or a DB.
"""
import argparse
import json
from pathlib import Path

from testnet12_age_pages import age_group
from testnet12_audit_fixtures import read_pinned, require
from testnet12_inclusion_observations import credited
from testnet12_resume_observations import digest

PINS = {
    "done38-matched.json": "dfbeea2bc3c85441277a236dc914b752df059634e8360cc1f2592c6aad2cd780",
    "origins.json": "13673d14d8dc307db410ba015073135b5dffe666f59d5dddedcb2ed25d853ca6",
    "fee-verified.json": "9e3c45e42677107da884c20a8b8b6f53917522a3a937da2b2a48dbe1322e242c",
}


def load(root):
    return tuple(read_pinned(root / "epoch38" / name, pin) for name, pin in PINS.items())


def fork_credit(fee, parent, selected):
    ids = fee["ids"]
    require(len(ids) == len(set(ids.values())) == 3 and all(digest(k) and digest(v) for k, v in ids.items()),
            "expected three blocks with distinct transaction IDs")
    require(fee["parent"] == parent["child"] and fee["parent"] not in ids
            and fee["selected"] == selected["tip"] and fee["selected"] in ids
            and fee["registered"] == selected["child"] and fee["registered"] not in ids,
            "wrong parent, selection or registration")
    source = fee["source"]
    require(all(digest(source[k]) for k in ("transactionId", "blockHash", "hash"))
            and source["transactionId"] not in ids.values(), "ordinary source confused with coinbase")
    require(fee["fee"] == 758_850 and fee["remainder"] == fee["fee"] // 10
            and fee["amount"] == fee["fee"] - fee["remainder"] == 682_965, "fee split mismatch")
    # The shared amount and parent are reported once for the group. The selected
    # tip identifies the one credit independently of display order or amount.
    chosen = selected["tip"]
    return credited([(block, tx, fee["amount"]) for block, tx in ids.items()], {ids[chosen]: chosen})


def inspect_rows(rows, origins):
    require(len(origins) == 2 and len({o["id"] for o in origins}) == 2
            and len({o[k] for o in origins for k in ("origin", "registration")}) == 4, "duplicate origin or ID")
    for o, born, amount in zip(origins, (29649, 29650), (663_334, 1_467_979)):
        require(all(digest(o[k]) for k in ("id", "origin", "registration"))
                and o["originDaa"] == born - 1 and o["registered"] == born
                and o["threshold"] == born + 1000 and o["amount"] == amount, "wrong origin or registration DAA")
    inventory, by_daa = {}, {}
    for row in rows:
        daa = row["score"]
        amounts, counts = row["amounts"], row["counts"]
        require(row["match"] is True and row["exact"] is (daa != 30646)
                and len(amounts) == len(counts) == 3 and all(type(v) is int and v >= 0 for v in amounts + counts)
                and row["sdk"] == [amounts[0], amounts[1], 0], "SDK or aggregate mismatch")
        require(row["ages"] == [daa - o["registered"] for o in origins], "wrong ages")
        observed = {}
        for tx, index, value, born, coin, age in row["boundary"]:
            require(digest(tx) and type(index) is int and index >= 0 and type(value) is int and value > 0
                    and coin is True and age == daa - born, "bad boundary entry")
            point = (tx, index)
            require(point not in observed and inventory.setdefault(point, (value, born)) == (value, born),
                    "duplicate or changed boundary outpoint")
            observed[point] = (value, born, age)
        by_daa[daa] = observed
        expected = {"pending": [], "mature": []}
        for o in origins:
            born = o["registered"]
            age = daa - born
            if age in (999, 1000):
                require(observed.get((o["id"], 0)) == (o["amount"], born, age), "missing 999/1000 boundary")
            expected[age_group(daa, born, True)].append([o["id"], 0, str(o["amount"]), str(born), True])
        for bucket, entries in expected.items():
            require(all(e[4] is True for e in row[bucket]) and sorted(entries) == sorted(row[bucket]),
                    "wrong SDK outpoints or maturity classification")
    crossing = {pt: value for pt, (value, born, age) in by_daa[30651].items()
                if age == 500 and by_daa[30650].get(pt) == (value, born, 499)}
    require(len(crossing) == 1 and sum(crossing.values()) == 639_214, "missing separate 499/500 transition")
    return crossing, inventory


def reconcile(report, origins, fee):
    rows = report["rows"]
    require([r["score"] for r in rows] == list(range(30646, 30652)) and report["samples"] == 13
            and report["stable"] == len(rows) and report["parentMatches"] == 5
            and len({r["tip"] for r in rows}) == 6
            and all(digest(r["tip"]) and digest(r["child"]) and r["tip"] != r["child"] for r in rows),
            "wrong observation window")
    crossing, inventory = inspect_rows(rows, origins)
    credit = fork_credit(fee, rows[3], rows[4])
    require(not set(fee["ids"].values()).intersection(tx for tx, _ in inventory), "fee and aged outputs overlap")
    credited_sompi = sum(credit.values())
    entering = sum(crossing.values())
    for prior, current in zip(rows, rows[1:]):
        daa = current["score"]
        due = [o for o in origins if o["threshold"] == daa]
        maturity = sum(o["amount"] for o in due)
        incoming = entering if daa == 30651 else 0
        debit = fee["fee"] if daa == 30650 else 0
        delta = [v - p for v, p in zip(current["amounts"], prior["amounts"])]
        counts = [v - p for v, p in zip(current["counts"], prior["counts"])]
        require(delta[:2] == [maturity, incoming - maturity - debit]
                and counts[:2] == [len(due), int(bool(incoming)) - len(due)], "mature or pending delta mismatch")
        if daa == 30650:
            require(delta[2] == credited_sompi and counts[2] == 1 and sum(delta) == -fee["remainder"],
                    "selected stasis credit mismatch")
        # New stasis additions in other samples are only visible as net totals.
    return dict(stableSamples=len(rows), reportedParentMatches=report["parentMatches"],
                matureTransitions=[dict(registered=o["registered"], threshold=o["threshold"], sompi=o["amount"])
                                   for o in origins],
                pendingFeeSompi=fee["fee"], separatePendingAt500Sompi=entering,
                reportedSiblings=len(fee["ids"]), selectedTransactionId=next(iter(credit)),
                selectedStasisCredits=len(credit), selectedStasisSompi=credited_sompi,
                rawSiblingHeadersAndScriptsVerified=False, rawRegistrationVerified=False,
                individualAndBatchRpcVerified=False, sdkExecuted=False, ledgerRestoreVerified=False,
                rollbackVerified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(reconcile(*load(parser.parse_args().root)), sort_keys=True))
