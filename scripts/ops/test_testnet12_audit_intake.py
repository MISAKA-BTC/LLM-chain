import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import testnet12_audit_intake as intake


class Intake(unittest.TestCase):
    def test_changed_advice_same_id_and_disappearing_id_do_not_close_issues(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            audit = root / "audit.md"
            audit.write_text("| T12-IBD-001 | open |\n")
            files = dict.fromkeys(intake.NAMES, b"T12-IBD-001\n")
            first = intake.record(root, files, audit)
            self.assertEqual(first["untracked"], [])
            self.assertFalse(intake.record(root, files, audit)["changed"])
            files[intake.NAMES[0]] += b"more instructions\n"
            second = intake.record(root, files, audit)
            self.assertEqual(second["added"], [])
            self.assertIn("+more instructions", (root / second["snapshot"] / "changes.diff").read_text())
            self.assertNotEqual(first["snapshot"], second["snapshot"])
            files[intake.NAMES[1]] += b"T12-SDK-024\n"
            self.assertEqual(intake.record(root, files, audit)["untracked"], ["T12-SDK-024"])
            files[intake.NAMES[1]] = b"T12-IBD-001\n"
            self.assertEqual(intake.record(root, files, audit)["disappeared"], ["T12-SDK-024"])

    def test_corrupt_baseline_and_incomplete_snapshot_never_advance_cursor(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            files = dict.fromkeys(intake.NAMES, b"T12-IBD-001\n")
            first = intake.record(root, files)
            old = (root / "latest.json").read_bytes()
            (root / first["snapshot"] / intake.NAMES[1]).write_bytes(b"T12-IBD-001 edited")
            with self.assertRaisesRegex(ValueError, "previous snapshot changed"):
                intake.record(root, files)
            del files[intake.NAMES[2]]
            with self.assertRaisesRegex(ValueError, "incomplete audit"):
                intake.record(root, files)
            self.assertEqual((root / "latest.json").read_bytes(), old)

    def test_changed_remote_restarts_all_reads_and_records_only_the_stable_set(self):
        def transfer(data, after=None):
            sums = "".join(f"{hashlib.sha256(data).hexdigest()}  {name}\n" for name in intake.NAMES).encode()
            return [sums, *([data] * len(intake.NAMES)), after or sums]

        mixed = transfer(b"T12-IBD-001", transfer(b"changed")[0])
        stable = transfer(b"T12-RPC-026")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            with patch.object(intake.subprocess, "check_output", side_effect=mixed + stable) as get:
                result = intake.acquire(root, "audit", None)
            self.assertEqual(get.call_count, 2 * (2 + len(intake.NAMES)))
            self.assertEqual(result["captureAttempts"], 2)
            self.assertEqual(result["added"], ["T12-RPC-026"])
            self.assertEqual(len(result["pendingReview"]), 1)
            prior = (root / "latest.json").read_bytes()
            with patch.object(intake.subprocess, "check_output", side_effect=mixed * 2) as get:
                with self.assertRaises(intake.CaptureChanged):
                    intake.acquire(root, "audit", None)
            self.assertEqual(get.call_count, 2 * (2 + len(intake.NAMES)))
            self.assertEqual((root / "latest.json").read_bytes(), prior)

    def test_other_acquisition_errors_are_not_hidden_by_retry(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(intake, "capture", side_effect=OSError("read")) as get:
            with self.assertRaises(OSError):
                intake.acquire(Path(tmp), "audit", None)
            self.assertEqual(get.call_count, 1)
            self.assertFalse((Path(tmp) / "latest.json").exists())

    def test_inconsistent_remote_digest_fails(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(
            intake.subprocess, "check_output", return_value=b"wrong"
        ) as get:
            with self.assertRaisesRegex(ValueError, "invalid remote"):
                intake.acquire(Path(tmp), "audit", None)
            self.assertEqual(get.call_count, 1)
            self.assertFalse((Path(tmp) / "latest.json").exists())

    def test_busy_store_prevents_both_capture_and_acknowledgement(self):
        with tempfile.TemporaryDirectory() as tmp, (Path(tmp) / "intake.lock").open("a") as lock:
            intake.fcntl.flock(lock, intake.fcntl.LOCK_EX | intake.fcntl.LOCK_NB)
            for mode in (["--host", "audit"], ["--acknowledge", "0" * 64]):
                with patch("sys.argv", ["intake", "--store", tmp, *mode]), patch.object(
                    intake, "acquire"
                ) as get, patch.object(intake, "acknowledge") as ack, patch.object(intake.os, "umask"):
                    with self.assertRaises(BlockingIOError):
                        intake.main()
                    get.assert_not_called()
                    ack.assert_not_called()

    def test_repeated_capture_preserves_unread_revisions_and_missing_ids(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            audit = root / "audit.md"
            audit.write_text("| T12-IBD-001 | open |\n")
            files = dict.fromkeys(intake.NAMES, b"T12-IBD-001\n")
            first = intake.record(root, files, audit)
            files[intake.NAMES[0]] += b"new advice\n"
            second = intake.record(root, files, audit)
            for name in intake.NAMES[:2]:
                files[name] += b"T12-SDK-024\n"
            intake.record(root, files, audit)
            files[intake.NAMES[0]] = b"T12-IBD-001\n"
            partial = intake.record(root, files, audit)
            self.assertEqual(partial["disappeared"], [])
            self.assertEqual(partial["disappearedByFile"], {intake.NAMES[0]: ["T12-SDK-024"]})
            files[intake.NAMES[1]] = b"T12-IBD-001\n"
            last = intake.record(root, files, audit)
            again = intake.record(root, files, audit)
            self.assertEqual(again["changed"], [])
            self.assertEqual(again["untracked"], ["T12-SDK-024"])
            self.assertFalse(again["issuesAssessed"])
            pending = again["pendingReview"]
            self.assertEqual(len(pending), 5)
            self.assertEqual(pending, last["pendingReview"])
            self.assertEqual(pending[:1], first["pendingReview"])
            self.assertEqual(pending[:2], second["pendingReview"])
            with self.assertRaisesRegex(ValueError, "oldest"):
                intake.acknowledge(root, pending[1]["indexSha256"])
            self.assertFalse((root / "reviewed.json").exists())
            before = (root / "latest.json").read_bytes()
            intake.acknowledge(root, pending[0]["indexSha256"])
            self.assertEqual((root / "latest.json").read_bytes(), before)
            self.assertEqual(intake.record(root, files, audit)["pendingReview"], pending[1:])
            with self.assertRaisesRegex(ValueError, "oldest"):
                intake.acknowledge(root, pending[0]["indexSha256"])

    def test_legacy_chain_requires_review_and_preserves_untracked_history(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            audit = root / "audit.md"
            audit.write_text("| T12-IBD-001 | open |\n")
            previous = None
            baseline = {}
            for name, extra in [("audit-first", b"T12-SDK-024\n"), ("audit-second", b"")]:
                files = dict.fromkeys(intake.NAMES, b"T12-IBD-001\n" + extra)
                directory = root / name
                directory.mkdir()
                for filename, data in files.items():
                    (directory / filename).write_bytes(data)
                (directory / "changes.diff").write_bytes(intake.changes(baseline, files))
                raw = json.dumps(dict(snapshot=name, previous=previous, files=intake.inventory(files)))
                (directory / "index.json").write_text(raw)
                previous, baseline = name, files
            with self.assertRaisesRegex(ValueError, "missing acquisition"):
                intake.record(root, files, audit)
            (root / "latest.json").write_text(raw)
            result = intake.record(root, files, audit)
            self.assertEqual(result["untracked"], ["T12-SDK-024"])
            self.assertEqual([r["snapshot"] for r in result["pendingReview"]], ["audit-first", "audit-second"])
            (root / "audit-first" / "changes.diff").write_text("incomplete")
            with self.assertRaisesRegex(ValueError, "previous diff changed"):
                intake.acknowledge(root, result["pendingReview"][0]["indexSha256"])
            self.assertFalse((root / "reviewed.json").exists())

    def test_legacy_snapshots_stay_readable_but_next_is_required_for_new_captures(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            prior = dict.fromkeys(intake.LEGACY_NAMES, b"T12-IBD-001\n")
            with patch.object(intake, "NAMES", intake.LEGACY_NAMES):
                first = intake.record(root, prior)
                intake.acknowledge(root, first["pendingReview"][0]["indexSha256"])
            original = (root / first["snapshot"] / "index.json").read_bytes()
            with self.assertRaisesRegex(ValueError, "incomplete audit"):
                intake.record(root, prior)
            name = "TESTNET12_DEVNET_NEXT.md"
            current = {**prior, name: b"T12-IBD-001 priority 2\n"}
            second = intake.record(root, current)
            self.assertEqual(second["changed"], [name])
            self.assertEqual(second["added"], [])
            self.assertEqual(len(second["pendingReview"]), 1)
            current[name] += b"resume from empty DB\n"
            third = intake.record(root, current)
            self.assertEqual(third["changed"], [name])
            self.assertIn("+resume from empty DB", (root / third["snapshot"] / "changes.diff").read_text())
            self.assertEqual((root / first["snapshot"] / "index.json").read_bytes(), original)
            with self.assertRaisesRegex(ValueError, "incomplete audit"):
                intake.record(root, prior)
            (root / second["snapshot"] / name).write_bytes(b"T12-IBD-001 changed\n")
            with self.assertRaisesRegex(ValueError, "previous snapshot changed"):
                intake.history(root)

    def test_remote_changed_after_last_download(self):
        data = b"T12-IBD-001\n"
        before = "".join(f"{hashlib.sha256(data).hexdigest()}  {name}\n" for name in intake.NAMES)
        with patch.object(intake.subprocess, "check_output", side_effect=[before.encode(), *([data] * len(intake.NAMES)), before.replace(hashlib.sha256(data).hexdigest(), "0" * 64).encode()]):
            with self.assertRaisesRegex(ValueError, "changed during capture"):
                intake.capture("audit", None)
