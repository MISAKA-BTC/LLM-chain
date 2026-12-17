"""Replay the public-version control independently of the private candidate."""
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import sys
import unittest
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from testnet12_reopen import kernel_rows


def digest(data):
    return hashlib.sha256(data).hexdigest()


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires restore56")
class RestoreControl(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_EPOCH_ROOT"])
        manifest = (root / "restore56/sha256").read_bytes()
        if digest(manifest) != "6f0c98bccddae60c12746780721c4661212daff1cba77cdd749609999d385dea":
            raise ValueError("changed restore56 inputs")
        cls.files = {}
        for line in manifest.decode().splitlines():
            pin, name = line.split()
            raw = (root / name).read_bytes()
            if digest(raw) != pin:
                raise ValueError(name)
            cls.files[Path(name).name] = ([json.loads(row) for row in raw.splitlines()]
                                          if name.endswith(".jsonl") else json.loads(raw))
        raw = (root / "resume31/before.json").read_bytes()
        if digest(raw) != "1ca918787e68e06453c9085790e9ddaaed2f7b4abb0f730f0310cea47e7334ea":
            raise ValueError("changed control")
        cls.control = json.loads(raw)

    def test_all_three_cuts_match_including_bonds_supply_and_import(self):
        source = self.control
        self.assertEqual(source["info"]["networkId"], "testnet-12")
        self.assertTrue(source["info"]["hasUtxoIndex"])
        self.assertEqual(source["dag"]["virtualDaaScore"], 24338)
        self.assertEqual(source["getPalwSettlement"]["safeFrontierDaa"], 18348)
        self.assertTrue(source["imp"]["pruningImportStable"])
        self.assertEqual(len(source["claims"]), 6)
        self.assertTrue(all(v["found"] and k == v["viewJson"]["claimId"] for k, v in source["claims"].items()))
        points = source["getPalwAcceptanceReads"]["outpoints"]
        self.assertEqual(len(points), 2)
        self.assertEqual({p["outpoint"] for p in points}, {v["viewJson"]["bond"] for v in source["claims"].values()})
        for label in ("cold", "restart", "repeat"):
            observed = deepcopy(self.files[label + ".json"])
            observed.pop("at")
            self.assertEqual(observed, {k: v for k, v in source.items() if k != "at"})
            rpc = Mock()
            rpc.call.return_value = observed["getPalwKernelRows"]
            self.assertEqual(kernel_rows(rpc, 24338)["totalRows"], 125)
            self.assertTrue(all(self.files["result.json"][label]["checks"].values()))

    def test_three_distinct_exits_and_two_reopens_of_one_copy(self):
        verified = self.files["verified.json"]
        before, after = self.files["pre.json"], self.files["post.json"]
        for row in (before, after):
            self.assertEqual((row["verified"], row["size"], row["manifest"]),
                             (950, 6539937610, verified["manifest"]))
        previous, db, pids = before["epoch"], None, set()
        for label, expected in zip(("cold", "restart", "repeat"), verified["runs"], strict=True):
            begin, end = [self.files[label + "-" + part + ".json"] for part in ("pre", "post")]
            stop = self.files[label + "-exit.json"]
            self.assertLess(previous, begin["at"])
            self.assertLess(begin["at"], self.files[label + ".json"]["at"])
            self.assertLess(self.files[label + ".json"]["at"], stop["at"])
            self.assertLess(stop["at"], end["at"])
            previous = end["at"]
            for item in (begin, end):
                self.assertIs(item["exists"], True)
                identity = (item["db"], item["dirs"]["consensus-001"][0])
                self.assertIn(db, (None, identity))
                db = identity
            self.assertNotIn(stop["pid"], pids)
            pids.add(stop["pid"])
            self.assertEqual(stop["exit"], 0)
            self.assertIs(stop["vanished"], True)
            self.assertGreater(stop["elapsed"], 0)
            samples = self.files[label + "-threads.jsonl"]
            self.assertEqual(samples[-1][1], stop["last"])
            # No banner observation means there is no post-banner window.
            # The source's zero sample count cannot establish zero workers.
            if stop["banner"] is None:
                self.assertEqual(label, "repeat")
                self.assertTrue(all(banner is None for _, _, banner in samples))
                self.assertEqual(expected, [label, stop["pid"], round(stop["elapsed"], 3), 0, None])
                continue
            self.assertEqual(samples[-1][2], stop["banner"])
            active = [sample[0] - stop["banner"] for _, sample, _ in samples
                      if sample[0] >= stop["banner"] and sample[2] > 0]
            self.assertEqual(expected, [label, stop["pid"], round(stop["elapsed"], 3), len(active), max(active, default=None)])
        self.assertLess(previous, after["epoch"])
