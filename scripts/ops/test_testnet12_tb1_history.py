from copy import deepcopy
import json
from pathlib import Path
import unittest

from testnet12_tb1_history import IDENTITY, project


class RelativeHistoryTests(unittest.TestCase):
    def setUp(self):
        path = Path(__file__).resolve().parents[2]/"docs/evidence/palw/testnet12-fence-30835-rc1/shared-301.json"
        report = json.loads(path.read_bytes())
        pt = report["captures"][-1]["point"]
        self.report = dict(observation=dict(point=pt), native=dict(copies=3, parent=pt["block"],
                           sharedSeats=report["sharedSeatsAtLastParent"]))
        self.rows = [[pt["block"] if i == 0 else f"{i:0128x}", pt["blue"]-i, pt["daa"]-i//3, 100000000-i*30000]
                     for i in range(961)]
        self.peers = [dict(who=dict(IDENTITY, peer=str(i+1)), data=self.rows) for i in range(3)]

    def test_full_trace_and_suffix(self):
        a = project(self.report, self.peers)
        self.assertEqual(a["firstHold"], {"timingOnly": 169})
        self.assertEqual(a["incomplete"], 792)
        self.assertEqual(a["increments"]["longestUnitBlueRun"], 960)
        self.assertFalse(a["actualDuties"])
        self.assertEqual(a["vss"]["both"], 393)

    def test_stretch_is_diagnostic(self):
        a = project(self.report, self.peers, stretch_percent=115)
        self.assertFalse(a["matchesNativeTestWindows"])
        self.assertEqual(a["horizonDaa"], 303)
        with self.assertRaises(ValueError):
            project(self.report, self.peers, stretch_percent=0)

    def test_missing_scores(self):
        del self.rows[430]
        a = project(self.report, self.peers)
        self.assertEqual(a["skippedBlue"], 1)
        self.assertGreater(a["firstHold"]["skippedBlue"], 0)

    def test_daa_advances_too_fast(self):
        for i, r in enumerate(self.rows):
            r[2] = self.rows[0][2]-i
        a = project(self.report, self.peers)
        self.assertNotIn("timingOnly", a["firstHold"])
        self.assertEqual(a["firstHold"]["noJointReady"], a["complete"])

    def test_input_refusals(self):
        for case in ["same", "missing", "diff", "tip", "repeat", "blue", "daa", "short", "profile", "mass"]:
            with self.subTest(case=case):
                s, report = deepcopy(self.peers), deepcopy(self.report)
                shared = s[0]["data"]
                if case == "same":
                    s[1]["who"] = s[0]["who"]
                elif case == "missing":
                    s.pop()
                elif case == "diff":
                    s[2]["data"] = deepcopy(self.rows)
                    s[2]["data"][4][3] += 1
                elif case == "tip":
                    shared[0][0] = "01"*64
                elif case == "repeat":
                    shared[7][0] = shared[8][0]
                elif case == "blue":
                    shared[8][1] += 1
                elif case == "daa":
                    shared[8][2] += 12
                elif case == "short":
                    del shared[300:]
                elif case == "profile":
                    s[0]["who"]["params"] = "00"*32
                elif case == "mass":
                    report["native"]["sharedSeats"]["preview"]["partition"][0] += 1
                with self.assertRaises(ValueError):
                    project(report, s)
