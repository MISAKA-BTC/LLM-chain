#!/usr/bin/env python3
"""Read-only comparison of address-critical production sources and fixed vectors.

Does not compile or run Rust. The report distinguishes source invariance and
independent hash/codec fixture checks from Rust tests, which run separately.

Usage:
    python3 scripts/verify/pq-address-invariance.py \
        --original ORIGINAL_TREE --updated UPDATED_TREE \
        --output docs/evidence/pq-hardening-2026-12-03/address-invariance.json

Python's standard library is sufficient. Both input trees are read-only. Input
locations are not written to the report: original and updated are logical input
labels and all checked source paths are relative to the corresponding tree.
"""

import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import sys


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def function_source(text, marker):
    """Extract a named Rust function; ignore braces inside literals/comments."""
    start = text.index(marker)
    i = text.index("{", start)
    depth = 0
    while i < len(text):
        if text.startswith("//", i):
            end = text.find("\n", i)
            i = len(text) if end == -1 else end + 1
            continue
        if text.startswith("/*", i):
            comment_depth = 1
            i += 2
            while comment_depth:
                if text.startswith("/*", i):
                    comment_depth += 1
                    i += 2
                elif text.startswith("*/", i):
                    comment_depth -= 1
                    i += 2
                else:
                    i += 1
            continue
        raw = re.match(r'r(#+)?"', text[i:])
        if raw:
            closing = '"' + (raw.group(1) or "")
            i = text.index(closing, i + raw.end()) + len(closing)
            continue
        if text[i] == '"':
            i += 1
            while text[i] != '"':
                i += 2 if text[i] == "\\" else 1
            i += 1
            continue
        character = re.match(r"'(?:\\.|[^'\\])'", text[i:])
        if character:
            i += character.end()
            continue
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                return text[start:i + 1]
        i += 1
    raise ValueError(f"unclosed function: {marker}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--original", type=Path, required=True, help="Repository tree extracted from the original ZIP")
    parser.add_argument("--updated", type=Path, required=True, help="Updated repository tree to compare")
    parser.add_argument("--output", type=Path, required=True, help="Write comparison and independent vector results here")
    args = parser.parse_args()
    original = args.original
    updated = args.updated
    checks = []

    def compare(label, old, new):
        checks.append({
            "check": label,
            "equal": old == new,
            "original_sha256": sha256(old),
            "updated_sha256": sha256(new),
            "original_bytes": len(old),
            "updated_bytes": len(new),
        })

    for relative in [
        "crypto/addresses/src/lib.rs",
        "crypto/addresses/src/bech32.rs",
        "crypto/addresses/src/wasm.rs",
        "crypto/hashes/src/lib.rs",
        "crypto/hashes/src/hashers.rs",
        "crypto/txscript/src/standard.rs",
        "crypto/txscript/src/script_class.rs",
        "crypto/txscript/src/opcodes/mod.rs",
        "crypto/txscript/src/script_builder.rs",
        "wallet/bip32/src/mnemonic/seed.rs",
        "wallet/bip32/src/mnemonic/language.rs",
        "wallet/bip32/src/mnemonic/bits.rs",
        "wallet/bip32/src/mnemonic/words/english.txt",
        "wallet/keys/src/kaspa_pq_wasm.rs",
        "wallet/core/src/account/variants/mldsa.rs",
        "wallet/core/src/storage/keydata/data.rs",
        "wallet/core/src/tx/generator/generator.rs",
        "wallet/core/src/tx/generator/signer.rs",
    ]:
        compare(relative, (original / relative).read_bytes(), (updated / relative).read_bytes())

    relative = "wallet/keys/src/kaspa_pq.rs"
    compare(
        relative + " :: entire production prefix before cfg(test)",
        (original / relative).read_bytes().split(b"#[cfg(test)]", 1)[0],
        (updated / relative).read_bytes().split(b"#[cfg(test)]", 1)[0],
    )

    for relative, markers in {
        "wallet/bip32/src/mnemonic/phrase.rs": [
            "pub fn from_entropy(", "pub fn new<S>(", "fn build_checksum(", "pub fn to_seed(",
        ],
        "wallet/core/src/wallet/mod.rs": [
            "pub async fn create_account_mldsa(", "pub async fn create_prv_key_data(",
        ],
        "wallet/pq-cli/src/main.rs": ["fn save_mnemonic(", "fn read_mnemonic(", "async fn run("],
        "consensus/core/src/mldsa87_primitives.rs": [
            "pub fn p2pkh_mldsa87_spk(", "pub fn p2pkh_mldsa87_payload(", "pub fn mldsa87_key_id(",
        ],
    }.items():
        old = (original / relative).read_text(encoding="utf-8")
        new = (updated / relative).read_text(encoding="utf-8")
        for marker in markers:
            compare(relative + " :: " + marker, function_source(old, marker).encode(), function_source(new, marker).encode())

    # This file also contains a signature verifier. Its sole intended change
    # selects the portable backend; compare the address functions above without
    # normalization and independently restrict the remaining delta to that call.
    relative = "consensus/core/src/mldsa87_primitives.rs"
    old = (original / relative).read_bytes()
    new = (updated / relative).read_bytes()
    def portable_backend_only(source):
        for name in (b"key", b"verifier"):
            args = b'(&' + name + b', hash.as_byte_slice(), b"kaspa-pq-v2/tx/mldsa87", &signature)'
            source = source.replace(b"ml_dsa_87::portable::verify" + args, b"ml_dsa_87::verify" + args)
        return source

    compare(relative + " :: no delta except portable verifier backend",
            portable_backend_only(old), portable_backend_only(new))
    checks[-1]["comparison_note"] = "Only the documented verifier backend call is normalized for this one check; address functions above are compared without normalization."
    checks[-1]["raw_updated_sha256"] = sha256(new)

    phrase_relative = "wallet/bip32/src/mnemonic/phrase.rs"
    for expression, label in [
        (r"const PBKDF2_ROUNDS: u32 = (\d+);", "BIP39 iteration count"),
        (r"pub enum WordCount \{([\s\S]*?)\n\}", "WordCount serialization variant order"),
    ]:
        old = re.search(expression, (original / phrase_relative).read_text(encoding="utf-8")).group(1)
        new = re.search(expression, (updated / phrase_relative).read_text(encoding="utf-8")).group(1)
        if label.startswith("WordCount"):
            old = ",".join(re.findall(r"^\s*(Words\d+),", old, re.MULTILINE))
            new = ",".join(re.findall(r"^\s*(Words\d+),", new, re.MULTILINE))
        compare(label, old.encode(), new.encode())

    # Import the independently implemented hash/codec reference shipped beside
    # this script. Avoid producing cache files in either input repository.
    sys.dont_write_bytecode = True
    reference_path = Path(__file__).resolve().with_name("pq-address-reference.py")
    spec = importlib.util.spec_from_file_location("address_reference", reference_path)
    reference = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(reference)
    reference_values = reference.calculate_reference(original)
    master = bytes.fromhex(reference_values["bip39_seed"])
    old12_test = function_source((updated / phrase_relative).read_text(encoding="utf-8"), "fn existing_twelve_word_wallet_keeps_its_bip39_seed(")
    embedded_master = "".join(re.findall(r'"([0-9a-f]{16,})"', old12_test))
    vectors = [{"check": "existing 12-word BIP39 seed fixed vector", "equal": embedded_master == master.hex(), "expected": master.hex()}]

    seed = bytes.fromhex(reference_values["keygen_seeds"][0]["keygen_seed"])
    cli_test = function_source((updated / "wallet/pq-cli/src/main.rs").read_text(encoding="utf-8"), "fn encrypted_seed_roundtrip(")
    raw_seed = re.search(r"KaspaPqMlDsa87KeyPair::from_seed\(\[([\s\S]*?)\]\)", cli_test).group(1)
    embedded_seed = bytes(int(value, 16) for value in re.findall(r"0x([0-9a-f]{2})", raw_seed))
    vectors.append({"check": "existing 12-word simnet/0/0/0 keygen seed", "equal": embedded_seed == seed, "expected": seed.hex()})

    nist_path = reference.NIST_VECTOR_PATH
    compare("unchanged NIST vector source", (original / nist_path).read_bytes(), (updated / nist_path).read_bytes())
    nist = json.loads((original / nist_path).read_text(encoding="utf-8"))["keyGen"][0]
    public_key = bytes.fromhex(nist["pk"])
    keys_test = function_source((updated / "wallet/keys/src/kaspa_pq.rs").read_text(encoding="utf-8"), "fn address_format_keeps_the_existing_nist_keygen_vector(")
    raw_seed = re.search(r"KaspaPqMlDsa87KeyPair::from_seed\(\[([\s\S]*?)\]\)", keys_test).group(1)
    embedded_nist_seed = bytes(int(value, 16) for value in re.findall(r"0x([0-9a-f]{2})", raw_seed))
    vectors.append({"check": "address test ML-DSA seed matches unchanged NIST case 0", "equal": embedded_nist_seed == bytes.fromhex(nist["seed"]), "expected": nist["seed"].lower()})
    payload = hashlib.blake2b(public_key, key=reference.ADDRESS_DOMAIN, digest_size=64).digest()
    for prefix in ["misaka", "misakatest", "misakasim", "misakadev"]:
        expected = reference_values["addresses_from_nist_public_key"][prefix]
        vectors.append({"check": prefix + " address fixed vector", "equal": '"' + expected + '"' in keys_test, "expected": expected})

    report = {
        "status": "pass" if all(check["equal"] for check in checks + vectors) else "fail",
        "original_root": "original",
        "updated_root": "updated",
        "path_convention": "Repository-relative paths; original and updated are logical CLI input labels, not host filesystem locations.",
        "source_check_count": len(checks),
        "independent_vector_check_count": len(vectors),
        "source_checks": checks,
        "independent_vector_checks": vectors,
        "address_contract": {
            "payload_domain": reference.ADDRESS_DOMAIN.decode(),
            "payload_bytes": len(payload),
            "nist_public_key_payload_hex": payload.hex(),
            "address_version": 2,
            "script_version": 0,
            "script_bytes": 69,
            "script_hex_from_nist_payload": (bytes([0x76, 0xC4, 0x40]) + payload + bytes([0x88, 0xA6])).hex(),
            "keygen_domain": reference.KEYGEN_DOMAIN.decode(),
        },
        "limitations": [
            "Source comparison and independent Python hash/codec checks only; Rust tests run separately.",
            "The 12-word fixture freezes BIP39 and keygen seed; the Rust test compares its derived ML-DSA key/address to that fixed seed.",
            "The four explicit address literals use an independent unchanged NIST public key, not a newly generated public key.",
        ],
    }
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"status": report["status"], "source_checks": len(checks), "vector_checks": len(vectors)}))
    if report["status"] != "pass":
        for check in checks + vectors:
            if not check["equal"]:
                print("FAILED: " + check["check"])
        raise SystemExit(1)


if __name__ == "__main__":
    main()
