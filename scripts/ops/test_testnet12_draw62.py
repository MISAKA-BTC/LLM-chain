"""Pin the old public producer's submissions and four negative detail reads.

The refusal summaries identify a class prefix and a position, not a block.
They cannot prove a matching initial authorization or a first inference time.
"""
from copy import deepcopy
from hashlib import sha256
import json
import os
from pathlib import Path
import unittest

from testnet12_clock45 import load as prior_inputs
from testnet12_resume_observations import PEERS, digest


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires draw62 and clock45")
class Draw62(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_EPOCH_ROOT"])
        manifest = (root / "draw62/sha256").read_bytes()
        if sha256(manifest).hexdigest() != "0df7e477aa738a0ca2d7c875827575bd3a80bbcc4e6309380e410bd5e994aaf3":
            raise ValueError("changed draw62 manifest")
        cls.data = {}
        for line in manifest.decode().splitlines():
            pin, name = line.split()
            raw = (root / name).read_bytes()
            if sha256(raw).hexdigest() != pin:
                raise ValueError(name)
            cls.data[Path(name).stem] = json.loads(raw)
        cls.prior = prior_inputs(root)

    def submissions(self):
        candidates, claims = set(), []
        for key, first, n in (("b", 2528, 58), ("c", 716, 20)):
            feed = self.data[key]
            prior = self.prior[key + ".json"]
            self.assertEqual((feed["unit"], feed["pid"]), (PEERS[key], prior["pid"]))
            self.assertEqual([r[3] for r in prior["rows"] if r[2] == "number"][-1], first - 1)
            shape = ["io", "number", "submit"]
            if key == "c":
                shape = ["decode", "return", *shape, "cache"]
            rows = feed["rows"]
            self.assertEqual([row[2] for row in rows], shape * n)
            self.assertTrue(all(a[0] <= b[0] for a, b in zip(rows, rows[1:])))
            self.assertEqual([r[3] for r in rows if r[2] == "number"], list(range(first, first+n)))
            for _, _, _, short, block, cid in (r for r in rows if r[2] == "submit"):
                self.assertTrue(digest(block) and digest(cid))
                self.assertEqual(short, cid[:16])
                candidates.add(block)
                claims.append(cid)
        self.assertEqual((len(candidates), len(set(claims))), (78, 78))
        return claims

    def check_detail(self, detail):
        claims = self.submissions()
        self.assertEqual(detail.keys(), PEERS.keys())
        tip = detail["a"]["first"]
        self.assertEqual(tip[1], 30711)
        self.assertTrue(digest(tip[0]) and tip[0] in tip[2])
        for key, peer in detail.items():
            self.assertEqual((peer["unit"], peer["first"], peer["last"]), (PEERS[key], tip, tip))
            self.assertEqual([r[0] for r in peer["rows"]], claims)
            for _, available, found, now in peer["rows"]:
                self.assertIs(available, True)
                self.assertIs(found, False)
                self.assertEqual(now, tip[1]+1)

    def test_identical_absent_claims_on_four_nodes(self):
        self.check_detail(self.data["detail"])

    def test_wrong_or_unavailable_read_is_not_a_negative(self):
        for index, value in ((0, "1"*128), (1, False), (2, True), (3, 30711)):
            detail = deepcopy(self.data["detail"])
            detail["b"]["rows"][20][index] = value
            with self.assertRaises(AssertionError):
                self.check_detail(detail)

    def test_positional_refusal_counts_are_not_submission_counts(self):
        classes = {k: self.prior["summary.json"]["report"][k]["classId"] for k in "bc"}
        self.assertEqual(self.data["post"].keys(), PEERS.keys())
        for peer, view in self.data["post"].items():
            self.assertEqual(view["unit"], PEERS[peer])
            self.assertEqual(sorted(view["classes"]), sorted(classes.values()))
            self.assertEqual(view["verdict"].keys(), classes.keys())
            total = 0
            for key, n in (("b", 58), ("c", 20)):
                self.assertEqual(len(view["verdict"][key]), n)
                for count, (at, label, prefix), labels in view["verdict"][key]:
                    self.assertEqual(prefix, classes[key][:16])
                    self.assertIn(label, labels)
                    self.assertTrue(set(labels) <= {"Block", "merged blue"})
                    self.assertEqual(len(set(labels)), count)
                    self.assertLess(at, self.data["detail"][peer]["start"] * 1_000_000)
                    total += count
            self.assertEqual(total, view["n"])
            self.assertEqual(total, 133 if peer == "d" else 134)
