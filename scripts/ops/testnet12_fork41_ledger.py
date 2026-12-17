"""Offline fork41 replay for the public T12 legacy mapping. Requires cryptography."""
import argparse
from hashlib import blake2b
import json
import operator
from pathlib import Path
import runpy
from struct import Struct
import time

from testnet12_audit_fixtures import require

# Use the repository's byte-level reference. The accumulated state is independent
# of the public audit's saved commitment and can be checked after each mutation.
REFERENCE = runpy.run_path(str(Path(__file__).resolve().parents[1] / "verify/pq-utxo-commitment-reference.py"))
WORDS = Struct(f"<{REFERENCE['LANES']}I")


def legacy_element(data):
    # Public T12 has no activated utxo_commitment_v2 at this cut. ChaCha20
    # uses the reference layout (64-bit counter, 64-bit nonce), both zero.
    try:
        from cryptography.hazmat.primitives.ciphers import Cipher, algorithms
    except ModuleNotFoundError as error:
        if error.name != "cryptography":
            raise
        return REFERENCE["element"](data, 1)

    key = blake2b(data, digest_size=32, key=b"MuHashElement").digest()
    stream = Cipher(algorithms.ChaCha20(key, bytes(16)), mode=None).encryptor()
    return stream.update(bytes(WORDS.size)) + stream.finalize()


class Ledger:
    def __init__(self, entries):
        self.db = {}
        self.lanes = [0] * REFERENCE["LANES"]
        for entry in entries:
            self.apply(entry, True)

    def apply(self, entry, adding):
        key, value = entry
        if adding:
            require(key not in self.db, "duplicate outpoint")
        else:
            require(self.db.get(key) == value, "missing or changed spent outpoint")
        words = WORDS.unpack(legacy_element(key + value))
        # Python ints retain the high bits. Reduce each lane modulo 2^32 only
        # when serializing, exactly as after modular additions/subtractions.
        self.lanes = list(map(operator.add if adding else operator.sub, self.lanes, words))
        if adding:
            self.db[key] = value
        else:
            del self.db[key]

    def commitment(self):
        buf = WORDS.pack(*(x & REFERENCE["MASK"] for x in self.lanes))
        return blake2b(buf, digest_size=64, key=b"UtxoCommitment64").hexdigest()


def inspect(root):
    # The byte-level fallback is practical only for small fixtures.
    from importlib.util import find_spec
    require(find_spec("cryptography") is not None, "install cryptography for the complete fork41 replay")
    import testnet12_fork41 as fork

    window, data = fork.load(root)
    fork.verify(window, data)
    before, reference = data["before.json"], data["restore.json"]
    spent, change, reward = fork.changes(data)
    start = time.monotonic_ns()
    ledger = Ledger(fork.entries(data["old-ledger.gz"]))
    initial = ledger.commitment()
    elapsed = time.monotonic_ns() - start
    require(len(ledger.db) == before["old"][4] == before["before"][4] == 154900
            and before["old"][2] == initial == before["before"][2], "wrong initial ledger")
    require(before["oldDelta"]["tx"] == before["new"][0]["tx"]
            and len(before["oldDelta"]["tx"]) == 1
            and not any(before["oldDelta"]["tx"][0][k] for k in ("ins", "outs")), "old branch has effects")
    saved = ledger.db.copy()
    journal = ((), ((spent, False), (change, True)), ((reward, True),))

    def forward():
        states = []
        for block, step, mutations in zip(before["new"], reference["steps"], journal, strict=True):
            key = block["h"]
            header = data[key + ".gz"][0]["header"]
            require(header["hash"] == step[0] == key and header["daaScore"] == step[1] == block["daa"],
                    "wrong accepting block")
            for pair, adding in mutations:
                ledger.apply(pair, adding)
            digest = ledger.commitment()
            require(digest == header["utxoCommitment"] == step[3] and len(ledger.db) == step[5],
                    "UTXO commitment or count differs")
            states.append(dict(acceptingBlock=key, daa=step[1], utxos=len(ledger.db), commitment=digest))
        return states

    applied = forward()
    final = ledger.db.copy()
    for mutations in reversed(journal):
        for pair, adding in reversed(mutations):
            ledger.apply(pair, not adding)
    require(ledger.db == saved and ledger.commitment() == initial, "undo differs from original UTXOs")
    require(forward() == applied and ledger.db == final, "redo differs from first application")
    return dict(initialUtxos=len(saved), initialCommitment=initial, firstScanNs=elapsed, applied=applied,
                undoExact=True, redoExact=True, oldBranchSpentInputs=0, palwRecomputed=False,
                settlementFrontierVerified=False, ibdVerified=False, nodeRestartVerified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(inspect(parser.parse_args().root), sort_keys=True))
