"""Reconstruct both deterministic TB1 custody test vectors with a second implementation.

Only the public halves of the four published test seeds are used. No live RPC,
holder journal or signatures. This checks encoding, not release eligibility.
"""
from hashlib import sha3_512, shake_256
from itertools import product
import json
from pathlib import Path
import re

from cryptography.hazmat.primitives.asymmetric import mldsa


def uint(value, size=4):
    return value.to_bytes(size, "big")


def sized(data):
    return uint(len(data)) + data


def vector(key_type):
    keys = [key_type.from_seed_bytes(bytes([i])*32).public_key().public_bytes_raw() for i in range(4)]
    roster = sha3_512(b"MISAKA/private/TB1/roster/v1" + uint(4) +
                      b"".join(uint(i, 66) + key for i, key in enumerate(keys, 1))).digest()
    round_ref = sized(b"private custody EXEC")
    ends = b"".join(b"\x01" + uint(8, 8) + bytes([i])*64 + bytes([12])*64 for i in range(4))
    supporters = b"".join(uint(d) + uint(h) for d, h in product(range(3), repeat=2))
    dealers = b"".join(uint(i) for i in range(3))
    qualification = sha3_512(b"MISAKA/private/TB1/Qualification/v1" + round_ref + bytes([21])*64 +
                             uint(12, 8) + roster + ends + uint(9) + supporters + uint(3) + dealers).digest()
    constants = b"".join(uint(i) + uint(10+i, 66) for i in range(3))
    seed = shake_256(sized(b"PALW-TB1/beacon") + round_ref + qualification +
                     bytes([31])*64 + uint(3) + constants).hexdigest(32)
    return dict(publicKeyBytes=len(keys[0]), roster=roster.hex(), qualification=qualification.hex(), seed=seed)


def review():
    root = Path(__file__).resolve().parents[2]
    archive = (root/"docs/evidence/palw/tb1-moe2-native-2026-11-21/holder-custody.txt").read_text()
    tests = (root/"misaka/palw/remote/src/tb1_exposure/tests.rs").read_text()
    case = tests.split("fn three_holders_killed_before_signing_recover_only_the_original_release() {", 1)[1].split("\n}", 1)[0]
    old, current = vector(mldsa.MLDSA65PrivateKey), vector(mldsa.MLDSA87PrivateKey)
    if not all(re.search(rf"\b{k} {old[k]}\b", archive) and f'"{current[k]}"' in case for k in ("qualification", "seed")):
        raise ValueError("custody vectors differ from archive or current fixture")
    return dict(archived65=old, current87=current)


if __name__ == "__main__":
    print(json.dumps(review(), indent=2))
