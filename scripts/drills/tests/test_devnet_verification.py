import hashlib
import json
import re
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

    def test_t13_plan_covers_every_original_case_without_crediting_a_missing_observation(self):
        docs = matrix.SOURCE.parents[1] / "maintenance"
        drill = (docs / "t13-recovery-closure-drill.md").read_text(encoding="utf-8")
        plans = re.findall(r"^\| ([A-D]\d\d) \| ([^|]+) \| ([^|]+) \| `([^|]+)` \| 未実施 \|$", drill, re.M)
        self.assertEqual([p[0] for p in plans], matrix.IDS)
        ledger = (docs / "t13-implementation-finish92.md").read_text(encoding="utf-8")
        impacts = [(line[3:6], line.split("|")[-2]) for line in ledger.splitlines()
                   if re.match(r"^\| \[[SRMC]\d\d\]", line)]
        self.assertEqual(len(impacts), 99)
        self.assertEqual(len({key for key, _ in impacts}), 99)
        self.data["profile"] = "T13 synthetic plan"
        for row, (case, contract, method, path) in zip(self.rows, plans):
            self.assertEqual(path, case + "/")
            affected = [key for key, ids in impacts if case in re.findall(r"\b[A-D]\d\d\b", ids)]
            self.assertTrue(affected, case)
            row.update(plan=f"{contract} {method} {path} {','.join(affected)}",
                       result="no observation", next="resume the same session")
        self.assertEqual(self.audit(ready=True, close=True)["groups"]["NOT_RUN"], matrix.IDS)
        for row in self.rows:
            with self.subTest(case=row["id"]):
                row["status"] = "PASS"
                with self.assertRaisesRegex(ValueError, "evidence required"):
                    self.audit(close=True)
                row["status"] = "NOT_RUN"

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
                      startMs=100, endMs=43200100, cycles=360, continuous=True, unattended=True)
        sample.update(changes)
        path = self.path.with_name(row["id"] + ".json")
        path.write_text(json.dumps(sample))
        row["timing"] = path.name
        row["evidence"] = [dict(path=path.name, sha256=matrix.evidence_digest(path.resolve().parent, path.name))]

    def test_independent_twelve_hour_clocks(self):
        self.data["profile"] = "test"
        for row in self.rows:
            if row["id"] not in ("C05", "D05"):
                continue
            row.update(status="PASS", result="synthetic", plan="boundary")
            for change in [dict(session="prior"), dict(clock="DAA"), dict(endMs=43200099),
                           dict(accelerated=True), dict(startMs=False), dict(profile="other")]:
                self.timing(row, **change)
                with self.assertRaises(ValueError):
                    self.audit()
            invalid = ([dict(continuous=False), dict(unattended=False)] if row["id"] == "C05" else
                       [dict(cycles=n) for n in (None, True, 359, 361, 360.0)])
            for change in invalid:
                self.timing(row, **change)
                with self.assertRaises(ValueError):
                    self.audit()
            if row["id"] == "D05":
                self.timing(row, endMs=43200101, cycles=361)
                with self.assertRaises(ValueError):
                    self.audit()
                self.timing(row, endMs=43320000, cycles=361)
                self.audit()
            self.timing(row)
            self.audit()

    def test_old_plans_are_read_only_and_keep_original_clocks(self):
        self.data.update(profile="test", schema=matrix.LEGACY_SCHEMA)
        for row in self.rows:
            row.update(plan="old")
            if row["id"] in matrix.LEGACY_CRITERIA:
                row.update(criterion=matrix.LEGACY_CRITERIA[row["id"]])
        self.audit()
        with self.assertRaisesRegex(ValueError, "historical"):
            self.audit(ready=True)
        for row in self.rows:
            if row["id"] in matrix.LEGACY_CRITERIA:
                row.update(status="PASS", result="synthetic")
                self.timing(row)
                with self.assertRaisesRegex(ValueError, "604800000"):
                    self.audit()
                if row["id"] == "C05":
                    self.timing(row, endMs=604800100)
                    with self.assertRaisesRegex(ValueError, "24-hour"):
                        self.audit()
                self.timing(row, endMs=604800100, dayOneMs=86400100, cycles=5040)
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
