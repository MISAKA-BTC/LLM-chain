from copy import deepcopy
import unittest

from testnet12_tb1_cut_gaps import BEAT, first_missing, route_counts


class MissingCuts(unittest.TestCase):
    def setUp(self):
        self.trace = [[str(n), n, n, 0] for n in (1, 2, 5, 6, 7)]
        self.blocks = {
            "5": dict(selectedParentHash="2", mergeSetBluesHashes=["2", "a", "b"], mergeSetRedsHashes=["red"]),
            "a": dict(isChainBlock=False, blockKind=BEAT),
            "b": dict(isChainBlock=False, blockKind="FALLBACK", header=dict(palwCommitment=[0]*262 + [3, 0, 0, 0])),
        }

    def check(self, offsets, start, count):
        return first_missing(self.trace, self.blocks, offsets, start, count)

    def test_two_missing_scores_on_one_mixed_edge_do_not_implicate_one_owner(self):
        result = self.check({2, 3}, 0, 2)
        self.assertEqual(result["distinctJumpEdges"], 1)
        self.assertEqual(result["firstMissing"], [dict(blueOffset=2, count=2)])
        self.assertEqual(result["edgeGroups"], [dict(labels=["FALLBACK/" + "00"*64 + ":3", BEAT], count=2)])
        self.assertEqual(result["exactAll"], 0)

    def test_suffix_and_first_missing_are_not_conflated(self):
        self.assertEqual(self.check({1, 2}, 0, 1)["firstMissing"], [dict(blueOffset=2, count=1)])
        self.assertEqual(self.check({1, 2}, 2, 1)["exactAll"], 1)
        self.assertEqual(self.check({1, 2}, 3, 0)["starts"], 0)
        with self.assertRaisesRegex(ValueError, "partial suffix"):
            self.check({1, 2}, 3, 1)

    def test_wrong_parent_duplicate_color_and_wrong_distance_are_rejected(self):
        for blues in [["2", "a", "a"], ["2", "b"], ["a", "2", "b"]]:
            alt = deepcopy(self.blocks)
            alt["5"]["mergeSetBluesHashes"] = blues
            with self.assertRaisesRegex(ValueError, "Blue jump"):
                first_missing(self.trace, alt, {2}, 0, 1)
        self.blocks["a"]["isChainBlock"] = True
        with self.assertRaisesRegex(ValueError, "selected block"):
            self.check({2}, 0, 1)

    def test_denials_require_the_same_attempt_and_local_submission_is_distinct(self):
        logs = {i: {"a": {"selectedMergeDenied"}, "b": {"ownDenied", "relay"}} for i in range(3)}
        logs[1]["b"].add("submit")
        logs[2]["b"].add("selectedMergeDenied")
        self.assertEqual(route_counts(["a", "b"], logs)["localProducer"], 0)
        logs[0]["a"].add("producer")
        logs[1]["a"].add("producer")
        result = route_counts(["a", "b"], logs)
        self.assertEqual(result["localProducer"], 1)
        self.assertEqual(result["allDenied"], 1)
        del logs[1]["a"]
        self.assertEqual(route_counts(["a", "b"], logs)["allDenied"], 0)
        with self.assertRaisesRegex(ValueError, "missing attempt or service"):
            route_counts(["a", "b"], {0: logs[0]})
