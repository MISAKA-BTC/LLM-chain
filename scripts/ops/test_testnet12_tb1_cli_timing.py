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

    def test_measured_worker_costs_preserve_slot_and_time_limits(self):
        report = timing.smol_final_slots()
        self.assertEqual(report, timing.read(timing.E/"tb1-smol-slots-623.json"))
        mac = report["mac"]
        self.assertEqual((mac["minerMs"], mac["replayMs"]), (11157, 13500))
        baseline = timing.observed_final_slots()
        for original, measured, slower in zip(baseline["cases"], mac["cases"], report["sensitivity"]["cases"], strict=True):
            for key in ("occupied", "empty"):
                self.assertLessEqual(slower[key].get("timingOnly", 0), measured[key].get("timingOnly", 0))
                self.assertLessEqual(measured[key].get("timingOnly", 0), original[key].get("timingOnly", 0))
                for case in (measured, slower):
                    self.assertEqual(sum(v for k,v in case[key].items() if k not in ("total", "execCloseToFinalMs")), 284)
                    self.assertEqual(case[key]["execCloseToFinalMs"]["within600s"], 0)
        self.assertEqual([c["occupied"].get("timingOnly", 0) for c in mac["cases"]], [0, 0, 0, 85, 167, 203, 217])
        for invalid in (-1, True, 1.5):
            self.assertRaises(ValueError, timing.observed_final_slots, miner_ms=invalid)
            self.assertRaises(ValueError, timing.observed_final_slots, replay_ms=invalid)

    def test_rolling_smol_upper_bounds(self):
        report = timing.smol_rolling_slots()
        self.assertEqual(report, timing.read(timing.E/"tb1-smol-rolling-632.json"))
        for cases in report["cases"].values():
            for before, after in zip(cases["order"], cases["mac"], strict=True):
                self.assertTrue(all(0 < after[k] <= v for k, v in before.items()))
            self.assertLess(cases["mac"][-1]["calendars"], cases["order"][-1]["calendars"])
