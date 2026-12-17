#!/usr/bin/env python3
"""Typed public setup readers; no signing, submission, installation or fleet writes.

Native CLI inspection is replayed from exact public bytes. Runtime operations,
accepted state and process/log identity use the existing native runtime owner.
A user-supplied control declaration is retained as a declaration, not proof of
undisclosed independence. The native candidate boundary must also be satisfied.
"""
from __future__ import annotations

import argparse
from contextlib import closing, contextmanager
import hashlib
import importlib.machinery
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from types import ModuleType

sys.dont_write_bytecode = True
ROOT = Path("/Users/wata/Downloads/palw-testnet-work")
FLEET = ROOT / "mac-devnet-short-court-rolling-three"
COMPONENT_ROOT = Path(__file__).resolve().parent.parent
COMPONENTS = {
    "runtime": ("activation/minimal_native_runtime_v1.py",
        "04c2055c61e2a5b436c8f35407a971a71d00e49ef1f283a3576cbb41c3e7c76a"),
    "packet": ("resident_permit_v1.py",
        "dfe2cb6d973303370ed10227802759e040b2d28f1474d12d5c0f2a9d89e92562"),
    "ack": ("runtime_clock_ack_v1.py",
        "0ec94c62f2bd2e853b118ce640452a20aacb956ada39185890f3b5daeb5b9cd2"),
    "preparation": ("controller_preparation_v1.py",
        "476b33cf21cf6c8a9c72950a27687b118eb51c1773b0a2f5f6fb8feb3405f8f6"),
}
LIMIT = 16 << 20
U64_MAX = (1 << 64) - 1
MODULES = {}
INSPECTIONS = {}
LOADING = set()
KINDS = {
    "fast-cycle-worker-policy-v1.json": "cycle-worker",
    "fast-review-randomness-policy-v2.json": "review-randomness",
    "resident-cycle-lease-policy-v1.json": "cycle-lease",
    "resident-duty-key-policy-v1.json": "duty-keys",
    "common-fees.json": "common-fees",
    "common-fees-next.json": "common-fees",
    "autonomous-operation-policy-v1.json": "operation-policy",
    "minimal-review-worker.json": "review-worker-settings",
    "autonomous-minimal-review-policy-v2.json": "worker-policy",
    "minimal-review-gateway.json": "review-gateway",
    "minimal-review-collector-v2.json": "minimal-collector",
    "autonomous-minimal-review-payments-v2.json": "minimal-payments",
    "autonomous-minimal-review-payment-successors-v3.json": "payment-successors",
    "minimal-miner-worker.json": "miner-worker-settings",
    "autonomous-minimal-owner-policy-v2.json": "worker-policy",
    "minimal-miner-gateway.json": "miner-gateway",
    "minimal-original-producer-v2.json": "original-settings",
    "autonomous-minimal-original-policy-v2.json": "original-policy",
    "resident-mining-publication-v2.json": "resident-publication",
    "resident-job-template-v2.borsh": "job-template",
    "resident-mining-successors-v3.json": "publication-successors",
    "minimal-miner-successors-v3.json": "miner-successors",
    "autonomous-minimal-original-template-v3.json": "original-template",
    "managed-court-archives-v1.json": "managed-archives",
}
CORE = {
    "fast-cycle-worker-policy-v1.json", "fast-review-randomness-policy-v2.json",
    "resident-cycle-lease-policy-v1.json", "resident-duty-key-policy-v1.json",
    "common-fees.json", "common-fees-next.json", "autonomous-operation-policy-v1.json",
}
REVIEW = {
    "minimal-review-worker.json", "autonomous-minimal-review-policy-v2.json",
    "minimal-review-gateway.json", "minimal-review-collector-v2.json",
    "autonomous-minimal-review-payments-v2.json",
    "autonomous-minimal-review-payment-successors-v3.json",
}
PRODUCER = set(KINDS) - CORE - REVIEW
UNSIGNED = {
    "common-fees", "managed-archives", "original-settings", "native-lease",
    "resident-publication", "review-worker-settings", "miner-worker-settings",
    "minimal-collector", "review-gateway", "miner-gateway",
}
CONTEXT_KINDS = {"resident-publication", "minimal-collector"}
QUERY_VIEWS = {
    "minimal-resident-state-v1", "minimal-resident-cycle-v1",
    "minimal-review-candidate-snapshot-v1",
}


class SetupBlocked(RuntimeError):
    def __init__(self, code, detail):
        self.code = code
        super().__init__(code + ": " + detail)


def need(ok, code, detail):
    if not ok:
        raise SetupBlocked(code, detail)


def exact(value, keys, label):
    need(isinstance(value, dict) and set(value) == set(keys),
         "MISSING_OR_UNKNOWN_FIELDS", label + " requires " + ", ".join(sorted(keys)))
    return value


def uint(value):
    return type(value) is int and 0 <= value < U64_MAX


def native_uint(value):
    if type(value) is int:
        need(uint(value), "INVALID_NATIVE_INTEGER", str(value))
        return value
    need(isinstance(value, str) and re.fullmatch("0|[1-9][0-9]*", value),
         "INVALID_NATIVE_INTEGER", "native decimal required")
    number = int(value)
    need(uint(number), "INVALID_NATIVE_INTEGER", "native value exceeds finite u64")
    return number


def hash_id(value, width=128):
    return isinstance(value, str) and re.fullmatch("[0-9a-f]{" + str(width) + "}", value) is not None and int(value, 16) != 0


