import unittest
from unittest.mock import patch

import testnet12_blue_merges as merges


class Merges(unittest.TestCase):
    def setUp(self):
        self.trace = [["p", 1, 3, 10], ["q", 3, 3, 15], ["r", 4, 4, 19]]
        self.data = {}
        for k, blue, daa, time in self.trace:
            self.data[k] = dict(header=dict(blueScore=blue, daaScore=daa, timestamp=time, parentsByLevel=[[]]),
                                isChainBlock=True, blockKind=merges.BEAT, selectedParentHash="x",
                                mergeSetBluesHashes=[], mergeSetRedsHashes=[])
        self.data["q"].update(selectedParentHash="p", mergeSetBluesHashes=["p", "s"], mergeSetRedsHashes=["t"])
        self.data["r"].update(selectedParentHash="q", mergeSetBluesHashes=["q"])
        for k in ["s", "t"]:
            self.data[k] = dict(isChainBlock=False, blockKind="FALLBACK", selectedParentHash="x")

    def review(self, **options):
        # Header/hash and signature verification runs on the real three-peer capture.
        with patch.object(merges, "validate_header", side_effect=lambda k, b, *_: (b["blockKind"], None, k)):
            return merges.classify(self.data, self.trace, {}, {}, 3, **options)

    def test_unchanged_daa_can_merge(self):
        r = self.review()
        self.assertEqual(r["segments"]["earlier"], {"edges": 1, "blueDelta": 2, "blue.FALLBACK": 1, "red.FALLBACK": 1})
        self.assertEqual(r["segments"]["fromStopObservation"], {"edges": 1, "blueDelta": 1})
        self.assertEqual(r["sideBlocks"], 2)

    def test_double_count(self):
        self.data["r"]["mergeSetRedsHashes"] = ["s"]
        with self.assertRaises(ValueError):
            self.review()

    def test_overlap(self):
        self.data["q"]["mergeSetRedsHashes"] = ["s"]
        with self.assertRaises(ValueError):
            self.review()

    def test_wrong_parent(self):
        self.data["q"]["selectedParentHash"] = "s"
        with self.assertRaises(ValueError):
            self.review()

    def test_wrong_score(self):
        self.data["q"]["mergeSetBluesHashes"] = ["p"]
        with self.assertRaises(ValueError):
            self.review()

    def test_selected_as_side(self):
        self.data["q"]["mergeSetRedsHashes"] = ["r"]
        with self.assertRaises(ValueError):
            self.review()

    def test_verified_empty_red_is_accounted_but_never_an_attempt(self):
        self.data["t"].update(blockKind=merges.BEAT, header=dict(palwStateRoot="0"*128, palwCommitment=[]))
        report = self.review(quarantined_red={"t"})
        self.assertEqual(report["segments"]["earlier"]["red." + merges.BEAT], 1)
        isolated = [g for g in report["groups"] if g["model"] == "UNCOMMITTED_RED_HEARTBEAT"]
        self.assertEqual([(g["bond"], g["red"]) for g in isolated], [(None, 1)])
        self.assertEqual(report["signedAttempts"], 1)

    def test_quarantine_cannot_hide_blue_selected_or_missing_side(self):
        for key in ("s", "p", "missing"):
            if key == "s":
                self.data[key].update(blockKind=merges.BEAT, header=dict(palwStateRoot="0"*128, palwCommitment=[]))
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.review(quarantined_red={key})

    def test_quarantine_rejects_real_commitments_and_attempts(self):
        for kind, root, payload in [(merges.BEAT, "1"*128, []), (merges.BEAT, "0"*128, [1]), ("REAL", "0"*128, [])]:
            self.data["t"].update(blockKind=kind, header=dict(palwStateRoot=root, palwCommitment=payload))
            with self.subTest(kind=kind, payload=payload), self.assertRaises(ValueError):
                self.review(quarantined_red={"t"})
