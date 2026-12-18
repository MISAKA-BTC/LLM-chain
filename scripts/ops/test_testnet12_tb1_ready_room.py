import unittest

from testnet12_tb1_ready_room import E, evaluate, read, scan, stage_rates


def trace(scores):
    return [[None, b, i] for i, b in enumerate(scores)]


class ReadyRoomTests(unittest.TestCase):
    def setUp(self):
        self.preview = read(E/"shared-301.json")["sharedSeatsAtLastParent"]["preview"]
        self.rates = stage_rates(self.preview["phases"]["EXEC"])
        self.assertEqual(self.rates, [1, 1, 1, 1])

    def test_ready_quorum_and_full_holder_thresholds(self):
        for width in (8, 9, 15, 16):
            cuts = [0, 1, 2, 5, 5+width]
            result = scan(trace(range(6+width)), [(cuts, self.rates)])
            self.assertEqual(result["exact"], 1)
            self.assertEqual(result["withRoom"]["minimum"], int(width >= 9))
            self.assertEqual(result["withRoom"]["oneContestedDealer"], int(width >= 16))

    def test_intermediate_cut_cannot_be_omitted_even_without_complaints(self):
        result = scan(trace([0, 1, *range(3, 21)]), [([0, 1, 2, 3, 20], self.rates)])
        self.assertEqual((result["complete"], result["exact"], result["withRoom"]["minimum"]), (1, 0, 0))

    def test_joint_projection_cannot_combine_independent_origins(self):
        rows = trace(range(14))
        windows = [([0, 1, 2, 3, 12], self.rates), ([12, 13, 14, 15, 24], self.rates)]
        self.assertEqual(scan(rows, windows)["complete"], 0)
        self.assertEqual(scan(trace(range(25)), windows)["withRoom"]["minimum"], 1)
        with self.assertRaises(ValueError):
            scan(rows, windows[:1]*2)

    def test_reveals_do_not_also_vote_consistent(self):
        result = scan(trace(range(81)), [([0, 48, 52, 64, 80], self.rates)])
        self.assertEqual(result["withRoom"]["fourContestedDealers"], 1)
        self.assertEqual(result["withRoom"]["independentMaxima"], 0)

    def test_invalid_traces_and_capacity(self):
        with self.assertRaises(ValueError):
            evaluate(trace([1, 2, 2]), self.preview)
        self.preview["phases"]["EXEC"][4][1] = 0
        with self.assertRaises(ValueError):
            stage_rates(self.preview["phases"]["EXEC"])
