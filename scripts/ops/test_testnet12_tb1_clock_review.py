import unittest
from copy import deepcopy

from testnet12_tb1_history import double_blue_preview, paid_closes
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
        # EXEC close at row 392, PANEL close at 410, release at 414, freeze at 415, publication
        # at 417. Observation at 418, vote at 419, approval observed at 420, Final at 421 (DAA 210).
        for width, fits in ((13, 0), (14, 1), (16, 1)):
            self.preview["paidLimits"]["finalDaa"] = width
            result = replay_clock(self.preview, self.rows)
            self.assertEqual(result["firstHold"], dict(timingOnly=1))
            paid = result["paidTiming"]
            self.assertEqual(paid["withinWidthIfOpenAtClose"], fits)
            self.assertEqual(paid["minerHeaderRoomMs"]["min"], 9000)
            if fits:
                self.assertEqual(paid["panelReplayHeaderRoomMs"]["min"], 1000*(1+2*(width-14)))
            else:
                self.assertIsNone(paid["panelReplayHeaderRoomMs"])
            self.assertNotIn("traceSha256", result)

    def test_incompatible_limits(self):
        self.preview["paidLimits"]["panelCanOpenByLatestFinal"] = False
        with self.assertRaisesRegex(ValueError, "funding bounds"):
            replay_clock(self.preview, self.rows)

    def test_independent_closes_do_not_substitute_missing_vss_or_panel(self):
        rows = [r for r in self.rows if r[1] != 32]
        self.assertEqual(replay_clock(self.preview, rows)["firstHold"], {"skippedBlue": 1})
        check = paid_closes(self.preview, rows, 1)
        self.assertEqual((check["exactExecAndPanel"], check["pairedOriginalRoom"]), (1, 1))
        self.assertFalse(check["recoveryProven"])
        rows = [r for r in rows if r[1] != 410]
        check = paid_closes(self.preview, rows, 1)
        self.assertEqual((check["exactExec"], check["exactPanel"], check["pairedOriginalRoom"]), (1, 0, 0))
        self.assertIsNone(check["execToPanelHeaders"])

    def test_fast_blue_exposes_two_distinct_daa_conflicts(self):
        rows = [[None, i, i//4, i*1000] for i in reversed(range(1377))]
        check = paid_closes(self.preview, rows, 1)
        self.assertEqual(check["pairedPanelBeforeExecRelease"], 1)
        self.assertEqual(check["execFinalBeforePanelRelease"], 1)
        self.assertEqual(check["signedFinalMinusPanelRelease"]["max"], 98 + 16 - 207)
        self.assertEqual(check["lastFreezeMinusExecRelease"]["max"], 101 - 198)
        self.assertEqual(check["pairedOriginalRoom"], 0)

    def test_nine_headers_and_inclusive_final_are_necessary_not_sufficient(self):
        self.preview["paidLimits"]["finalDaa"] = 11
        # Leave nine selected intervals and an a+4 freeze whose parent is still too early.
        rows = [r for r in self.rows if r[1] not in range(397, 406)]
        check = paid_closes(self.preview, rows, 1)
        self.assertEqual(check["execFinalBeforePanelRelease"], 0)
        self.assertEqual(check["lastFreezeMinusExecRelease"]["min"], 0)
        self.assertEqual((check["pairedTooFewHeaders"], check["pairedOriginalRoom"]), (0, 0))
        self.assertEqual(check["lastVoteParentMinusExecRelease"]["min"], -1)
        check = paid_closes(self.preview, [r for r in rows if r[1] != 406], 1)
        self.assertEqual((check["pairedTooFewHeaders"], check["pairedOriginalRoom"]), (1, 0))
        self.assertIsNone(check["lastFreezeMinusExecRelease"])

    def test_double_blue_never_extends_signed_deadlines(self):
        wide = deepcopy(self.preview)
        for row in wide["relativeRounds"].values():
            row["vssAndFreezeBlue"] = [2*n for n in row["vssAndFreezeBlue"]]
        shared = dict(paidPreview=self.preview, doubleBluePreview=wide)
        self.assertEqual(double_blue_preview(shared), wide)
        wide["relativeRounds"]["PANEL"]["deadlineExclusiveDaa"] += 1
        with self.assertRaisesRegex(ValueError, "other terms"):
            double_blue_preview(shared)

    def test_independent_deadlines_do_not_credit_missing_role_or_late_final(self):
        rows = [r for r in self.rows if r[1] != 608]
        for limit, fits in [(13, 0), (14, 1)]:
            self.preview["paidLimits"]["finalDaa"] = limit
            check = paid_closes(self.preview, rows, 1)
            self.assertEqual(check["pairedRoomAndEarliestFinal"], fits)
            self.assertEqual(check["withRolePublication"], 0)
            self.assertEqual(paid_closes(self.preview, self.rows, 1)["withRolePublication"], fits)
