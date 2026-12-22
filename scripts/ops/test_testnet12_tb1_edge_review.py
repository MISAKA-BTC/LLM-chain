from dataclasses import replace
import unittest

from testnet12_tb1_edge_review import Lane, compare_openings, project


class Review(unittest.TestCase):
    def setUp(self):
        self.lane = Lane(2, (48,16,16,16), 150, 153, 160, 110)
        self.rows = [(i+1, i, 100+i//2, 0, i) for i in range(115)]

    def run_lane(self, rows=None, *, busy=(), **kw):
        return project(self.rows if rows is None else rows, 1, replace(self.lane, **kw), [1]*4, busy=busy)

    def test_blue_jumps_do_not_replace_edges(self):
        jumped = [(i, 7*b, d, 77, p) for i,b,d,t,p in self.rows]
        self.assertEqual(self.run_lane(jumped), self.run_lane())
        self.assertEqual(self.run_lane()["phaseEdges"], [2,50,66,82,98])
        self.assertEqual(self.run_lane()["freezeEdge"], 100)
        self.assertFalse(self.run_lane()["signingAuthorized"])

    def test_stalls_and_half_open_expiry(self):
        self.assertEqual(self.run_lane(self.rows[:100])["status"], "pending")
        stalled = [(i,b,100,t,p) for i,b,d,t,p in self.rows]
        self.assertEqual(self.run_lane(stalled)["status"], "edgeLimit")
        fast = [(i,b,100+b,t,p) for i,b,d,t,p in self.rows]
        self.assertEqual(self.run_lane(fast, freeze_from_daa=198, release_daa=199, end_daa=202)["status"], "expired")
        self.assertEqual(self.run_lane(max_edges=98)["status"], "edgeLimit")

    def test_no_second_choice_or_undersized_phase(self):
        self.assertEqual(self.run_lane(busy={100})["status"], "occupiedFreeze")
        self.assertEqual(self.run_lane(phase_edges=(47,16,16,16))["status"], "stageCapacity")

    def test_invalid_receipt_reorg_repeat_and_time_reversal(self):
        for rows in (self.rows[1:], self.rows[:20]+self.rows[21:], self.rows[:20]+self.rows,
                     self.rows[:20]+[(21,20,101,0,20)]):
            with self.assertRaises(ValueError):
                self.run_lane(rows)
        with self.assertRaises(ValueError):
            self.run_lane(start_edges=True)

    def test_busy_paid_freeze_does_not_poison_role(self):
        rows = [(i+1, i*3, i//2, 0, i, 2 if i == 268 else 1, "LEGACY_HEARTBEAT") for i in range(820)]
        rates = {k:[1]*4 for k in ("EXEC","PANEL","ROLE")}
        a = compare_openings(rows, rates, [0], respect_busy=True)
        b = compare_openings(rows, rates, [0], respect_busy=False)
        self.assertEqual(a["outcomes"]["EXEC"], {"occupiedFreeze":1})
        self.assertEqual(a["outcomes"]["paidTiming"], {"noFreeze":1})
        self.assertEqual(a["outcomes"]["ROLE"], {"timingOnly":1})
        self.assertEqual(b["outcomes"]["paidTiming"], {"timingOnly":1})
        self.assertFalse(a["signingAuthorized"] or b["signingAuthorized"])

    def test_explicit_occupancy_is_anchored_to_global_selected_indices(self):
        rows = [(i+1, i*3, i//2, 0, i, 1, "LEGACY_HEARTBEAT") for i in range(820)]
        rates = {k:[1]*4 for k in ("EXEC","PANEL","ROLE")}
        a = compare_openings(rows, rates, [2,4], respect_busy=True, occupied_indices={270})
        self.assertEqual(a["outcomes"]["EXEC"], {"occupiedFreeze":1, "timingOnly":1})
        self.assertEqual(a["occupancy"], "explicitSensitivity")
        self.assertFalse(a["signingAuthorized"])
        for invalid in ({-1}, {True}, {820}, [270]):
            with self.assertRaises(ValueError):
                compare_openings(rows, rates, [2], respect_busy=True, occupied_indices=invalid)
        with self.assertRaises(ValueError):
            compare_openings(rows, rates, [2], respect_busy=False, occupied_indices=set())
