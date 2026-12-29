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

    def timing(self, row, **changes):
        sample = dict(session="test", profile="test", case=row["id"], accelerated=False,
                      clock="monotonic" if row["id"] == "C05" else "RateClock",
                      startMs=100, endMs=604800100, dayOneMs=86400100, continuous=True, unattended=True)
        sample.update(changes)
        path = self.path.with_name(row["id"] + ".json")
        path.write_text(json.dumps(sample))
        row["timing"] = path.name
        row["evidence"] = [dict(path=path.name, sha256=matrix.evidence_digest(path.resolve().parent, path.name))]

    def test_independent_seven_day_clocks(self):
        self.data["profile"] = "test"
        for row in self.rows:
            if row["id"] not in ("C05", "D05"):
                continue
            row.update(status="PASS", result="synthetic", plan="boundary")
            for change in [dict(session="prior"), dict(clock="DAA"), dict(endMs=604800099),
                           dict(accelerated=True), dict(startMs=False), dict(profile="other")]:
                self.timing(row, **change)
                with self.assertRaises(ValueError):
                    self.audit()
            if row["id"] == "C05":
                for change in [dict(continuous=False), dict(unattended=False), dict(dayOneMs=86400099),
                               dict(dayOneMs=604800100)]:
                    self.timing(row, **change)
                    with self.assertRaises(ValueError):
                        self.audit()
            self.timing(row)
            self.audit()

    def test_digest_and_path(self):
        report = self.path.with_name("report")
        report.write_bytes(b"test")
        self.data["profile"] = "test"
        item = dict(path="report", sha256=hashlib.sha256(b"test").hexdigest())
        for row in self.rows:
            row.update(plan="fixture", status="PASS", result="synthetic", evidence=[item])
        with self.assertRaises(ValueError):
            self.audit()
        for row in self.rows:
            if row["id"] in ("C05", "D05"):
                self.timing(row)
        self.assertTrue(self.audit()["allReportedPass"])
        report.write_bytes(b"changed")
        with self.assertRaises(ValueError):
            self.audit()
        item["path"] = "../report"
        with self.assertRaises(ValueError):
            self.audit()


if __name__ == "__main__":
    unittest.main()
