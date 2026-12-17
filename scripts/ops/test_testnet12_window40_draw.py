"""Set T12_EPOCH_ROOT to the parent of window40."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

import testnet12_window40_draw as audit


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "external window40 observations required")
class DrawObservations(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = audit.load(Path(os.environ["T12_EPOCH_ROOT"]))

    def changed(self, name):
        data = self.data.copy()
        data[name] = deepcopy(data[name])
        return data

    def test_hash_join_ignores_peer_order_and_preserves_unknowns(self):
        data = self.changed("blocks.json")
        data["blocks.json"]["a"]["rows"].reverse()
        result = audit.verify(data)
        self.assertEqual([result["producers"][k]["submissions"] for k in "bc"], [57, 20])
        self.assertEqual([result["producers"][k]["same_timestamp"] for k in "bc"], [56, 18])
        self.assertEqual(result["peers"], 4)
        self.assertEqual(result["nonselected_per_peer"], 77)
        self.assertEqual(result["frozen_refusal_summaries_per_peer"], 77)
        self.assertEqual(result["log_lines_per_peer"], 134)
        self.assertFalse(result["node0_gap"]["storage_refusal_cause_verified"])
        self.assertFalse(result["refusal_hash_join_verified"])
        self.assertFalse(result["simultaneous_event_order_verified"])
        for key in ("dag_color", "transaction_acceptance", "award", "paid_claim", "reward"):
            self.assertIsNone(result[key])

    def test_swapping_a_submission_between_producers_is_detected(self):
        data = self.changed("draw-b.json")
        data["draw-c.json"] = deepcopy(self.data["draw-c.json"])
        b, c = (data[f"draw-{k}.json"] for k in "bc")
        x, y = (next(e for e in view["events"] if e[2] == "submitted") for view in (b, c))
        x[3], y[3] = y[3], x[3]
        b["rows"][0]["last"], c["rows"][0]["last"] = x[3], y[3]
        with self.assertRaisesRegex(ValueError, "wrong submission owner"):
            audit.verify(data)

    def test_duplicate_missing_or_selected(self):
        for field, value in ((0, self.data["blocks.json"]["c"]["rows"][1][0]), (4, True), (5, "0"*128)):
            with self.subTest(field=field):
                data = self.changed("blocks.json")
                data["blocks.json"]["c"]["rows"][0][field] = value
                with self.assertRaises(ValueError):
                    audit.verify(data)

    def test_changed_header_same_reported_hash(self):
        data = self.changed("submissions.gz")
        data["submissions.gz"][0]["timestamp"] += 1
        with self.assertRaisesRegex(ValueError, "header observation"):
            audit.verify(data)

    def test_wrong_refusal_class_or_missing_peer_entry(self):
        data = self.changed("post.json")
        report = data["post.json"]["d"]["verdict"]
        report["c"][0][1][2] = report["b"][0][1][2]
        with self.assertRaisesRegex(ValueError, "refusal summary"):
            audit.verify(data)
        report["c"].pop(0)
        with self.assertRaisesRegex(ValueError, "missing refusal"):
            audit.verify(data)

    def test_gap_does_not_advance_submission(self):
        for field, value in (("nodeProduced", 687), ("afterLast", "0"*128), ("produced", 687)):
            with self.subTest(field=field):
                data = self.changed("counter-c.json")
                row = data["counter-c.json"]["cross"][1]
                target = row["telemetry"] if field == "produced" else row
                target[field] = value
                with self.assertRaises(ValueError):
                    audit.verify(data)

    def test_tied_time_cannot_replace_submission_identity(self):
        data = self.changed("draw-b.json")
        events = data["draw-b.json"]["events"]
        self.assertEqual(events[2][:2], events[3][:2])
        events[3][3] = events[7][3]
        with self.assertRaisesRegex(ValueError, "generation or submission"):
            audit.verify(data)


if __name__ == "__main__":
    unittest.main()
