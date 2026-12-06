#!/usr/bin/env python3
"""Independent, pre-change wallet fixture calculation (no Rust dependencies).

The inputs and algorithms are taken from the unchanged source copy, not the
working implementation. This calculates BIP39 -> the existing ML-DSA keygen
seed, and separately the existing address format for the first bundled NIST
ACVP keyGen public key. It does not implement or execute ML-DSA itself.

Usage:
    python3 scripts/verify/pq-address-reference.py \
        --original ORIGINAL_TREE --output reference.json

Python's standard library is sufficient. The report uses repository-relative
paths and a logical input label; it does not record host filesystem locations.
"""

import argparse
import hashlib
import json
from pathlib import Path
import struct


PHRASE = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about"
KEYGEN_DOMAIN = b"kaspa-pq-wallet-v1/mldsa87/keygen"
ADDRESS_DOMAIN = b"kaspa-pq-v2/address/mldsa87"
CHARSET = "qpzry9x8gf2tvdw0s3jn54khce6mua7l"
NIST_VECTOR_PATH = "crypto/txscript/src/mldsa87_acvp_vectors.json"


def convert_8_to_5(data):
    accumulator = 0
    bits = 0
    output = []
    for byte in data:
        accumulator = (accumulator << 8) | byte
        bits += 8
        while bits >= 5:
            bits -= 5
            output.append((accumulator >> bits) & 31)
    if bits:
        output.append((accumulator << (5 - bits)) & 31)
    return output


def polymod(values):
    state = 1
    generators = [0x98F2BC8E61, 0x79B76D99E2, 0xF33E5FB3C4, 0xAE2EABE2A8, 0x1E4F43E470]
    for value in values:
        high = state >> 35
        state = ((state & 0x07FFFFFFFF) << 5) ^ value
        for bit, generator in enumerate(generators):
            if high & (1 << bit):
                state ^= generator
    return state ^ 1


def address(prefix, public_key):
    payload = hashlib.blake2b(public_key, key=ADDRESS_DOMAIN, digest_size=64).digest()
    body = convert_8_to_5(bytes([2]) + payload)
    check = polymod([ord(c) & 31 for c in prefix] + [0] + body + [0] * 8)
    checksum = convert_8_to_5(check.to_bytes(5, "big"))
    return prefix + ":" + "".join(CHARSET[value] for value in body + checksum)


def calculate_reference(original):
    # Check the read-only source domains so a stale input cannot silently
    # produce apparently current fixture values.
    wallet_source = (original / "wallet/keys/src/kaspa_pq.rs").read_text(encoding="utf-8")
    hash_source = (original / "crypto/hashes/src/lib.rs").read_text(encoding="utf-8")
    if KEYGEN_DOMAIN.decode() not in wallet_source:
        raise ValueError("original wallet source does not contain the expected keygen domain")
    if ADDRESS_DOMAIN.decode() not in hash_source:
        raise ValueError("original hash source does not contain the expected address domain")
    master_seed = hashlib.pbkdf2_hmac("sha512", PHRASE.encode(), b"mnemonic", 2048, 64)
    paths = []
    for network, account, change, index in [("simnet", 0, 0, 0), ("mainnet", 0, 0, 0), ("testnet-12", 7, 1, 42)]:
        network_bytes = network.encode()
        transcript = (
            struct.pack("<I", len(network_bytes)) + network_bytes
            + struct.pack("<III", account, change, index)
            + struct.pack("<I", len(master_seed)) + master_seed
        )
        keygen_seed = hashlib.blake2b(transcript, key=KEYGEN_DOMAIN, digest_size=32).hexdigest()
        paths.append({"network": network, "account": account, "change": change, "index": index, "keygen_seed": keygen_seed})
    if paths[0]["keygen_seed"] != "3ce8aad0fbfc9b8f5b84f00cc78b8176c2186ef1856ccff2354068a424b92ec0":
        raise ValueError("reference calculation differs from the frozen simnet keygen seed")

    vector_path = original / NIST_VECTOR_PATH
    vectors = json.loads(vector_path.read_text(encoding="utf-8"))
    keygen = vectors["keyGen"][0]
    public_key = bytes.fromhex(keygen["pk"])
    if len(public_key) != 2592:
        raise ValueError("NIST case 0 is not an ML-DSA-87 public key")
    prefixes = ["misaka", "misakatest", "misakasim", "misakadev"]
    addresses = {prefix: address(prefix, public_key) for prefix in prefixes}
    return {
        "source_root": "original",
        "path_convention": "Repository-relative paths; original is the logical --original input label.",
        "fixture_kind": "Public BIP39 test phrase and bundled NIST ACVP keyGen case 0; no wallet secrets.",
        "bip39_seed": master_seed.hex(),
        "keygen_seeds": paths,
        "nist_keygen_seed": keygen["seed"].lower(),
        "nist_source": vectors["source"],
        "nist_vector_path": NIST_VECTOR_PATH,
        "addresses_from_nist_public_key": addresses,
        "limitation": "Independent hash/codec reference only; Rust ML-DSA execution is a separate test.",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--original", type=Path, required=True, help="Repository tree extracted from the original ZIP")
    parser.add_argument("--output", type=Path, required=True, help="Write the independent reference JSON here")
    args = parser.parse_args()
    report = calculate_reference(args.original)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"status": "pass", "keygen_paths": len(report["keygen_seeds"]), "addresses": len(report["addresses_from_nist_public_key"])}))


if __name__ == "__main__":
    main()