def digest(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def checked(item):
    exact(item, {"path", "sha256"}, "public reference")
    need(isinstance(item["path"], str), "INVALID_PUBLIC_PATH", "absolute public file path required")
    path = Path(item["path"])
    need(path.is_absolute() and path.is_file() and not path.is_symlink()
         and path.resolve() == path, "MISSING_PUBLIC_REFERENCE", str(path))
    need(path.suffix not in {".seed", ".key", ".pem"}
         and "db" not in path.parts, "PRIVATE_INPUT_FORBIDDEN", str(path))
    need(isinstance(item["sha256"], str) and re.fullmatch("[0-9a-f]{64}", item["sha256"]),
         "INVALID_DIGEST", str(path))
    need(digest(path) == item["sha256"], "CHANGED_PUBLIC_REFERENCE", str(path))
    return path


def unique(pairs):
    result = {}
    for key, value in pairs:
        need(key not in result, "DUPLICATE_JSON_FIELD", key)
        result[key] = value
    return result


def decode(raw):
    return json.loads(raw, object_pairs_hook=unique)


def read(item):
    path = checked(item)
    need(path.stat().st_size <= LIMIT, "PUBLIC_INPUT_TOO_LARGE", str(path))
    return decode(path.read_bytes())


def reference(path):
    path = Path(path).resolve()
    return {"path": str(path), "sha256": digest(path)}


@contextmanager
def loading(item):
    key = (item["path"], item["sha256"])
    need(key not in LOADING and len(LOADING) < 32,
         "CYCLIC_RECEIPT_LINEAGE", "setup context recurses or exceeds 32 ancestors")
    LOADING.add(key)
    try:
        yield
    finally:
        LOADING.remove(key)


def public_component_owner(module, name, path):
    # The normal controller imports these two modules by their public names.
    # Reuse that exact owner only after binding its canonical source and loader.
    spec = getattr(module, "__spec__", None)
    loader = getattr(module, "__loader__", None)
    need(isinstance(module, ModuleType)
         and getattr(module, "__name__", None) == name
         and getattr(module, "__file__", None) == str(path)
         and type(spec) is importlib.machinery.ModuleSpec
         and spec.name == name and spec.origin == str(path)
         and type(loader) is importlib.machinery.SourceFileLoader
         and spec.loader is loader and loader.name == name and loader.path == str(path),
         "CHANGED_IMPORT_OWNER", name)
    return module



def component(name):
    relative, sha = COMPONENTS[name]
    path = checked({"path": str(COMPONENT_ROOT / relative), "sha256": sha})
    if name == "ack":
        component("packet")
    public_name = {"packet": "resident_permit_v1", "ack": "runtime_clock_ack_v1"}.get(name)
    if public_name:
        if name in MODULES:
            need(sys.modules.get(public_name) is MODULES[name],
                 "CHANGED_IMPORT_OWNER", public_name)
        if public_name in sys.modules:
            module = public_component_owner(sys.modules[public_name], public_name, path)
            MODULES[name] = module
            return module
    if name == "preparation":
        # Check owners even for a cached preparation module: subsequent imports
        # must not silently use a substituted packet parser or ACK validator.
        component("packet")
        component("ack")
    if name in MODULES:
        return MODULES[name]
    module_name = public_name or "minimal_setup_pinned_" + name
    spec = importlib.util.spec_from_file_location(module_name, path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[module_name] = module
    try:
        spec.loader.exec_module(module)
    except BaseException:
        if sys.modules.get(module_name) is module:
            del sys.modules[module_name]
        raise
    MODULES[name] = module
    return module


def context(item):
    with loading(item):
        runtime = component("runtime")
        value = runtime.load_runtime_context(item)
    need(value.get("schema") == "same-four-minimal-runtime-context-v1",
         "MISSING_ADOPTED_CONTEXT", "ordinary runtime adoption/reopen lineage required")
    # Reuse the native runtime's qualification/operation validation, then bind
    # exact immutable candidate and build evidence; a free-standing PASS is not enough.
    operation = read(value["nativeRuntimeOperation"])
    review = read(operation["review"])
    plan = read(review["plan"])
    qualification = read(plan["qualification"])
    candidate = read(value["candidate"])
    need(qualification.get("schema") == "same-four-minimal-source-qualification-v1"
         and qualification.get("candidate") == value["candidate"]
         and qualification.get("sourceCommit") == candidate.get("head"),
         "QUALIFICATION_IDENTITY_MISMATCH", "candidate/qualified source differs")
    need(candidate.get("schema") == "integrated-private-fixed-candidate-v1"
         and candidate.get("state") == "FIXED_PRIVATE_CANDIDATE_OWNER_GATES_VERIFIED",
         "MISSING_INTEGRATED_QUALIFICATION", "existing P2 alone cannot qualify Minimal setup")
    for key, artifact in (("nodeBinary", "node"), ("cliBinary", "cli")):
        need(qualification.get(key) == value[key]
             and candidate["artifacts"][artifact] == value[key],
             "QUALIFICATION_BINARY_MISMATCH", key)
        checked(value[key])
    gate = read(qualification["gate"])
    need(gate.get("candidate") == value["candidate"],
         "QUALIFICATION_GATE_MISMATCH", "final gate must name this candidate")
    for name in ("inputs", "snapshot", "manifest", "artifactCopy", "metadataFile", "assembly"):
        checked(candidate[name])
    need(hash_id(value.get("minimalProfileId")) and hash_id(value.get("activationId")),
         "MISSING_NATIVE_ADOPTION", "actual Minimal profile and adoption IDs required")
    return value


def native_command(argv):
    result = subprocess.run(argv, stdin=subprocess.DEVNULL, capture_output=True,
        text=True, timeout=30, env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"})
    need(result.returncode == 0, "NATIVE_INSPECTION_REJECTED", result.stderr[:1000])
    need(len(result.stdout.encode()) <= LIMIT and len(result.stderr.encode()) <= LIMIT,
         "NATIVE_INSPECTION_TOO_LARGE", "bounded native output required")
    return result


def inspection(item, cli, metadata, kind):
    row = read(item)
    exact(row, {"schema", "kind", "binary", "input", "publicKeys", "argv", "exit", "stdout", "stderr"},
          "native inspection")
    need(row["schema"] == "same-four-native-resident-inspection-v1"
         and row["kind"] == kind and row["binary"] == cli,
         "NATIVE_INSPECTION_SCOPE_MISMATCH", kind)
    checked(cli)
    checked(row["input"])
    need(isinstance(row["publicKeys"], list) and len(row["publicKeys"]) <= 3,
         "INVALID_PUBLIC_KEYS", kind)
    if kind == "key-identity":
        need(not row["publicKeys"], "INVALID_PUBLIC_KEYS", "key identity has one exact input")
        argv = [cli["path"], "palw", "resident-authority", "key-identity",
                "--public-key-file", row["input"]["path"], "--json"]
    else:
        need(kind in set(KINDS.values()) | {"native-lease"}, "UNKNOWN_AUTHORITY_KIND", kind)
        argv = [cli["path"], "palw", "resident-authority", "inspect",
                "--kind", kind, "--input", row["input"]["path"]]
        for public in row["publicKeys"]:
            raw = checked(public).read_text().strip()
            need(re.fullmatch("[0-9a-fA-F]{5184}", raw) is not None,
                 "INVALID_PUBLIC_KEYS", "ML-DSA-87 public key must be 2592 bytes")
            argv.extend(["--public-key-file", public["path"]])
        if kind in CONTEXT_KINDS:
            argv.extend(["--consensus-params", metadata["params"],
                         "--consensus-schedule", metadata["schedule"]])
        argv.append("--json")
    need(row["argv"] == argv and type(row["exit"]) is int and row["exit"] == 0,
         "UNSAFE_OR_CHANGED_NATIVE_COMMAND", "only the exact read-only native command is allowed")
    expected = decode(row["stdout"])
    cache_key = (item["sha256"], cli["sha256"], row["input"]["sha256"],
                 tuple(x["sha256"] for x in row["publicKeys"]))
    if cache_key not in INSPECTIONS:
        actual = native_command(argv)
        need(decode(actual.stdout) == expected and actual.stderr == row["stderr"],
             "NATIVE_INSPECTION_RESULT_MISMATCH", kind)
        INSPECTIONS[cache_key] = expected
    if kind == "key-identity":
        exact(expected, {"publicKeyHex", "addressPayload", "mldsa87KeyId", "operationalKeyCommitment"},
              "native key identity")
        need(expected["publicKeyHex"].lower() == checked(row["input"]).read_text().strip().lower()
             and all(hash_id(expected[k]) for k in ("addressPayload", "mldsa87KeyId", "operationalKeyCommitment")),
             "NATIVE_IDENTITY_MISMATCH", "public bytes and native identities differ")
        return expected
    need(expected.get("kind") == kind and hash_id(expected.get("authorityId"))
         and expected.get("nativeAdmissionConfirmed") is False,
         "NATIVE_AUTHORITY_ID_MISMATCH", kind)
    need(expected.get("signaturesVerified") is (kind not in UNSIGNED),
         "NATIVE_SIGNATURE_STATE_MISMATCH", kind)
    if kind != "job-template":
        need(expected.get("path") == row["input"]["path"]
             and expected.get("runtimeConfigurationInstalled") is False,
             "NATIVE_INSPECTION_INSTALL_CLAIM", kind)
    return expected


def declaration(item):
    value = read(item)
    exact(value, {"schema", "source", "operators"}, "control declaration")
    need(value["schema"] == "same-four-user-control-declaration-v1",
         "MISSING_ACTUAL_CONTROL_DECLARATION", "actual user/operator mapping is required")
    checked(value["source"])
    rows = value["operators"]
    need(isinstance(rows, list) and 3 <= len(rows) <= 32,
         "MISSING_ACTUAL_CONTROL_DECLARATION", "explicit finite miner/reviewer mapping required")
    operators, controllers = {}, {}
    for row in rows:
        exact(row, {"operator", "controller", "controlGroup"}, "declared operator")
        need(hash_id(row["operator"]) and hash_id(row["controlGroup"])
             and isinstance(row["controller"], str) and 0 < len(row["controller"]) <= 256,
             "INVALID_CONTROL_DECLARATION", "operator, actual controller and control group required")
        need(row["operator"] not in operators,
             "DUPLICATE_CONTROL_DECLARATION", row["operator"])
        prior = controllers.setdefault(row["controller"], row["controlGroup"])
        need(prior == row["controlGroup"], "SPLIT_DECLARED_CONTROLLER",
             "the same declared controller cannot impersonate different control groups")
        operators[row["operator"]] = row
    return operators


def point(value):
    exact(value, {"block", "blue", "daa"}, "native point")
    need(hash_id(value["block"]) and uint(value["blue"]) and uint(value["daa"]),
         "INVALID_NATIVE_POINT", "exact block/blue/DAA required")
    return value


def query_record(item, expected_point, metadata, view):
    row = read(item)
    exact(row, {"schema", "view", "key", "point", "metadata", "value"}, "native query receipt")
    need(row["schema"] == "same-four-minimal-readonly-query-v1"
         and row["view"] == view and view in QUERY_VIEWS
         and row["point"] == expected_point and row["metadata"] == metadata,
         "NATIVE_QUERY_SCOPE_MISMATCH", view)
    value = row["value"]
    need(isinstance(value, dict) and value.get("selectedBlock") == expected_point["block"],
         "NATIVE_QUERY_PARENT_MISMATCH", view)
    need(isinstance(row["key"], str) and row["key"].split("/", 1)[0] == expected_point["block"],
         "NATIVE_QUERY_PARENT_MISMATCH", "query is not pinned to this point")
    if view == "minimal-resident-state-v1":
        need(row["key"] == expected_point["block"]
             and native_uint(value["selectedBlue"]) == expected_point["blue"]
             and native_uint(value["selectedDaa"]) == expected_point["daa"]
             and hash_id(value["nativePostStateRoot"])
             and value.get("genesis") == metadata["genesis"]
             and value.get("consensusParamsId") == metadata["params"]
             and value.get("consensusScheduleId") == metadata["schedule"]
             and value.get("readOnly") is True,
             "NATIVE_QUERY_STATE_MISMATCH", view)
    return row


def common_native_view(value):
    # Import epoch is a local read-generation fence, not a consensus identity.
    # Native methods check it internally; seats need not have equal counters.
    value = dict(value)
    if "importEpoch" in value:
        native_uint(value.pop("importEpoch"))
    return value


def replay_query(row):
    runtime = component("runtime")
    rpc = runtime.module(runtime.api().RPC_HELPER, "minimal_setup_readonly_rpc")
    for seat in range(1, 5):
        with closing(rpc.WsRpc(port=38119 + seat, timeout=15)) as peer:
            before = peer.call("getBlockDagInfo")
            need(before["sink"] == row["point"]["block"], "STALE_SELECTED_PARENT", "setup point moved")
            result = peer.call("getPalwFenceSchedule", {"view": row["view"], "key": row["key"]})
            need(result.get("available") is True and result.get("found") is True
                 and common_native_view(decode(result["viewJson"])) == common_native_view(row["value"]),
                 "NATIVE_QUERY_RESULT_MISMATCH", "seat " + str(seat))
            need(peer.call("getBlockDagInfo") == before,
                 "STALE_SELECTED_PARENT", "selected state changed during query")
    return row["value"]


def _records(plan, ctx):
    rows = plan["inspections"]
    need(isinstance(rows, list) and len(rows) <= 128,
         "MISSING_NATIVE_INSPECTIONS", "bounded exact runtime file inventory required")
    inspected = {}
    for row in rows:
        exact(row, {"node", "name", "receipt"}, "configuration inspection")
        need(type(row["node"]) is int and row["node"] in (1, 2, 3, 4)
             and row["name"] in KINDS, "UNKNOWN_RUNTIME_CONFIG", str(row))
        key = (row["node"], row["name"])
        need(key not in inspected, "DUPLICATE_RUNTIME_CONFIG", str(key))
        output = inspection(row["receipt"], ctx["cliBinary"], ctx["metadataAfter"], KINDS[row["name"]])
        inspected[key] = (row, output, read(row["receipt"])["input"])
    for seat in range(1, 5):
        required = CORE | (REVIEW if plan["phase"] == "resident-install" else set())
        if seat == 1 and plan["phase"] == "resident-install":
            required |= PRODUCER
        need(all((seat, name) in inspected for name in required),
             "MISSING_RUNTIME_CONFIG", "seat " + str(seat) + ": " +
             ", ".join(sorted(name for name in required if (seat, name) not in inspected)))
    need(all(seat == 1 or name not in PRODUCER for seat, name in inspected),
         "DUPLICATE_JOB_SOURCE", "Original/Job/publication source belongs only to node 1")
    return inspected


def _bindings(plan, ctx, inspected):
    meta = ctx["metadataAfter"]
    initial = read(plan["leaseSourceState"])
    source_point = point(initial["point"])
    state = query_record(plan["leaseSourceState"], source_point, meta, "minimal-resident-state-v1")["value"]
    need(state["nativeMinimalActivation"] == state["configuredMinimalActivation"] == ctx["activationId"],
         "MISSING_NATIVE_ADOPTION", "source is not after the exact Minimal adoption")
    role = state["state"]["currentRole"]
    need(role is not None, "MISSING_NATIVE_ROLE", "initial assignment/authority required")
    identities = plan["keyIdentities"]
    previews = plan["leasePreviews"]
    need(isinstance(identities, list) and [r.get("node") for r in identities] == [1, 2, 3, 4]
         and isinstance(previews, list) and [r.get("node") for r in previews] == [1, 2, 3, 4],
         "MISSING_NATIVE_KEYS_OR_PREVIEWS", "ordered same four native identities and previews required")
    leases = []
    for seat, identity, preview in zip(range(1, 5), identities, previews):
        exact(identity, {"node", "worker", "owner"}, "native seat identities")
        exact(preview, {"node", "receipt"}, "native lease preview")
        worker = inspection(identity["worker"], ctx["cliBinary"], meta, "key-identity")
        owner = inspection(identity["owner"], ctx["cliBinary"], meta, "key-identity")
        cycle = inspected[(seat, "fast-cycle-worker-policy-v1.json")][1]
        lease = inspected[(seat, "resident-cycle-lease-policy-v1.json")][1]
        randomness = inspected[(seat, "fast-review-randomness-policy-v2.json")][1]
        terms = lease["terms"]
        for record in (cycle, lease, randomness):
            t = record["terms"]
            need(t["genesis"] == meta["genesis"] and t["profile"] == ctx["minimalProfileId"]
                 and t["consensus_params"] == meta["params"] and t["consensus_schedule"] == meta["schedule"],
                 "AUTHORITY_CONTEXT_MISMATCH", "seat " + str(seat))
        need(cycle["terms"]["holder"] == randomness["terms"]["holder"] == worker["addressPayload"]
             and randomness["terms"]["base_authority"] == cycle["authorityId"]
             and terms["worker"] == worker["mldsa87KeyId"] and terms["owner"] == owner["mldsa87KeyId"]
             and role["operationalKeyIds"][seat-1] == worker["mldsa87KeyId"]
             and role["operationalKeyCommitments"][seat-1] == worker["operationalKeyCommitment"],
             "NATIVE_ROLE_KEY_MISMATCH", "seat " + str(seat))
        need(terms["initial_assignment"] == role["assignment"]
             and terms["initial_authority"] == role["authority"]
             and terms["initial_source_anchor"] == source_point["block"],
             "INITIAL_LEASE_SOURCE_MISMATCH", "seat " + str(seat))
        value = inspection(preview["receipt"], ctx["cliBinary"], meta, "native-lease")
        p = value["terms"]
        source = p["source"]
        need(p["policy"] == terms and source["source_anchor"] == source_point["block"]
             and source["source_daa_score"] == source_point["daa"]
             and source["role_assignment"] == role["assignment"]
             and source["role_epoch"] == native_uint(role["epoch"])
             and source["operational_keys"] == role["operationalKeyCommitments"],
             "LEASE_PREVIEW_SOURCE_MISMATCH", "preview is not the signed native source")
        leases.append((value["authorityId"], p["derived_lease"]))
        original = inspected[(seat, "common-fees.json")][1]["terms"]
        effective = inspected[(seat, "common-fees-next.json")][1]
        target = effective["terms"]
        need(target["genesis"] == original["genesis"] == meta["genesis"]
             and target["maximum_fee_sompi"] == original["maximum_fee_sompi"]
             and len(target["entries"]) > len(original["entries"])
             and target["entries"][:len(original["entries"])] == original["entries"],
             "FEE_PREFIX_CHANGED", "existing fee contract must remain an exact prefix")
        operation = inspected[(seat, "autonomous-operation-policy-v1.json")][1]["terms"]
        need(operation["genesis"] == meta["genesis"] and operation["fee_plan"] == effective["authorityId"],
             "FEE_AUTHORITY_MISMATCH", "ordinary payer authority differs from exact effective fee plan")
    need(all(row == leases[0] for row in leases), "LEASE_PREVIEW_DISAGREEMENT",
         "four owners must consent to the same derived lease and ID")
    _duty_bindings(plan, ctx, inspected, role)
    _resident_bindings(plan, ctx, inspected, leases[0][0], role)
    return leases[0][0]


def _duty_bindings(plan, ctx, inspected, role):
    """Bind existing public duty keys, never generate keys or infer selection.

    The signed policy's type, exact fields, finite budgets, two domains and
    signatures are checked by the qualified native inspect command. Saved
    prepare-tb1-keys output is public provenance, not a fresh custody proof:
    the ordinary native worker still checks local seeds, the selected Bond
    owner, successor generation, funds, exposure and original duty deadlines.
    """
    rows = plan["dutyKeyBindings"]
    need(isinstance(rows, list) and len(rows) == 4
         and all(isinstance(row, dict) and type(row.get("node")) is int
                 and row["node"] == seat for seat, row in enumerate(rows, 1)),
         "MISSING_DUTY_PUBLIC_BINDINGS", "ordered four separate duty owners/exports required")
    source_point = point(read(plan["leaseSourceState"])["point"])
    for seat, row in enumerate(rows, 1):
        exact(row, {"node", "owner", "keyExport"}, "existing duty public binding")
        owner = inspection(row["owner"], ctx["cliBinary"], ctx["metadataAfter"], "key-identity")
        worker = inspection(plan["keyIdentities"][seat-1]["worker"],
                            ctx["cliBinary"], ctx["metadataAfter"], "key-identity")
        duty = inspected[(seat, "resident-duty-key-policy-v1.json")][1]
        terms = duty["terms"]
        need(terms["owner"] == owner["mldsa87KeyId"]
             and terms["worker"] == worker["mldsa87KeyId"]
             and terms["worker"] == role["operationalKeyIds"][seat-1],
             "DUTY_OWNER_WORKER_MISMATCH", "duty policy differs from its independently inspected owner or worker")
        need(terms["initial_assignment"] == role["assignment"]
             and terms["initial_authority"] == role["authority"],
             "DUTY_INITIAL_LINEAGE_MISMATCH", "signed duty policy differs from the exact bootstrap lineage")
        need(uint(terms["not_before_daa"]) and uint(terms["expires_daa"])
             and terms["not_before_daa"] <= source_point["daa"] < terms["expires_daa"],
             "EXPIRED_OR_EXTENDED_AUTHORITY", "duty source is outside its signed finite interval")
        export = read(row["keyExport"])
        exact(export, {"schema", "binary", "custody", "sourceHandoff", "publicExport",
                       "argv", "exit", "stdout", "stderr"}, "existing native public key export")
        custody = str(FLEET / ("node-" + str(seat)) / "journal")
        argv = [ctx["cliBinary"]["path"], "mining", "prepare-tb1-keys",
                "--custody", custody, "--existing-only"]
        need(export["schema"] == "same-four-existing-tb1-public-export-v1"
             and export["binary"] == ctx["cliBinary"]
             and export["sourceHandoff"] == plan["sourceHandoff"]
             and export["custody"] == custody and export["argv"] == argv
             and type(export["exit"]) is int and export["exit"] == 0
             and isinstance(export["stdout"], str) and isinstance(export["stderr"], str),
             "DUTY_PUBLIC_EXPORT_SCOPE_MISMATCH", "saved existing-only native command/custody/source differs")
        public = read(export["publicExport"])
        need(decode(export["stdout"]) == public,
             "DUTY_PUBLIC_EXPORT_RESULT_MISMATCH", "saved stdout differs from exact public export bytes")
        exact(public, {"algorithm", "signingKeyHex", "endpointKey", "channels"}, "native common-role public export")
        need(public["algorithm"] == "ML-DSA-87"
             and isinstance(public["signingKeyHex"], str)
             and re.fullmatch("[0-9a-fA-F]{5184}", public["signingKeyHex"]) is not None
             and isinstance(worker["publicKeyHex"], str)
             and public["signingKeyHex"].lower() == worker["publicKeyHex"].lower()
             and hash_id(public["endpointKey"])
             and isinstance(public["channels"], list) and len(public["channels"]) == 3,
             "DUTY_PUBLIC_CHANNEL_MISMATCH", "native operational key/three channels differ")
        commitments, keys = [], [public["signingKeyHex"].lower()]
        for expected, channel in zip(("EXEC", "PANEL", "ROLE"), public["channels"]):
            exact(channel, {"purpose", "publicKeyHex", "commitment"}, "native public channel")
            need(channel["purpose"] == expected
                 and isinstance(channel["publicKeyHex"], str)
                 and re.fullmatch("[0-9a-fA-F]{5184}", channel["publicKeyHex"]) is not None
                 and hash_id(channel["commitment"]),
                 "DUTY_PUBLIC_CHANNEL_MISMATCH", "native EXEC/PANEL/ROLE order or key width differs")
            commitments.append(channel["commitment"])
            keys.append(channel["publicKeyHex"].lower())
        need(len(set(keys)) == 4
             and len(set([public["endpointKey"]] + commitments)) == 4
             and terms["channels"] == commitments,
             "DUTY_PUBLIC_CHANNEL_MISMATCH", "signed channel commitments differ from the saved native public export")
        # No seed reads or export-command replay: ordinary Worker::check_local_keys
        # and Worker::check_duty remain mandatory after the real installation.


def _resident_bindings(plan, ctx, inspected, lease, role):
    """Cross-file IDs only; native inspect owns type/signature/domain validation."""
    meta = ctx["metadataAfter"]
    def get(seat, name):
        return inspected[(seat, name)][1]
    for (seat, name), (_, output, _) in inspected.items():
        terms = output.get("terms", output)
        for field, wanted in (("genesis", meta["genesis"]),
                              ("consensus_params", meta["params"]),
                              ("consensus_schedule", meta["schedule"]), ("params", meta["params"]), ("schedule", meta["schedule"])):
            if field in terms:
                need(terms[field] == wanted, "CONFIGURATION_CONTEXT_MISMATCH", name + ":" + field)
        if "profile" in terms:
            need(terms["profile"] == ctx["minimalProfileId"],
                 "CONFIGURATION_PROFILE_MISMATCH", name)
        if terms.get("fast_final_profile") is not None:
            need(terms["fast_final_profile"] == ctx["minimalProfileId"],
                 "CONFIGURATION_PROFILE_MISMATCH", name)
    for seat in range(1, 5):
        worker = get(seat, "fast-cycle-worker-policy-v1.json")
        cycle = get(seat, "resident-cycle-lease-policy-v1.json")
        fees = get(seat, "common-fees-next.json")
        wanted = {
            "fast-cycle-resident.packet": worker["authorityId"],
            "minimal-randomness-resident-v2.packet": worker["authorityId"],
            "resident-job-v2.packet": worker["authorityId"],
            "resident-cycle-lease-v1.packet": cycle["authorityId"],
            "resident-role-publication-v1.packet":
                get(seat, "resident-duty-key-policy-v1.json")["authorityId"],
        }
        if plan["phase"] == "resident-install":
            review = get(seat, "minimal-review-worker.json")
            review_policy = get(seat, "autonomous-minimal-review-policy-v2.json")
            collector = get(seat, "minimal-review-collector-v2.json")
            payments = get(seat, "autonomous-minimal-review-payments-v2.json")
            extension = get(seat, "autonomous-minimal-review-payment-successors-v3.json")
            need(review_policy["terms"]["worker_configuration"] == review["authorityId"],
                 "WORKER_SETTINGS_ID_MISMATCH", "review seat " + str(seat))
            need(payments["terms"]["fee_plan"] == fees["authorityId"]
                 and lease in payments["terms"]["leases"]
                 and extension["terms"]["base_policy"] == payments["authorityId"],
                 "PAYMENT_AUTHORITY_MISMATCH", "review seat " + str(seat))
            wanted.update({
                "minimal-review-resident-v2.packet": collector["authorityId"],
                "minimal-miner-resident-v2.packet": collector["authorityId"],
            })
            if seat == 1:
                wanted["resident-mining-group-v2.packet"] = get(1, "resident-mining-publication-v2.json")["authorityId"]
        for packet_name, authority in wanted.items():
            rows = [r for r in fees["terms"]["entries"] if r["packet"] == packet_name]
            need(rows == [{"assignment": authority, "packet": packet_name, "outpoint": "ordinary-policy"}],
                 "ORDINARY_FEE_ASSIGNMENT_MISMATCH", "seat " + str(seat) + " " + packet_name)
    if plan["phase"] != "resident-install":
        return
    original = get(1, "minimal-original-producer-v2.json")
    original_policy = get(1, "autonomous-minimal-original-policy-v2.json")
    template = get(1, "resident-job-template-v2.borsh")
    original_template = get(1, "autonomous-minimal-original-template-v3.json")
    miner = get(1, "minimal-miner-worker.json")
    miner_policy = get(1, "autonomous-minimal-owner-policy-v2.json")
    miner_successor = get(1, "minimal-miner-successors-v3.json")
    publication = get(1, "resident-mining-publication-v2.json")
    publication_successor = get(1, "resident-mining-successors-v3.json")
    need(original_policy["terms"]["configuration"] == original["authorityId"]
         and original_template["terms"]["base_authority"] == original_policy["authorityId"]
         and original_template["terms"]["job_template"] == template["authorityId"],
         "ORIGINAL_TEMPLATE_ID_MISMATCH", "exact settings/base authority/JobTemplate required")
    need(miner_policy["terms"]["worker_configuration"] == miner["authorityId"]
         and miner_successor["terms"]["worker_configuration"] == miner["authorityId"]
         and lease in miner["terms"]["leases"],
         "WORKER_SETTINGS_ID_MISMATCH", "miner must retain its exact raw settings ID/lease")
    need(publication_successor["terms"]["base_configuration"] == publication["authorityId"]
         and lease in publication["terms"]["leases"],
         "PUBLICATION_AUTHORITY_MISMATCH", "exact publisher base and initial lease required")
    need(template["genesis"] == meta["genesis"] and template["profile"] == ctx["minimalProfileId"]
         and template["workerPolicy"] == get(1, "fast-cycle-worker-policy-v1.json")["authorityId"]
         and template["initialLease"] == lease and template["initialAuthority"] == role["authority"],
         "JOB_TEMPLATE_SOURCE_MISMATCH", "native signed template differs from bootstrap source")
    for (seat, name), (_, output, _) in inspected.items():
        scope = output.get("terms", {}).get("scope")
        if scope is not None:
            original_cycle = get(seat, "resident-cycle-lease-policy-v1.json")["terms"]
            need(scope["initial_assignment"] == role["assignment"]
                 and scope["initial_authority"] == role["authority"]
                 and scope["maximum_successor_generations"] <= original_cycle["maximum_successor_generations"]
                 and scope["first_sequence"] >= original_cycle["first_sequence"]
                 and scope["end_sequence_exclusive"] <= original_cycle["end_sequence_exclusive"],
                 "SUCCESSOR_SCOPE_EXTENDED", name)


def startup_review(plan_ref):
    plan = read(plan_ref)
    exact(plan, {"schema", "phase", "runtimeContext", "sourceHandoff", "sourceCheckpoint",
                 "sourceState", "leaseSourceState", "nodes", "files", "retainedPublic", "inspections",
                 "keyIdentities", "leasePreviews", "dutyKeyBindings", "controlDeclaration", "publicConflictReview",
                 "canonicalPreparation"} | ({"telemetryConfigs"} if isinstance(plan,dict) and "telemetryConfigs" in plan else set()),
          "worker startup plan")
    need(plan["schema"] == "same-four-minimal-worker-startup-plan-v1"
         and plan["phase"] in ("lease-setup", "resident-install"),
         "UNKNOWN_SETUP_PHASE", "lease-setup or resident-install required")
    point(plan["sourceCheckpoint"])
    ctx = context(plan["runtimeContext"])
    runtime = component("runtime")
    handoff = runtime.validate_handoff(plan["sourceHandoff"])
    need(handoff["checkpoint"] == plan["sourceCheckpoint"] and handoff["topology"] == ctx["topology"]
         and handoff["nodeBinary"] == ctx["nodeBinary"] and handoff["cliBinary"] == ctx["cliBinary"]
         and handoff["metadata"] == ctx["metadataAfter"],
         "STARTUP_HANDOFF_MISMATCH", "actual source handoff belongs to another runtime")
    source_state = query_record(plan["sourceState"], plan["sourceCheckpoint"],
                                ctx["metadataAfter"], "minimal-resident-state-v1")
    native = read(handoff["native"])
    need(len(native["reports"]) == 4
         and all(common_native_view(row["nativeView"]) == common_native_view(source_state["value"]) for row in native["reports"]),
         "SOURCE_STATE_HANDOFF_MISMATCH", "query must equal all four actual source capture views")
    declaration(plan["controlDeclaration"])
    inspected = _records(plan, ctx)
    if plan["phase"] == "lease-setup":
        need(plan["leaseSourceState"] == plan["sourceState"],
             "INITIAL_LEASE_SOURCE_MISMATCH", "bootstrap must use its actual captured source")
    else:
        _, _, _, previous = installed_context(plan["runtimeContext"])
        old_plan = read(previous["plan"])
        need(previous["phase"] == "lease-setup" and plan["leaseSourceState"] == old_plan["leaseSourceState"],
             "INITIAL_LEASE_SOURCE_MISMATCH", "resident install must retain its authenticated bootstrap source")
        old_records = _records(old_plan, ctx)
        need(all(inspected[(seat, name)][2]["sha256"] == old_records[(seat, name)][2]["sha256"]
                 for seat in range(1, 5) for name in CORE),
             "ORIGINAL_AUTHORITY_REPLACED", "resident install cannot reset original budgets or fee authority")
    initial_lease = _bindings(plan, ctx, inspected)
    protected = read(handoff["protectedEvidence"])
    # A new signed ID may not make previously consumed authority look unused.
    # Preserve any existing authority and original common-fee plan byte for byte.
    for (seat, name), (_, _, input_ref) in inspected.items():
        root = FLEET / ("node-" + str(seat)) / "journal"
        old = protected["keysAndJournals"][str(root)].get(name)
        if old is not None and (KINDS[name] not in UNSIGNED or name == "common-fees.json"):
            need(old["sha256"] == input_ref["sha256"], "ORIGINAL_AUTHORITY_REPLACED", name)
    runtime.validate_install_files(plan["files"], protected,
        job_template=runtime.job_template_install_context(plan, ctx, initial_lease))
    files = {(r["node"], Path(r["targetPath"]).name): r for r in plan["files"]}
    need(len(files) == len(plan["files"]), "DUPLICATE_INSTALL_TARGET", "unique files required")
    retained = {}
    for row in plan["retainedPublic"]:
        exact(row, {"node", "name", "reference"}, "retained public configuration")
        key = (row["node"], row["name"])
        need(key in inspected and key not in files and key not in retained,
             "UNREVIEWED_RETAINED_CONFIG", str(key))
        root = FLEET / ("node-" + str(row["node"])) / "journal"
        need(row["reference"]["path"] == str(root / row["name"]),
             "RETAINED_PATH_MISMATCH", str(key))
        checked(row["reference"])
        stored = protected["keysAndJournals"][str(root)].get(row["name"])
        need(stored is not None and stored["sha256"] == row["reference"]["sha256"],
             "MISSING_RETAINED_NATIVE_CONFIG", str(key))
        retained[key] = row["reference"]
    need(set(files) | set(retained) == set(inspected),
         "UNINSPECTED_INSTALL", "every installed/retained config needs its exact native inspection")
    for key, (_, output, original) in inspected.items():
        installed = files[key]["sourceRef"] if key in files else retained[key]
        need(installed["sha256"] == original["sha256"],
             "INSPECTED_BYTES_MISMATCH", str(key))
    prior_nodes = read(handoff["processProof"])["nodes"]
    nodes = plan["nodes"]
    need(isinstance(nodes, list) and [r.get("node") for r in nodes] == [1, 2, 3, 4],
         "MISSING_FOUR_NODE_SETUP", "ordered actual four-node settings required")
    telemetry = None
    need("telemetryConfigs" in plan or not any(runtime.TELEMETRY_ENV in x.get("environment", {}) for x in nodes),
         "UNBOUND_TELEMETRY_CONFIG", "retained telemetry needs its exact public refs")
    if "telemetryConfigs" in plan:
        telemetry = runtime.validate_telemetry_configs(plan["telemetryConfigs"], nodes, read(ctx["candidate"])["head"])
    for row, old in zip(nodes, prior_nodes):
        exact(row, {"node", "argv", "environment", "cwd"}, "startup node")
        need(row["argv"] == old["argv"] and row["cwd"] == old["cwd"],
             "CHANGED_RUNTIME_TOPOLOGY", "setup cannot change node arguments or working directories")
        changes = {k for k in set(row["environment"]) | set(old["environment"])
                   if row["environment"].get(k) != old["environment"].get(k)}
        if telemetry is not None:
            changes.discard(runtime.TELEMETRY_ENV)
        need(not changes or (row["node"] == 1
                             and (plan["phase"] == "resident-install" or plan["canonicalPreparation"] is not None)
                             and changes == {"MISAKA_HEARTBEAT_MAD2_PACKET"}),
             "UNAUTHORIZED_SETUP_ENVIRONMENT", "only the producer publication path may change")
    publication_paths = [r["environment"]["MISAKA_HEARTBEAT_MAD2_PACKET"]
                         for r in nodes if "MISAKA_HEARTBEAT_MAD2_PACKET" in r["environment"]]
    if plan["canonicalPreparation"] is not None:
        need(plan["phase"] == "lease-setup", "UNEXPECTED_SETUP_AUTHORITY", "canonical preparation is setup only")
        canonical_packet(plan["canonicalPreparation"], ctx, plan["sourceCheckpoint"], publication_paths,
                         native_selected_parent(native, plan["sourceCheckpoint"]))
    if plan["phase"] == "resident-install":
        publication = inspected[(1, "resident-mining-publication-v2.json")][1]["terms"]
        wanted = str(FLEET / "node-1/journal" / publication["packetName"])
        need(publication_paths == [wanted] and initial_lease in publication["leases"],
             "PUBLISHER_INSTALL_MISMATCH", "single source packet path or initial lease differs")
    conflict = read(plan["publicConflictReview"])
    exact(conflict, {"schema", "sourceHandoff", "protectedEvidence", "inspectedInputs", "notes"},
          "public configuration review")
    need(conflict["schema"] == "same-four-minimal-public-configuration-review-v1"
         and conflict["sourceHandoff"] == plan["sourceHandoff"]
         and conflict["protectedEvidence"] == handoff["protectedEvidence"]
         and conflict["inspectedInputs"] == [
             {"node": seat, "name": name, "input": inspected[(seat, name)][2]}
             for seat, name in sorted(inspected)]
         and isinstance(conflict["notes"], str) and bool(conflict["notes"].strip()),
         "PUBLIC_REVIEW_INPUT_MISMATCH", "actual unchanged public inventory and review notes required")
    return {"schema": "same-four-minimal-worker-startup-review-v1", "plan": plan_ref,
        "phase": plan["phase"], "runtimeContext": plan["runtimeContext"],
        "topologyBefore": ctx["topology"], "topologyAfter": ctx["topology"],
        "nodeBinary": ctx["nodeBinary"], "sourceCheckpoint": plan["sourceCheckpoint"],
        "sameProtocolIdentity": True, "nodes": nodes, "producerNode": 1,
        "files": plan["files"], "publicConflictReview": plan["publicConflictReview"],
        "initialLease": initial_lease,
        **({"telemetryConfigs":plan["telemetryConfigs"],"telemetryReview":telemetry} if telemetry is not None else {})}


def load_worker_startup_review(item):
    with loading(item):
        value = read(item)
        need(value.get("schema") == "same-four-minimal-worker-startup-review-v1"
             and isinstance(value.get("plan"), dict),
             "MISSING_TYPED_STARTUP_REVIEW", "derived startup review required")
        expected = startup_review(value["plan"])
        need(value == expected, "STARTUP_REVIEW_MISMATCH", "review is not reproducible from native inputs")
        return value


def installed_context(item):
    ctx = context(item)
    current = ctx
    runtime = component("runtime")
    for _ in range(32):
        operation = runtime.validate_operation(current["nativeRuntimeOperation"])
        if operation.get("startupReview") is not None:
            review = load_worker_startup_review(operation["startupReview"])
            plan = read(review["plan"])
            need(review["nodeBinary"] == ctx["nodeBinary"] and review["topologyAfter"] == ctx["topology"],
                 "INSTALLATION_RUNTIME_MISMATCH", "installed setup belongs to another binary/topology")
            for row in plan["files"]:
                checked({"path": row["targetPath"], "sha256": row["newSha256"]})
            for row in plan["retainedPublic"]:
                checked(row["reference"])
            return ctx, current["nativeRuntimeOperation"], operation["startupReview"], review
        previous = current.get("previousContext")
        need(previous is not None, "MISSING_ACTUAL_WORKER_INSTALLATION",
             "adoption-only context cannot authorize setup or resident mining")
        current = context(previous)
    raise SetupBlocked("CYCLIC_RECEIPT_LINEAGE", "installation not found within 32 native contexts")


def native_hex(value, label):
    need(isinstance(value, str) and len(value) % 2 == 0 and 0 < len(value) <= 2 * LIMIT
         and re.fullmatch("[0-9a-f]+", value) is not None,
         "INVALID_NATIVE_PUBLIC_BYTES", label)
    return bytes.fromhex(value)


def _static_job_identity(raw, start, end):
    """Read only stable IDs from a natively inspected Borsh StaticJobV1.

    The full object is still validated by the native inspector/RPC. Its first
    optional economics record is fixed 690 bytes (u16, 8 Hash64, 4 u128,
    3 [u8;32], 2 u64). RegistrationTerms is the final fixed 642 bytes.
    No signatures, domain hashes, consensus decisions or allocations are made.
    """
    need(0 <= start < end <= len(raw) and raw[start] in (0, 1),
         "NATIVE_JOB_FRAMING_MISMATCH", "bounded StaticJobV1 option/header required")
    fields = start + 1 + (690 if raw[start] else 0)
    registration = end - (2 + 10 * 64)
    need(fields + 11 * 64 + 2592 < registration,
         "NATIVE_JOB_FRAMING_MISMATCH", "native Job identity fields truncated")
    return {
        "model": raw[fields + 5 * 64:fields + 6 * 64].hex(),
        "execution": raw[registration + 2 + 3 * 64:registration + 2 + 4 * 64].hex(),
        "ownerKey": raw[fields + 11 * 64:fields + 11 * 64 + 2592],
        "fields": raw[fields:end],
        "economics": raw[start + 1:fields] if raw[start] else None,
    }


def template_identity(inspected):
    _, output, input_ref = inspected
    raw = checked(input_ref).read_bytes()
    need(len(raw) >= 4, "NATIVE_JOB_FRAMING_MISMATCH", "signed template truncated")
    length = int.from_bytes(raw[:4], "little")
    need(length <= 1 << 20 and len(raw) == 4 + length + 3 * (2592 + 4627),
         "NATIVE_JOB_FRAMING_MISMATCH", "exact native signed template framing required")
    body = raw[4:4 + length]
    need(body[:4] == b"\x02\x00\x01\x00",
         "NATIVE_JOB_FRAMING_MISMATCH", "only native JobTemplateV2/baseV1 supported")
    # Tail widths are native OriginalFeeV1=2716 and ReviewJobTermsV1=482.
    tail = (2716 + 4 + 68 * len(output["originalInputs"]) + 64 + 2
            + 482 + 4 + 68 * len(output["reviewInputs"]) + 8)
    job_end = len(body) - tail
    identity = _static_job_identity(body, 332, job_end)
    original_count = len(output["originalInputs"])
    review_count = len(output["reviewInputs"])
    original_vector = job_end + 2716
    review_start = original_vector + 4 + 68 * original_count + 64 + 2
    review_vector = review_start + 482
    need(int.from_bytes(body[original_vector:original_vector + 4], "little") == original_count
         and int.from_bytes(body[review_vector:review_vector + 4], "little") == review_count,
         "NATIVE_JOB_FRAMING_MISMATCH", "inspected input counts differ from signed raw template")
    identity.update(
        notBefore=int.from_bytes(body[284:292], "little"),
        expires=int.from_bytes(body[292:300], "little"),
        firstSequence=int.from_bytes(body[260:268], "little"),
        endSequence=int.from_bytes(body[268:276], "little"),
        jobsPerCycle=int.from_bytes(body[276:284], "little"),
        maximumReward=int.from_bytes(body[300:308], "little"),
        maximumCcu=int.from_bytes(body[316:332], "little"),
        originalFee=body[job_end:original_vector],
        reviewTerms=body[review_start:review_vector],
        originalStock=[body[original_vector + 4 + 68*i:original_vector + 4 + 68*(i+1)]
                       for i in range(original_count)],
        reviewStock=[body[review_vector + 4 + 68*i:review_vector + 4 + 68*(i+1)]
                     for i in range(review_count)])
    return identity


def immutable_trial(offer, template, parent):
    """Bind all signed immutable bytes and finite original stock.

    Native JobTemplateV2.check_trial remains authoritative for nonce, derived
    economics IDs/targets and expiry hashes. Only its explicitly substituted
    spans may differ here. No new terms, funding, signatures or claims are made.
    """
    job_end = len(offer) - 2716 - 482
    actual = _static_job_identity(offer, 266, job_end)
    original_fee = offer[job_end:job_end + 2716]
    review = offer[job_end + 2716:]
    source = original_fee[2592:2660]
    matches = [i for i, authorized in enumerate(template["originalStock"]) if source == authorized]
    need(len(matches) == 1, "NATIVE_TRIAL_INPUT_MISMATCH", "Original fee source is outside exact signed stock")
    ordinal = matches[0]
    jobs = template["jobsPerCycle"]
    sequence = int.from_bytes(offer[258:266], "little")
    need(jobs > 0 and template["firstSequence"] <= sequence < template["endSequence"]
         and sequence == template["firstSequence"] + ordinal // jobs
         and ordinal < len(template["reviewStock"]),
         "NATIVE_TRIAL_SEQUENCE_MISMATCH", "fee stock ordinal is outside signed cycle/slot range")
    expected_original = bytearray(template["originalFee"])
    expected_original[2592:2660] = source
    need(original_fee == expected_original, "NATIVE_TRIAL_FEE_TERMS_MISMATCH",
         "Original fee owner, cap or carrier envelope differs")
    expected_review = bytearray(template["reviewTerms"])
    expected_review[66:130] = review[66:130]  # Native candidate commitment.
    expected_review[130:194] = bytes.fromhex(parent["block"])
    expected_review[310:378] = template["reviewStock"][ordinal]
    need(review == expected_review, "NATIVE_TRIAL_REVIEW_TERMS_MISMATCH",
         "review policy, role prices/liability, deadlines, Bond or original fee stock differs")
    economics = actual["economics"]
    need(economics is not None and len(economics) == 690
         and int.from_bytes(economics[546:562], "little") == template["maximumCcu"]
         and 0 < int.from_bytes(economics[682:690], "little") <= template["maximumReward"],
         "NATIVE_TRIAL_ECONOMICS_BOUND_MISMATCH", "native frozen work/reward exceeds signed template")
    base, trial = bytearray(template["fields"]), bytearray(actual["fields"])
    need(len(base) == len(trial) and len(base) >= 3757 + 642,
         "NATIVE_TRIAL_JOB_MISMATCH", "native static Job framing differs")
    # After optional economics, each field offset follows StaticJobV1. Quote
    # starts at 3409; anchor at +68+3*64; max_reward at +68+4*64+2*8.
    # RegistrationTerms is the last642 bytes and its expiry_policy the last64.
    mutable = [(9*64, 11*64), (11*64+2592, 11*64+2592+32+33),
               (3669, 3733), (3749, 3757), (len(base)-64, len(base))]
    for start, end in mutable:
        base[start:end] = bytes(end-start)
        trial[start:end] = bytes(end-start)
    need(base == trial, "NATIVE_TRIAL_JOB_MISMATCH",
         "beneficiary, model, resources, policies, deadlines or signed Job terms differ")
    need(actual["fields"][3669:3733] == bytes.fromhex(parent["block"])
         and int.from_bytes(actual["fields"][3749:3757], "little")
             == int.from_bytes(economics[682:690], "little"),
         "NATIVE_TRIAL_JOB_MISMATCH", "native source/reward substitutions differ")
    return actual


def native_selected_parent(capture, current):
    need(capture.get("schema") == "same-four-minimal-native-capture-v1"
         and capture.get("checkpoint") == current and capture.get("readOnly") is True
         and [r.get("node") for r in capture.get("reports", [])] == [1, 2, 3, 4],
         "MISSING_CURRENT_PARENT_PROOF", "authenticated four-node current native capture required")
    parents = []
    for row in capture["reports"]:
        block = row["block"]
        need(row["checkpoint"] == current and block["header"]["hash"] == current["block"],
             "MISSING_CURRENT_PARENT_PROOF", "captured block differs from current setup point")
        parents.append(block["verboseData"]["selectedParentHash"])
    need(hash_id(parents[0]) and all(x == parents[0] for x in parents),
         "MISSING_CURRENT_PARENT_PROOF", "four current selected parents disagree")
    return parents[0]


def candidate_boundary(item, declared, ctx, initial_parent, lease, template):
    row = query_record(item, initial_parent, ctx["metadataAfter"], "minimal-review-candidate-snapshot-v1")
    value = row["value"]
    need(value.get("profile") == ctx["minimalProfileId"]
         and type(value.get("candidateCount")) is int
         and value.get("candidateCount") == len(value.get("candidates", []))
         and value.get("admissionProven") is False
         and value.get("fundsReserved") is False and value.get("signed") is False
         and hash_id(value.get("candidateSnapshot")),
         "NATIVE_CANDIDATE_SNAPSHOT_MISMATCH", "native finite candidate snapshot required")
    miner = value["minerOperator"]
    need(miner in declared and declared[miner]["controlGroup"] == value["minerControlGroup"],
         "MINER_CONTROL_MAPPING_MISMATCH", "actual declared miner/native group differs")
    groups = set()
    for candidate in value["candidates"]:
        operator = candidate["operator"]
        need(operator in declared and declared[operator]["controlGroup"] == candidate["controlGroup"],
             "REVIEWER_CONTROL_MAPPING_MISMATCH", "actual declared reviewer/native group differs")
        need(candidate["roleMask"] == 3 and operator != miner
             and candidate["controlGroup"] != value["minerControlGroup"],
             "NATIVE_REVIEW_INDEPENDENCE_MISSING", "both common Panel roles exclude the miner/control group")
        groups.add(candidate["controlGroup"])
    need(len(groups) >= 2, "NATIVE_REVIEW_INDEPENDENCE_MISSING",
         "G14 and Gate C require distinct available control groups")
    need(row["key"].count("/") == 1, "NATIVE_CANDIDATE_QUERY_MISMATCH", "exact native offer required")
    original = native_hex(row["key"].split("/")[1], "native input offer")
    prepared = native_hex(value["canonicalOfferHex"], "native prepared offer")
    snapshot = native_hex(value["canonicalSnapshotHex"], "native snapshot")
    need(len(snapshot) >= 5570 and snapshot[:2] == b"\x02\x00",
         "NATIVE_CANDIDATE_QUERY_MISMATCH", "native snapshot framing differs")
    template_fields = template_identity(template)
    for offer in (original, prepared):
        need(len(offer) > 266 + 2716 + 482 and offer[:2] == b"\x02\x00"
             and offer[66:130].hex() == ctx["minimalProfileId"]
             and offer[130:194].hex() == lease
             and offer[194:258].hex() == initial_parent["block"],
             "NATIVE_CANDIDATE_LEASE_MISMATCH", "offer is not for this source/lease/profile")
        actual = immutable_trial(offer, template_fields, initial_parent)
        need(all(actual[k] == template_fields[k] for k in ("model", "execution", "ownerKey")),
             "NATIVE_CANDIDATE_JOB_MISMATCH", "native candidates differ from installed signed JobTemplate")
    # Native preparation may replace only the candidate-snapshot Hash64.
    position = len(original) - 482 + 66
    need(len(original) == len(prepared)
         and original[:position] == prepared[:position]
         and original[position+64:] == prepared[position+64:]
         and prepared[position:position+64].hex() == value["candidateSnapshot"],
         "NATIVE_CANDIDATE_PREPARATION_MISMATCH", "prepared offer changes more than the native candidate commitment")
    need(snapshot[2:66] == original[2:66]
         and snapshot[66:130].hex() == ctx["minimalProfileId"]
         and snapshot[130:194].hex() == lease
         and snapshot[2850:5442] == template_fields["ownerKey"]
         and snapshot[5442:5506].hex() == template_fields["model"]
         and snapshot[5506:5570].hex() == template_fields["execution"],
         "NATIVE_CANDIDATE_JOB_MISMATCH", "snapshot belongs to another template model/contract/owner")
    need(template_fields["notBefore"] <= initial_parent["daa"] < template_fields["expires"],
         "EXPIRED_OR_EXTENDED_AUTHORITY", "signed JobTemplate is outside its finite DAA interval")
    return row


def canonical_packet(item, ctx, parent, paths, source_parent):
    value = read(item)
    exact(value, {"schema", "binary", "request", "candidate", "packet", "argv", "exit", "stdout", "stderr"},
          "canonical native preparation")
    need(value["schema"] == "same-four-minimal-canonical-preparation-v1"
         and value["binary"] == ctx["cliBinary"] and type(value["exit"]) is int and value["exit"] == 0,
         "MISSING_NATIVE_CANONICAL_PREPARATION", "successful exact qualified CLI preparation required")
    for key in ("binary", "request", "candidate", "packet"):
        checked(value[key])
    argv = [ctx["cliBinary"]["path"], "mining", "prepare-mad2-model-proposal",
            "--pinned-block", parent["block"], "--candidate", value["candidate"]["path"],
            "--request", value["request"]["path"], "--output-packet", value["packet"]["path"]]
    need(value["argv"] == argv and paths == [value["packet"]["path"]],
         "CANONICAL_PREPARATION_COMMAND_MISMATCH", "exact native command/producer path required")
    packet, seen = component("packet").read_public_packet(value["packet"]["path"])
    need(seen is not None and seen["sha256"] == value["packet"]["sha256"],
         "CANONICAL_PACKET_CHANGED", "native prepared packet bytes changed")
    output = decode(value["stdout"])
    need(hash_id(source_parent) and output.get("point") == output.get("selectedParent")
             == packet.get("source_parent") == source_parent
         and output.get("transactions") == packet.get("transactions")
         and output.get("modelAdmission") == packet.get("model_admission")
         and type(output.get("reviewDaa")) is int and output["reviewDaa"] == parent["daa"]
         and output.get("commitment") == packet.get("model_admission", {}).get("commitment")
         and packet.get("model_admission", {}).get("profile") == ctx["minimalProfileId"]
         and hash_id(packet.get("source_parent"))
         and packet.get("pinned_block") == parent["block"]
         and packet.get("genesis") == ctx["metadataAfter"]["genesis"]
         and packet.get("source_parent") != parent["block"]
         and isinstance(packet.get("model_admission"), dict)
         and isinstance(packet.get("transactions"), list) and len(packet["transactions"]) == 3,
         "CANONICAL_PACKET_PARENT_MISMATCH", "native preparation/source/three-carrier group differs")
    return {"packet": value["packet"], "nativeInspection": item, "miningParent": parent["block"]}


def _load_controller(item, mode):
    request = read(item)
    exact(request, {"schema", "mode", "runtimeContext", "initialParent", "nativeState", "bounds",
                    "canonicalPreparation", "candidateSnapshot"}, "controller input")
    need(request["schema"] == "same-four-minimal-setup-input-v1" and request["mode"] == mode,
         "CONTROLLER_PHASE_MISMATCH", "exact requested setup mode required")
    parent = point(request["initialParent"])
    ctx, operation_ref, review_ref, setup = installed_context(request["runtimeContext"])
    need((setup["phase"] == "resident-install") == (mode == "resident"),
         "INSTALLATION_PHASE_MISMATCH", "initial setup cannot impersonate resident installation")
    plan = read(setup["plan"])
    bounds = request["bounds"]
    exact(bounds, {"beforeBlue", "beforeDaa", "allowedChildren", "maxWallSeconds", "evidence"}, "finite controller bounds")
    need(all(uint(bounds[k]) for k in ("beforeBlue", "beforeDaa", "allowedChildren", "maxWallSeconds"))
         and parent["blue"] + bounds["allowedChildren"] < bounds["beforeBlue"]
         and parent["daa"] < bounds["beforeDaa"]
         and 1 <= bounds["allowedChildren"] <= 4096 and 30 <= bounds["maxWallSeconds"] <= 7200,
         "INVALID_FINITE_CONTROLLER_BOUNDS", "strict finite integer limits required")
    need(isinstance(bounds["evidence"], list) and bounds["evidence"],
         "MISSING_FINITE_BOUND_EVIDENCE", "reviewed native finite plan required")
    for ref in bounds["evidence"]:
        checked(ref)
    inspected = _records(plan, ctx)
    for (seat, name), (_, output, _) in inspected.items():
        terms = output.get("terms", {})
        expiry = terms.get("expires_daa", terms.get("expiresExclusiveDaa"))
        if expiry is not None:
            need(uint(expiry) and uint(terms.get("not_before_daa", terms.get("notBeforeDaa")))
                 and terms.get("not_before_daa", terms.get("notBeforeDaa")) <= parent["daa"] < bounds["beforeDaa"] <= expiry,
                 "EXPIRED_OR_EXTENDED_AUTHORITY", "controller exceeds signed finite expiry: " + name)
        if name == "resident-job-template-v2.borsh":
            frame = template_identity(inspected[(seat, name)])
            need(frame["notBefore"] <= parent["daa"] < bounds["beforeDaa"] <= frame["expires"],
                 "EXPIRED_OR_EXTENDED_AUTHORITY", "controller exceeds signed JobTemplate expiry")
    state_row = query_record(request["nativeState"], parent, ctx["metadataAfter"], "minimal-resident-state-v1")
    need(state_row["value"]["nativeMinimalActivation"] == state_row["value"]["configuredMinimalActivation"] == ctx["activationId"],
         "MISSING_NATIVE_ADOPTION", "current setup state must retain exact adopted profile")
    paths = [r["environment"]["MISAKA_HEARTBEAT_MAD2_PACKET"]
             for r in setup["nodes"] if "MISAKA_HEARTBEAT_MAD2_PACKET" in r["environment"]]
    runtime = component("runtime")
    inputs = {"initialParent": parent, "metadataAfter": ctx["metadataAfter"],
        "nodeBinary": ctx["nodeBinary"], "topology": ctx["topology"],
        "clockLineage": {"origin": ctx["clockLineage"]["origin"], "runRoot": ctx["clockLineage"]["runRoot"]},
        "nativeValidationLock": runtime.api().NATIVE_LOCK, "fleetLock": runtime.api().FLEET_LOCK,
        "beforeBlue": bounds["beforeBlue"], "beforeDaa": bounds["beforeDaa"],
        "maxWallSeconds": bounds["maxWallSeconds"], "allowedChildren": bounds["allowedChildren"],
        "allowLocalPaidPacket": mode != "lease-setup", "localPacketPaths": paths,
        "clockAcknowledgements": ctx["clockAcknowledgements"]}
    # Obtain authenticated current H/P only from the existing runtime owner.
    live = runtime.verify_running_context(request["runtimeContext"])
    need(live["currentCheckpoint"] == parent, "STALE_SELECTED_PARENT", "runtime moved from prepared parent")
    need(live["clockAcknowledgements"] == inputs["clockAcknowledgements"],
         "CLOCK_ACK_OWNER_MISMATCH", "current launch/log identities differ")
    query_rows = [state_row]
    if mode == "canonical-setup":
        need(request["canonicalPreparation"] is not None
             and (plan["canonicalPreparation"] is None
                  or request["canonicalPreparation"] == plan["canonicalPreparation"])
             and request["candidateSnapshot"] is None,
             "MISSING_NATIVE_CANONICAL_PREPARATION", "exact canonical preparation only")
        inputs["canonicalPacket"] = canonical_packet(request["canonicalPreparation"], ctx, parent, paths,
                                                       native_selected_parent(live["nativeCapture"], parent))
    elif mode == "resident":
        need(request["canonicalPreparation"] is None and request["candidateSnapshot"] is not None,
             "MISSING_NATIVE_REVIEW_CANDIDATES", "native review snapshot required")
        leases = state_row["value"]["state"]["activeLeases"]
        matches = [x for x in leases if x["id"] == setup["initialLease"]]
        need(len(matches) == 1 and matches[0]["profile"] == ctx["minimalProfileId"] and matches[0]["closed"] is False,
             "MISSING_ACCEPTED_INITIAL_LEASE", "native accepted active lease required")
        declared = declaration(plan["controlDeclaration"])
        query_rows.append(candidate_boundary(request["candidateSnapshot"], declared, ctx, parent,
                                             setup["initialLease"], inspected[(1, "resident-job-template-v2.borsh")]))
        row, output, settings_ref = inspected[(1, "resident-mining-publication-v2.json")]
        journal = str(FLEET / "node-1/journal")
        inputs["publisher"] = {"packetPath": str(Path(journal) / output["terms"]["packetName"]),
            "journalRoot": journal, "configurationId": output["authorityId"], "profile": ctx["minimalProfileId"],
            "settings": settings_ref, "installationReceipt": operation_ref,
            "authorityInspections": [x[0]["receipt"] for x in inspected.values()]}
    else:
        need(request["canonicalPreparation"] is None and request["candidateSnapshot"] is None,
             "UNEXPECTED_SETUP_AUTHORITY", "bootstrap lease setup accepts ordinary edges only")
    component("preparation").validate_inputs(inputs, mode)
    # These are read-only checks against the *actual current* nodes, after all
    # static/authority guards. No boolean in an input can manufacture readiness.
    for query in query_rows:
        replay_query(query)
    ready = mode == "resident"
    value = {"schema": "same-four-minimal-" + mode + "-controller-inputs-v1",
        "setupOnly": not ready, "readyForResidentMining": ready,
        "workerRuntime": operation_ref if ready else None,
        "setupRuntime": operation_ref, "startupReview": review_ref, "controllerInputs": inputs}
    return value, live


def load_lease_setup_controller(item):
    return _load_controller(item, "lease-setup")[0]


def load_canonical_setup_controller(item):
    return _load_controller(item, "canonical-setup")[0]


def load_resident_controller(item):
    return _load_controller(item, "resident")[0]


def verify_controller_runtime(item):
    mode = read(item).get("mode")
    need(mode in ("lease-setup", "canonical-setup", "resident"),
         "CONTROLLER_PHASE_MISMATCH", "unknown controller mode")
    return _load_controller(item, mode)[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("startup-review", "lease-setup", "canonical-setup", "resident"))
    parser.add_argument("--input", required=True)
    parser.add_argument("--sha256", required=True)
    args = parser.parse_args()
    item = {"path": args.input, "sha256": args.sha256}
    try:
        if args.mode == "startup-review":
            result = startup_review(item)
        else:
            result = _load_controller(item, args.mode)[0]
        print(json.dumps(result, sort_keys=True, indent=2))
    except (RuntimeError, KeyError, ValueError, TypeError, IndexError, OSError, subprocess.SubprocessError) as error:
        print(json.dumps({"status": "BLOCKED", "error": str(error),
            "code": error.code if isinstance(error, SetupBlocked) else "MISSING_OR_INVALID_PREREQUISITE",
            "runtimeWrites": 0, "nativeAcceptanceInferred": False}), file=sys.stderr)
        raise SystemExit(2)


if __name__ == "__main__":
    main()
