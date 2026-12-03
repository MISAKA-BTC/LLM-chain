#!/usr/bin/env python3
"""Independent SHA3-512 reproduction of the TB1 record-context fixture.

No Rust encoder, libcrux, or generated Rust output is imported. The public-key
bytes below are synthetic identity inputs, not usable signature keypairs.

The original Rust fixture already used ML-DSA-87 keys (2592 bytes), while its
expected digest exactly described the same fields with ML-DSA-65 keys (1952
bytes). Reproduce both to distinguish a stale vector from a wire change.

Canonical preimage: the literal domain, without a terminator or length prefix,
followed by each of the ten fields as u64be(length) || field. Record integers
are big endian. CrossCheck carries two 66-byte fields, hence payload_bytes=132.

Run with Python 3.6+ (hashlib SHA3 support). --preimage can export the exact
ML-DSA-87 preimage for checking with another SHA3-512 implementation.
"""

import argparse
import hashlib
import json
from pathlib import Path


DOMAIN = b"MISAKA/private/TB1/VSS/channel/v1"
EXPECTED_MLDSA87 = (
    "441323c6342675ec0f4474f1b6bcc1af762bd0062c16943e7ec43d9af71c059b"
    "d5bd989eb201f4bbf3c441626c3616004cd294216db8fc02ee2a6c7be19ed586"
)
STALE_MLDSA65 = (
    "e7f7b189edf0a45d624351e1226dec90720fc81b40b22459bf92c00995e5781e"
    "a610365758fb0e85cf480ff392c31bccfc0d907f4cd0fb4495d28e4a2793aa0c"
)


def fields(identity_bytes):
    return [
        ("label", b"record"),
        ("round", bytes([7]) * 64),
        ("dealer", (2).to_bytes(4, "big")),
        ("sender", (0).to_bytes(4, "big")),
        ("recipient", (1).to_bytes(4, "big")),
        ("phase_cross_check", bytes([2])),
        ("sequence", (0).to_bytes(8, "big")),
        ("payload_bytes", (2 * 66).to_bytes(4, "big")),
        ("sender_identity", bytes([17]) * identity_bytes),
        ("recipient_identity", bytes([34]) * identity_bytes),
    ]


def encode(identity_bytes):
    return DOMAIN + b"".join(len(value).to_bytes(8, "big") + value for _, value in fields(identity_bytes))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--preimage", type=Path, help="write the exact ML-DSA-87 context preimage")
    args = parser.parse_args()
    current = encode(2592)
    stale = encode(1952)
    assert len(current) == 5392
    assert len(stale) == 4112
    assert hashlib.sha3_512(current).hexdigest() == EXPECTED_MLDSA87
    assert hashlib.sha3_512(stale).hexdigest() == STALE_MLDSA65
    assert current != stale
    if args.preimage is not None:
        args.preimage.write_bytes(current)
    print(json.dumps({
        "domain_hex": DOMAIN.hex(),
        "field_byte_lengths": {name: len(value) for name, value in fields(2592)},
        "mldsa87": {
            "preimage_bytes": len(current),
            "preimage_sha256": hashlib.sha256(current).hexdigest(),
            "context_sha3_512": EXPECTED_MLDSA87,
        },
        "stale_mldsa65": {
            "preimage_bytes": len(stale),
            "context_sha3_512": STALE_MLDSA65,
        },
    }, indent=2))


if __name__ == "__main__":
    main()
