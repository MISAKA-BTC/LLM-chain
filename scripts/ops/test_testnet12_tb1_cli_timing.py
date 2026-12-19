from unittest import TestCase

import testnet12_tb1_cli_timing as timing


class ObservedFinalSlots(TestCase):
    def test_only_complete_real_windows_with_unchanged_occupancy(self):
        report = timing.observed_final_slots()
        self.assertEqual(report, timing.read(timing.E/"tb1-final-slots-622.json"))
        scores = timing.read(timing.E/"tb1-rc3-room-603.json")["selectedScores"]
        eligible = sum(row[2]+16 < scores[-1][2] for row in scores)
        self.assertEqual(eligible, 284)
        for case in report["cases"]:
            for mode in ("empty", "occupied"):
                counts = case[mode]
                self.assertEqual(counts["total"], eligible)
                self.assertEqual(sum(n for k, n in counts.items() if k != "total"), eligible)
            self.assertLessEqual(case["occupied"].get("timingOnly", 0), case["empty"].get("timingOnly", 0))
        self.assertEqual([c["occupied"].get("timingOnly", 0) for c in report["cases"]], [0, 0, 0, 88, 171, 207, 217])
