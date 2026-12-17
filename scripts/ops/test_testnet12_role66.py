"""Recheck the read-only one-sompi diagnostic separately from funded selection."""
from copy import deepcopy
from hashlib import sha256
import json
import os
from pathlib import Path
import unittest

from testnet12_public_fence_observe import candidate_summary, pinned_document


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires role66")
class Role66(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_EPOCH_ROOT"])
        manifest = (root / "role66/sha256").read_bytes()
        if sha256(manifest).hexdigest() != "502023c567487504ff89c38683b3a78263d9662386a14fe5caada613f9eea305":
            raise ValueError("changed role66 inputs")
        docs = {}
        for line in manifest.decode().splitlines():
            pin, name = line.split()
            body = (root / name).read_bytes()
            if sha256(body).hexdigest() != pin:
                raise ValueError(name)
            docs[Path(name).stem] = json.loads(body)
        cls.fleet, cls.report = docs["fleet"], docs["result"]
        cls.roster = pinned_document("testnet12-tb1-successor-public/candidate-bindings.json",
                                     "232d7121f9c9b378747583e8e104f632a63bb19a039f85c48e8bb1fa7e5ee841")

    def test_absent_registration_and_readiness_at_selected_checkpoint(self):
        self.assertEqual(set(self.fleet), set("abcd"))
        tip = self.report["point"]
        state = self.report["state"]
        for node in self.fleet.values():
            self.assertEqual((node["point"], node["last"], node["root"], node["daa"]),
                             (tip, tip, self.report["root"], 30717))
            for name in ("tb", "pool", "EXEC", "PANEL", "ROLE", "joint", "bft"):
                view = node[name]
                self.assertIs(view["available"], True)
                self.assertIs(view["found"], name in ("tb", "pool", "bft"))
                self.assertEqual(view["nowDaa"], 30718 if name == "bft" else 30717)
                self.assertEqual(view, self.fleet["a"][name])
            tb = node["tb"]["data"]
            self.assertEqual((tb["selectedTip"], tb["selectedTipBlueScore"]), (tip, node["blue"]))
            self.assertEqual((tb["committeeSize"], tb["mad2PlanId"]), (4, state["plan"]))
            self.assertEqual((tb["initialRecovery"]["state"], tb["bootstrapPreparation"]["state"]), ("absent", "absent"))
            for duty in ("EXEC", "PANEL", "ROLE"):
                self.assertEqual(node[duty]["data"], dict(selectedTip=tip, readyCut=None))
            self.assertEqual(node["joint"]["data"], dict(point=tip, jointReady=None))
            bft = node["bft"]["data"]
            self.assertEqual((bft["selectedBlock"], bft["selectedDaa"]), (tip, 30717))
            self.assertIs(bft["authorityEnrolled"], False)
            self.assertIsNone(bft["authority"])
            self.assertIs(node["execStatus"]["available"], False)

    def test_operator_bond_match_is_specific_to_the_observed_exposure(self):
        point = self.report["point"]
        pool = deepcopy(self.fleet["a"]["pool"]["data"])
        result = candidate_summary(pool, point, "1", self.roster)
        digest = sha256(json.dumps(pool["seats"], sort_keys=True, separators=(",", ":")).encode()).hexdigest()
        self.assertEqual(digest, self.report["state"]["operatorsAndBondsSha256"])
        self.assertEqual((result["seats"], sorted(result["matchingProvisionalSeats"])), (24, [0, 1, 2, 3]))
        with self.assertRaisesRegex(ValueError, "candidate_probe_mismatch"):
            candidate_summary(pool, point, "100000000", self.roster)
        first = self.roster["seats"][0]
        row = next(row for row in pool["seats"] if all(row[k] == first[k] for k in ("operator", "transactionId", "index")))
        row["index"] += 1
        self.assertNotIn(first["seat"], candidate_summary(pool, point, "1", self.roster)["matchingProvisionalSeats"])
