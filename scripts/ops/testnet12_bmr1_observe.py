"""Offline BMR1 row diagnostic for a separately pinned T12 selected parent.

Input is {checkpoint, kernel, bonds}. Use palw_fleet_pin.observe's checkpoint
and both complete getPalwStateProof replies for that block. The caller owns
selection, import stability and the checkpoint's authenticity. No UTXO,
new duty admission, history replay or DB compatibility verdict is implied.
"""
import argparse
from collections import Counter
import json
from pathlib import Path
import struct
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "drills"))
from paid_devnet_resume import read_committed_court_rows, wire_bytes
from protected_claim_observation import hash64, require
from testnet12_reopen_claims import _parent_rows

# Duty::tag -> Duty::purpose (Borsh enum ordinal). Zero denotes a priced escrow reference.
PURPOSE = (1, 1, 2, 3, 1, 1, 1, 5, 1, 2, 5, 2, 3)


def _operator(raw):
    # PalwBondStateV2 starts with the length-prefixed public key and operator.
    require(len(raw) >= 4, "short bond")
    start = 4 + int.from_bytes(raw[:4], "little")
    require(len(raw) >= start + 64, "short operator")
    return raw[start:start + 64]


def _lot(raw):
    # palw_bmr1::Lot. Its trailing sequence counts debits, not lot numbers.
    require(len(raw) >= 223 and raw[204] < 6 and raw[213] in (0, 1), "invalid lot")
    held = 214 + 8 * raw[213]
    require(len(raw) == held + 9 and raw[held] in (0, 1), "invalid lot tail")
    return int.from_bytes(raw[132:140], "little"), int.from_bytes(raw[205:213], "little")


def inspect_rows(rows, operators):
    """Use only authenticated table 212 and Borsh outpoint -> operator rows."""
    sources, lots, pointers = {}, {}, {}
    totals = Counter()
    for key, raw in rows.items():
        tag = key[:1]
        if tag == b"K" and len(key) == 134 and 1 <= key[1] <= 12:
            # palw_bmr1::duty_pointer and duty_lot_owners
            bond = key[66:130] + key[130:][::-1]
            require(len(raw) == 76 and raw[:68] == bond, "wrong duty funding")
            pair = bond, int.from_bytes(raw[68:], "little")
        elif (tag, len(key)) in ((b"F", 69), (b"L", 77), (b"c", 77)):
            # The key uses big-endian indices, Borsh values use little endian.
            bond = key[1:65] + key[65:69][::-1]
            if tag == b"F":
                require(len(raw) == 148 and raw[:68] == bond, "invalid funding source")
                owner = raw[68:132]
                require(bond not in operators or operators[bond] == owner, "bond operator mismatch")
                sources[bond] = (owner, *struct.unpack_from("<QQ", raw, 132))
                continue
            pair = bond, int.from_bytes(key[69:], "big")
            if tag == b"L":
                index, remaining = _lot(raw)
                require(raw[:68] == bond and index == pair[1] != 0, "wrong lot identity")
                lots[pair] = raw[68:132], remaining, raw[204]
                totals[bond] += remaining
                continue
            require(len(raw) == 64, "invalid priced escrow owner")
        else:
            continue  # Other court rows share tag bytes, e.g. F + 64-byte claim.
        require(pair[1] and pair not in pointers, "zero or duplicate lot reference")
        pointers[pair] = key[1] if tag == b"K" else 0

    # ensure_unused_lot checks all three ranges from sequence + 1 onward,
    # including closed lots and dangling references beyond a gap.
    for bond, index in lots.keys() | pointers.keys():
        require(bond in sources, "missing funding source")
        owner, reserved, sequence = sources[bond]
        require(index <= sequence, "lot number collides with future allocation")
        require((bond, index) in lots, "missing referenced lot")
        actual, remaining, purpose = lots[bond, index]
        require(actual == owner and remaining <= reserved, "wrong lot owner or amount")
        if (bond, index) in pointers:
            require(purpose == PURPOSE[pointers[bond, index]], "wrong referenced lot purpose")
    for bond, (_, reserved, sequence) in sources.items():
        require(sequence < (1 << 64) - 1, "lot sequence exhausted")
        # Reconcile nominal amounts. A prior slash may leave less net collateral.
        require(totals[bond] == reserved, "lot sum differs from source reservation")
    escrows = sum(role == 0 for role in pointers.values())
    return dict(status="rows-checked" if sources and lots else "not-observed",
                sources=len(sources), lots=len(lots), dutyPointers=len(pointers) - escrows,
                escrowOwners=escrows,
                sourcesWithoutCurrentBond=len(sources.keys() - operators.keys()),
                reservedSompi=sum(totals.values()))


class SavedReplies:
    def __init__(self, kernel, bonds):
        self.replies = {"kernel-aux-v32": kernel, "bonds": bonds}

    def call(self, method, args):
        require(method == "getPalwStateProof", "unexpected read")
        return self.replies[args["collection"]]


def snapshot(rpc, checkpoint):
    block = hash64(checkpoint["block"])
    parent = hash64(checkpoint["parent"])
    root = hash64(checkpoint["parentStateRoot"])
    require(root == checkpoint["palwCommitment"], "wrong selected parent commitment")
    kernel = rpc.call("getPalwStateProof", dict(blockHash=block, collection="kernel-aux-v32"))
    require(kernel["available"] is True and kernel["header"]["hash"] == block, "missing kernel opening")
    rows = read_committed_court_rows(SavedReplies(kernel, None), checkpoint)
    bonds = rpc.call("getPalwStateProof", dict(blockHash=block, collection="bonds"))
    _parent_rows(SavedReplies(None, bonds), checkpoint, "bonds")
    operators = {wire_bytes(r["key"]): _operator(wire_bytes(r["value"])) for r in bonds["rows"]}
    return dict(block=block, parent=parent, parentStateRoot=root, **inspect_rows(rows, operators))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    doc = json.loads(parser.parse_args().input.read_bytes())
    report = snapshot(SavedReplies(doc["kernel"], doc["bonds"]), doc["checkpoint"])
    print(json.dumps(report, sort_keys=True))
    sys.exit(0 if report["status"] == "rows-checked" else 2)
