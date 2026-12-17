"""Offline balances33 review. Pass the directory containing checked.json and d/."""
import argparse
import json
from pathlib import Path
import re

from testnet12_audit_fixtures import read_pinned, require
from testnet12_resume_observations import digest, PEERS

INPUTS = {
    "checked.json": "6a22d574b75bdc0d1cd4e3b84fff6ded48778df084d3016e6105f389b6102949",
    "d/pair.json": "b297c582056a27742e8fd06af4de26f68d5bdd39716275dc0305ea1d0946ea5a",
    "d/sdk.json": "04372794f88a6688452ef40dd6e2427076c38f6a0d10a540adf030b7fa097283",
    "locks.json": "94a775d4aac3c015b33b3c5abb66f0d0c0b03d7228a5e413c00868a0c0524364",
    "map.json": "d0654484805e53e537821177476fddcb7605bf016df6775111f6e868fabc4d60",
}


def normal(group):
    entries = {}
    for point, amount, born, coinbase in group["normal"]:
        require(re.fullmatch("[0-9a-f]{128}:[0-9]+", point) and point not in entries and coinbase is False
                and 0 < int(amount) and 0 <= int(born) <= 30625, "invalid normal output")
        entries[point] = (int(amount), int(born))
    require(group["count"] == group["cb"] + len(entries) and digest(group["hash"], 64)
            and int(group["total"]) >= sum(amount for amount, _ in entries.values()), "bad SDK group")
    return entries


def groups(row, tip):
    require(row["active"] is True and row["first"][1:] == row["last"][1:] == tip, "SDK tip changed")
    require(row["balance"] == [row["mature"]["total"], row["pending"]["total"], "0"], "SDK balance mismatch")
    all_rows, mature, pending = (normal(row[k]) for k in ("all", "mature", "pending"))
    require(not mature.keys() & pending.keys() and mature | pending == all_rows, "normal output partition")
    return all_rows, mature


def reconcile(files):
    sdk, checked, pair, locks, mapping = (files[k] for k in ("d/sdk.json", "checked.json", "d/pair.json", "locks.json", "map.json"))
    for client in [sdk, pair["client"]]:
        require(client["version"] == "1.1.0" and client["uid"] == 65305, "different SDK client")
    tip = pair["first"]["tip"]
    require(tip[1] == 30626 and tip[0].startswith("b9551e52") and locks.keys() == PEERS.keys(), "wrong pair point")
    for name, peer in locks.items():
        require(peer["unit"] == PEERS[name] and peer["tip"] == peer["end"] == tip, "different lock point")
    lock = pair["first"]["lock"]
    require(lock.startswith("e3469ff8") and lock.endswith(":0"), "wrong collateral")
    one, = pair["client"]["rows"]
    _, mature = groups(one, [tip[0], str(tip[1]), tip[2]])
    require(pair["first"]["at"] * 1000 <= one["first"][0] <= one["last"][0] <= pair["last"]["at"] * 1000,
            "SDK reading not bracketed")
    for reading in [pair["first"], pair["last"]]:
        accepted, bond = reading["accepted"], reading["bond"]
        require(reading["tip"] == tip and accepted["available"] is True and accepted["sink"] == tip[0]
                and accepted["virtualDaa"] == tip[1], "different accepted point")
        out, = accepted["outpoints"]
        view = json.loads(bond["viewJson"])
        require(bond["available"] is True and bond["found"] is True and view["status"] == "active"
                and bond["nowDaa"] == view["nowDaa"] == view["locks"]["atDaa"] == 30627, "bad bond evaluation")
        require(reading["lock"] == view["bond"] == out["outpoint"] == lock and out["present"] is True
                and out["isCoinbase"] is False and out["scriptVersion"] == 0
                and mapping["0000" + out["scriptHex"]] == one["a"]
                and out["amount"] == view["collateralSompi"] == 3_119_145_986_560
                and mature.get(lock) == (out["amount"], out["blockDaaScore"]), "collateral mismatch")

    snapshots = {r["a"]: r for r in sdk["rows"]}
    reports = {r["a"]: r for r in checked["rows"]}
    require(len(mapping) == len(sdk["rows"]) == len(checked["rows"]) == len(reports) == 4
            and reports.keys() == snapshots.keys() == set(mapping.values()), "addresses differ")
    require(checked["tip"][1] == "30625" and checked["step"][:2] == [checked["tip"][0], 30625], "wrong SDK point")
    require(all(snapshots[one["a"]][k] == one[k] for k in ("all", "mature")), "paired SDK groups changed")
    seen, overlaps, counts = set(), {}, []
    for address, row in snapshots.items():
        report = reports[address]
        outputs, available = groups(row, checked["tip"])
        require(not seen.intersection(outputs), "repeated output across addresses")
        seen.update(outputs)
        keys = ("all", "mature", "pending")
        require(all(report[k] == row[k]["count"] for k in keys)
                and report["all"] == report["mature"] + report["pending"] + report["unlisted"]
                and int(row["all"]["total"]) == int(row["mature"]["total"]) + int(row["pending"]["total"]) + report["other"],
                "address total mismatch")
        counts.append(tuple(report[k] for k in keys))
        matches = []
        for point, (amount, born) in available.items():
            peers = sorted(name for name, peer in locks.items() if point in peer["items"])
            if peers:
                matches.append([point, amount, born, False, peers])
                overlaps[point] = amount
        require(report["overlap"] == matches, "lock overlap mismatch")
    require(sorted(counts) == [(1782, 1582, 106), (8841, 8650, 85), (12302, 12291, 6), (38962, 38953, 5)]
            and len(seen) == 68, "wrong large wallet populations")
    require(set(overlaps) == {lock} and all(lock in p["items"] for p in locks.values()), "missing four-peer collateral")
    gross = int(one["balance"][0])
    subtotal = gross - sum(overlaps.values())
    require(one["mature"]["count"] == 1582 and gross == 236_312_417_719_368 and subtotal == 233_193_271_732_808,
            "wrong single-bond subtotal")
    return dict(sdkDaa=30625, pairDaa=30626, bondEvaluationDaa=30627, addresses=len(counts),
                reportedOutputs=sum(n for n, _, _ in counts), normalOutputsChecked=len(seen),
                coinbaseDetailsReplayed=False, matureSompi=gross, distinctBonds=len(overlaps),
                afterSingleBondSompi=subtotal, spendableSompi=None)


def inspect(root):
    return reconcile({key: read_pinned(root / key, pin) for key, pin in INPUTS.items()})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(inspect(parser.parse_args().root), sort_keys=True))
