#!/usr/bin/env python3
"""Offline boundary tests. Synthetic bytes are NOT native acceptance evidence.

No subprocess, socket, signature, node, runtime install or fleet mutation is
allowed. Native boundaries are explicit mocks; existing pure packet/parser
components load from their exact repository file paths.
"""
import copy
import importlib.util
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
MODULE_PATH = HERE / "minimal_worker_setup_v1.py"
# Staged runs explicitly supply the existing native source tree; repository runs use their own root.
NATIVE_SOURCE_ROOT = Path(os.environ.get("MINIMAL_SETUP_NATIVE_SOURCE_ROOT", str(HERE.parents[3])))
spec = importlib.util.spec_from_file_location("staged_minimal_setup_tests", MODULE_PATH)
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)


def hid(number, width=128):
    return format(number, "0" + str(width) + "x")


META = {"genesis": hid(1), "params": hid(2, 64), "schedule": hid(3, 64)}
PARENT = {"block": hid(4), "blue": 100, "daa": 100}
PROFILE, LEASE, ACTIVATION = hid(5), hid(6), hid(7)


class OfflineCase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="minimal-setup-boundaries-")
        self.root = Path(self.temp.name).resolve()
        self.addCleanup(self.temp.cleanup)
        self.guard_native = patch.object(m, "native_command",
            side_effect=AssertionError("native command forbidden in offline test"))
        self.guard_subprocess = patch.object(subprocess, "run",
            side_effect=AssertionError("subprocess forbidden in offline test"))
        self.guard_socket = patch.object(socket, "socket",
            side_effect=AssertionError("socket forbidden in offline test"))
        self.guard_native.start()
        self.guard_subprocess.start()
        self.guard_socket.start()
        self.addCleanup(self.guard_native.stop)
        self.addCleanup(self.guard_subprocess.stop)
        self.addCleanup(self.guard_socket.stop)
        m.INSPECTIONS.clear()
        m.LOADING.clear()

    def file(self, name, value):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(value, bytes):
            path.write_bytes(value)
        elif isinstance(value, str):
            path.write_text(value)
        else:
            path.write_text(json.dumps(value, sort_keys=True))
        return m.reference(path)

    def blocked(self, code, function, *args):
        with self.assertRaises(m.SetupBlocked) as error:
            function(*args)
        self.assertEqual(error.exception.code, code)

    def context(self):
        return {"schema": "same-four-minimal-runtime-context-v1",
            "minimalProfileId": PROFILE, "activationId": ACTIVATION,
            "metadataAfter": META, "nodeBinary": self.file("node.bin", b"not-executable"),
            "cliBinary": self.file("cli.bin", b"not-executable"),
            "topology": self.file("topology.json", {}),
            "clockLineage": {"origin": self.file("origin.json", {}), "runRoot": str(m.FLEET / "variable-clock")},
            "clockAcknowledgements": {"synthetic": "offline fixture, never a native proof"}}

    def state(self, leases=None):
        return {"selectedBlock": PARENT["block"], "selectedBlue": str(PARENT["blue"]),
            "selectedDaa": str(PARENT["daa"]), "nativePostStateRoot": hid(8),
            "genesis": META["genesis"], "consensusParamsId": META["params"],
            "consensusScheduleId": META["schedule"], "nativeMinimalActivation": ACTIVATION,
            "configuredMinimalActivation": ACTIVATION, "readOnly": True,
            "state": {"activeLeases": leases or [], "activeLeasesComplete": True}}

    def query(self, name, view, value, key=None):
        return self.file(name, {"schema": "same-four-minimal-readonly-query-v1",
            "view": view, "key": key or PARENT["block"], "point": PARENT,
            "metadata": META, "value": value})

    def static_job(self, economics=False):
        fields = bytearray(4500 + 642)
        fields[5 * 64:6 * 64] = bytes.fromhex(hid(30))
        fields[11 * 64:11 * 64 + 2592] = bytes([13]) * 2592
        registration = len(fields) - 642
        fields[registration:registration + 2] = b"\x03\x00"
        fields[registration + 194:registration + 258] = bytes.fromhex(hid(31))
        if not economics:
            return b"\x00" + bytes(fields)
        fields[3669:3733] = bytes.fromhex(PARENT["block"])
        fields[3749:3757] = (50).to_bytes(8, "little")
        frozen = bytearray(690)
        frozen[:2] = b"\x01\x00"
        frozen[546:562] = (42).to_bytes(16, "little")
        frozen[682:690] = (50).to_bytes(8, "little")
        return b"\x01" + bytes(frozen) + bytes(fields)

    def template(self, economics=False):
        # A framing-only fixture: native inspection is mocked, never claimed.
        header = bytearray(332)
        header[:4] = b"\x02\x00\x01\x00"
        for offset, value in ((260, 2), (268, 3), (276, 1), (284, 1), (292, 200), (300, 100)):
            header[offset:offset+8] = value.to_bytes(8, "little")
        header[316:332] = (42).to_bytes(16, "little")
        original_stock = bytes.fromhex(hid(210)) + bytes(4)
        review_stock = bytes.fromhex(hid(211)) + bytes(4)
        original = bytearray(2716)
        original[2592:2660] = original_stock
        review = bytearray(482)
        review[:2] = b"\x02\x00"
        tail = (bytes(original) + (1).to_bytes(4, "little") + original_stock + bytes(64+2)
                + bytes(review) + (1).to_bytes(4, "little") + review_stock + bytes(8))
        body = bytes(header) + self.static_job(economics=economics) + tail
        raw = len(body).to_bytes(4, "little") + body + bytes(3 * (2592 + 4627))
        ref = self.file("template.borsh", raw)
        return ({"receipt": self.file("template-inspection.json", {"synthetic": True})},
                {"originalInputs": [{}], "reviewInputs": [{}]}, ref)

    def candidate(self):
        job = self.static_job(economics=True)
        head = (b"\x02\x00" + bytes.fromhex(META["genesis"]) + bytes.fromhex(PROFILE)
                + bytes.fromhex(LEASE) + bytes.fromhex(PARENT["block"]) + (2).to_bytes(8, "little"))
        frame = m.template_identity(self.template())
        review = bytearray(frame["reviewTerms"])
        review[130:194] = bytes.fromhex(PARENT["block"])
        review[310:378] = frame["reviewStock"][0]
        offer = head + job + frame["originalFee"] + bytes(review)
        review[66:130] = bytes.fromhex(hid(60))
        prepared = head + job + frame["originalFee"] + bytes(review)
        snapshot = bytearray(5570)
        snapshot[:2] = b"\x02\x00"
        snapshot[2:66] = bytes.fromhex(META["genesis"])
        snapshot[66:130] = bytes.fromhex(PROFILE)
        snapshot[130:194] = bytes.fromhex(LEASE)
        snapshot[2850:5442] = bytes([13]) * 2592
        snapshot[5442:5506] = bytes.fromhex(hid(30))
        snapshot[5506:5570] = bytes.fromhex(hid(31))
        declared = {hid(40 + i): {"operator": hid(40 + i), "controller": "controller-" + str(i),
                                    "controlGroup": hid(50 + i)} for i in range(3)}
        value = {"version": 1, "selectedBlock": PARENT["block"], "profile": PROFILE,
            "candidateCount": 2, "candidateSnapshot": hid(60), "minerOperator": hid(40),
            "minerControlGroup": hid(50), "candidateDaa": 101,
            "candidates": [{"operator": hid(41 + i), "controlGroup": hid(51 + i),
                            "panel": hid(70 + i), "roleMask": 3} for i in range(2)],
            "canonicalOfferHex": prepared.hex(), "canonicalSnapshotHex": snapshot.hex(),
            "admissionProven": False, "fundsReserved": False, "signed": False}
        ref = self.query("candidate-query.json", "minimal-review-candidate-snapshot-v1",
                         value, PARENT["block"] + "/" + offer.hex())
        return ref, value, declared

    def canonical(self, ctx):
        packet = {"genesis": META["genesis"], "pinned_block": PARENT["block"],
            "source_parent": hid(90), "model_admission": {"version": 1, "profile": PROFILE, "commitment": hid(91)},
            "transactions": [{"public_synthetic": i} for i in range(3)]}
        packet_ref = self.file("canonical-packet.json", packet)
        request = self.file("canonical-request.json", {})
        candidate = self.file("canonical-model.json", {})
        report = {"point": hid(90), "selectedParent": hid(90), "reviewDaa": PARENT["daa"],
            "modelAdmission": packet["model_admission"], "transactions": packet["transactions"], "commitment": hid(91)}
        row = {"schema": "same-four-minimal-canonical-preparation-v1", "binary": ctx["cliBinary"],
            "request": request, "candidate": candidate, "packet": packet_ref,
            "argv": [ctx["cliBinary"]["path"], "mining", "prepare-mad2-model-proposal",
                "--pinned-block", PARENT["block"], "--candidate", candidate["path"],
                "--request", request["path"], "--output-packet", packet_ref["path"]],
            "exit": 0, "stdout": json.dumps(report), "stderr": ""}
        return self.file("canonical-preparation.json", row), row, packet


