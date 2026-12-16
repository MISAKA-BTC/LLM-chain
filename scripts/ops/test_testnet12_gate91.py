import os
from copy import deepcopy
from pathlib import Path
import unittest

import testnet12_gate91 as gate


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "retained public evidence required")
class Gate91(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = gate.load(Path(os.environ["T12_EPOCH_ROOT"]))
        cls.merges = gate.merge_rows(cls.data["picked.gz"])
        cls.submission = next(q for q in cls.data["records.gz"] if q["header"]["powAlgoId"] == 6)
        cls.row = next(r for r in cls.data["auth"] if r["hash"] == cls.submission["blockHash"])
        cls.models = {r["classId"] for r in cls.data["auth"]}
        pre = bytes(cls.submission["statePreimage"])
        cls.roots = {label: pre[i:i+64].hex() for label, i in gate.ROOT_OFFSETS.items()}
        cls.inventory = gate.class_inventory(next(q for q in cls.data["records.gz"] if q["collection"] == "classes"), cls.roots)

    def test_active_does_not_authorize_new_mining(self):
        report = gate.verify(self.data)
        self.assertEqual((report["signatures"], report["distinctAnchors"], report["changedParent"]), (41, 41, 41))
        self.assertEqual(report["mergeColors"], {"Blue": 22, "Red": 19})
        self.assertEqual(report["postCutOpeningsWithoutMiningAuthority"], 73)
        self.assertEqual(report["distinctParentBlocks"], 41)
        for field in ("miningPermissionAtInferenceStart", "bondEligibilityAtSubmission", "claimAccepted"):
            self.assertIsNone(report[field])
        self.assertFalse(report["releaseQualification"])

    def test_duplicate_or_two_color_merge_is_rejected(self):
        picked = self.data["picked.gz"]
        with self.assertRaisesRegex(ValueError, "selected blocks"):
            gate.merge_rows(picked[:-1] + picked[:1])
        first = deepcopy(picked[0])
        v = first["verboseData"]
        v["mergeSetRedsHashes"].append(v["mergeSetBluesHashes"][0])
        with self.assertRaisesRegex(ValueError, "invalid merge"):
            gate.merge_rows([first, *picked[1:]])

    def test_aux_substitution_does_not_reconstruct_the_root(self):
        reply = deepcopy(self.submission)
        row = next(r for r in reply["rows"] if r["key"][0] == 212 and r["value"])
        row["value"][0] ^= 1
        with self.assertRaisesRegex(ValueError, "aux opening"):
            gate.check_aux(reply, self.roots, self.models, self.data["checked.json"]["proofs"][reply["blockHash"]], False)

    def test_cannot_move_an_opening_to_another_parent(self):
        report = dict(self.data["checked.json"]["proofs"][self.submission["blockHash"]], parent="0"*128)
        with self.assertRaisesRegex(ValueError, "different parent"):
            gate.check_aux(self.submission, self.roots, self.models, report, False)

    def test_signatures_require_exact_attempt_and_historical_bond(self):
        header = deepcopy(self.submission["header"])
        keys = self.data["keys"]["b"]["bond"]
        with self.assertRaisesRegex(ValueError, "missing historical bond"):
            gate.check_attempt(header, self.row, self.inventory, {})
        with self.assertRaisesRegex(ValueError, "attempt ID"):
            gate.check_attempt(header, dict(self.row, claim="0"*128), self.inventory, keys)
        header["palwCommitment"][-1] ^= 1
        with self.assertRaisesRegex(ValueError, "signature"):
            gate.check_attempt(header, self.row, self.inventory, keys)

    def test_frozen_label_cannot_replace_opened_status(self):
        with self.assertRaisesRegex(ValueError, "class or artifact"):
            gate.check_attempt(self.submission["header"], dict(self.row, status="Frozen"), self.inventory, {})
