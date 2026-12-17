"""Offline T12-RPC-023 follow-up. Emit a separate T12_FEE_FOLLOW fixture."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import re

from testnet12_audit_fixtures import read_pinned, require


OLD_SHA = "bc768697c92f459bc1f232e951e7d1dda74c75fe0908a66e9e7f0b96aabbfda1"
PINS = {
    "follow.json": "1e466946ce4a918ff880c630abd82cf3f18f6e7bb63833d9cb0f54552ef6c2e4",
    "fleet.json": "60fb5503c198188e08e7fe871df91d54be0bbfd5c4f7df4a41131f142f0b530a",
    "verified.json": "2daf1aae2335920b11c29185b03239320d7f4777ac3511b5abcbfd422d4f388a",
}
# Host, previous edge count, additional spends, out-of-range points.
CHAINS = {"b": ("seat5", 315, 8, 1), "c": ("node0", 232, 9, 1), "d": ("seat7", 209, 9, 2)}


def point(s):
    require(re.fullmatch(r"[0-9a-f]{128}:(0|[1-9][0-9]*)", s) and int(s.split(":")[1]) < 2**32, "invalid outpoint")
    return s


def reconcile(old, follow, fleet, verified):
    tip, step = follow["tip"], follow["step"]
    require(tip[1] == 30626 and step[:2] == tip[:2] and step[-1] is True, "follow anchor")
    require(verified["first"] == tip[0] and verified["root"] == step[2]
            and verified["last"] == verified["stable"][0] and verified["stable"][1] == 30630
            and (verified["advance"], verified["unspent"], verified["missing"]) == (8, 3, 30), "summary anchor")
    require(set(fleet) == set("abcd") and set(follow["rows"]) == set(CHAINS), "missing hosts")
    common = sorted(point(s) for s in follow["common"])
    require(len(common) == len(set(common)) == 25, "common collateral")
    fixture = ["common " + p for p in common]
    seen = set(common)
    baseline = []
    locked = {"a": []}
    counts = {"a": 25}
    tails = {}
    delta = 0
    for host, (name, prior, added, unknown_count) in CHAINS.items():
        require(fleet[host]["node"] == "misaka-t12-" + name, "wrong host")
        row = follow["rows"][host]
        events = row["events"]
        require(len(events) == row["n"] == prior + added and row["extra"] == events[prior:], "history suffix")
        unknown = [point(s) for s in row["unknown"]]
        require(len(unknown) == unknown_count, "unknown count")
        chain = [point(events[0][0])]
        amount = events[0][4]
        total = extra = 0
        previous_daa = 0
        for i, (src, dst, block, daa, before, after, fee) in enumerate(events):
            require(src == chain[-1] and point(dst).endswith(":0"), "disconnected fee lineage")
            require(re.fullmatch("[0-9a-f]{128}", block) and type(daa) is int and previous_daa <= daa <= tip[1]
                    and (daa <= 30571) == (i < prior), "history position")
            require(all(type(n) is int and n > 0 for n in (before, after, fee))
                    and before == amount and before - after == fee, "fee conservation")
            previous_daa, amount = daa, after
            chain.append(dst)
            total += fee
            if i < prior:
                baseline.append(f"spent {src} {dst}")
            else:
                extra += fee
        require((chain[-1], amount, total, extra) == (row["last"], row["amount"], row["fee"], row["delta"]), "wrong tail or fees")
        require(previous_daa == 30623, "last spend position")
        delta += extra
        for p in chain + unknown:
            require(p not in seen, "duplicate reservation or collateral overlap")
            seen.add(p)
        baseline.append(f"live {chain[prior]} {prior}")
        baseline.extend("unknown " + p for p in unknown)
        fixture.extend("unknown " + p for p in unknown)
        fixture.append(f"chain {prior} " + " ".join(chain))
        locked[host] = chain[prior:] + unknown
        counts[host] = len(common) + len(chain) + len(unknown)
        tails[chain[-1]] = amount
    require(sorted(old.splitlines()) == sorted(baseline), "previous 756 edges, three tails or four unknowns differ")

    wanted = {p for group in locked.values() for p in group}
    reference = None
    for host, report in fleet.items():
        index = report["index"]
        require(report["tip"] == report["end"] == fleet["b"]["tip"] and report["tip"][1] == 30629
                and index["available"] is True and index["sink"] == report["tip"][0]
                and index["virtualDaa"] == 30629, "unavailable or moving index")
        require(report["n"] == counts[host] and sorted(report["locked"]) == sorted(locked[host]), "wrong host reservations")
        entries = {r["outpoint"]: r for r in index["outpoints"]}
        require(len(index["outpoints"]) == len(entries) == 33 and set(entries) == wanted, "index coverage")
        require(reference is None or reference == entries, "four-node index divergence")
        reference = entries
        for p, obs in entries.items():
            require(obs["present"] is (p in tails), "unexpected spend state")
            if p in tails:
                require(obs["amount"] == tails[p] and obs["isCoinbase"] is False
                        and obs["blockDaaScore"] == 30623, "unconfirmed fee output")
    summary = dict(oldSpent=756, added=26, spent=782, addedFeesSompi=delta, common=25, unknown=4,
                   newTails=sorted(tails), indexedPointsPerNode=len(wanted), retained=len(seen),
                   commonUtxosIndependentlyChecked=False, unknownOriginsResolved=False,
                   ledgerReplayVerified=False, liveReorgVerified=False)
    return ("\n".join(fixture) + "\n").encode(), summary


def inspect(root):
    raw = (root / "fees-03.txt").read_bytes()
    require(sha256(raw).hexdigest() == OLD_SHA, "old fixture digest")
    data = [read_pinned(root / "age34" / name, digest) for name, digest in PINS.items()]
    return reconcile(raw.decode("ascii"), *data)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="directory containing fees-03.txt and age34/")
    parser.add_argument("--output", type=Path, required=True, help="new T12_FEE_FOLLOW file")
    args = parser.parse_args()
    fixture, summary = inspect(args.root)
    with args.output.open("xb") as output:
        output.write(fixture)
    print(json.dumps(dict(summary, fixtureSha256=sha256(fixture).hexdigest()), sort_keys=True))


if __name__ == "__main__":
    main()