class PublicReferenceTests(OfflineCase):
    def test_exact_raw_bytes_round_trip_and_whitespace_change(self):
        ref = self.file("raw.json", b'{"x":1}')
        self.assertEqual(m.read(ref), {"x": 1})
        Path(ref["path"]).write_text('{ "x": 1 }')
        self.blocked("CHANGED_PUBLIC_REFERENCE", m.read, ref)

    def test_missing_reference(self):
        self.blocked("MISSING_PUBLIC_REFERENCE", m.checked,
                     {"path": str(self.root / "missing.json"), "sha256": "0" * 64})

    def test_symlink_reference(self):
        original = self.file("original.json", {})
        link = self.root / "alias.json"
        link.symlink_to(original["path"])
        self.blocked("MISSING_PUBLIC_REFERENCE", m.checked, {"path": str(link), "sha256": original["sha256"]})

    def test_private_seed_is_never_read(self):
        ref = self.file("private.seed", b"synthetic")
        self.blocked("PRIVATE_INPUT_FORBIDDEN", m.read, ref)

    def test_boolean_reference_is_not_path(self):
        self.blocked("INVALID_PUBLIC_PATH", m.checked, {"path": True, "sha256": "1" * 64})

    def test_duplicate_fields_rejected(self):
        self.blocked("DUPLICATE_JSON_FIELD", m.read, self.file("duplicate.json", '{"a":1,"a":2}'))

    def test_no_boolean_or_unbounded_uint(self):
        for value in (False, True, -1, 1.0, m.U64_MAX):
            self.assertFalse(m.uint(value))
        for value in (True, "-1", "00", str(m.U64_MAX)):
            self.blocked("INVALID_NATIVE_INTEGER", m.native_uint, value)

    def test_recursive_lineage_refused(self):
        ref = self.file("recursive.json", {})
        with m.loading(ref):
            with self.assertRaises(m.SetupBlocked):
                with m.loading(ref):
                    pass
        self.assertFalse(m.LOADING)


class NativeInspectionTests(OfflineCase):
    def fixture(self):
        ctx = self.context()
        ref = self.file("signed-authority.json", {"synthetic": "not native signed"})
        output = {"kind": "cycle-worker", "authorityId": hid(11), "terms": {},
            "path": ref["path"], "signaturesVerified": True, "nativeAdmissionConfirmed": False,
            "runtimeConfigurationInstalled": False}
        row = {"schema": "same-four-native-resident-inspection-v1", "kind": "cycle-worker",
            "binary": ctx["cliBinary"], "input": ref, "publicKeys": [],
            "argv": [ctx["cliBinary"]["path"], "palw", "resident-authority", "inspect",
                     "--kind", "cycle-worker", "--input", ref["path"], "--json"],
            "exit": 0, "stdout": json.dumps(output), "stderr": ""}
        return ctx, row, output

    def test_exact_read_only_replay_and_cache_rechecks_files(self):
        ctx, row, output = self.fixture()
        ref = self.file("inspection.json", row)
        with patch.object(m, "native_command", return_value=SimpleNamespace(stdout=row["stdout"], stderr="")) as native:
            self.assertEqual(m.inspection(ref, ctx["cliBinary"], META, "cycle-worker"), output)
            self.assertEqual(m.inspection(ref, ctx["cliBinary"], META, "cycle-worker"), output)
            self.assertEqual(native.call_count, 1)
            Path(row["input"]["path"]).write_text("{}")
            self.blocked("CHANGED_PUBLIC_REFERENCE", m.inspection, ref, ctx["cliBinary"], META, "cycle-worker")

    def test_saved_signature_boolean_cannot_override_native_inspector(self):
        ctx, row, output = self.fixture()
        actual = dict(output, signaturesVerified=False)
        with patch.object(m, "native_command", return_value=SimpleNamespace(stdout=json.dumps(actual), stderr="")):
            self.blocked("NATIVE_INSPECTION_RESULT_MISMATCH", m.inspection,
                         self.file("inspection.json", row), ctx["cliBinary"], META, "cycle-worker")

    def test_sign_command_refused_before_execution(self):
        ctx, row, _ = self.fixture()
        row["argv"][3] = "sign"
        self.blocked("UNSAFE_OR_CHANGED_NATIVE_COMMAND", m.inspection,
                     self.file("inspection.json", row), ctx["cliBinary"], META, "cycle-worker")

    def test_unknown_kind_refused(self):
        ctx, row, _ = self.fixture()
        row["kind"] = "made-up-authority"
        self.blocked("UNKNOWN_AUTHORITY_KIND", m.inspection,
                     self.file("inspection.json", row), ctx["cliBinary"], META, row["kind"])

    def test_key_identity_uses_native_address_and_legacy_and_commitment_separately(self):
        ctx = self.context()
        key = self.file("public.hex", "ab" * 2592)
        output = {"publicKeyHex": "ab" * 2592, "addressPayload": hid(10),
            "mldsa87KeyId": hid(11), "operationalKeyCommitment": hid(12)}
        row = {"schema": "same-four-native-resident-inspection-v1", "kind": "key-identity",
            "binary": ctx["cliBinary"], "input": key, "publicKeys": [],
            "argv": [ctx["cliBinary"]["path"], "palw", "resident-authority", "key-identity",
                     "--public-key-file", key["path"], "--json"],
            "exit": 0, "stdout": json.dumps(output), "stderr": ""}
        with patch.object(m, "native_command", return_value=SimpleNamespace(stdout=row["stdout"], stderr="")):
            self.assertEqual(m.inspection(self.file("identity.json", row), ctx["cliBinary"], META, "key-identity"), output)


