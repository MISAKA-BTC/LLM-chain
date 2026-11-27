import copy
import json
import unittest
from pathlib import Path

from decoder_review_material import check_attempts, check_readout_sample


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
                           ("wrong_ticket_exit", True)):
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                check_readout_sample(dict(sample, **{key: value}), attempts, self.spec)
