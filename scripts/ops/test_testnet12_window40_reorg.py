"""Set T12_EPOCH_ROOT to the directory containing window40."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

import testnet12_window40_reorg as audit


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "external window40 observations required")
class ReorgObservations(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = audit.load(Path(os.environ["T12_EPOCH_ROOT"]))
        cls.obs = cls.data["reorg.json"]

    def changed(self, name):
        data = self.data.copy()
        data[name] = deepcopy(data[name])
        return data

    def test_observed_deltas_are_not_restart_or_state_reconstruction(self):
        result = audit.verify(self.data)
        self.assertEqual(result["peers"], 4)
        self.assertEqual(result["removed"], [self.obs["old"]])
        self.assertEqual(result["added"], self.obs["path"])
        groups = result["accepted_by_block"]
        self.assertEqual(list(map(len, groups)), [1, 2, 1])
        self.assertEqual([tx for batch in groups for tx in batch], self.obs["ids"])
        self.assertEqual(groups[1][0], self.obs["newCoin"])
        self.assertNotIn(self.obs["oldCoin"], self.obs["ids"])
        roots = result["header_commitments"]
        for key in ("utxo", "palw"):
            self.assertEqual(roots[1][key], roots[2][key])
        self.assertEqual(roots[-1]["palw"], self.obs["root"])
        for flag in ("utxo_set_reconstructed", "palw_state_replayed", "restart_verified", "ledger_undo_redo_verified"):
            self.assertFalse(result[flag])

    def test_not_found_is_not_an_empty_delta(self):
        data = self.changed("again40.json")
        rows = data["again40.json"]["b"]["rows"]
        rows[self.obs["new"]] = rows[self.obs["old"]]
        with self.assertRaisesRegex(ValueError, "missing header"):
            audit.verify(data)

    def test_replacement_must_remove_old_and_keep_receipt_grouping(self):
        for change in ("removed", "group", "duplicate", "order"):
            with self.subTest(change=change):
                data = self.changed("settled40.json")
                row = data["settled40.json"]["c"]["rows"][self.obs["old"]]
                groups = row["acceptedTransactionIds"]
                if change == "removed":
                    row["removedChainBlockHashes"].clear()
                elif change == "group":
                    groups[0]["acceptedTransactionIds"].append(groups[1]["acceptedTransactionIds"].pop(0))
                elif change == "duplicate":
                    groups[1]["acceptedTransactionIds"][0] = self.obs["oldCoin"]
                else:
                    groups[1]["acceptedTransactionIds"].reverse()
                with self.assertRaisesRegex(ValueError, "virtual chain delta"):
                    audit.verify(data)

    def test_sorted_merkle_leaves_do_not_determine_rpc_order(self):
        mid = self.obs["path"][1]
        parent = self.data["branches40.json"]["a"]["pairs"][self.obs["new"]]["header"]["acceptedIdMerkleRoot"]
        expected = self.data["last40.json"]["a"]["pairs"][mid]["header"]["acceptedIdMerkleRoot"]
        ids = self.obs["ids"][1:3]
        self.assertEqual(audit.accepted_root(parent, ids[::-1]), expected)
        self.assertNotEqual(audit.accepted_root(parent, [self.obs["oldCoin"], ids[1]]), expected)

    def test_peer_agreement_cannot_replace_recalculation(self):
        data = self.changed("last40.json")
        for report in data["last40.json"].values():
            report["pairs"][self.obs["path"][1]]["header"]["acceptedIdMerkleRoot"] = "0"*128
        with self.assertRaisesRegex(ValueError, "wrong accepted root"):
            audit.verify(data)

    def test_unequal_sibling_commitments_and_wrong_terminal_root(self):
        for field in ("utxoCommitment", "palwStateRoot"):
            data = self.changed("branches40.json")
            for peer in data["branches40.json"].values():
                peer["pairs"][self.obs["old"]]["header"][field] = "0"*128
            with self.assertRaisesRegex(ValueError, "sibling commitments"):
                audit.verify(data)
        data = self.changed("reorg.json")
        data["reorg.json"]["root"] = data["branches40.json"]["a"]["pairs"][self.obs["old"]]["header"]["palwStateRoot"]
        with self.assertRaisesRegex(ValueError, "terminal PALW"):
            audit.verify(data)

    def test_different_anchor_page_tip_and_monitoring_gap(self):
        data = self.changed("anchor.json")
        data["anchor.json"]["b"]["pages"][-1][-1] = self.obs["new"]
        with self.assertRaisesRegex(ValueError, "extra page tip"):
            audit.verify(data)
        data = self.changed("precise-17h.json")
        data["precise-17h.json"]["b"]["watch"]["gaps"] = 0
        with self.assertRaisesRegex(ValueError, "monitoring window"):
            audit.verify(data)


if __name__ == "__main__":
    unittest.main()
