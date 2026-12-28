#!/usr/bin/env python3
"""Validate the RFC-0020 §11 static inventory and check selected retired surfaces.

This reads pinned Git blobs for the inventory, and the working tree for the
removal checks. It cannot attest to live obligations, reachability or release.
"""
import argparse
import hashlib
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DOC = ROOT / "docs/maintenance"
AUDIT = DOC / "t13-audit"
RFC = ROOT / "docs/rfc/0020-devnet-release-and-migration.md"
PQ = ROOT / "misaka/evm/contracts/pq-account"
CLI = ROOT / "misaka/apps/cli"
TEXT = {"id", "subject", "source_commit", "result", "activation_ref", "historical_reason"}
UNMEASURED = {"pending_obligations_root", "candidate_digest"}
DISPOSITIONS = {"REMOVE", "HISTORY", "KEEP", "MOVE_SHARED"}


def require(ok, why):
    if not ok:
        raise ValueError(why)


def unique(pairs):
    result = {}
    for k, v in pairs:
        require(k not in result, f"duplicate JSON key {k}")
        result[k] = v
    return result


def schema():
    section = RFC.read_text().split("### 11.2 ", 1)[1].split("### 11.7 ", 1)[0]
    ids = re.findall(r"^\| ([0-9]{2}) \|", section, re.M)
    fields = section.split("AuditEntry {", 1)[1].split("}", 1)[0]
    require(ids == [f"{i:02d}" for i in range(1, 34)], "RFC-0020 disposition table changed")
    return ids, {k.strip() for k in fields.split(",")}


def validate(row, fields):
    label = row.get("id")
    require(set(row) == fields, f"{label} unexpected or missing fields {set(row) ^ fields}")
    for key, value in row.items():
        if key in TEXT:
            ok = isinstance(value, str) and value.strip()
        elif key in UNMEASURED:
            ok = value is None
        else:
            ok = (isinstance(value, list) and value and all(isinstance(x, str) and x.strip() for x in value)
                  and len(set(value)) == len(value))
        require(ok, f"{label} bad {key}")
    require(row["result"] == "STATIC_ONLY", f"{label} a static inventory cannot certify completion")
    require(set(row["disposition"]) <= DISPOSITIONS, f"{label} unknown disposition")
    require(re.fullmatch("[a-f0-9]{40}", row["source_commit"]), f"{label} invalid pin")
    for path in row["source_paths"] + row["evidence_refs"]:
        require(not Path(path).is_absolute() and ".." not in Path(path).parts
                and not any(c in path for c in "\n\r\0:"), f"{label} invalid path {path!r}")
    for ref in row["normative_refs"]:
        require(re.fullmatch(r"(?:RFC|ADR)-[0-9]{4}", ref), f"{label} invalid reference {ref}")
        matches = list((ROOT / "docs" / ref[:3].lower()).glob(ref[4:] + "-*.md"))
        require(len(matches) == 1, f"{label} absent or ambiguous {ref}")
    for ref in row["evidence_refs"]:
        require(re.search(rf"^## {label}\s", (ROOT / ref).read_text(), re.M), f"{label} missing evidence section {ref}")


def inventory():
    ids, fields = schema()
    rows = []
    for file in sorted(AUDIT.glob("*.json")):
        group = json.loads(file.read_text(), object_pairs_hook=unique)
        require(isinstance(group, list) and group, f"{file} empty group")
        for row in group:
            validate(row, fields)
        require(file.stem == group[0]["id"] + "-" + group[-1]["id"], f"{file} range mismatch")
        rows.extend(group)
    require([r["id"] for r in rows] == ids, "missing, repeated or unordered route IDs")
    return rows


