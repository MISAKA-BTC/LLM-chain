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

    def test_inconsistent_remote_digest_fails(self):
        with patch.object(intake.subprocess, "check_output", return_value=b"wrong"):
            with self.assertRaisesRegex(ValueError, "changed during capture"):
                intake.capture("audit", None)