class ControlAndSnapshotTests(OfflineCase):
    def test_three_declared_controllers_need_real_mapping_rows(self):
        source = self.file("user-declaration.txt", "Offline fixture, no actual independence claim")
        rows = [{"operator": hid(i), "controller": "person-" + str(i), "controlGroup": hid(100 + i)}
                for i in (1, 2, 3)]
        ref = self.file("control.json", {"schema": "same-four-user-control-declaration-v1",
            "source": source, "operators": rows})
        self.assertEqual(len(m.declaration(ref)), 3)
        rows[1]["controller"] = rows[0]["controller"]
        changed = self.file("split-control.json", {"schema": "same-four-user-control-declaration-v1",
            "source": source, "operators": rows})
        self.blocked("SPLIT_DECLARED_CONTROLLER", m.declaration, changed)

    def test_native_state_metadata_and_parent_are_bound(self):
        ref = self.query("state.json", "minimal-resident-state-v1", self.state())
        self.assertEqual(m.query_record(ref, PARENT, META, "minimal-resident-state-v1")["point"], PARENT)
        value = self.state()
        value["consensusScheduleId"] = hid(98, 64)
        self.blocked("NATIVE_QUERY_STATE_MISMATCH", m.query_record,
                     self.query("wrong.json", "minimal-resident-state-v1", value), PARENT, META, "minimal-resident-state-v1")

    def test_valid_native_boundary_projection_is_only_synthetic(self):
        ref, _, declared = self.candidate()
        result = m.candidate_boundary(ref, declared, self.context(), PARENT, LEASE, self.template())
        self.assertEqual(result["point"], PARENT)

    def test_other_lease_is_not_a_candidate_for_installed_template(self):
        ref, value, declared = self.candidate()
        row = m.read(ref)
        changed = bytearray.fromhex(value["canonicalOfferHex"])
        changed[130:194] = bytes.fromhex(hid(99))
        row["value"]["canonicalOfferHex"] = changed.hex()
        self.blocked("NATIVE_CANDIDATE_LEASE_MISMATCH", m.candidate_boundary,
            self.file("wrong-lease.json", row), declared, self.context(), PARENT, LEASE, self.template())

    def test_snapshot_model_must_match_signed_template(self):
        ref, value, declared = self.candidate()
        row = m.read(ref)
        changed = bytearray.fromhex(value["canonicalSnapshotHex"])
        changed[5442:5506] = bytes.fromhex(hid(99))
        row["value"]["canonicalSnapshotHex"] = changed.hex()
        self.blocked("NATIVE_CANDIDATE_JOB_MISMATCH", m.candidate_boundary,
            self.file("wrong-model.json", row), declared, self.context(), PARENT, LEASE, self.template())

    def test_reviewer_cannot_share_miner_control_group(self):
        ref, _, declared = self.candidate()
        row = m.read(ref)
        row["value"]["candidates"][0]["controlGroup"] = hid(50)
        declared[hid(41)]["controlGroup"] = hid(50)
        self.blocked("NATIVE_REVIEW_INDEPENDENCE_MISSING", m.candidate_boundary,
            self.file("aliased.json", row), declared, self.context(), PARENT, LEASE, self.template())

    def test_two_reviewers_require_two_available_control_groups(self):
        ref, _, declared = self.candidate()
        row = m.read(ref)
        row["value"]["candidates"][1]["controlGroup"] = hid(51)
        declared[hid(42)]["controlGroup"] = hid(51)
        self.blocked("NATIVE_REVIEW_INDEPENDENCE_MISSING", m.candidate_boundary,
            self.file("one-group.json", row), declared, self.context(), PARENT, LEASE, self.template())


class CanonicalPacketTests(OfflineCase):
    def test_exact_ordinary_cli_packet_without_json_flag(self):
        ctx = self.context()
        ref, row, _ = self.canonical(ctx)
        result = m.canonical_packet(ref, ctx, PARENT, [row["packet"]["path"]], hid(90))
        self.assertEqual(result["nativeInspection"], ref)
        self.assertNotIn("--json", row["argv"])

    def test_valid_report_cannot_authorize_another_packet(self):
        ctx = self.context()
        ref, row, packet = self.canonical(ctx)
        report = json.loads(row["stdout"])
        report["transactions"][0]["public_synthetic"] = 88
        row["stdout"] = json.dumps(report)
        self.blocked("CANONICAL_PACKET_PARENT_MISMATCH", m.canonical_packet,
                     self.file("changed-report.json", row), ctx, PARENT, [row["packet"]["path"]], hid(90))

    def test_wrong_native_review_clock_rejected(self):
        ctx = self.context()
        ref, row, _ = self.canonical(ctx)
        report = json.loads(row["stdout"])
        report["reviewDaa"] = True
        row["stdout"] = json.dumps(report)
        self.blocked("CANONICAL_PACKET_PARENT_MISMATCH", m.canonical_packet,
                     self.file("boolean-clock.json", row), ctx, PARENT, [row["packet"]["path"]], hid(90))

    def test_unbound_producer_path_rejected(self):
        ctx = self.context()
        ref, _, _ = self.canonical(ctx)
        self.blocked("CANONICAL_PREPARATION_COMMAND_MISMATCH", m.canonical_packet,
                     ref, ctx, PARENT, [str(self.root / "other.packet")], hid(90))


