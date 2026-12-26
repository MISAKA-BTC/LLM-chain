"""Cross-check MAD2 template accounting against the pinned T12 history and native meter.

Arguments: original pages, extension, body verifier, profile, native meter.
Only aggregate counts and hashes leave the replay.
"""
import json
import sys
from pathlib import Path

from testnet12_mad2_room import BODY, QUOTES, check, mass, root, transaction_hash
from testnet12_tb1_mass import E, digest, measure, read, require


def quotes():
    keys = ("computeMass", "transientMass", "storageMass")
    first = read(E/"mad2-handoff-322.json")["unsignedQuotes"]["quotes"]
    model = read(E/"mad2-model-fees-325.json")["estimates"]["ordinaryProfileOnly"]["model"]
    require(len(first) == 2 and all(tuple(row["combinedMass"][k] for k in keys) == QUOTES["enrollment"]
                                    for row in first.values()), "enrollment costs changed")
    for stage, parts in (("proposal", ("proposal", "disclosure")), ("vote", ("vote",))):
        require(tuple(sum(model[name][k] for name in parts) for k in keys) == QUOTES[stage],
                "model costs changed")


def verify(block, row):
    rows = block["transactions"]
    hashes = [bytes.fromhex(transaction_hash(tx)) for tx in rows]
    require(root(hashes, BODY).hex() == block["header"]["hashMerkleRoot"], "different historical root")
    for tx, (txid, stored, compute, transient, _) in zip(rows[1:], row["txs"], strict=True):
        require(transaction_hash(tx, identifier=True) == txid and mass(tx) == (compute, transient, stored),
                "different historical txid or cost")
    if row["lifecycle"]:
        try:
            check(block)
        except ValueError as exc:
            require("competing specialized" in str(exc), "unexpected lifecycle refusal")
        else:
            raise ValueError("specialized transaction accepted")
    elif not row["txs"]:
        require(check(block)["combinedMass"] == list(QUOTES["enrollment"]), "unexpected coinbase-only cost")


def replay(pages, extension, binary, profile, meter):
    quotes()
    trace, evidence = measure(pages, extension, binary, profile, meter, verify=verify)
    checksum = digest(evidence)
    require(checksum == read(E/"tb1-exclusive-mass-363.json")["bodyMassSha256"], "different native costs")
    return dict(bodyMassSha256=checksum, bodies=len(evidence),
                checkedOccurrences=sum(len(row["txs"]) for row in evidence.values()),
                withLifecycle=sum(bool(row["lifecycle"]) for row in evidence.values()),
                selected=sum(bool(evidence[r[0]]["lifecycle"]) for r in trace), selectedTotal=len(trace),
                coinbaseOnly=sum(not row["txs"] for row in evidence.values()))


if __name__ == "__main__":
    print(json.dumps(replay(*map(Path, sys.argv[1:])), sort_keys=True))
