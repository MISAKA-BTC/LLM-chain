"""Mutation checks on copies of the December 18 public RPC captures."""
from copy import deepcopy
import gzip
import json
from pathlib import Path
import sys
import unittest

from testnet12_base_authority import replay, report, selected_path, snapshot
from testnet12_parent46_signatures import attempt_id, verify_witness


class ReplayChecks(unittest.TestCase):
    def setUp(self):
        a = folder/"auth288"
        d = folder/"route287"
        self.rows = json.loads((a/"auth-1797547431105436000.json").read_bytes())
        self.row = self.rows[0]
        self.model = self.row["facts"]["classId"]
        self.blocks = json.loads((d/"refused0.json").read_bytes())
        self.chain = json.loads((d/"peer0.json").read_bytes())["blocks"] + json.loads((a/"extend0.json").read_bytes())
        self.path = selected_path(self.chain, self.row["tip"])

    def test_snapshot(self):
        for field, key, value, reason in (
                ("facts", "notReadyReason", "", "wrong admission"),
                ("facts", "bondRegisteredPubkey", "", "wrong bond"),
                ("inventory", "truncated", True, "incomplete"),
                ("inventory", "claims", [{}], "populated"),
                ("end", 1, 31699, "unstable")):
            with self.subTest(field=field, key=key), self.assertRaisesRegex(ValueError, reason):
                rows = deepcopy(self.rows)
                rows[0][field][key] = value
                snapshot(rows, self.model)
        with self.assertRaisesRegex(ValueError, "duplicate peer"):
            snapshot([self.row]*3, self.model)

    def test_signature(self):
        raw = bytearray(next(iter(self.blocks.values()))["header"]["palwCommitment"])
        raw[-1] ^= 1
        with self.assertRaisesRegex(ValueError, "invalid attempt signature"):
            verify_witness(bytes(raw), self.row["inventory"]["bondPubkey"], attempt_id(raw[4:3266]).hex(),
                           self.model, self.row["inventory"]["bond"])

    def test_chain(self):
        self.chain[-1]["header"]["nonce"] ^= 1
        with self.assertRaisesRegex(ValueError, "wrong heartbeat hash"):
            selected_path(self.chain, self.row["tip"])

    def test_openings(self):
        for name, reason in (("bonds", "wrong bond root"), ("classes", "wrong class root"),
                             ("kernel-aux-v32", "wrong aux opening"), ("sibling", "different sibling state"),
                             ("details", "wrong attempt observations")):
            def opening(j, collection):
                with gzip.open(folder/"auth288"/f"open-0-{j}-{collection}.json.gz") as src:
                    result = json.load(src)
                if collection == name:
                    result["rows"][0]["value"].append(0)
                return result
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, reason):
                path, row = deepcopy(self.path), deepcopy(self.row)
                if name == "sibling":
                    parent = next(iter(self.blocks.values()))["verboseData"]["selectedParentHash"]
                    path[parent]["palwStateRoot"] = "0"*128
                if name == "details":
                    row["details"].popitem()
                replay(row, self.blocks, path, opening)

    def test_baseline(self):
        self.assertEqual(report(folder), json.loads(evidence.read_bytes()))


if __name__ == "__main__":
    folder, evidence = map(Path, sys.argv[1:])
    unittest.main(argv=[sys.argv[0]], verbosity=2)