class FiveApiTests(OfflineCase):
    def fixture(self, mode):
        ctx = self.context()
        native_context = self.file("runtime-context.json", {"synthetic": True})
        operation = self.file("native-operation.json", {"synthetic": True})
        review = self.file("startup-review.json", {"synthetic": True})
        phase = "resident-install" if mode == "resident" else "lease-setup"
        plan = self.file("startup-plan.json", {"canonicalPreparation": None,
            "controlDeclaration": self.file("control-declaration.json", {"synthetic": True})})
        setup = {"phase": phase, "plan": plan, "initialLease": LEASE,
                 "nodes": [{"node": i, "environment": {}} for i in range(1, 5)]}
        rows = {}
        for seat in range(1, 5):
            for name in ("fast-cycle-worker-policy-v1.json", "resident-cycle-lease-policy-v1.json"):
                rows[(seat, name)] = ({"receipt": self.file("inspection-" + str(seat) + "-" + name, {})}, {"terms": {"not_before_daa": 1, "expires_daa": 200}}, {})
        req = {"schema": "same-four-minimal-setup-input-v1", "mode": mode,
            "runtimeContext": native_context, "initialParent": PARENT,
            "nativeState": self.query("state.json", "minimal-resident-state-v1", self.state()),
            "bounds": {"beforeBlue": 110, "beforeDaa": 150, "allowedChildren": 2,
                       "maxWallSeconds": 60, "evidence": [self.file("finite-bound-review.json", {})]},
            "canonicalPreparation": None, "candidateSnapshot": None}
        live = {"schema": "same-four-minimal-running-runtime-verification-v1",
            "currentCheckpoint": PARENT, "clockAcknowledgements": ctx["clockAcknowledgements"],
            "nativeCapture": {"schema": "same-four-minimal-native-capture-v1", "checkpoint": PARENT,
                "readOnly": True, "reports": [
                    {"node": i, "checkpoint": PARENT, "block": {"header": {"hash": PARENT["block"]},
                        "verboseData": {"selectedParentHash": hid(90)}}} for i in range(1, 5)]}}
        runtime = SimpleNamespace(api=lambda: SimpleNamespace(NATIVE_LOCK="/readonly/native.lock",
            FLEET_LOCK="/readonly/fleet.lock"), verify_running_context=lambda ref: live)
        preparation = SimpleNamespace(validate_inputs=lambda inputs, mode: inputs)
        original_component = m.component
        def comp(name):
            if name == "runtime": return runtime
            if name == "preparation": return preparation
            return original_component(name)
        for name, value in (
            ("installed_context", lambda ref: (ctx, operation, review, setup)),
            ("_records", lambda plan, context: rows),
            ("component", comp),
            ("replay_query", lambda row: row["value"]),
        ):
            guard = patch.object(m, name, value)
            guard.start()
            self.addCleanup(guard.stop)
        return req, setup, rows, ctx, live

    def test_startup_review_api_recomputes_exact_result(self):
        plan = self.file("plan.json", {})
        expected = {"schema": "same-four-minimal-worker-startup-review-v1", "plan": plan,
                    "phase": "lease-setup", "readyForResidentMining": False}
        with patch.object(m, "startup_review", return_value=expected):
            self.assertEqual(m.load_worker_startup_review(self.file("review.json", expected)), expected)
            changed = dict(expected, readyForResidentMining=True)
            self.blocked("STARTUP_REVIEW_MISMATCH", m.load_worker_startup_review,
                         self.file("forged-review.json", changed))

    def test_startup_schema_cannot_be_replaced_by_pass_boolean(self):
        self.blocked("MISSING_TYPED_STARTUP_REVIEW", m.load_worker_startup_review,
                     self.file("pass-only.json", {"status": "PASS", "readyForResidentMining": True}))

    def test_lease_api_and_verifier_return_only_native_runtime_projection(self):
        req, _, _, _, live = self.fixture("lease-setup")
        ref = self.file("input.json", req)
        result = m.load_lease_setup_controller(ref)
        self.assertFalse(result["readyForResidentMining"])
        self.assertTrue(result["setupOnly"])
        self.assertIsNone(result["workerRuntime"])
        self.assertEqual(m.verify_controller_runtime(ref), live)

    def test_canonical_api_accepts_new_receipt_for_existing_bound_packet_path(self):
        req, setup, _, ctx, _ = self.fixture("canonical-setup")
        canonical, row, _ = self.canonical(ctx)
        setup["nodes"][0]["environment"]["MISAKA_HEARTBEAT_MAD2_PACKET"] = row["packet"]["path"]
        req["canonicalPreparation"] = canonical
        result = m.load_canonical_setup_controller(self.file("input.json", req))
        self.assertFalse(result["readyForResidentMining"])
        self.assertEqual(result["controllerInputs"]["canonicalPacket"]["packet"], row["packet"])

    def test_resident_api_requires_accepted_lease_even_with_installed_phase(self):
        req, _, _, _, _ = self.fixture("resident")
        req["candidateSnapshot"] = self.file("candidate.json", {})
        self.blocked("MISSING_ACCEPTED_INITIAL_LEASE", m.load_resident_controller,
                     self.file("input.json", req))

    def test_resident_api_valid_projection_does_not_run_a_node(self):
        req, setup, rows, ctx, _ = self.fixture("resident")
        req["nativeState"] = self.query("accepted-state.json", "minimal-resident-state-v1",
            self.state([{"id": LEASE, "profile": PROFILE, "closed": False}]))
        candidate, _, declared = self.candidate()
        req["candidateSnapshot"] = candidate
        rows[(1, "resident-job-template-v2.borsh")] = self.template()
        pubref = self.file("resident-mining-publication-v2.json", {})
        rows[(1, "resident-mining-publication-v2.json")] = (
            {"receipt": self.file("publication-inspection.json", {})},
            {"authorityId": hid(88), "terms": {"packetName": "resident-mining-group-v2.json"}}, pubref)
        setup["nodes"][0]["environment"]["MISAKA_HEARTBEAT_MAD2_PACKET"] = str(m.FLEET / "node-1/journal/resident-mining-group-v2.json")
        with patch.object(m, "declaration", return_value=declared):
            result = m.load_resident_controller(self.file("input.json", req))
        self.assertTrue(result["readyForResidentMining"])
        self.assertFalse(result["setupOnly"])
        self.assertEqual(result["workerRuntime"], result["controllerInputs"]["publisher"]["installationReceipt"])

    def test_lease_install_cannot_be_promoted_by_request_mode(self):
        req, setup, _, _, _ = self.fixture("resident")
        setup["phase"] = "lease-setup"
        self.blocked("INSTALLATION_PHASE_MISMATCH", m.load_resident_controller, self.file("input.json", req))

    def test_controller_mode_is_exact(self):
        req, _, _, _, _ = self.fixture("lease-setup")
        self.blocked("CONTROLLER_PHASE_MISMATCH", m.load_resident_controller, self.file("input.json", req))

    def test_expired_finite_authority_blocks_before_runtime_read(self):
        req, _, rows, _, _ = self.fixture("lease-setup")
        rows[(1, "fast-cycle-worker-policy-v1.json")][1]["terms"]["expires_daa"] = 99
        self.blocked("EXPIRED_OR_EXTENDED_AUTHORITY", m.load_lease_setup_controller, self.file("input.json", req))

    def test_boolean_bounds_are_not_finite_authority(self):
        req, _, _, _, _ = self.fixture("lease-setup")
        req["bounds"]["allowedChildren"] = True
        self.blocked("INVALID_FINITE_CONTROLLER_BOUNDS", m.load_lease_setup_controller, self.file("input.json", req))

    def test_stale_parent_rejected_by_actual_runtime_boundary(self):
        req, _, _, _, live = self.fixture("lease-setup")
        live["currentCheckpoint"] = dict(PARENT, block=hid(99))
        self.blocked("STALE_SELECTED_PARENT", m.load_lease_setup_controller, self.file("input.json", req))

    def test_changed_clock_ack_owner_rejected(self):
        req, _, _, _, live = self.fixture("lease-setup")
        live["clockAcknowledgements"] = {"different": "native owner"}
        self.blocked("CLOCK_ACK_OWNER_MISMATCH", m.load_lease_setup_controller, self.file("input.json", req))

    def test_unknown_verifier_mode_rejected(self):
        self.blocked("CONTROLLER_PHASE_MISMATCH", m.verify_controller_runtime, self.file("unknown.json", {"mode": True}))

    def test_adoption_only_context_is_not_an_installation(self):
        ctx = {"nativeRuntimeOperation": self.file("adoption.json", {})}
        runtime = SimpleNamespace(validate_operation=lambda item: {"startupReview": None})
        with patch.object(m, "context", return_value=ctx), patch.object(m, "component", return_value=runtime):
            self.blocked("MISSING_ACTUAL_WORKER_INSTALLATION", m.installed_context, self.file("context.json", ctx))



