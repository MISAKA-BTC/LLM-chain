"""Set T12_EPOCH_ROOT to the directory containing join53 and join53-extra."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_join53 import load, reconcile


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires join53 observations")
class Join53(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = load(Path(os.environ["T12_EPOCH_ROOT"]))

    def changed(self, key):
        return {**self.data, key: deepcopy(self.data[key])}

    def test_only_selected_outputs_and_virtual_to_selected_once(self):
        r = reconcile(self.data)
        self.assertEqual([r[k] for k in ("feeSources", "candidateOutputs", "present", "absent")], [5, 13, 5, 8])
        self.assertEqual([r[k] for k in ("grossSompi", "workerSompi", "differenceSompi")], [4869437, 4382495, 486942])
        self.assertEqual([r[k] for k in ("lineages", "ordinaryTransactions", "remainingSompi")], [3, 24, 294763737541])
        self.assertEqual((r["virtualAlreadyPresent"], r["acceptingDaa"]), (2, 30689))
        self.assertEqual((r["earlierBlock"][:8], r["acceptingBlock"][:8]), ("e923c20a", "70f3796b"))
        self.assertEqual((r["priorOutputs"], r["sharedOutputs"]), (11, 10))
        self.assertEqual((r["firstTailSink"][:8], r["tailSink"][:8]), ("9f07cc4e", "b16bfe9a"))
        self.assertFalse(r["tailAncestryVerified"])
        self.assertEqual([r[k] for k in ("earlierDifferenceSompi", "tailDifferenceSompi", "tailWorkerSompi")],
                         [96463, 147046, 1323416])
        self.assertFalse(r["restartVerified"] or r["reorgVerified"] or r["settlementVerified"])

    def test_equal_script_and_value_do_not_identify_selected_outpoint(self):
        d = self.changed("accounting.json")
        group = next(g for g in d["accounting.json"]["groups"].values() if len(g) == 4)
        selected = next(row for row in group if row[-1])
        other = next(row for row in group if not row[-1])
        selected[-1], other[-1] = False, True
        with self.assertRaises(ValueError):
            reconcile(d)

    def test_all_peers_repeating_a_candidate_does_not_prove_it(self):
        d = self.changed("all.json")
        for peer in d["all.json"].values():
            rows = peer["u"][0]["outpoints"]
            rows.append(rows[0].copy())
        with self.assertRaisesRegex(ValueError, "duplicate outpoint"):
            reconcile(d)

    def test_source_fee_must_come_from_selected_transaction(self):
        d = self.changed("series.gz")
        pair = next(b["acceptedTransactions"] for b in d["series.gz"]
                    if b["chainBlockHeader"]["hash"].startswith("8357a0ec"))
        pair[-1]["inputs"][0]["verboseData"]["utxoEntry"]["amount"] += 1
        with self.assertRaisesRegex(ValueError, "fee sources"):
            reconcile(d)

    def test_same_daa_cannot_swap_blocks_or_repeat_receipts(self):
        for case in ("early", "duplicate", "wrong-parent", "wrong-root"):
            d = self.changed("follow.gz")
            history, blocks = d["follow.gz"]
            old = d["ledger.json"]["pin"][0]
            if case == "early":
                history[0]["chainBlockHeader"]["hash"] = old
            elif case == "duplicate":
                history[0]["acceptedTransactions"][2] = history[0]["acceptedTransactions"][1]
            elif case == "wrong-parent":
                blocks[1]["verboseData"]["selectedParentHash"] = old
            else:
                history[0]["chainBlockHeader"]["acceptedIdMerkleRoot"] = "0" * 128
            with self.subTest(case=case), self.assertRaises(ValueError):
                reconcile(d)

    def test_virtual_outputs_and_history_are_not_additive(self):
        for name in ("parents.json", "tail.json"):
            d = self.changed(name)
            for peer in d[name].values():
                peer["u"]["outpoints"][0]["amount"] *= 2
            with self.subTest(name=name), self.assertRaises(ValueError):
                reconcile(d)

    def test_missing_prior_row_even_if_all_peers_agree(self):
        for index in (0, 5):
            d = self.changed("coins.json")
            for peer in d["coins.json"].values():
                peer["u"]["outpoints"].pop(index)
            with self.subTest(index=index), self.assertRaisesRegex(ValueError, "prior outpoint coverage"):
                reconcile(d)

    def test_prior_only_output_is_checked_against_history(self):
        d = self.changed("coins.json")
        for peer in d["coins.json"].values():
            peer["u"]["outpoints"][5]["amount"] += 1
        with self.assertRaisesRegex(ValueError, "prior-only coinbase"):
            reconcile(d)

    def test_follow_peer_identity_and_count(self):
        for key, value in (("unit", "kaspad-t12"), ("n", 1)):
            d = self.changed("follow.json")
            d["follow.json"]["b"][key] = value
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "follow-up history"):
                reconcile(d)

    def test_three_peer_tail_cannot_substitute_for_four_peer_reread(self):
        for case in ("missing", "different-output", "copied"):
            d = self.changed("first-tail.json")
            peers = d["first-tail.json"]
            if case == "missing":
                del peers["d"]
            elif case == "different-output":
                for peer in peers.values():
                    peer["u"]["outpoints"][-1]["amount"] += 1
            else:
                for key in peers:
                    peers[key] = d["tail.json"][key]
            with self.subTest(case=case), self.assertRaises(ValueError):
                reconcile(d)

    def test_earlier_source_and_known_zero_reserve(self):
        for key, value in (("known", False), ("balanceSompi", 1), ("blockHash", "0" * 128),
                           ("gross", 964638), ("outputs", [868175])):
            d = self.changed("at-30689.gz")
            obs = d["at-30689.gz"]
            row = obs["source"][0] if key in ("gross", "outputs") else obs["reserve"]["reserveBalances"][0]
            row[key] = value
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "earlier fee or known zero reserve"):
                reconcile(d)

    def test_changed_virtual_parent_or_empty_delta_with_hidden_receipt(self):
        d = self.changed("inputs.json")
        d["inputs.json"]["a"]["last"][2].pop()
        with self.assertRaises(ValueError):
            reconcile(d)
        d = self.changed("parents.gz")
        d["parents.gz"][1]["chainBlockAcceptedTransactions"].append(d["follow.gz"][0][0])
        with self.assertRaises(ValueError):
            reconcile(d)


if __name__ == "__main__":
    unittest.main()
