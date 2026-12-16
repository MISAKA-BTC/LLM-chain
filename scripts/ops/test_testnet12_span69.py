"""Recorded update costs, not evidence of priority selection or authorization."""
from collections import Counter, defaultdict
import os
from pathlib import Path
import unittest

from testnet12_audit_fixtures import read_pinned


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires public audit snapshots")
class Span69(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_EPOCH_ROOT"])
        cls.costs = read_pinned(root / "span69/result.json",
                                "3647986d948c7bb5b7683c953b1fbfad319a69b7a226582d5a072ef6b59f1ecb")
        cls.groups = read_pinned(root / "span69/groups.json",
                                 "492d417998b44c20e8d900800b82c95444318373063882538d6c18310f818dc3")
        cls.checks = read_pinned(root / "predict65/result.json",
                                 "847f2f92b63f134b64a23e665a25f69a832abf3b49fa85354ec1d7a0f3d5827e")["checks"]

    def test_costs_per_class_and_seat(self):
        rows = self.costs["rows"]
        by_tx = {r[0]: r for r in rows}
        self.assertEqual((len(rows), len(by_tx)), (204, 204))
        for row in rows:
            self.assertEqual(row[3] - row[4], row[5])
        for check in self.checks:
            row = by_tx[check["tx"]]
            self.assertEqual((row[2], row[5], row[13], row[14]),
                             (check["hash"], check["fee"], check["key"], check["bond"]))

        def verify(items, summary):
            self.assertEqual(len(items), summary["n"])
            for i, name in enumerate(("fees", "base", "storage", "compute", "transient"), 5):
                self.assertEqual(sum(x[i] for x in items), summary[name])
            self.assertEqual(sum(x[12] for x in items), summary["payload"])
            self.assertEqual(max(x[9] for x in items), summary["peak"])
            self.assertEqual(sum(x[9] > 250000 for x in items), summary["above250k"])

        verify(rows, self.costs["overall"])
        self.assertEqual(set(self.costs["classes"]), {r[13] for r in rows})
        for key, summary in self.costs["classes"].items():
            verify([r for r in rows if r[13] == key], summary)
        pairs = self.costs["pairs"]
        self.assertEqual(len(pairs), 6)
        self.assertCountEqual([(p["key"], p["bond"]) for p in pairs], {tuple(r[13:]) for r in rows})
        for pair in pairs:
            self.assertEqual(pair["n"], 34)
            verify([r for r in rows if r[13:] == [pair["key"], pair["bond"]]], pair)
        dormant, = {c["key"] for c in self.checks if c["series"][-1][2].startswith("Dormant")}
        self.assertEqual(self.costs["classes"][dormant]["fees"], 76387598)

    def test_individual_and_joint_transient_mass(self):
        by_source = defaultdict(list)
        rows = self.costs["rows"]
        for row in rows:
            by_source[row[1]].append(row)
        singles = [r for r in rows if r[9] > 250000]
        self.assertEqual(len(singles), 9)
        peak = max(singles, key=lambda r: r[9])
        self.assertEqual((peak[0], peak[9]), (self.groups["maxSingle"], 319436))
        bundles = self.groups["bundles"]
        self.assertCountEqual([b["source"] for b in bundles], by_source.keys())
        for bundle in bundles:
            items = by_source[bundle["source"]]
            self.assertCountEqual([r[0] for r in items], bundle["ids"])
            for i, key in ((5, "fees"), (7, "storage"), (8, "compute"), (9, "transient")):
                self.assertEqual(sum(r[i] for r in items), bundle[key])
        self.assertEqual(Counter(len(items) for items in by_source.values()), {1: 156, 2: 24})
        largest = max(bundles, key=lambda b: b["transient"])
        self.assertEqual(largest, self.groups["maxTransient"])
        self.assertEqual((len(largest["ids"]), largest["transient"]), (2, 453596))
