"""Synthetic fixed-Blue G1 scenarios without node, signing or database calls."""
import unittest
from pathlib import Path
from unittest.mock import patch

import testnet12_tb1_first_window as window


def capture(jump=None):
    # 309 selected edges to +155 DAA give exactly one eligible origin.
    peers = [dict(window.RC3, peer=f"p{i}", importEpoch=7) for i in range(4)]
    rows = [[f"{i+2:0128x}", 1000+i+int(jump is not None and i >= jump),
             2000+(i+1)//2, 1_000_000+i*60_000, f"{i+1:0128x}", 1, 8] for i in range(310)]
    anchors = [[[dict(peer), dict(block=r[0], blue=r[1], daa=r[2], parent=r[4]), [r[0]]]
                for peer in peers] for r in (rows[0], rows[-1])]
    return dict(trace=rows, peers=peers, anchors=anchors, diagnosticOnly=True)


class FirstWindowTests(unittest.TestCase):
    def test_fixed_windows_are_diagnostic_only(self):
        report = window.review(capture())
        self.assertEqual(report["origins"], 1)
        self.assertIs(report["diagnosticOnly"], True)
        for k in ("adopted", "signingAuthorized", "activationAllowed", "roleChecked", "reservationVerified"):
            self.assertIs(report[k], False)
        for trial in report["trials"].values():
            result = trial["conservativeHeader"]
            self.assertEqual(result, trial["ignoreOccupancy"])
            self.assertEqual(result["outcomes"], {"timingAndStageSlots": 1})
            self.assertEqual(result["headerMargins"]["approvalRoomMs"]["min"], 420_000)
            self.assertEqual(result["headerMargins"]["earliestFinalSpareDaa"]["min"], 3)

    def test_opening_checks_use_the_same_header_occupancy(self):
        for blocked, expected in (([0], "occupiedRecovery"), (range(2,33), "noBindingRoom"),
                                  (range(2,32), "headerRoomOnly"), ([85], "headerRoomOnly"),
                                  ([86], "occupiedStage"), ([101], "occupiedStage")):
            with self.subTest(blocked=blocked):
                data = capture()
                for i in blocked:
                    data["trace"][i][5] = 2
                for trial in window.review(data)["trials"].values():
                    self.assertEqual(trial["ignoreOccupancy"]["openingAfterTiming"], {"headerRoomOnly": 1})
                    occupied = trial["conservativeHeader"]
                    self.assertEqual(occupied["outcomes"], {"timingAndStageSlots": 1})
                    self.assertEqual(occupied["openingAfterTiming"], {expected: 1})

    def test_spare_only_in_separate_diagnostics_and_checks_worker_time(self):
        data = capture()
        self.assertNotIn("commonSpare3", window.review(data)["trials"])
        for rate, expected in ((1, "shortInference"), (60000, "partialMeasurementsFit")):
            for index, row in enumerate(data["trace"]):
                row[3] = 1000 + rate*index
            report = window.review(data, compare_spare=True)
            for name in ("common", "commonSpare3"):
                result = report["trials"][name]["conservativeHeader"]["afterHeaderRoom"]
                self.assertFalse(result["publicTimingConfirmed"])
                self.assertEqual(result["outcomes"], {expected: 1})
        self.assertEqual(window._trial(False)["PANEL"]["vssAndFreezeBlue"][1], 85)

    def test_fixed_blue_is_not_an_edge(self):
        for cut, affected in ((85, {"common", "split"}), (267, {"split"}), (269, {"common"})):
            with self.subTest(cut=cut):
                trials = window.review(capture(jump=cut))["trials"]
                self.assertEqual({k for k, v in trials.items()
                                  if v["ignoreOccupancy"]["outcomes"] == {"blueSkipped": 1}}, affected)

    def test_non_boundary_jump_reduces_stage_capacity(self):
        for trial in window.review(capture(jump=100))["trials"].values():
            result = trial["ignoreOccupancy"]
            self.assertEqual(result["outcomes"], {"stageCapacity": 1})
            self.assertEqual(result["shortStages"], {"PANEL.correction": 1})
            self.assertIsNone(result["headerMargins"]["approvalRoomMs"])

    def test_close_cannot_move_past_occupied_header(self):
        for offset, column, value, kind, trial in (
            (269, 5, 2, "occupiedExecClose", "common"),
            (286, 6, 9, "occupiedPanelClose", "common"),
            (267, 5, 2, "occupiedExecClose", "split"),
            (284, 6, 9, "occupiedPanelClose", "split"),
        ):
            with self.subTest(offset=offset):
                data = capture()
                data["trace"][offset][column] = value
                result = window.review(data)["trials"][trial]
                self.assertEqual(result["ignoreOccupancy"]["outcomes"], {"timingAndStageSlots": 1})
                self.assertEqual(result["conservativeHeader"]["outcomes"], {kind: 1})

    def test_release_is_strict_and_final_is_inclusive(self):
        data = capture()
        for i in range(266, 271):
            data["trace"][i][2] += 1
        for trial in window.review(data)["trials"].values():
            self.assertEqual(trial["ignoreOccupancy"]["outcomes"], {"lateClose": 1})
        for end, reason in ((302, "timingAndStageSlots"), (303, "lateFinal")):
            data = capture()
            for i in range(295, end):
                data["trace"][i][5] = 2
            result = window.review(data)["trials"]["common"]["conservativeHeader"]
            self.assertEqual(result["outcomes"], {reason: 1})
            if end == 302:
                self.assertEqual(result["headerMargins"]["earliestFinalSpareDaa"]["min"], 0)

    def test_bad_trace_or_peer_pin_fails(self):
        for field, value in ((1, 1000), (2, 2040), (3, 0), (4, "1"*128), (5, True)):
            with self.subTest(field=field), self.assertRaises(ValueError):
                data = capture()
                data["trace"][1][field] = value
                window.review(data)
        data = capture()
        data["anchors"][1][2][1]["daa"] += 1
        with self.assertRaises(ValueError):
            window.review(data)
        data = capture()
        data["peers"][0]["peer"] = "p1"
        with self.assertRaises(ValueError):
            window.review(data)

    def test_short_tail_fails(self):
        data = capture()
        data["trace"][-1][2] -= 1
        for _, point, _ in data["anchors"][-1]:
            point["daa"] -= 1
        with self.assertRaisesRegex(ValueError, "not enough"):
            window.review(data)

    def test_wrong_digest_rejected_before_parsing(self):
        with patch("sys.argv", ["review", str(Path(__file__)), "--sha256", "0"*64]):
            with self.assertRaisesRegex(ValueError, "different captured history"):
                window.main()


if __name__ == "__main__":
    unittest.main()
