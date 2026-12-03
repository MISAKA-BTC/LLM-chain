#!/usr/bin/env python3
"""Independent byte-level UTXO element-map vectors (Python standard library).

This is a reference calculation, not a security proof. It does not import the
Rust implementation. With --check, compare the checked-in vectors exactly.
"""

import argparse
import hashlib
import json
import struct
from pathlib import Path

LANES = 1024
MASK = (1 << 32) - 1
ELEMENT_DOMAIN = b"LLMarket/UTXO/LtHash32/SHAKE256/v2\0"
FINAL_DOMAIN = b"UtxoCommitment64/SHAKE256-LtHash32/v2"


def rotate(value, count):
    return ((value << count) | (value >> (32 - count))) & MASK


def chacha20_block(key, counter):
    # rand_chacha 0.3: original ChaCha layout, 64-bit block counter and stream 0.
    initial = list(struct.unpack("<4I", b"expand 32-byte k"))
    initial += list(struct.unpack("<8I", key))
    initial += [counter & MASK, counter >> 32, 0, 0]
    words = initial.copy()

    def quarter(a, b, c, d):
        words[a] = (words[a] + words[b]) & MASK
        words[d] = rotate(words[d] ^ words[a], 16)
        words[c] = (words[c] + words[d]) & MASK
        words[b] = rotate(words[b] ^ words[c], 12)
        words[a] = (words[a] + words[b]) & MASK
        words[d] = rotate(words[d] ^ words[a], 8)
        words[c] = (words[c] + words[d]) & MASK
        words[b] = rotate(words[b] ^ words[c], 7)

    for _ in range(10):
        for indices in ((0, 4, 8, 12), (1, 5, 9, 13), (2, 6, 10, 14), (3, 7, 11, 15),
                        (0, 5, 10, 15), (1, 6, 11, 12), (2, 7, 8, 13), (3, 4, 9, 14)):
            quarter(*indices)
    return struct.pack("<16I", *[(a + b) & MASK for a, b in zip(words, initial)])


def element(data, version):
    if version == 1:
        seed = hashlib.blake2b(data, digest_size=32, key=b"MuHashElement").digest()
        return b"".join(chacha20_block(seed, block) for block in range(64))
    return hashlib.shake_256(ELEMENT_DOMAIN + data).digest(LANES * 4)


def commitment(operations, version):
    lanes = [0] * LANES
    for sign, data in operations:
        values = struct.unpack("<1024I", element(data, version))
        lanes = [(a + sign * b) & MASK for a, b in zip(lanes, values)]
    raw = struct.pack("<1024I", *lanes)
    key = b"UtxoCommitment64" if version == 1 else FINAL_DOMAIN
    return {
        "commitment": hashlib.blake2b(raw, digest_size=64, key=key).hexdigest(),
        "state_sha256": hashlib.sha256(raw).hexdigest(),
        "state_first_64_bytes": raw[:64].hex(),
    }


def vectors():
    assert chacha20_block(bytes(32), 0).hex() == (
        "76b8e0ada0f13d90405d6ae55386bd28bdd219b8a08ded1aa836efcc8b770dc7"
        "da41597c5157488d7724e03fb8d84a376a43b8f41518a11cc387b669b2ee6586"
    )
    cases = {
        "empty": [],
        "single": [(1, b"hello kaspa-pq")],
        "add_remove": [(1, b"alpha"), (1, b"beta"), (1, b"gamma"), (-1, b"beta")],
        "long": [(1, bytes(range(256)) * 17)],
    }
    return {
        "element_domain_hex": ELEMENT_DOMAIN.hex(),
        "final_domain_hex": FINAL_DOMAIN.hex(),
        "v1": {name: commitment(ops, 1) for name, ops in cases.items()},
        "v2": {name: commitment(ops, 2) for name, ops in cases.items()},
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    actual = vectors()
    if args.check:
        fixture = Path(__file__).resolve().parents[2] / "consensus-vectors/pq-utxo-commitment/vectors.json"
        if json.loads(fixture.read_text()) != actual:
            raise SystemExit("UTXO commitment reference vectors differ")
        print("UTXO commitment independent reference: all V1/V2 vectors match")
    else:
        print(json.dumps(actual, indent=2) + "\n", end="")
