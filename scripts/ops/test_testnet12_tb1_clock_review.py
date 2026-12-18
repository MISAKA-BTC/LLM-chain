import unittest

from testnet12_tb1_clock_review import BEAT, E, controls, read, replay_clock


class ClockReview(unittest.TestCase):
    def setUp(self):
        self.preview = read(E/"shared-301.json")["sharedSeatsAtLastParent"]["preview"]
        paid = read(E/"tb1-paid-clock-304.json")["results"]["paidPreview"]
        self.preview.update(relativeRounds=paid["rounds"], paidLimits=paid["nativeLimits"])
        self.rows = [[None, i, i//2, i*1000] for i in reversed(range(689))]
        self.rows[-2][2] = 1  # Only the first origin can reach DAA +344.

    def test_controls_keep_real_daa_and_time_without_identity(self):
        trace = [["a", 3, 7, 0], ["b", 6, 7, 1], ["c", 7, 8, 2]]
        blocks = dict(b=dict(mergeSetBluesHashes=["a", "x", "y"]), c=dict(mergeSetBluesHashes=["b"]),
                      x=dict(blockKind=BEAT), y=dict(blockKind="FALLBACK"))
        result = controls(trace, blocks)
        self.assertEqual(result["unitBlue"], [[None, 2, 8, 2], [None, 1, 7, 1], [None, 0, 7, 0]])
        self.assertEqual(result["heartbeatMergesOnly"][0], [None, 3, 8, 2])
        blocks["b"]["mergeSetBluesHashes"].pop()
        with self.assertRaises(ValueError):
            controls(trace, blocks)

    def test_inclusive_final_needs_separate_approval(self):
        # EXEC close at row 392, PANEL close at 410, freeze at 414, publication
        # at 416. Observation at 417, vote at 418, Final at 419 (DAA 209).
        for width, fits in ((12, 0), (13, 1), (16, 1)):
            self.preview["paidLimits"]["finalDaa"] = width
            result = replay_clock(self.preview, self.rows)
            self.assertEqual(result["firstHold"], dict(timingOnly=1))
            paid = result["paidTiming"]
            self.assertEqual(paid["withinWidthIfOpenAtClose"], fits)
            self.assertEqual(paid["minerHeaderRoomMs"]["min"], 10000)
            if fits:
                self.assertEqual(paid["panelReplayHeaderRoomMs"]["min"], 1000*(1+2*(width-13)))
            else:
                self.assertIsNone(paid["panelReplayHeaderRoomMs"])
            self.assertNotIn("traceSha256", result)

    def test_incompatible_limits(self):
        self.preview["paidLimits"]["panelCanOpenByLatestFinal"] = False
        with self.assertRaisesRegex(ValueError, "funding bounds"):
            replay_clock(self.preview, self.rows)
