#!/opt/homebrew/bin/python3
"""Synthetic Python-only predicate tests. Never a native qualification receipt."""
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("prepared_fixed_candidate", HERE / "integrated_fixed_candidate.py")
helper = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helper)
runner = helper.import_pinned("prepared_fixed_parser", helper.RUNNER)

class Boundaries(unittest.TestCase):
    def owners(self):
        names = ["synthetic::" + name for name in helper.OWNER_NAMES]
        values = {("kaspa_consensus_core", name): {"status": "ok", "receipt": {"synthetic": True}}
                  for name in names}
        return names, values

    def test_known_public_failures_remain_failed_and_owner_receipts_remain_actual(self):
        owners, values = self.owners()
        known = {("kaspa_consensus_core", "synthetic::public_failure_" + str(n)) for n in range(5)}
        for key in known:
            values[key] = {"status": "FAILED", "receipt": {"synthetic": True}}
        verdict = helper.classify_statuses(values, known, owners)
        self.assertFalse(verdict["allSelectedNativeTestsPassed"])
        self.assertFalse(verdict["publicReleaseQualified"])
        self.assertEqual(len(verdict["actualFailedTests"]), 5)
        self.assertEqual(len(verdict["owner11"]), 11)

    def test_unknown_failure_is_fatal(self):
        owners, values = self.owners()
        values[("kaspa_consensus_core", "unexpected")] = {"status": "FAILED", "receipt": {}}
        with self.assertRaisesRegex(RuntimeError, "unexpected native failure"):
            helper.classify_statuses(values, set(), owners)

    def test_known_failure_cannot_cover_an_owner_failure(self):
        owners, values = self.owners()
        key = ("kaspa_consensus_core", owners[0])
        values[key]["status"] = "FAILED"
        with self.assertRaisesRegex(RuntimeError, "owner test did not pass"):
            helper.classify_statuses(values, {key}, owners)

    def test_missing_ignored_or_duplicate_owner_cannot_be_credited(self):
        owners, original = self.owners()
        for replacement in ("ignored", "missing"):
            values = {key: dict(value) for key, value in original.items()}
            key = ("kaspa_consensus_core", owners[0])
            if replacement == "missing":
                del values[key]
            else:
                values[key]["status"] = replacement
            with self.assertRaises(RuntimeError):
                helper.classify_statuses(values, set(), owners)
        with self.assertRaisesRegex(RuntimeError, "exact owner11"):
            helper.classify_statuses(original, set(), [owners[0], *owners[:-1]])

    def row_fixture(self, directory, text):
        target, label, names = "kaspa_consensus_core", "synthetic-receipt", ["synthetic::one"]
        binary_hash, head = "a" * 64, "b" * 40
        program = {"executable": "/synthetic-never-executed/native", "binarySha256": binary_hash}
        log, resources = directory / (label + ".log"), directory / (label + ".resources.jsonl")
        log.write_text(text)
        resources.write_text('{"synthetic":true}\n')
        parsed = runner.parse_test_log(text, names, [])
        row = dict(parsed, label=label, argv=[program["executable"], "--exact", "--test-threads=2", *names],
                   source=str(helper.SOURCE), head=head, binarySha256Before=binary_hash,
                   binarySha256After=binary_hash, binaryUnchanged=True, diskGuardStopped=False,
                   minFreeBytes=helper.FLOOR, exit=101 if parsed["failed"] else 0,
                   log=str(log), logSha256=helper.sha(log), resources=str(resources),
                   resourcesSha256=helper.sha(resources), selected=names, selectedCount=1,
                   ok=parsed["namesAndCountsValid"])
        (directory / (label + ".json")).write_text(json.dumps(row))
        return dict(row, target=target), target, label, names, {target: program}, head

    def check_row(self, directory, fixture):
        row, target, label, names, programs, head = fixture
        return helper.verify_row(row, target, label, names, [], 2, programs, directory, head, runner)

    def test_receipt_and_log_are_verified_without_executing_a_binary(self):
        with tempfile.TemporaryDirectory(prefix="synthetic-", dir=HERE) as temp:
            directory = Path(temp)
            fixture = self.row_fixture(directory, "test synthetic::one ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored;\n")
            observed = self.check_row(directory, fixture)
            self.assertEqual(observed[("kaspa_consensus_core", "synthetic::one")]["status"], "ok")

    def test_duplicate_missing_or_new_ignore_in_log_is_rejected(self):
        texts = [
            "test synthetic::one ... ok\ntest synthetic::one ... ok\n\ntest result: ok. 2 passed; 0 failed; 0 ignored;\n",
            "test synthetic::other ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored;\n",
            "test synthetic::one ... ignored\n\ntest result: ok. 0 passed; 0 failed; 1 ignored;\n",
        ]
        for text in texts:
            with self.subTest(text=text), tempfile.TemporaryDirectory(prefix="synthetic-", dir=HERE) as temp:
                directory = Path(temp)
                with self.assertRaises(RuntimeError):
                    self.check_row(directory, self.row_fixture(directory, text))

    def test_substituting_summary_for_raw_receipt_is_rejected(self):
        with tempfile.TemporaryDirectory(prefix="synthetic-", dir=HERE) as temp:
            directory = Path(temp)
            fixture = self.row_fixture(directory, "test synthetic::one ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored;\n")
            fixture[0]["head"] = "c" * 40
            with self.assertRaisesRegex(RuntimeError, "execution receipt"):
                self.check_row(directory, fixture)

    def test_format_only_input_copy_substitution_is_rejected(self):
        with tempfile.TemporaryDirectory(prefix="synthetic-", dir=HERE) as temp:
            directory = Path(temp)
            source = directory / "original-inputs.json"
            copied = directory / "assembly-inputs.json"
            spec = {"fixedDirectory": str(directory), "head": "b" * 40}
            source.write_text(json.dumps(spec, indent=2) + "\n")
            copied.write_bytes(source.read_bytes())
            current = {"metadata": {"synthetic": True}}
            pending = {"inputs": helper.ref(source), "inputCopy": helper.ref(copied),
                       "preflight": current, "artifacts": {"node": {"path": "/synthetic-node"},
                                                          "cli": {"path": "/synthetic-cli"}}}
            destination = directory / "candidate.pending.json"
            destination.write_text(json.dumps(pending))
            with patch.object(helper, "fixed_artifacts", return_value=directory), \
                 patch.object(helper, "metadata", return_value=current["metadata"]):
                helper.validate_pending(helper.ref(destination), helper.ref(source), spec, current)
                copied.write_text(json.dumps(spec, indent=4) + "\n")
                self.assertEqual(helper.load(source), helper.load(copied))
                pending["inputCopy"] = helper.ref(copied)
                destination.write_text(json.dumps(pending))
                with self.assertRaisesRegex(RuntimeError, "binding changed since copy"):
                    helper.validate_pending(helper.ref(destination), helper.ref(source), spec, current)

    def test_mutated_log_and_symlinked_receipt_are_rejected(self):
        with tempfile.TemporaryDirectory(prefix="synthetic-", dir=HERE) as temp:
            directory = Path(temp)
            fixture = self.row_fixture(directory, "test synthetic::one ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored;\n")
            Path(fixture[0]["log"]).write_text("tampered\n")
            with self.assertRaisesRegex(RuntimeError, "reference changed"):
                self.check_row(directory, fixture)
        with tempfile.TemporaryDirectory(prefix="synthetic-", dir=HERE) as temp:
            directory = Path(temp)
            fixture = self.row_fixture(directory, "test synthetic::one ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored;\n")
            receipt = directory / (fixture[2] + ".json")
            stored = directory / "elsewhere.json"
            receipt.rename(stored)
            receipt.symlink_to(stored)
            with self.assertRaisesRegex(RuntimeError, "noncanonical"):
                self.check_row(directory, fixture)

if __name__ == "__main__":
    # The tests exercise only parser/predicate code with explicit synthetic rows.
    # Any accidental subprocess invocation is a test failure.
    with patch.object(helper.subprocess, "Popen", side_effect=AssertionError("native child forbidden")), \
         patch.object(helper.subprocess, "run", side_effect=AssertionError("process forbidden")), \
         patch.object(helper.subprocess, "check_output", side_effect=AssertionError("command forbidden")):
        result = unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(Boundaries))
    report = {"state": "SYNTHETIC_PYTHON_BOUNDARIES_ONLY", "testsRun": result.testsRun,
              "failures": len(result.failures), "errors": len(result.errors), "ok": result.wasSuccessful(),
              "helperSha256": helper.sha(HERE / "integrated_fixed_candidate.py"),
              "cargoNativeCliRpcExecuted": False, "sourceEdited": False, "candidateQualified": False}
    helper.save(HERE / "python-boundary-tests.json", report)
    raise SystemExit(0 if result.wasSuccessful() else 1)
