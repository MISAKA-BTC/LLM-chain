"""The component check must fail closed on a changed ledger, count or tail."""
import copy
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from compare_market_load import evaluate


class Gates(unittest.TestCase):
    def setUp(self):
        trial = dict(issued_actions=9600, durable_actions=9600, peak_burst_backlog=112,
                     output="same", total_bytes=50, verified=19200, hits=0,
                     admit_ns=[0, 5_000_000], cancel_ns=[0, 5_000_000],
                     close_ns=[0, 100_000_000], db_ns=[0, 50_000_000],
                     tokens_s=100, rss_bytes=512*2**20, cpu_s=2.5, wall_s=1,
                     max_bytes=2*2**20, backlog=0, late=0)
        self.arms = [copy.deepcopy(trial) for _ in range(3)]
        self.arms[0].update(issued_actions=0, durable_actions=0, peak_burst_backlog=0)
        self.arms[-1].update(tokens_s=80, close_ns=[0, 99_999_999], verified=9600, hits=9600)

    def test_inclusive_limits_but_strictly_faster(self):
        self.assertTrue(all(evaluate(self.arms).values()))
        self.arms[-1]["close_ns"][1] += 1
        self.assertFalse(evaluate(self.arms)["faster_close"])

    def test_reject_one_failed_gate(self):
        for field, bad in (("total_bytes", 51), ("output", "other"), ("verified", 9599),
                           ("hits", 9601), ("tokens_s", 79.9), ("backlog", 1), ("late", 1),
                           ("rss_bytes", 512*2**20+1), ("cpu_s", 2.51), ("max_bytes", 2*2**20+1),
                           ("db_ns", [0, 50_000_001]), ("admit_ns", [0, 5_000_001]),
                           ("cancel_ns", [0, 5_000_001])):
            with self.subTest(field=field):
                trial = copy.deepcopy(self.arms)
                trial[-1][field] = bad
                self.assertFalse(all(evaluate(trial).values()))

    def test_durable_counts_and_peak_required_even_when_drained(self):
        for i in range(3):
            for key in ("issued_actions", "durable_actions", "peak_burst_backlog"):
                with self.subTest(arm=i, key=key):
                    trial = copy.deepcopy(self.arms)
                    trial[i][key] += 1
                    self.assertFalse(evaluate(trial)["durable_actions"])
                    del trial[i][key]
                    self.assertFalse(evaluate(trial)["durable_actions"])

    def test_matching_gate_cannot_pass_on_fast_serialization(self):
        for row in self.arms:
            row.update(contract="continuous", trades=17, cancelled=15, clob_ns=[1, 300])
        self.assertFalse(evaluate(self.arms, "continuous")["faster_match"])
        self.arms[-1]["clob_ns"][1] -= 1
        self.assertTrue(all(evaluate(self.arms, "continuous").values()))
        self.assertFalse(evaluate(self.arms, "listing")["contract"])
        self.arms[-1]["cancelled"] -= 1
        self.assertFalse(evaluate(self.arms, "continuous")["cancellations"])