class ImmutableTrialTests(OfflineCase):
    def check_mutation(self, offset, code):
        ref, _, declared = self.candidate()
        row = m.read(ref)
        source = bytearray.fromhex(row["key"].split("/")[1])
        prepared = bytearray.fromhex(row["value"]["canonicalOfferHex"])
        source[offset] ^= 1
        prepared[offset] ^= 1
        row["key"] = PARENT["block"] + "/" + source.hex()
        row["value"]["canonicalOfferHex"] = prepared.hex()
        self.blocked(code, m.candidate_boundary, self.file("mutated-trial.json", row),
                     declared, self.context(), PARENT, LEASE, self.template())

    def test_unsigned_other_beneficiary_cannot_borrow_valid_model_candidates(self):
        self.check_mutation(266 + 691 + 3*64, "NATIVE_TRIAL_JOB_MISMATCH")

    def test_resource_limits_must_remain_in_exact_signed_job(self):
        self.check_mutation(266 + 691 + 3361, "NATIVE_TRIAL_JOB_MISMATCH")

    def test_job_policy_must_remain_in_exact_signed_job(self):
        self.check_mutation(266 + 691 + 8*64, "NATIVE_TRIAL_JOB_MISMATCH")

    def test_signed_deadline_cannot_be_extended(self):
        self.check_mutation(266 + 691 + 3401, "NATIVE_TRIAL_JOB_MISMATCH")

    def test_review_role_prices_cannot_be_replaced(self):
        ref, _, _ = self.candidate()
        size = len(bytes.fromhex(m.read(ref)["value"]["canonicalOfferHex"]))
        self.check_mutation(size - 482 + 442, "NATIVE_TRIAL_REVIEW_TERMS_MISMATCH")

    def test_original_fee_stock_is_exact(self):
        ref, _, _ = self.candidate()
        size = len(bytes.fromhex(m.read(ref)["value"]["canonicalOfferHex"]))
        self.check_mutation(size - 482 - 2716 + 2592, "NATIVE_TRIAL_INPUT_MISMATCH")

    def test_review_fee_stock_matches_same_original_ordinal(self):
        ref, _, _ = self.candidate()
        size = len(bytes.fromhex(m.read(ref)["value"]["canonicalOfferHex"]))
        self.check_mutation(size - 482 + 310, "NATIVE_TRIAL_REVIEW_TERMS_MISMATCH")

    def test_cycle_sequence_matches_original_fee_ordinal(self):
        self.check_mutation(258, "NATIVE_TRIAL_SEQUENCE_MISMATCH")

    def test_native_economics_cannot_increase_signed_ccu_bound(self):
        self.check_mutation(266 + 1 + 546, "NATIVE_TRIAL_ECONOMICS_BOUND_MISMATCH")

    def test_template_may_already_contain_native_economics(self):
        ref, _, declared = self.candidate()
        result = m.candidate_boundary(ref, declared, self.context(), PARENT, LEASE, self.template(economics=True))
        self.assertEqual(result["point"], PARENT)

    def test_prepared_offer_may_change_only_candidate_commitment(self):
        ref, _, declared = self.candidate()
        row = m.read(ref)
        prepared = bytearray.fromhex(row["value"]["canonicalOfferHex"])
        prepared[266 + 691 + 3296] ^= 1  # nonce is native-only, but cannot change during snapshot prepare.
        row["value"]["canonicalOfferHex"] = prepared.hex()
        self.blocked("NATIVE_CANDIDATE_PREPARATION_MISMATCH", m.candidate_boundary,
            self.file("prepared-mutation.json", row), declared, self.context(), PARENT, LEASE, self.template())

    def test_canonical_source_parent_requires_authentic_current_selected_parent(self):
        ctx = self.context()
        ref, row, _ = self.canonical(ctx)
        self.blocked("CANONICAL_PACKET_PARENT_MISMATCH", m.canonical_packet,
                     ref, ctx, PARENT, [row["packet"]["path"]], hid(92))


class SourceContractTests(OfflineCase):
    def test_staged_native_clock_patch_uses_actual_rpc_fields(self):
        runtime_path = HERE / "minimal_native_runtime_v1.py"
        if not runtime_path.exists():
            runtime_path = m.COMPONENT_ROOT / "activation/minimal_native_runtime_v1.py"
        staged = runtime_path.read_text()
        self.assertNotIn("'nativeMinimalActivation','clock'", staged)
        self.assertIn("'nativeMinimalActivation','rateClockElapsedMs','rateClockAbsoluteMs'", staged)
        actual = (NATIVE_SOURCE_ROOT / "rpc/service/src/resident_observation.rs")
        # COMPONENT_ROOT = repo/scripts/drills/isolated-resident-controller
        text = actual.read_text()
        self.assertIn('"rateClockElapsedMs"', text)
        self.assertIn('"rateClockAbsoluteMs"', text)

    def test_native_borsh_framing_source_contracts_remain_exact(self):
        repo = NATIVE_SOURCE_ROOT
        review = (repo / "consensus/core/src/palw_minimal_review_v1.rs").read_text()
        self.assertIn("pub const VERSION: u16 = 2;", review)
        terms = (repo / "consensus/core/src/palw_minimal_review_v1/job.rs").read_text()
        self.assertIn("wire_struct!(MinimalReviewJobTermsV1;u16,Hash64,Hash64,Hash64,PalwBondKeyV2,u64,u64,[u64;2],[u64;2],crate::tx::TransactionOutpoint,u64,crate::palw_native_carriage_v22::NativeCarrierEnvelopeV22,u64,[u64;2],[u64;2],u64)", terms)
        self.assertEqual(2 + 3*64 + 68 + 2*8 + 2*16 + 68 + 8 + 48 + 8 + 2*16 + 8, 482)
        self.assertEqual(2 + 8*64 + 4*16 + 3*32 + 2*8, 690)



class FourNodeReplayTests(OfflineCase):
    def replay(self, mismatch=False):
        calls = []
        canonical = dict(self.state(), importEpoch="1")
        receipt = m.read(self.query("query.json", "minimal-resident-state-v1", canonical))
        class Peer:
            def __init__(self, port, timeout):
                self.seat = port - 38119
            def call(self, method, params=None):
                calls.append((self.seat, method, params))
                if method == "getBlockDagInfo":
                    return {"sink": PARENT["block"], "stable": "fixture"}
                value = dict(canonical, importEpoch=str(self.seat))
                if mismatch and self.seat == 4:
                    value["nativePostStateRoot"] = hid(199)
                return {"available": True, "found": True, "viewJson": json.dumps(value)}
            def close(self):
                pass
        runtime = SimpleNamespace(module=lambda ref, name: SimpleNamespace(WsRpc=Peer),
                                  api=lambda: SimpleNamespace(RPC_HELPER={}))
        with patch.object(m, "component", return_value=runtime):
            result = m.replay_query(receipt)
        return result, calls

    def test_actual_four_nodes_are_all_compared_ignoring_only_local_import_epoch(self):
        result, calls = self.replay()
        self.assertEqual(result["nativePostStateRoot"], hid(8))
        self.assertEqual([seat for seat, method, params in calls if method == "getPalwFenceSchedule"], [1, 2, 3, 4])
        self.assertEqual(len(calls), 12)

    def test_one_node_different_post_state_is_rejected(self):
        self.blocked("NATIVE_QUERY_RESULT_MISMATCH", self.replay, True)


