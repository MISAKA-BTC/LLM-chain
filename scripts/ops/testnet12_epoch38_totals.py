"""Compare address-index totals on stable public views. Never execute the remote collector."""
import argparse
from hashlib import sha256
import json
from pathlib import Path

from testnet12_age_pages import reader
from testnet12_audit_fixtures import require, read_pinned
from testnet12_epoch38 import load as reports, reconcile
from testnet12_resume_observations import PEERS, digest

MANIFEST = "1cbc1b5609961255d2b863c75f2b3e167f5ceed202b835b3ffcc79310da99247"
STABLE = ("totalsBefore.json", "repeat48.json", "totals49.json", "repeat50.json")


def load(root):
    folder = root / "epoch38"
    raw = (folder / "totals.sha256").read_bytes()
    require(sha256(raw).hexdigest() == MANIFEST, "changed totals manifest")
    pins = {name: pin for pin, name in (line.split() for line in raw.decode().splitlines())}
    read = reader(root / "age34")
    return (reports(root), [read(f"address{i}.gz") for i in (3, 0)],
            {k: read_pinned(folder / k, pins[k]) for k in (*STABLE, "totals50.json")})


def totals(fleet, accounts, origins, score, child):
    require(fleet.keys() == PEERS.keys(), "incomplete checkpoint")
    base = fleet["a"]
    stamp = base["first"]
    require(stamp[:2] == [child, score] and stamp[2] and all(map(digest, stamp[2]))
            and len(set(stamp[2])) == len(stamp[2]), "wrong checkpoint")
    for peer in fleet.values():
        require(peer["first"] == stamp == peer["last"], "unstable checkpoint")
        require(peer["idx"] is True and peer["totals"] == base["totals"] and peer["u"] == base["u"],
                "different balance or acceptance read")
    view = base["u"]
    require(view["available"] is True and [view["sink"], view["virtualDaa"]] == stamp[:2],
            "different acceptance checkpoint")
    points = {r["outpoint"]: r for r in view["outpoints"]}
    require(len(points) == len(view["outpoints"]) == len(base["totals"]) == 2, "missing or duplicate output")
    values = []
    for account, origin in zip(accounts, origins, strict=True):
        entry = points[origin["id"] + ":0"]
        require(entry["present"] is True and entry["isCoinbase"] is True
                and entry["amount"] == origin["amount"] and entry["blockDaaScore"] == origin["registered"]
                and entry["scriptVersion"] == 0 and "0000" + entry["scriptHex"] == account["script"],
                "different address or registration")
        values.append(base["totals"][account["addr"]])
    require(len({a["addr"] for a in accounts}) == 2 and all(type(v) is int and v >= 0 for v in values),
            "invalid address totals")
    return values


def inspect(inputs, accounts, views):
    reconcile(*inputs)
    report, origins, fee = inputs
    # The rejected page has the same DAA on both sides of a sink transition.
    sample = views["totals50.json"]["c"]
    require(sample["first"][:2] == [fee["selected"], 30650]
            and sample["last"][:2] == [fee["registered"], 30650], "missing same-score transition")
    values = [totals(views[name], accounts, origins, row["score"], row["child"])
              for name, row in zip(STABLE, report["rows"][1:5], strict=True)]
    a, b = values[0]
    require(values[1:] == [[a, b], [a, b - fee["fee"]], [a + fee["amount"], b - fee["fee"]]],
            "fee debit or selected credit mismatch")
    return dict(stableDaa=[30647, 30648, 30649, 30650], peers=len(PEERS),
                rejectedSameDaaSample="totals50.json", firstObservedDebitVirtualDaa=30649,
                firstObservedCreditVirtualDaa=30650,
                netSompi=sum(values[-1]) - sum(values[0]), individualRpcResponsesRetained=False,
                liveRpcExecuted=False, restartVerified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(inspect(*load(parser.parse_args().root)), sort_keys=True))
