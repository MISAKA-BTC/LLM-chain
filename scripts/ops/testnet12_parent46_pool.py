"""Offline common-role candidates at one selected point. Pass the parent of parent46.

Group the observed bond UTXO scripts without merging or excluding candidates.
A key fingerprint or a script cannot identify the party operating a seat.
"""
import argparse
from collections import defaultdict
from hashlib import sha256
import json
from pathlib import Path

from testnet12_audit_fixtures import read_pinned, require
from testnet12_resume_observations import PEERS, digest

MANIFEST = "f68dbc9ddfcb19f725c37a1053cd66e0604fc81c2b825579e941c1d3a408a301"


def load(root):
    folder = root / "parent46"
    manifest = (folder / "inputs.sha256").read_bytes()
    require(sha256(manifest).hexdigest() == MANIFEST, "changed parent46 manifest")
    pins = {name: pin for pin, name in (line.split() for line in manifest.decode().splitlines())}
    require(len(pins) == 43, "incomplete manifest")
    return {name: read_pinned(folder / name, pins[name]) for name in ("pool.json", "pool-check.json", "bond.json", "ops.json")}


def inspect(data):
    report = data["pool-check.json"]
    fleet, bonds, ops = (data[name] for name in ("pool.json", "bond.json", "ops.json"))
    point = report["point"]
    require(digest(point) and fleet.keys() == bonds.keys() == ops.keys() == PEERS.keys(), "different fleet")
    first = fleet["a"]
    pool, keys, reads = first["pool"], first["keys"], first["reads"]
    require(pool["commonRolesActive"] is True and reads["available"] is True and reads["virtualDaa"] == 30669,
            "unavailable pool")
    for peer, unit in PEERS.items():
        row, bond, pair = fleet[peer], bonds[peer], ops[peer]
        require(row["unit"] == bond["unit"] == pair["unit"] == unit
                and row["first"] == row["last"] == row["end"] == pool["point"] == reads["sink"] == point
                and pair["first"] == pair["last"] == pair["reads"]["sink"] == point, "different observation point")
        require((row["pool"], row["keys"], row["reads"]) == (pool, keys, reads)
                and bond["bond"] == bonds["a"]["bond"] and pair["reads"] == ops["a"]["reads"], "peer disagreement")

    seats = pool["seats"]
    outputs = {r["outpoint"]: r for r in reads["outpoints"]}
    require(len(seats) == len(outputs) == len(reads["outpoints"]) == report["candidates"] == 24, "candidate count")
    candidates, operators, fingerprints = set(), set(), set()
    groups = defaultdict(list)
    for seat in seats:
        tx, index, operator = seat["transactionId"], seat["index"], seat["operator"]
        key = f"{tx}:{index}"
        require(digest(tx) and type(index) is int and 0 <= index < 2**32 and digest(operator)
                and key in keys and key in outputs and key not in candidates, "invalid candidate")
        present, size, fingerprint = keys[key]
        require(present is True and size == 2592 and digest(fingerprint, 64), "unknown key")
        candidates.add(key)
        operators.add(operator)
        fingerprints.add(fingerprint)
        out = outputs[key]
        require(out["present"] is True and out["isCoinbase"] is False and out["scriptVersion"] == 0
                and digest(out["scriptHex"], 138) and type(out["amount"]) is int and out["amount"] > 0, "invalid UTXO")
        groups[(out["scriptVersion"], out["scriptHex"])].append(key)
    require(len(operators) == len(fingerprints) == len(keys) == report["knownKeys"] == 24, "operator or key count")
    require(sorted(map(len, groups.values())) == report["groups"] == [1] * 16 + [8], "script groups")
    shared = next(group for group in groups.values() if len(group) == 8)
    tx = shared[0].split(":")[0]
    require(sorted(shared) == sorted(report["sameScript"]) == [f"{tx}:{i}" for i in range(8)]
            and len({s["transactionId"] for s in seats}) == 17, "shared transaction outputs")
    require(sum(outputs[k]["amount"] for k in shared) == report["sharedAmount"] == 751250568008320
            and sum(o["amount"] for o in outputs.values()) == report["amount"] == 1029624589914240, "bond amounts")

    # Only these two keys have raw bytes in the separate bond query.
    raw, pair = bonds["a"]["bond"], ops["a"]["reads"]
    require(sorted(raw) == sorted(report["bonds"]) == [f"{tx}:0", f"{tx}:5"] and pair["available"] is True
            and pair["virtualDaa"] == reads["virtualDaa"] and pair["outpoints"] == [outputs[k] for k in sorted(raw)],
            "different queried bonds")
    for k, encoded in raw.items():
        require(digest(encoded, 2592 * 2) and sha256(bytes.fromhex(encoded)).hexdigest() == keys[k][2], "raw key mismatch")
    return dict(point=point, peers=len(fleet), candidateSeats=len(candidates), operatorIds=len(operators),
                publicKeyFingerprints=len(fingerprints), rawKeysMatched=len(raw), bondScripts=len(groups),
                sameTransactionSameScriptOutputs=len(shared), operatingEntities=None, selectionHistory=None,
                independentOperators=None, honestFraction=None, mergedOrExcluded=0)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(inspect(load(parser.parse_args().root)), sort_keys=True))