class CoreBindingTests(OfflineCase):
    def fixture(self):
        ctx = self.context()
        role = {"assignment": hid(100), "authority": hid(101), "epoch": "3",
                "operationalKeyIds": [hid(110 + i) for i in range(4)],
                "operationalKeyCommitments": [hid(120 + i) for i in range(4)]}
        state = self.state()
        state["state"]["currentRole"] = role
        plan = {"phase": "lease-setup",
                "leaseSourceState": self.query("lease-source.json", "minimal-resident-state-v1", state),
                "keyIdentities": [], "leasePreviews": [], "dutyKeyBindings": [],
                "sourceHandoff": self.file("duty-source-handoff.json", {"synthetic": True})}
        inspected, outputs = {}, {}
        common = {"genesis": META["genesis"], "consensus_params": META["params"],
                  "consensus_schedule": META["schedule"], "profile": PROFILE}
        for seat in range(1, 5):
            identity = self.file("worker-" + str(seat) + ".json", {"worker": seat})
            owner = self.file("owner-" + str(seat) + ".json", {"owner": seat})
            worker_identity = {"addressPayload": hid(130 + seat),
                "mldsa87KeyId": role["operationalKeyIds"][seat-1],
                "operationalKeyCommitment": role["operationalKeyCommitments"][seat-1],
                "publicKeyHex": format(seat, "02x") * 2592}
            owner_identity = {"mldsa87KeyId": hid(140 + seat)}
            outputs[identity["sha256"]] = worker_identity
            outputs[owner["sha256"]] = owner_identity
            plan["keyIdentities"].append({"node": seat, "worker": identity, "owner": owner})
            # Newly mandatory native DutyKeys public contract; this is still an
            # offline fixture. Native signatures/custody are not authenticated.
            duty_owner = self.file("duty-owner-" + str(seat) + ".json", {"dutyOwner": seat})
            outputs[duty_owner["sha256"]] = {"mldsa87KeyId": hid(800 + seat)}
            channels = [{"purpose": purpose,
                "publicKeyHex": format(20 + seat * 3 + index, "02x") * 2592,
                "commitment": hid(900 + seat * 3 + index)}
                for index, purpose in enumerate(("EXEC", "PANEL", "ROLE"))]
            public = {"algorithm": "ML-DSA-87", "signingKeyHex": worker_identity["publicKeyHex"],
                "endpointKey": hid(850 + seat), "channels": channels}
            custody = str(m.FLEET / ("node-" + str(seat)) / "journal")
            exported = self.file("duty-public-" + str(seat) + ".json", public)
            export = self.file("duty-export-" + str(seat) + ".json", {
                "schema": "same-four-existing-tb1-public-export-v1", "binary": ctx["cliBinary"],
                "custody": custody, "sourceHandoff": plan["sourceHandoff"], "publicExport": exported,
                "argv": [ctx["cliBinary"]["path"], "mining", "prepare-tb1-keys", "--custody", custody, "--existing-only"],
                "exit": 0, "stdout": json.dumps(public), "stderr": ""})
            plan["dutyKeyBindings"].append({"node": seat, "owner": duty_owner, "keyExport": export})
            duty = {"authorityId": hid(820 + seat), "terms": dict(common,
                owner=hid(800 + seat), worker=worker_identity["mldsa87KeyId"],
                initial_assignment=role["assignment"], initial_authority=role["authority"],
                not_before_daa=1, expires_daa=200,
                channels=[row["commitment"] for row in channels])}
            cycle = {"authorityId": hid(150 + seat),
                     "terms": dict(common, holder=worker_identity["addressPayload"])}
            terms = dict(common, worker=worker_identity["mldsa87KeyId"], owner=owner_identity["mldsa87KeyId"],
                initial_assignment=role["assignment"], initial_authority=role["authority"],
                initial_source_anchor=PARENT["block"])
            lease = {"authorityId": hid(160 + seat), "terms": terms}
            randomness = {"authorityId": hid(170 + seat),
                "terms": dict(common, holder=worker_identity["addressPayload"], base_authority=cycle["authorityId"])}
            source = {"source_anchor": PARENT["block"], "source_daa_score": PARENT["daa"],
                "role_assignment": role["assignment"], "role_epoch": 3,
                "operational_keys": role["operationalKeyCommitments"]}
            preview = self.file("preview-" + str(seat) + ".json", {"preview": seat})
            outputs[preview["sha256"]] = {"authorityId": LEASE,
                "terms": {"policy": terms, "source": source, "derived_lease": {"same_native_body": True}}}
            plan["leasePreviews"].append({"node": seat, "receipt": preview})
            original = {"genesis": META["genesis"], "maximum_fee_sompi": 100,
                "entries": [{"assignment": hid(180 + seat), "packet": "retained.packet", "outpoint": "ordinary-policy"}]}
            rows = [{"assignment": cycle["authorityId"], "packet": packet, "outpoint": "ordinary-policy"}
                for packet in ("fast-cycle-resident.packet", "minimal-randomness-resident-v2.packet", "resident-job-v2.packet")]
            rows.append({"assignment": lease["authorityId"], "packet": "resident-cycle-lease-v1.packet", "outpoint": "ordinary-policy"})
            rows.append({"assignment": duty["authorityId"], "packet": "resident-role-publication-v1.packet", "outpoint": "ordinary-policy"})
            effective = {"authorityId": hid(190 + seat), "terms": dict(original, entries=original["entries"] + rows)}
            operation = {"authorityId": hid(200 + seat), "terms": {"genesis": META["genesis"], "fee_plan": effective["authorityId"]}}
            for name, output in [
                ("fast-cycle-worker-policy-v1.json", cycle), ("resident-cycle-lease-policy-v1.json", lease),
                ("fast-review-randomness-policy-v2.json", randomness), ("common-fees.json", {"terms": original}),
                ("common-fees-next.json", effective), ("autonomous-operation-policy-v1.json", operation),
                ("resident-duty-key-policy-v1.json", duty)]:
                inspected[(seat, name)] = ({}, output, {})
        guard = patch.object(m, "inspection", side_effect=lambda ref, cli, meta, kind: outputs[ref["sha256"]])
        guard.start()
        self.addCleanup(guard.stop)
        return plan, ctx, inspected, outputs

    def test_four_distinct_owner_policies_derive_one_exact_initial_lease(self):
        plan, ctx, records, _ = self.fixture()
        self.assertEqual(m._bindings(plan, ctx, records), LEASE)

    def test_legacy_key_fingerprint_cannot_impersonate_native_address(self):
        plan, ctx, records, _ = self.fixture()
        records[(1, "fast-cycle-worker-policy-v1.json")][1]["terms"]["holder"] = hid(110)
        self.blocked("NATIVE_ROLE_KEY_MISMATCH", m._bindings, plan, ctx, records)

    def test_initial_source_cannot_be_replaced_with_new_parent(self):
        plan, ctx, records, _ = self.fixture()
        records[(1, "resident-cycle-lease-policy-v1.json")][1]["terms"]["initial_source_anchor"] = hid(211)
        self.blocked("INITIAL_LEASE_SOURCE_MISMATCH", m._bindings, plan, ctx, records)

    def test_preview_is_not_accepted_from_disagreeing_seat(self):
        plan, ctx, records, outputs = self.fixture()
        outputs[plan["leasePreviews"][3]["receipt"]["sha256"]]["authorityId"] = hid(212)
        self.blocked("LEASE_PREVIEW_DISAGREEMENT", m._bindings, plan, ctx, records)

    def test_fee_extension_cannot_replace_original_prefix(self):
        plan, ctx, records, _ = self.fixture()
        records[(1, "common-fees-next.json")][1]["terms"]["entries"] = []
        self.blocked("FEE_PREFIX_CHANGED", m._bindings, plan, ctx, records)

    def test_resident_job_fee_uses_cycle_worker_and_not_job_template_id(self):
        plan, ctx, records, _ = self.fixture()
        for row in records[(1, "common-fees-next.json")][1]["terms"]["entries"]:
            if row["packet"] == "resident-job-v2.packet":
                row["assignment"] = hid(213)
        self.blocked("ORDINARY_FEE_ASSIGNMENT_MISMATCH", m._bindings, plan, ctx, records)