def read_sources(rows):
    specs = sorted({f"{r['source_commit']}:{p}" for r in rows for p in r["source_paths"]})
    with subprocess.Popen(["git", "cat-file", "--batch"], cwd=ROOT,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as git:
        sources = {}
        for spec in specs:
            git.stdin.write((spec + "\n").encode())
            git.stdin.flush()
            header = git.stdout.readline().split()
            require(len(header) == 3 and header[1] == b"blob", f"missing pinned file {spec}")
            sources[spec] = git.stdout.read(int(header[2])).decode("utf8")
            require(git.stdout.read(1) == b"\n", "truncated git output")
        git.stdin.close()
        require(git.wait() == 0, "git cat-file failed")
    return sources


def symbols(rows):
    sources = read_sources(rows)
    for row in rows:
        texts = [sources[row["source_commit"] + ":" + p] for p in row["source_paths"]]
        names = set(re.findall(r"[A-Za-z_]\w*", "\n".join(texts), re.ASCII))
        missing = set(row["symbols"]) - names
        require(not missing, f"{row['id']} missing pinned symbols {missing}")
    return len(sources)


def licence_writers():
    panel = (ROOT / "kaspad/src/palw_panel/tir_shard.rs").read_text()
    for writer in ("tir_shard_objects_v1", "tir_shard_readiness_object_v1"):
        pattern = (r'#\[cfg\(feature = "private-integration-config"\)\]\s+'
                   r'pub\(\w+\) (?:async )?fn ' + writer + r'\(')
        require(re.search(pattern, panel), f"public shard writer {writer}")
    # New funding and contextual node admission must retire the same wire
    # objects. Do not scan decoders, legacy settlement or Court fixtures.
    expected = {
        "ClassShardPlanDeclared", "BondShardsDeclared", "ShardReceiptLicensed",
        "TirShardPlanDeclared", "TirShardReceiptLicensed", "TirSeatReadinessProved",
        "ReceiptLicensed", "ReceiptLicensedV2", "ReceiptLicensedBatchV1", "OptimisticLicensed",
    }
    for path, name in [
        ("consensus/core/src/palw_lifecycle_objects_v2.rs", "check_licence_issuer"),
        ("misaka/palw/remote/src/bundle.rs", "check_new_licence_carrier_v1"),
    ]:
        source = (ROOT / path).read_text()
        match = re.search(r"(?ms)^([ \t]*)(?:pub )?fn " + name + r"\(.*?^\1}", source)
        require(match, f"missing licence policy in {path}")
        actual = set(re.findall(r"\bO::(\w+)\s*\{", match[0]))
        require(actual == expected, f"licence policy drift in {path}: {sorted(expected ^ actual)}")
    for path, call in [
        ("misaka/apps/cli/src/palw_fp.rs", "check_new_licence_carrier_v1(&object)"),
        ("misaka/palw/remote/src/bundle.rs", "check_new_licence_carrier_v1(object)"),
    ]:
        require(call in (ROOT / path).read_text(), f"missing carrier check in {path}")


def removed_surfaces():
    licence_writers()
    for path in ("consensus/core/src/palw_mas1.rs", "consensus/core/src/palw_mas1/cost.rs",
                 "misaka/apps/cli/src/palw_shard_licensing.rs", "misaka/apps/cli/src/evm_send.rs",
                 "kaspad/src/palw_panel/batch_licence.rs", "misaka/palw/gateway/src/imagegen.rs",
                 "misaka/evm/contracts/pq-account/test/ProxySwap.t.sol",
                 "misaka/evm/contracts/pq-account/test/SessionPolicy.t.sol"):
        require(not (ROOT / path).exists(), f"retired path returned {path}")
    for path, pattern in [
        (ROOT / "misaka/palw/sdk/src", r"\bprepare_model_verification_attestation_object_v1\b"),
        (CLI / "src", r"\b(?:SignSession|sign_session|run_sign_session|executeSession|VersionPublish|VersionPromote|VersionWithdraw)\b"),
        (CLI / "src", r"\b(?:EvmWalletCmd|ModelEvmBuy|ModelEvmSell|ModelEvmSeed|evm_send|ShardPlan|BondShards|palw_shard_licensing)\b"),
        (PQ / "src", r"\b(?:\w*Session\w*|ecrecover|_recover\w*|ERC1271_ENVELOPE_TAG)\b"),
        (ROOT / "kaspad/src/palw_panel", r"\bmod\s+batch_licence\b"),
        (ROOT / "consensus/core/src", r"\bmod\s+palw_mas1\b"),
        (ROOT / "misaka/palw/gateway/src", r"\bmod\s+imagegen\b"),
    ]:
        files = list(path.rglob("*.sol" if path == PQ / "src" else "*.rs"))
        require(files, f"empty source path {path}")
        for file in files:
            found = re.search(pattern, file.read_text())
            if found:
                raise ValueError(f"inspect retired name {found[0]} at {file}")
    meta = json.loads(subprocess.check_output(["cargo", "metadata", "--locked", "--offline", "--no-deps",
                                              "--format-version", "1"], cwd=ROOT))
    gateway, = (p for p in meta["packages"] if p["name"] == "misaka-palw-gateway")
    retired = {"misaka-palw-sdk", "misaka-palw-tir-lower", "misaka-palw-tir-artifact"}
    require(not retired.intersection(d["name"] for d in gateway["dependencies"]), "old gateway dependencies")
    cli, = (p for p in meta["packages"] if p["name"] == "misaka-cli")
    require(set(cli["features"]["prea"]) == {"dep:alloy-primitives", "dep:alloy-sol-types"},
            "PREA direct dependencies changed")
    require(cli["features"].get("evm-send") == ["prea"], "evm-send must only alias PREA")
    signers = {"alloy-signer", "alloy-signer-local", "alloy-consensus", "alloy-eips"}
    require(not signers.intersection(d["name"] for d in cli["dependencies"]), "legacy CLI signer dependencies")
    require(not any("legacy-secp256k1" in flag for group in cli["features"].values() for flag in group),
            "legacy CLI key feature")
    require(not any("legacy-secp256k1" in d["features"] for d in cli["dependencies"]), "legacy CLI key dependency")


def compiled_abi():
    expected = {
        "MisakaPqSmartAccount": "535e1547 963068e2 054f7d9c 1626ba7e a7fd8492 5c94efec 32b49b47 ffec3c49 49ccdfe7 80c69b93 e0dee422 534260a0",
        "MisakaPqAccountFactory": "cc35844c f36e53a3 25ca4c9c",
        "MisakaPqEntryPoint": "c45a0155 ae658c2b",
    }
    subprocess.run(["forge", "build", "--offline", "--skip", "test"], cwd=PQ, check=True, stdout=subprocess.DEVNULL)
    for name, selectors in expected.items():
        doc = json.loads((PQ / "out" / (name + ".sol") / (name + ".json")).read_text())
        require(sorted(doc["methodIdentifiers"].values()) == sorted(selectors.split()), f"ABI drift {name}")
        require(not any(a["type"] == "fallback" for a in doc["abi"]), f"unexpected fallback in {name}")
        code = bytes.fromhex(doc["bytecode"]["object"].removeprefix("0x"))
        require(code, f"empty creation code {name}")
        print(name, "creation_sha256", hashlib.sha256(code).hexdigest())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--forge", action="store_true", help="build and compare deployed interfaces with pinned solc")
    args = parser.parse_args()
    rows = inventory()
    n = symbols(rows)
    removed_surfaces()
    if args.forge:
        compiled_abi()
    print(f"STATIC_ONLY {len(rows)} entries, {n} pinned files, {sum(len(r['symbols']) for r in rows)} identifiers")
