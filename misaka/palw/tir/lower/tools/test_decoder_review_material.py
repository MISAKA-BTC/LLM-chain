import copy
import hashlib
import io
import json
import tempfile
import unittest
import zipfile
from pathlib import Path

from decoder_review_material import CourtMismatch, MissingCourtOpening, build, check_attempts, check_readout_sample, recheck_court


class DecoderReviewMaterial(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        evidence = Path(__file__).resolve().parents[5] / "docs/evidence/palw/pgm1-common-runtime"
        review = json.loads((evidence / "runtime-review-dense-360m.json").read_bytes())
        cls.trial = review["local_trial"]
        cls.spec = review["execution"]

    def check(self, attempts, terminals):
        return check_attempts(attempts, terminals, self.spec, full_work=True)

    def test_original_and_resealed_review_inputs(self):
        attempts, terminals = self.trial["attempts"], self.trial["terminal_checks"]
        self.check(attempts, terminals)
        for change in ("token", "root", "count", "ticket", "winner", "terminal", "duplicate"):
            with self.subTest(change=change):
                records, ends = copy.deepcopy((attempts, terminals))
                first = records[0]
                work = first["work"]
                if change == "token":
                    first["output_ids"][0] += 100
                elif change == "root":
                    work["roots"][3] = "00" * 64
                elif change == "count":
                    work["counts"][0] += 1
                elif change == "ticket":
                    work["ticket"] = "00" * 32
                elif change == "winner":
                    work["ticket_meets_target"] = not work["ticket_meets_target"]
                elif change == "terminal":
                    ends[0]["record"] = 1
                else:
                    records.append(copy.deepcopy(first))
                    ends.append(dict(ends[0], record=len(ends)))
                with self.assertRaises(ValueError):
                    self.check(records, ends)

    def test_readout_sample_matches_its_claim_geometry(self):
        sample, attempts = self.trial["sampled_readout"], self.trial["attempts"]
        record = check_readout_sample(sample, attempts, self.spec)
        self.assertEqual(record, attempts[sample["record"]])
        for key, value in (("record", len(attempts)), ("position", record["input_tokens"] - 2),
                           ("decision", True), ("first_lane", 1), ("first_lane", self.spec["width"]),
                           ("wrong_ticket_exit", True), ("changed_readout", {"lane": 63, "exit": 2}),
                           ("changed_readout", {"lane": 64, "exit": 1})):
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                check_readout_sample(dict(sample, **{key: value}), attempts, self.spec)

    def test_late_readout_contradiction_before_end_delivery(self):
        from check_decoder_residency import reseal_changed_readout
        from export_ticket_tile import export, export_readout

        root = Path(__file__).resolve().parents[5]
        checker = root / "target/debug/palw-check-ticket-tile"
        if not checker.is_file():
            self.skipTest("requires the compiled model-free Court checker")
        evidence = root / "docs/evidence/palw/pgm1-common-runtime"
        for bundle in ("dense-360m-32-review.zip", "mixtral-32-review.zip"):
            with self.subTest(bundle=bundle), zipfile.ZipFile(evidence / bundle) as archive, tempfile.TemporaryDirectory() as tmp:
                directory = Path(tmp)
                trial = json.loads(archive.read("trial.json"))
                panel = json.loads(archive.read("review/panel/report.json"))
                changed, rows = reseal_changed_readout(panel, archive.read("review/producer/readout.i32le"))
                sample = trial["sampled_readout"]
                index = sample["record"]
                claim = trial["attempts"][index]
                claim["work"] = changed["records"][index]["work"]
                pins = claim["attempt"], claim["work"]["ticket"]
                with self.assertRaises(MissingCourtOpening) as missing:
                    recheck_court(trial, directory, checker, pins)
                self.assertEqual([line.split()[3] for line in str(missing.exception).splitlines()],
                                 [f"end-{index}.bin", "tile.bin", "row.bin"])
                for name, field, data in (("tile.bin", "opening", export(changed)),
                                          ("row.bin", "row_evidence", export_readout(changed, io.BytesIO(rows)))):
                    (directory / name).write_bytes(data)
                    sample[field + "_bytes"] = len(data)
                    sample[field + "_sha256"] = hashlib.sha256(data).hexdigest()
                with self.assertRaisesRegex(CourtMismatch, "authenticated Readout mismatch at lane 0"):
                    recheck_court(trial, directory, checker, pins)

    def test_independent_assignment(self):
        evidence = Path(__file__).resolve().parents[5] / "docs/evidence/palw/pgm1-common-runtime"
        source = evidence / "court-review-360m"
        suite = evidence / "quality-suite-360m.json"
        trial = json.loads((source / "trial.json").read_bytes())
        target = "004ce4e7664376afdee0fa998f563d1ebab89a3c8b72680eba54faeb5327fa4e3f"
        jobs = source / "jobs.json"
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "trial.json"
            def review(data):
                path.write_text(json.dumps(data))
                return build(suite, "dense-360m", path, jobs_path=jobs, fixed_target=target)
            result = review(trial)
            self.assertEqual(result["assigned_input_roots_checked"], 1)
            self.assertEqual(result["assigned_fixed_target"], target)
            changed = copy.deepcopy(trial)
            work = changed["attempts"][0]["work"]
            work.update(fixed_target_decimal=str(int(target, 16) + 1), ticket_meets_target=True)
            with self.assertRaisesRegex(ValueError, "assigned EXEC target"):
                review(changed)
            # Keep the assigned job file, but present a self-consistent Ticket on another Input root.
            changed = copy.deepcopy(trial)
            work = changed["attempts"][0]["work"]
            from check_decoder_work import work_ticket
            roots = work["roots"]
            roots[0] = "00" * 64
            work["ticket"] = work_ticket(bytes.fromhex(trial["decoder_spec"]["digest"]),
                                         bytes.fromhex(changed["attempts"][0]["attempt"]),
                                         zip(work["counts"], map(bytes.fromhex, roots))).hex()
            work["ticket_meets_target"] = int(work["ticket"], 16) < int(target, 16)
            with self.assertRaisesRegex(ValueError, "assigned Input root"):
                review(changed)
