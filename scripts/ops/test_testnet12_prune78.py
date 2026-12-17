"""Pinned public observations. No inference of reservation ownership, autonomous
recovery, or the cause of a concurrent free-space change from timestamp proximity.
"""
from decimal import Decimal
from hashlib import sha256
import os
from pathlib import Path
import unittest

from testnet12_audit_fixtures import read_pinned, require
from testnet12_resume_observations import PEERS


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires public pruning and retention snapshots")
class Prune78(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_EPOCH_ROOT"])
        manifest = (root / "prune78/raw.sha256").read_bytes()
        require(sha256(manifest).hexdigest() == "caac39a01d0cff506f5b71542bc20872950977b4a7c2406baa6192a9abd4648a",
                "wrong prune78 manifest")
        cls.data = {}
        for line in manifest.decode().splitlines():
            digest, path = line.split()
            cls.data[path] = read_pinned(root / path, digest)
        cls.events = read_pinned(root / "cadence76/events-c.json",
                                 "ae86f87e3a70c1d1d0a3cdafe3d29ba3be3f56456166c7751188d3519827223d")

    def test_gc_observed_space_can_fall_between_adjacent_submissions(self):
        gap = self.data["gc77/result.json"]["c"]["gap"]
        service = self.data["gc77/fleet.json"]["c"]
        self.assertEqual((service["unit"], str(service["pid"])), (self.events["unit"], self.events["pid"]))
        rows = self.events["intervals"]
        submits = dict(zip(self.events["numbers"], (r[0] for r in rows if r[2] == "submit"), strict=True))
        failed, = [r for r in rows if r[2] == "failed"]
        self.assertEqual(gap["refused"][:2], [failed[1], failed[0]])
        self.assertEqual(gap["refused"][3], [self.data["recovery22/verified.json"]["refused"], True])
        times = [submits[686], *(gap[k][1] for k in ("early", "refused", "hold", "gc", "late")), submits[687]]
        self.assertTrue(all(a < b for a, b in zip(times, times[1:])))
        for label, delta in (("early", 2424832), ("gc", -17035264), ("late", 2355200)):
            groups, allocated, before, after, _, _ = gap[label][3]
            self.assertEqual((groups, allocated, after - before), (1, 2424832, delta))
        _, allocated, before, after, _, _ = gap["gc"][3]
        floor = gap["hold"][3]
        self.assertEqual(floor - before, gap["shortBefore"])
        self.assertEqual(floor - after, gap["shortAfter"])
        self.assertGreater(floor - after, floor - before)
        self.assertEqual(floor - before - allocated, gap["optimisticShort"])
        self.assertEqual(self.data["recovery22/verified.json"]["change"]["scratch"], -785403904)

    def test_logical_and_process_limits_are_distinct(self):
        report = self.data["prune78/result.json"]["a"]
        cross = self.data["prune78/cross.json"]
        self.assertEqual((report["native"], len(report["logical"]), cross["n"]), (154, 3, 157))
        for used, requested, limit in report["logical"]:
            self.assertEqual(used + requested - limit, 26261658)
        self.assertEqual(len(cross["pairs"]), 4)
        self.assertEqual([p["next"][4] - p["prev"][4] for p in cross["pairs"]], [0, 0, 0, 33819321])
        for pair in cross["pairs"]:
            prev, curr = pair["prev"], pair["next"]
            self.assertEqual(prev[2:4], curr[2:4])
            self.assertEqual(curr[2:4], ["P", 7491124906])
            self.assertGreater(prev[3], prev[4])
            self.assertGreater(curr[3], curr[4])
            measured = (Decimal(curr[0]) - Decimal(curr[1])) * 1_000_000
            self.assertLessEqual(abs(measured - pair["elapsedUs"]), 1)
            self.assertLess(pair["deltaUs"], 1_000_000)
            for name, endpoint in (("deltaUs", curr[0]), ("waitUs", curr[1])):
                elapsed = (Decimal(endpoint) - Decimal(prev[0])) * 1_000_000
                self.assertGreater(elapsed, 0)
                self.assertLessEqual(abs(elapsed - pair[name]), 1)

    def test_body_availability_is_per_hash_not_per_daa(self):
        fleet = self.data["prune78/fleet.json"]
        old = self.data["gc77/fleet.json"]
        anchors = [k for triple in self.data["prune78/anchors.json"] for k in triple]
        self.assertEqual(len(set(anchors)), 12)
        self.assertEqual({k: peer["unit"] for k, peer in fleet.items()}, PEERS)
        self.assertEqual(len({peer["first"][0] for peer in fleet.values()}), 1)
        for k, peer in fleet.items():
            self.assertEqual(peer["first"], peer["last"])
            self.assertEqual(old[k]["first"], old[k]["last"])
            self.assertEqual(old[k]["first"][2], peer["first"][2])
            local = old[k]["headers"][1][0]
            self.assertEqual((local["hash"], local["daaScore"]),
                             (peer["first"][2], 6612 if k == "a" else 14269))
            self.assertEqual([r["k"] for r in peer["rows"]], anchors)
            bodies = [r for r in peer["rows"] if not r["only"]]
            self.assertEqual((len(bodies), sum(len(r["ids"]) for r in bodies)),
                             (12, 30) if k == "a" else (2, 8))
            self.assertEqual(local["hash"], anchors[1 if k == "a" else -2])
            for row, full in zip(peer["rows"], fleet["a"]["rows"], strict=True):
                for field in ("digest", "parent", "daa", "blue"):
                    self.assertEqual(row[field], full[field])
                if row["only"]:
                    self.assertIsNone(row["body"])
                else:
                    self.assertIsNotNone(row["body"])
                    self.assertEqual(row, full)
            parent, child = peer["rows"][-3:-1]
            self.assertEqual((parent["daa"], child["daa"]), (14269, 14269))
            self.assertEqual(child["parent"], parent["k"])
            self.assertIs(parent["only"], k != "a")
            if not parent["only"]:
                self.assertEqual(len(parent["ids"]), 1)
            self.assertEqual((child["only"], len(child["ids"])), (False, 7))