class StartupPreservationTests(OfflineCase):
    def test_existing_signed_authority_bytes_cannot_be_replaced(self):
        ctx = self.context()
        source_state = self.query("source-state.json", "minimal-resident-state-v1", self.state())
        source_handoff_ref = self.file("handoff.json", {})
        roots = {str(m.FLEET / ("node-" + str(seat)) / "journal"): {} for seat in range(1, 5)}
        name = "fast-cycle-worker-policy-v1.json"
        roots[str(m.FLEET / "node-1/journal")][name] = {"sha256": "1" * 64}
        protected = self.file("protected.json", {"keysAndJournals": roots})
        handoff = {"checkpoint": PARENT, "topology": ctx["topology"],
            "nodeBinary": ctx["nodeBinary"], "cliBinary": ctx["cliBinary"], "metadata": META,
            "native": self.file("native-capture.json", {"reports": [{"nativeView": self.state()} for _ in range(4)]}),
            "protectedEvidence": protected}
        plan = {"schema": "same-four-minimal-worker-startup-plan-v1", "phase": "lease-setup",
            "runtimeContext": self.file("context.json", {}), "sourceHandoff": source_handoff_ref,
            "sourceCheckpoint": PARENT, "sourceState": source_state, "leaseSourceState": source_state,
            "nodes": [], "files": [], "retainedPublic": [], "inspections": [], "keyIdentities": [], "leasePreviews": [],
            "dutyKeyBindings": [],
            "controlDeclaration": self.file("control.json", {}), "publicConflictReview": self.file("conflicts.json", {}),
            "canonicalPreparation": None}
        records = {(1, name): ({}, {}, {"sha256": "2" * 64})}
        runtime = SimpleNamespace(validate_handoff=lambda ref: handoff)
        with patch.object(m, "context", return_value=ctx), patch.object(m, "component", return_value=runtime), \
             patch.object(m, "declaration", return_value={}), patch.object(m, "_records", return_value=records), \
             patch.object(m, "_bindings", return_value=LEASE):
            self.blocked("ORIGINAL_AUTHORITY_REPLACED", m.startup_review, self.file("plan.json", plan))

class ImportOwnershipTests(OfflineCase):
    """Use the real controller imports and exact pinned public components."""

    def setUp(self):
        super().setUp()
        names = ("resident_permit_v1", "runtime_clock_ack_v1",
                 "controller_preparation_v1", "minimal_setup_pinned_packet",
                 "minimal_setup_pinned_ack", "minimal_setup_pinned_preparation")
        absent = object()
        saved = {name: sys.modules.get(name, absent) for name in names}
        cached = dict(m.MODULES)
        for name in names:
            sys.modules.pop(name, None)
        m.MODULES.clear()

        def restore():
            m.MODULES.clear()
            m.MODULES.update(cached)
            for name, module in saved.items():
                if module is absent:
                    sys.modules.pop(name, None)
                else:
                    sys.modules[name] = module
        self.addCleanup(restore)

        # Staging keeps the complete preparation patch beside this test. After
        # byte-identical integration its ordinary location is the parent dir.
        staged = HERE / "controller_preparation_v1.py"
        self.preparation_path = staged if staged.is_file() else m.COMPONENT_ROOT / "controller_preparation_v1.py"
        self.assertEqual(m.digest(self.preparation_path), m.COMPONENTS["preparation"][1])
        paths = patch.object(sys, "path", [str(self.preparation_path.parent), str(m.COMPONENT_ROOT), *sys.path])
        paths.start()
        self.addCleanup(paths.stop)
        preparation = patch.dict(m.COMPONENTS, {"preparation": (
            str(self.preparation_path), m.COMPONENTS["preparation"][1])})
        preparation.start()
        self.addCleanup(preparation.stop)

    def controller(self):
        module = importlib.import_module("controller_preparation_v1")
        self.assertEqual(module.__file__, str(self.preparation_path))
        return module

    def test_controller_first_reuses_the_actual_public_imports(self):
        controller = self.controller()
        packet, ack = sys.modules["resident_permit_v1"], sys.modules["runtime_clock_ack_v1"]
        self.assertIs(m.component("packet"), packet)
        self.assertIs(m.component("ack"), ack)
        preparation = m.component("preparation")
        self.assertIs(preparation.need, controller.need)
        self.assertIs(preparation.validate_ack_projection, ack.validate_ack_projection)

    def test_reader_first_keeps_public_owners_for_normal_controller(self):
        preparation = m.component("preparation")
        controller = self.controller()
        self.assertIs(controller.need, m.component("packet").need)
        self.assertIs(controller.validate_ack_projection, m.component("ack").validate_ack_projection)
        self.assertIs(preparation.need, controller.need)

    def test_identical_public_source_at_another_path_is_rejected(self):
        original = m.COMPONENT_ROOT / m.COMPONENTS["packet"][0]
        other = self.root / "resident_permit_v1.py"
        other.write_bytes(original.read_bytes())
        spec = importlib.util.spec_from_file_location("resident_permit_v1", other)
        module = importlib.util.module_from_spec(spec)
        sys.modules["resident_permit_v1"] = module
        spec.loader.exec_module(module)
        self.blocked("CHANGED_IMPORT_OWNER", m.component, "packet")

    def test_wrong_public_spec_origin_is_rejected(self):
        self.controller()
        sys.modules["resident_permit_v1"].__spec__.origin = str(self.root / "wrong.py")
        self.blocked("CHANGED_IMPORT_OWNER", m.component, "packet")

    def test_substituted_public_loader_is_rejected(self):
        self.controller()
        sys.modules["runtime_clock_ack_v1"].__loader__ = object()
        self.blocked("CHANGED_IMPORT_OWNER", m.component, "ack")

    def test_cached_public_owner_cannot_be_replaced(self):
        m.component("packet")
        sys.modules["resident_permit_v1"] = object()
        self.blocked("CHANGED_IMPORT_OWNER", m.component, "packet")

    def test_cached_preparation_rechecks_public_owners(self):
        m.component("preparation")
        sys.modules["runtime_clock_ack_v1"] = object()
        self.blocked("CHANGED_IMPORT_OWNER", m.component, "preparation")

    def test_explicitly_blocked_public_import_is_not_overridden(self):
        sys.modules["resident_permit_v1"] = None
        self.blocked("CHANGED_IMPORT_OWNER", m.component, "packet")




