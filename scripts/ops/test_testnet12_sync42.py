"""T12-RPC-026. Set T12_EPOCH_ROOT to the parent of sync42 and window40."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_sync42 import apply_delta, load, prefix_length, reconcile


class SyncRules(unittest.TestCase):
    def test_positive_threshold_is_strict_and_zero_does_not_trim(self):
        blues = [125581, 125583, 125584, 125585, 125588, 125589, 125592, 125594]
        self.assertEqual([prefix_length(blues, 125594, n) for n in (0, 10, 11, 12, 13)], [8, 2, 1, 1, 0])
        self.assertEqual(prefix_length([12, 13], 10, 1), 0)

    def test_remove_from_tip_before_appending_and_keep_ancestor_on_empty_addition(self):
        chain = ["parent", "old", "old-tip"]
        self.assertEqual(apply_delta(chain, ["old-tip", "old"], []), ["parent"])
        self.assertEqual(apply_delta(chain, ["old-tip", "old"], ["new", "next"]), ["parent", "new", "next"])
        with self.assertRaisesRegex(ValueError, "removal order"):
            apply_delta(chain, ["old", "old-tip"], ["new"])


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires public sync42 and window40 observations")
class Sync42(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = load(Path(os.environ["T12_EPOCH_ROOT"]))

    def changed(self, name):
        return {**self.data, name: deepcopy(self.data[name])}

    def test_boundary_and_two_distinct_restart_cursors(self):
        result = reconcile(self.data)
        rows = result["boundaries"]
        self.assertEqual(result["peers"], 4)
        self.assertEqual([r["minConfirmationCount"] for r in rows], [0, 10, 11, 12])
        self.assertEqual([r["added"] for r in rows], [8, 2, 1, 1])
        self.assertEqual([r["returnedTail"][:8] for r in rows], ["c46ed9b3", "23ba23cc", "9755c3bd", "9755c3bd"])
        self.assertEqual(set(result["resumedFrom"]), {r["returnedTail"] for r in rows[1:]})
        self.assertEqual(result["removedFirst"], [self.data["fork"]["old"]])
        self.assertEqual(result["joinedSuffixBlocks"], 9)
        self.assertEqual(result["acceptedIds"], 11)
        for key in ("settlementVerified", "candidateNodeVerified", "continuationBodiesVerified", "multiRemovalObserved"):
            self.assertFalse(result[key])

    def test_equal_blue_distance_must_exclude_target_even_when_versions_agree(self):
        data = {**self.data, "v2-11.gz": self.data["v2-10.gz"]}
        with self.assertRaisesRegex(ValueError, "V1/V2 boundary"):
            reconcile(data)

    def test_remove_old_even_when_trimmed_and_preserve_receipt_order(self):
        for version in (0, 1):
            data = self.changed("v2-12.gz")
            data["v2-12.gz"][version]["removedChainBlockHashes"].clear()
            with self.assertRaisesRegex(ValueError, "V1/V2 boundary"):
                reconcile(data)
        data = self.changed("v2-10.gz")
        data["v2-10.gz"][1]["acceptedTransactionIds"][1]["acceptedTransactionIds"].reverse()
        with self.assertRaisesRegex(ValueError, "V1/V2 boundary"):
            reconcile(data)

    def test_peer_report_cannot_override_original_transactions(self):
        data = self.changed("fleet.json")
        data["fleet.json"]["c"]["probes"][0]["hashes"][1] = "0" * 64
        with self.assertRaisesRegex(ValueError, "peer boundary"):
            reconcile(data)

    def test_resume_rejects_sink_cursor_repeated_removal_gaps_and_mixed_receipts(self):
        for error in ("sink", "removed", "skip", "repeat", "digest", "advanced", "unstable"):
            with self.subTest(error=error):
                data = self.changed("continued.json")
                view = data["continued.json"]["d"]
                row = view["out"][0]
                if error == "sink":
                    row["cursor"] = data["fleet.json"]["d"]["last"]
                elif error == "removed":
                    row["removed"].append(data["fork"]["old"])
                elif error == "skip":
                    row["added"].pop(0)
                elif error == "repeat":
                    row["added"].insert(0, row["cursor"])
                elif error == "digest":
                    row["hashes"].reverse()
                elif error == "advanced":
                    row["hashes"][-1] = "0" * 64
                else:
                    view["end"] = data["fleet.json"]["d"]["last"]
                with self.assertRaises(ValueError):
                    reconcile(data)
