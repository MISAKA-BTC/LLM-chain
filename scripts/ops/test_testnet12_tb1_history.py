from copy import deepcopy
import json
from pathlib import Path
import unittest

from testnet12_tb1_history import IDENTITY, paired_after_cut, project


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


class OrdinaryPaidWindowTests(unittest.TestCase):
    def setUp(self):
        self.rows = [[f"{i+1:0128x}", 100 + i, 300 + i, i*1000] for i in range(41)][::-1]
        self.peers = [dict(who=dict(IDENTITY, peer=str(i)), data=self.rows) for i in range(4)]
        self.point = dict(block=self.rows[0][0], blue=140, daa=340)
        self.cut = dict(afterBlock=self.rows[27][0], afterDaa=313)
        self.trial = dict(paidLimits=dict(finalDaa=20), relativeRounds={
            "EXEC": dict(vssAndFreezeBlue=[1, 2, 3, 4, 5, 6], releaseFromDaa=10, deadlineExclusiveDaa=14),
            "PANEL": dict(vssAndFreezeBlue=[7, 8, 9, 10, 11, 16], releaseFromDaa=17, deadlineExclusiveDaa=24),
            "ROLE": dict(vssAndFreezeBlue=[31, 32, 33, 34, 35, 36], releaseFromDaa=40, deadlineExclusiveDaa=48),
        })

    def run_trial(self):
        return paired_after_cut(self.peers, self.point, self.cut, {"test": self.trial})

    def test_cut_and_final_inclusive_but_not_role(self):
        result = self.run_trial()
        self.assertEqual((result["headers"], result["excludedEarlier"]), (28, 13))
        self.assertFalse(result["roleChecked"])
        self.assertEqual(result["trials"]["test"], dict(origins=1, pairedCloses=1, originalRoom=1,
                                                        earliestFinal=1, exactTwelve=1, exactTwelveAndEarliestFinal=1,
                                                        missingAtEarliestFinal=[dict(missing=0, origins=1)],
                                                        firstMissingAtEarliestFinal=[]))
        self.trial["paidLimits"]["finalDaa"] -= 1
        self.assertEqual(self.run_trial()["trials"]["test"]["earliestFinal"], 0)

    def test_missing_early_cut_does_not_hide_the_two_closes(self):
        for row in self.rows[:23]:
            row[1] += 1
        self.point["blue"] += 1
        trial = self.run_trial()["trials"]["test"]
        self.assertEqual((trial["pairedCloses"], trial["exactTwelve"]), (1, 0))
        self.assertEqual(trial["earliestFinal"], 0)
        # Missing the early cut also brings EXEC one DAA earlier. A preview
        # with release visible one parent sooner isolates the missing cut.
        self.trial["relativeRounds"]["EXEC"]["releaseFromDaa"] = 9
        trial = self.run_trial()["trials"]["test"]
        self.assertEqual(trial["missingAtEarliestFinal"], [dict(missing=1, origins=1)])
        self.assertEqual(trial["firstMissingAtEarliestFinal"], [dict(offset=5, purpose="EXEC", origins=1)])

    def test_partial_suffix_is_not_a_failed_window(self):
        self.cut = dict(afterBlock=self.rows[26][0], afterDaa=314)
        self.assertEqual(self.run_trial()["trials"]["test"], {"origins": 0})

    def test_wrong_checkpoint_daa_and_missing_peer(self):
        self.cut["afterDaa"] += 1
        with self.assertRaises(ValueError):
            self.run_trial()
        self.cut["afterDaa"] -= 1
        self.peers.pop()
        with self.assertRaises(ValueError):
            self.run_trial()
