import unittest

from testnet12_tb1_edge_chain import replay_origin


class EdgeChainTests(unittest.TestCase):
    def setUp(self):
        self.rows = [(i+1, i*3, i//2, 0, i) for i in range(4000)]
        self.rates = {k:[1]*4 for k in ("EXEC","PANEL","ROLE")}

    def audit(self, busy=(), rows=None):
        return replay_origin(self.rows if rows is None else rows, self.rates, 0, set(busy), [2,1,4,2,1,4])

    def test_handover_child_and_calendar_never_drift(self):
        r = self.audit(range(632,638))
        self.assertEqual(r["roleThrough"], 6)
        self.assertEqual(r["stages"][1]["anchor"], 639)
        self.assertEqual(r["stages"][1]["startDaa"], 316)
        self.assertEqual(r["stages"][1]["EXECClose"], 900)
        self.assertTrue(r["allPaidTiming"])
        self.assertFalse(r["admissionProven"] or r["signingAuthorized"])

    def test_paid_miss_is_not_retried_and_does_not_steal_role(self):
        r = self.audit([900])
        self.assertEqual(r["roleThrough"], 6)
        self.assertEqual(r["stages"][1]["EXEC"], "occupiedFreeze")
        self.assertFalse(r["allPaidTiming"])

    def test_expired_cho_is_not_reanchored(self):
        r = self.audit(range(632,640))
        self.assertEqual(r["roleThrough"], 0)
        self.assertEqual(r["stages"][0]["role"], "expiredStart")

    def test_no_success_without_observing_child_or_connected_path(self):
        self.assertEqual(self.audit(rows=self.rows[:633])["roleThrough"], 0)
        with self.assertRaises(ValueError):
            self.audit(rows=self.rows[:940]+self.rows[941:])

    def test_no_roles_after_lost_role_freeze(self):
        r = self.audit([564])
        self.assertEqual(r["roleThrough"], 0)
        self.assertEqual(r["stages"][0]["role"], "occupiedFreeze")


class PressureTests(unittest.TestCase):
    def test_equal_limit_is_not_an_overrun_and_each_axis_is_checked(self):
        from testnet12_tb1_edge_chain import mass_pressure
        trace = [("a", 1, 0, 0, "b", 3, "REAL")]
        bodies = [dict(index=0, block="a", lifecycleTags=["x", "y"])]
        row = dict(block="a", daa=0, lifecycle=2, txs=[["c",0,3,5,5], ["d",0,1,2,2]])
        def run(extra=(0,0), meter=None):
            return mass_pressure(trace, bodies, iter([dict(limit=10), row] if meter is None else meter),
                                 (6,3), extra)
        self.assertEqual(run(), set())
        for extra in [(1,0), (0,1)]:
            self.assertEqual(run(extra), {0})
        for malformed in ([], [dict(limit=10)], [dict(limit=10), dict(row, block="b")],
                          [dict(limit=10), row, row], [dict(limit=10), dict(row, txs=[]) ]):
            with self.assertRaises(ValueError):
                run(meter=malformed)
        with self.assertRaises(ValueError):
            run((-1,0))


class ProjectionTests(unittest.TestCase):
    def test_stale_anchor_incomplete_history_and_storage_overlap(self):
        from testnet12_tb1_edge_chain import reservation_overlap
        from testnet12_tb1_generation_calendar import g
        profile = g.preview.inputs()[2]
        rows = [(i+1, i*2, i//2, 0, i) for i in range(4000)]
        rates = {k:[1]*4 for k in ("EXEC","PANEL","ROLE")}
        stages = replay_origin(rows, rates, 0, set(), [2,1,4,2,1,4])["stages"]
        self.assertIsNone(reservation_overlap(rows, stages, profile, 144)[0])
        self.assertEqual(reservation_overlap(rows, stages, dict(profile, maxOpenAssignments=1), 144)[0], 2)
        for bad in (dict(anchor=631), dict(PANELClose=917), dict(paid="noFreeze")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                reservation_overlap(rows, [stages[0], dict(stages[1], **bad)], profile, 144)

    def test_half_open_windows_count_both_axes_and_protect_court(self):
        from testnet12_tb1_edge_chain import close_pressure
        trace = [(i+1, i*2, i, 0, i, 2 if i == 2 else 1) for i in range(4)]
        stages = [dict(PANELClose=2, EXECClose=1, ROLEClose=3)]
        axes = [([(2,4,[3,3]), (4,5,[1,2])], [(2,3,[2,1])])]
        with self.assertRaises(ValueError):
            close_pressure(trace, stages, axes, {}, 10)
        measured = {2:(7,7,7)}
        self.assertFalse(close_pressure(trace, stages, axes, measured, 10))
        hit, = close_pressure(trace, stages, axes, measured, 10, (0,1))
        self.assertEqual((hit["purpose"], hit["mass"]), ("PANEL", [10,11]))
