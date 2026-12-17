"""Negative checks on copies of the two repeated-DAA captures."""
from copy import deepcopy
import json
from pathlib import Path
import sys
import unittest

from testnet12_mad2_parent_replay import load, review, with_models


class ParentReplay(unittest.TestCase):
    def test_replay(self):
        self.assertEqual(with_models(first, second, models, registry), evidence)

    def test_edges(self):
        for case in ("peer", "header", "state", "registration", "postRoot", "row", "digest", "selection"):
            with self.subTest(case=case), self.assertRaises(ValueError):
                samples, pairs, proofs = deepcopy(first)
                if case == "peer":
                    samples[0]["peer"] = samples[1]["peer"]
                elif case == "header":
                    pairs[0]["child"]["header"]["nonce"] ^= 1
                elif case == "state":
                    proofs[0]["statePreimage"][10] ^= 1
                elif case == "registration":
                    for s in samples:
                        s["data"]["view"]["history"]["registration"] = 1
                elif case == "postRoot":
                    for s in samples:
                        s["data"]["view"]["nativePostStateRoot"] = second[0][0]["data"]["view"]["nativePostStateRoot"]
                elif case == "row":
                    for p in proofs:
                        p["rows"][0]["value"].append(0)
                elif case == "digest":
                    for s in samples:
                        s["data"]["view"]["kernel"]["rowsSha256"] = "f"*64
                elif case == "selection":
                    pairs[1]["child"]["verboseData"]["isChainBlock"] = False
                review((samples, pairs, proofs), second)

    def test_models(self):
        for case in ("authorization", "missing", "unbound", "wrongPoint"):
            with self.subTest(case=case), self.assertRaises(ValueError):
                rows = deepcopy(models)
                for _, view in rows:
                    if case == "authorization":
                        view["models"][0]["miningAuthorized"] = True
                    elif case == "missing":
                        view["models"].pop()
                    elif case == "unbound":
                        next(m for m in view["models"] if m["containerBinding"])["containerBinding"] = None
                    elif case == "wrongPoint":
                        view["root"]["selectedBlock"] = first[0][0]["data"]["point"]["block"]
                with_models(first, second, rows, registry)


if __name__ == "__main__":
    base = Path(__file__).resolve().parents[2]/"docs/evidence/palw"
    first, second = (load(Path(sys.argv[1]), s) for s in ("1797548844807868000", "1797548962589220000"))
    registry = json.loads((base/"devnet-seven-1216/registry.json").read_bytes())
    evidence = json.loads((base/"testnet12-fence-30835-rc1/parent-290.json").read_bytes())
    models = json.loads(Path(sys.argv[2]).read_bytes())
    unittest.main(argv=[sys.argv[0]], verbosity=2)
