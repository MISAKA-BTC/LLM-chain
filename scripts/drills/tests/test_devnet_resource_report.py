from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from devnet_resource_report import aggregate, cpu_seconds


class Samples(unittest.TestCase):
    def setUp(self):
        self.fleet = {i: (str(i), 0) for i in range(8)}
        self.path = {}

    def row(self, time, blue, cpu, fork=""):
        sink = str(blue) + fork
        tip = dict(sink=sink, parent=str(blue-1), state=1, utxo=2, blue=blue,
                   daa=blue//2, virtual=blue//2+1, timestamp=blue*1000)
        self.path[sink] = dict(tip)
        nodes = [dict(pid=i, peer=str(i), epoch=0, synced=True, **tip) for i in self.fleet]
        processes = {str(i): dict(exe="misaka-rfc12-private-node", time=f"0:{cpu:02}.10",
                                  rssKiB=100) for i in self.fleet}
        return dict(monotonic=time, genesis="g", nodes=[dict(issue="stale"), *nodes], processes=processes)

    def report(self, *rows):
        return aggregate(rows, self.fleet, self.path, "g")

    def test_actual_denominator_includes_stationary(self):
        d = self.report(self.row(0, 2, 0), self.row(13, 2, 1), self.row(30, 6, 3))
        self.assertEqual((d["stationary"], d["blueAdvance"], d["daaAdvance"]), (1, 4, 2))
        self.assertEqual(d["maxCombinedRssKiB"], 800)
        self.assertAlmostEqual(d["meanNodeCores"], 24/30)

    def test_no_bridge(self):
        for field, value in (("synced", False), ("epoch", 3), ("sink", "other"),
                             ("pid", 1), ("state", 2), ("peer", "8")):
            with self.subTest(field=field):
                mid = self.row(12, 3, 1)
                mid["nodes"][1][field] = value
                d = self.report(self.row(0, 2, 0), mid, self.row(21, 4, 2))
                self.assertEqual(d["intervals"], 0)
                self.assertIsNone(d["meanNodeCores"])

    def test_gaps_restarts_and_forks(self):
        d = self.report(self.row(0, 3, 1), self.row(30, 4, 2), self.row(45, 5, 0),
                        self.row(60, 5, 2, "fork"))
        self.assertEqual(d["excludedIntervals"], dict(sampling_gap=1, cpu_reset=1, branch_change=1))
        self.assertEqual(d["coveredSeconds"], 0)

    def test_duplicate_time_and_wrong_genesis(self):
        with self.assertRaises(ValueError):
            self.report(self.row(0, 2, 0), self.row(0, 3, 1))
        with self.assertRaises(ValueError):
            self.report(dict(self.row(0, 2, 0), genesis="other"))

    def test_io_metrics_are_deltas_from_the_same_process(self):
        rows = [self.row(15*i, i, i) for i in range(5)]
        for i, row in enumerate(rows):
            for node in row["nodes"][1:]:
                node.update(birth=1, p2pRx=10*i, p2pTx=100*i, diskRead=2*i,
                            diskWrite=3*i, mass=7*i, mempool=i+2)
        rows[2]["nodes"][3]["mass"] = 1
        rows[4]["nodes"][1]["birth"] = 2
        result = self.report(*rows)
        self.assertEqual(result["excludedIntervals"], {"pid_reused": 1})
        data = result["ioAndNetwork"]
        self.assertEqual(data["seconds"], 30)
        self.assertEqual(data["maxMempoolPerNode"], 5)
        self.assertEqual(data["nodeTotals"], dict(diskRead=32, diskWrite=48,
                                                  p2pRx=160, p2pTx=1600, mass=8*7 + 7*7 + (21-1)))
        del rows[0]["nodes"][2]["p2pRx"]
        with self.assertRaises(ValueError):
            self.report(*rows)

    def test_minutes_not_hours(self):
        self.assertAlmostEqual(cpu_seconds("109:37.53"), 6577.53)
        with self.assertRaises(ValueError):
            cpu_seconds("1:64.00")
