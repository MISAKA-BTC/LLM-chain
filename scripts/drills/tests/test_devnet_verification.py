import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import devnet_verification as matrix


class Coverage(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name) / "verification.json"
        self.data = matrix.create("test")
        self.rows = self.data["cases"]

    def audit(self, **kwargs):
        self.path.write_text(json.dumps(self.data))
        return matrix.audit(self.path, **kwargs)

    def test_all_unobserved_at_start(self):
        self.assertEqual(len(self.audit()["groups"]["NOT_RUN"]), 46)
        self.assertFalse(self.audit()["allReportedPass"])
        with self.assertRaises(ValueError):
            self.audit(ready=True)

    def test_fixed_ids_and_criteria(self):
        row = self.rows.pop()
        with self.assertRaises(ValueError):
            self.audit()
        self.rows.append(self.rows[0])
        with self.assertRaises(ValueError):
            self.audit()
        self.rows[-1] = dict(row, criterion="shorter")
        with self.assertRaises(ValueError):
            self.audit()

    def test_unobserved_and_missing_evidence(self):
        self.data["profile"] = "test"
        for row in self.rows:
            row.update(plan="fixture")
        self.rows[0].update(status="BLOCKED", result="missing")
        with self.assertRaises(ValueError):
            self.audit()
        self.rows[0]["next"] = "restore"
        self.assertFalse(self.audit(ready=True)["allReportedPass"])
        self.rows[0]["status"] = "PASS"
        with self.assertRaises(ValueError):
            self.audit()

    def test_interrupted_session_must_explain_unrun_work(self):
        self.data["profile"] = "test"
        for row in self.rows:
            row.update(plan="fixture")
        with self.assertRaises(ValueError):
            self.audit(close=True)
        for row in self.rows:
            row.update(result="stopped", next="resume")
        self.assertFalse(self.audit(close=True)["allReportedPass"])

    def test_digest_and_path(self):
        report = self.path.with_name("report")
        report.write_bytes(b"test")
        self.data["profile"] = "test"
        item = dict(path="report", sha256=hashlib.sha256(b"test").hexdigest())
        for row in self.rows:
            row.update(plan="fixture", status="PASS", result="synthetic", evidence=[item])
        self.assertTrue(self.audit()["allReportedPass"])
        report.write_bytes(b"changed")
        with self.assertRaises(ValueError):
            self.audit()
        item["path"] = "../report"
        with self.assertRaises(ValueError):
            self.audit()


if __name__ == "__main__":
    unittest.main()
