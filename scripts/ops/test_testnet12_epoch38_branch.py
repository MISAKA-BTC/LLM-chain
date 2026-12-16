"""Set T12_EPOCH_ROOT to the parent of epoch38 and epoch36."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_epoch38_branch import load, reconcile


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires the pinned public sibling blocks and V2 window")
class Epoch38Branch(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.reports, cls.data, cls.window = load(Path(os.environ["T12_EPOCH_ROOT"]))
        cls.fee = cls.reports[2]

    def test_only_one_equal_payment_registered_at_this_cut(self):
        result = reconcile(self.reports, self.data, self.window)
        self.assertEqual(result["siblingOutpoints"], {block: tx + ":0" for block, tx in self.fee["ids"].items()})
        self.assertEqual(result["selectedOutpoint"], self.fee["ids"][self.fee["selected"]] + ":0")
        self.assertTrue(result["selectedOutpoint"].startswith("325686ca"))
        self.assertEqual((result["registrationDaa"], result["registeredSompi"]), (30650, 682965))
        self.assertEqual((result["peerBatches"], result["presentPerBatch"]), (4, 1))
        self.assertTrue(result["acceptedOnceInWindow"] and result["windowEndsAtRegistration"])
        for key in ("individualReadsVerified", "headerAndTxIdsRecomputed", "sdkExecuted", "restartVerified",
                    "reorgRestoreVerified", "noRecreditAfterRestoreVerified"):
            self.assertFalse(result[key])

    def test_peer_batch_checks_identity_even_if_amount_and_count_match(self):
        for case in ("swap", "duplicate", "second", "age", "sink", "moving", "digest"):
            with self.subTest(case=case):
                data = deepcopy(self.data)
                view = data["digest.json"]["d"]
                rows = view["u"]["outpoints"]
                present, = [r for r in rows if r["present"]]
                left, right = [r for r in rows if not r["present"]]
                if case == "swap":
                    present["outpoint"], left["outpoint"] = left["outpoint"], present["outpoint"]
                elif case == "duplicate":
                    right.update(left)
                elif case == "second":
                    left.update(present, outpoint=left["outpoint"])
                elif case == "age":
                    present["blockDaaScore"] -= 1
                elif case == "sink":
                    view["u"]["sink"] = self.fee["selected"]
                elif case == "moving":
                    view["g"][0] = self.fee["selected"]
                else:
                    view["blocks"][self.fee["selected"]][0] = "0" * 64
                with self.assertRaises(ValueError):
                    reconcile(self.reports, data, self.window)

    def test_sibling_script_and_selected_parent_are_required(self):
        other = next(k for k in self.fee["ids"] if k != self.fee["selected"])
        for case in ("parent", "script", "index"):
            with self.subTest(case=case):
                data = deepcopy(self.data)
                block = data["tip-" + other + ".gz"]
                outputs = block["transactions"][0]["outputs"]
                if case == "parent":
                    block["verboseData"]["selectedParentHash"] = self.fee["source"]["blockHash"]
                elif case == "script":
                    outputs[0]["scriptPublicKey"] = data["blocks.json"]["a"]["blocks"][3]["transactions"][0]["outputs"][0]["scriptPublicKey"]
                else:
                    outputs.insert(0, dict(outputs[0], value=1))
                with self.assertRaisesRegex(ValueError, "sibling parent or payment"):
                    reconcile(self.reports, data, self.window)

    def test_v2_binds_the_source_and_registration_to_different_steps(self):
        for case in ("level", "source", "copy", "wrong-sibling", "fee"):
            with self.subTest(case=case):
                window = deepcopy(self.window)
                batch = window["chainBlockAcceptedTransactions"]
                registered = batch[-1]["acceptedTransactions"][0]
                source = batch[-2]["acceptedTransactions"][1]
                if case == "level":
                    batch[-1]["chainBlockHeader"]["parentsByLevel"][0][0] += 1
                elif case == "source":
                    source["verboseData"]["blockHash"] = self.fee["parent"]
                elif case == "copy":
                    batch[0]["acceptedTransactions"].append(registered)
                elif case == "wrong-sibling":
                    other = next(k for k in self.fee["ids"] if k != self.fee["selected"])
                    batch[-1]["acceptedTransactions"][0] = self.data["tip-" + other + ".gz"]["transactions"][0]
                else:
                    source["inputs"][0]["verboseData"]["utxoEntry"]["amount"] += 1
                with self.assertRaises(ValueError):
                    reconcile(self.reports, self.data, window)

    def test_maturity_registration_cannot_be_shifted_to_its_parent(self):
        data = deepcopy(self.data)
        page = data["inclusions.json"][1]
        page[-1]["acceptingBlockHash"] = page[-2]["acceptingBlockHash"]
        with self.assertRaises(ValueError):
            reconcile(self.reports, data, self.window)
