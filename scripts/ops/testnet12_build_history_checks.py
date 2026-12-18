"""Negative replay checks on copies of the build-history fixture. Supply the capture directory."""
from copy import deepcopy
import json
from pathlib import Path
import sys

from testnet12_build_history import verify


def check(folder):
    original = [json.loads((folder/name).read_bytes()) for name in ("pins.json", "peer0.json", "merge0.json", "full0.json")]
    baseline, workers = verify(*original)
    if len(workers) != 5 or baseline["linkedInputs"] != 2:
        raise ValueError("fixture mismatch")
    failures = {}

    def reject(label, message, modify):
        pins, data, extra, full = deepcopy(original)
        modify(pins, data["blocks"], data["receipts"], extra, full["chainBlockAcceptedTransactions"])
        try:
            verify(pins, data, extra, full)
        except ValueError as exc:
            if message not in str(exc):
                raise
            failures[label] = str(exc)
        else:
            raise ValueError("accepted changed " + label)

    def wrong_root(pins, blocks, receipts, extra, full):
        blocks[6]["header"]["acceptedIdMerkleRoot"] = full[5]["chainBlockHeader"]["acceptedIdMerkleRoot"] = "0"*128

    def change_output(pins, blocks, receipts, extra, full):
        for tx in (blocks[6]["transactions"][0], full[6]["acceptedTransactions"][0]):
            tx["outputs"][0]["value"] += 1

    def wrong_link(pins, blocks, receipts, extra, full):
        full[11]["acceptedTransactions"][1]["inputs"][0]["verboseData"]["utxoEntry"]["amount"] += 1

    def change_member(pins, blocks, receipts, extra, full):
        key = full[5]["acceptedTransactions"][2]["verboseData"]["blockHash"]
        extra[key]["transactions"][1]["outputs"][0]["value"] -= 1

    reject("root", "receipt root", wrong_root)
    reject("payment", "worker outputs", change_output)
    reject("linked input", "linked input", wrong_link)
    reject("merge body", "source transaction", change_member)
    reject("missing ID", "wrong receipt", lambda p, b, r, e, f: r[5]["acceptedTransactionIds"].pop())
    reject("ID order", "wrong receipt", lambda p, b, r, e, f: r[5]["acceptedTransactionIds"].reverse())
    reject("missing receipt", "wrong path", lambda p, b, r, e, f: r.pop())
    reject("header omission", "wrong V2 header", lambda p, b, r, e, f: f[3]["chainBlockHeader"].pop("timestamp"))
    reject("sample order", "out of order", lambda p, b, r, e, f: p.insert(1, p[-1]))
    reject("off chain", "identity or selection", lambda p, b, r, e, f: b[3]["verboseData"].update(isChainBlock=False))
    return failures


if __name__ == "__main__":
    print(json.dumps(check(Path(sys.argv[1])), indent=2))