class DutyKeyBoundaryTests(OfflineCase):
    """Saved public provenance cannot replace typed native authority or custody."""
    fixture = CoreBindingTests.fixture

    def change_export(self, plan, **changes):
        row = plan["dutyKeyBindings"][0]
        value = m.read(row["keyExport"])
        value.update(changes)
        row["keyExport"] = self.file("mutated-duty-export.json", value)
        return value

    def change_public(self, plan, **changes):
        row = plan["dutyKeyBindings"][0]
        export = m.read(row["keyExport"])
        value = m.read(export["publicExport"])
        value.update(changes)
        export["publicExport"] = self.file("mutated-duty-public.json", value)
        export["stdout"] = json.dumps(value)
        row["keyExport"] = self.file("mutated-duty-export.json", export)

    def test_boolean_node_is_not_seat_one(self):
        plan, ctx, records, _ = self.fixture()
        plan["dutyKeyBindings"][0]["node"] = True
        self.blocked("MISSING_DUTY_PUBLIC_BINDINGS", m._bindings, plan, ctx, records)

    def test_float_node_is_not_seat_one(self):
        plan, ctx, records, _ = self.fixture()
        plan["dutyKeyBindings"][0]["node"] = 1.0
        self.blocked("MISSING_DUTY_PUBLIC_BINDINGS", m._bindings, plan, ctx, records)

    def test_non_mapping_duty_binding_is_a_typed_refusal(self):
        plan, ctx, records, _ = self.fixture()
        plan["dutyKeyBindings"][0] = None
        self.blocked("MISSING_DUTY_PUBLIC_BINDINGS", m._bindings, plan, ctx, records)

    def test_duty_bindings_are_ordered_and_complete(self):
        plan, ctx, records, _ = self.fixture()
        plan["dutyKeyBindings"][1:3] = reversed(plan["dutyKeyBindings"][1:3])
        self.blocked("MISSING_DUTY_PUBLIC_BINDINGS", m._bindings, plan, ctx, records)

    def test_boolean_signing_key_is_a_typed_refusal(self):
        plan, ctx, records, _ = self.fixture()
        self.change_public(plan, signingKeyHex=True)
        self.blocked("DUTY_PUBLIC_CHANNEL_MISMATCH", m._bindings, plan, ctx, records)

    def test_wrong_width_public_signing_key_is_refused(self):
        plan, ctx, records, _ = self.fixture()
        self.change_public(plan, signingKeyHex="01" * 2591)
        self.blocked("DUTY_PUBLIC_CHANNEL_MISMATCH", m._bindings, plan, ctx, records)

    def test_boolean_stdout_is_a_typed_refusal(self):
        plan, ctx, records, _ = self.fixture()
        self.change_export(plan, stdout=True)
        self.blocked("DUTY_PUBLIC_EXPORT_SCOPE_MISMATCH", m._bindings, plan, ctx, records)

    def test_export_exit_boolean_is_not_success(self):
        plan, ctx, records, _ = self.fixture()
        self.change_export(plan, exit=False)
        self.blocked("DUTY_PUBLIC_EXPORT_SCOPE_MISMATCH", m._bindings, plan, ctx, records)

    def test_duty_owner_must_match_separately_inspected_identity(self):
        plan, ctx, records, _ = self.fixture()
        records[(1, "resident-duty-key-policy-v1.json")][1]["terms"]["owner"] = hid(991)
        self.blocked("DUTY_OWNER_WORKER_MISMATCH", m._bindings, plan, ctx, records)

    def test_duty_worker_must_match_native_role_operational_identity(self):
        plan, ctx, records, _ = self.fixture()
        records[(1, "resident-duty-key-policy-v1.json")][1]["terms"]["worker"] = hid(992)
        self.blocked("DUTY_OWNER_WORKER_MISMATCH", m._bindings, plan, ctx, records)

    def test_duty_initial_authority_cannot_be_replaced(self):
        plan, ctx, records, _ = self.fixture()
        records[(1, "resident-duty-key-policy-v1.json")][1]["terms"]["initial_authority"] = hid(993)
        self.blocked("DUTY_INITIAL_LINEAGE_MISMATCH", m._bindings, plan, ctx, records)

    def test_duty_interval_must_cover_exact_source(self):
        plan, ctx, records, _ = self.fixture()
        records[(1, "resident-duty-key-policy-v1.json")][1]["terms"]["expires_daa"] = PARENT["daa"]
        self.blocked("EXPIRED_OR_EXTENDED_AUTHORITY", m._bindings, plan, ctx, records)

    def test_export_must_be_existing_only(self):
        plan, ctx, records, _ = self.fixture()
        export = m.read(plan["dutyKeyBindings"][0]["keyExport"])
        self.change_export(plan, argv=export["argv"][:-1])
        self.blocked("DUTY_PUBLIC_EXPORT_SCOPE_MISMATCH", m._bindings, plan, ctx, records)

    def test_export_cannot_rebind_custody(self):
        plan, ctx, records, _ = self.fixture()
        self.change_export(plan, custody=str(m.FLEET / "node-2/journal"))
        self.blocked("DUTY_PUBLIC_EXPORT_SCOPE_MISMATCH", m._bindings, plan, ctx, records)

    def test_export_cannot_rebind_source_handoff(self):
        plan, ctx, records, _ = self.fixture()
        self.change_export(plan, sourceHandoff=plan["leaseSourceState"])
        self.blocked("DUTY_PUBLIC_EXPORT_SCOPE_MISMATCH", m._bindings, plan, ctx, records)

    def test_export_stdout_must_equal_exact_public_bytes(self):
        plan, ctx, records, _ = self.fixture()
        self.change_export(plan, stdout="{}")
        self.blocked("DUTY_PUBLIC_EXPORT_RESULT_MISMATCH", m._bindings, plan, ctx, records)

    def test_signed_channels_must_equal_public_export(self):
        plan, ctx, records, _ = self.fixture()
        records[(1, "resident-duty-key-policy-v1.json")][1]["terms"]["channels"][0] = hid(994)
        self.blocked("DUTY_PUBLIC_CHANNEL_MISMATCH", m._bindings, plan, ctx, records)

    def test_duplicate_channel_keys_are_refused(self):
        plan, ctx, records, _ = self.fixture()
        export = m.read(plan["dutyKeyBindings"][0]["keyExport"])
        public = m.read(export["publicExport"])
        public["channels"][1]["publicKeyHex"] = public["channels"][0]["publicKeyHex"]
        self.change_public(plan, channels=public["channels"])
        self.blocked("DUTY_PUBLIC_CHANNEL_MISMATCH", m._bindings, plan, ctx, records)

    def test_channel_purpose_order_is_exact(self):
        plan, ctx, records, _ = self.fixture()
        export = m.read(plan["dutyKeyBindings"][0]["keyExport"])
        public = m.read(export["publicExport"])
        self.change_public(plan, channels=list(reversed(public["channels"])))
        self.blocked("DUTY_PUBLIC_CHANNEL_MISMATCH", m._bindings, plan, ctx, records)

    def test_role_publication_fee_uses_exact_duty_authority(self):
        plan, ctx, records, _ = self.fixture()
        for row in records[(1, "common-fees-next.json")][1]["terms"]["entries"]:
            if row["packet"] == "resident-role-publication-v1.packet":
                row["assignment"] = hid(995)
        self.blocked("ORDINARY_FEE_ASSIGNMENT_MISMATCH", m._bindings, plan, ctx, records)


if __name__ == "__main__":
    unittest.main(verbosity=2)
