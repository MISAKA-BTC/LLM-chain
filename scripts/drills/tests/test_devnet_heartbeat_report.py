import copy
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from devnet_heartbeat_report import audit


def h(i):
    return f"{i:0128x}"


class Startup(unittest.TestCase):
    def setUp(self):
        build = dict(sourceCommit="a"*40, privateIntegrationClock=True)
        self.after = dict(build=build, network="devnet-1", genesis=h(1), tb1Generation=dict(id=h(9)))
        before = dict(blue=0, daa=0, virtual=0, sink=h(1), timestamp=5)
        first = dict(blue=1, daa=0, virtual=1, sink=h(2), timestamp=7, algo=8, transactions=1, parent=h(1), parents=[h(1)])
        last = dict(blue=2, daa=1, virtual=1, sink=h(3), timestamp=8, algo=8, transactions=1, parent=h(2), parents=[h(2)])
        self.events = [
            dict(commit="a"*40, genesis=h(1), peers=list("abcd"), privateClock=True, publicMeasurement=False,
                 targetDaa=0, maxBlocks=1, rulesId=h(9)),
            dict(initial=before, importEpochs=[0]*4, whenNs=1, requestedMs=5),
            dict(clockAcknowledged=4, permittedParent=h(1), virtualDaa=0, requestedMs=6, whenNs=2),
            dict(startupAttempt=dict(genesis=h(1)), whenNs=3),
            dict(clockAcknowledged=4, permittedParent=h(1), virtualDaa=0, requestedMs=7, whenNs=4),
            dict(child=first, requestedMs=7, whenNs=5),
            dict(final=dict(selected=copy.deepcopy(first), matchingSyncedPeers=4, blocks=1,
                            privateClock=True, publicMeasurement=False), whenNs=6),
            dict(child=last, requestedMs=7, whenNs=7),
        ]
        cut = dict(matchingPeers=4, selected=h(3), virtualParents=[h(3)], blue=2, daa=1, virtualDaa=1)
        self.opening = dict(point=copy.deepcopy(last), observations=dict(cut=cut))

    def test_selected_child_can_arrive_without_another_clock_command(self):
        result = audit(self.after, self.events, opening=self.opening)
        self.assertEqual((result["heartbeats"], result["clockCommands"], result["withoutClockCommand"]), (2, 2, 1))
        self.assertEqual((result["daaAdvance"], result["stationaryDaa"]), (1, 1))
        self.assertEqual((result["driverElapsedNs"], result["headerElapsedMs"]), (6, 3))
        self.assertEqual(result["childIntervals"], 1)
        self.assertEqual((result["firstToLastChildHeaderMs"], result["firstToLastChildDriverNs"]), (1, 2))
        self.assertFalse(result["publicMeasurement"])

    def test_one_child_cannot_establish_an_interval(self):
        result = audit(self.after, self.events[:6], live=True)
        self.assertEqual((result["childIntervals"], result["firstToLastChildHeaderMs"],
                          result["firstToLastChildDriverNs"]), (0, 0, 0))

    def test_premine_does_not_complete_the_funding_cut(self):
        self.assertFalse(audit(self.after, self.events[:-1], live=True)["closed"])
        with self.assertRaises(ValueError):
            audit(self.after, self.events[:-1])
        with self.assertRaises(ValueError):
            audit(self.after, self.events[:-1], opening=self.opening)

    def test_refuses_mixed_or_ambiguous_history(self):
        for index, field, value in [(0,"commit","b"*40), (0,"genesis",h(3)), (0,"peers",list("aabc")),
                                    (0,"publicMeasurement",True), (2,"clockAcknowledged",3), (3,"child",{}),
                                    (4,"permittedParent",h(2)), (7,"whenNs",5), (7,"requestedMs",9)]:
            with self.subTest(index=index, field=field), self.assertRaises(ValueError):
                rows = copy.deepcopy(self.events)
                rows[index][field] = value
                audit(self.after, rows, live=True)

    def test_refuses_wrong_parent_clock_or_algo(self):
        for field, value in [("parent",h(1)), ("parents",[h(2),h(3)]), ("algo",9), ("blue",1),
                             ("sink",h(1)), ("daa",0), ("timestamp",7), ("transactions",False)]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                rows = copy.deepcopy(self.events)
                rows[-1]["child"][field] = value
                audit(self.after, rows, live=True)
