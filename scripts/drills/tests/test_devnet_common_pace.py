import unittest
from devnet_common_pace import measure


def sweep(n, block):
    return [[n*500_000_000+i, n*500_000_000+i+5, block, True] for i in range(8)]


PATH = [dict(sink=str(i), blue=i*3, daa=i//2, parent=str(i-1), parents=[str(i-1)], algo=8) for i in range(6)]


class CommonPace(unittest.TestCase):
    def test_links_are_not_blue_deltas(self):
        stats = measure([sweep(n, k) for n, k in enumerate("00023")], PATH)
        self.assertEqual(stats["selectedLinks"], 3)
        self.assertEqual(stats["algorithms"], {8: 3})
        self.assertEqual(stats["daaAdvance"], 1)
        self.assertEqual(stats["selectedLinksPerSecond"], 1.5)
        self.assertEqual(stats["longestObservedStationarySeconds"], 1)
        self.assertEqual(stats["execTarget"], "not_checked")

    def test_break_observation(self):
        cases = [sweep(2, tip) for tip in "X222"]
        cases[1][7][3] = False
        cases[2][7][2] = "3"
        cases[3][7][1] += 300_000_000
        for bad in cases:
            result = measure([sweep(0, "0"), sweep(1, "1"), bad, sweep(3, "3"),
                              sweep(6, "4"), sweep(7, "4")], PATH)
            self.assertEqual(result["selectedLinks"], 1)
            self.assertEqual(result["coveredSeconds"], 1)
            self.assertEqual(result["excluded"]["sampling_gap"], 1)

    def test_bad_cut(self):
        for rows in ([sweep(0, "1"), sweep(1, "0")], [sweep(0, "0"), sweep(0, "0")],
                     [sweep(0, "0"), sweep(1, "1")[:7]], [sweep(0, "0")]):
            with self.assertRaises(ValueError):
                measure(rows, PATH)
