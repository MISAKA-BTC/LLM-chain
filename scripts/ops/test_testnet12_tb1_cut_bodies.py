from collections import Counter
import unittest

from testnet12_tb1_cut_bodies import ClockReplay, edges, intake, project


def trace(*scores):
    return [(str(i), n, i, i * 120000) for i, n in enumerate(scores)]


EMPTY = (0, False, True)
SIDE = (1, True, False)


class ProjectionTests(unittest.TestCase):
    def test_limit_origins_preserves_future_rejoin_and_rejects_incomplete_origins(self):
        rows = trace(0, 2, 3, 4)
        args = rows, [SIDE, EMPTY, EMPTY], [1, 3], [5, 5]
        view = project(*args, origins=1)
        self.assertEqual((view["complete"], view["projectedWithDeferral"]), (1, 1))
        self.assertEqual(project(*args, origins=0)["complete"], 0)
        for count in (-1, True, 2, 5):
            with self.assertRaises(ValueError):
                project(*args, origins=count)

    def test_exact_arrival_and_strict_crossing_are_distinct(self):
        rows = trace(0, 2, 3)
        landed = project(rows, [SIDE, EMPTY], [2, 3], [2, 3])
        self.assertEqual((landed["exactObserved"], landed["projectedWithDeferral"]), (1, 0))
        crossed = project(rows, [SIDE, EMPTY], [1, 3], [2, 3])
        self.assertEqual((crossed["exactObserved"], crossed["projectedWithDeferral"]), (0, 1))

    def test_debt_survives_consecutive_cuts_and_must_rejoin(self):
        rows = trace(0, 2, 3, 4)
        self.assertEqual(project(rows, [SIDE, EMPTY, EMPTY], [1, 2, 4], [4]*3)["projectedExact"], 1)
        self.assertEqual(project(rows[:3], [SIDE, EMPTY], [1, 2], [4]*2)["suffixPending"], 1)

    def test_do_not_credit_release_or_mixed_sides(self):
        rows = trace(0, 2, 3)
        self.assertEqual(project(rows, [SIDE, EMPTY], [1, 3], [1, 4])["releaseReached"], 1)
        self.assertEqual(project(rows, [(1, False, False), EMPTY], [1, 3], [2, 4])["mixedOrIneligible"], 1)

    def test_bad_tail_and_repeated_cut_rejected_before_scan(self):
        with self.assertRaises(ValueError):
            project(trace(0, 2, 5), [SIDE, EMPTY], [9], [9])
        with self.assertRaises(ValueError):
            project(trace(0, 1), [EMPTY], [1, 1], [2, 3])

    def test_red_side_must_also_be_inert_and_unique(self):
        rows = trace(0, 2)
        b = dict(selectedParentHash="0", mergeSetBluesHashes=["0", "a"], mergeSetRedsHashes=["r"],
                 header=dict(parentsByLevel=[["0", "a", "r"]]))
        checked = {"0": dict(heartbeat=True), "a": dict(eligible=True), "r": dict(eligible=False)}
        self.assertEqual(edges(rows, {"1": b}, checked), [(1, False, False)])
        checked["r"]["eligible"] = True
        self.assertEqual(edges(rows, {"1": b}, checked), [SIDE])
        for key in ("a", "missing"):
            with self.assertRaises(ValueError):
                edges(rows, {"1": dict(b, mergeSetRedsHashes=[key])}, checked)

    def test_clock_replay_moves_attempt_and_changes_next_parent_score(self):
        rows = trace(0, 2, 3)
        blocks = {"1": dict(mergeSetBluesHashes=["0", "a"], mergeSetRedsHashes=[]),
                  "2": dict(mergeSetBluesHashes=["1"], mergeSetRedsHashes=[]),
                  "a": dict(header=dict(blueScore=1, daaScore=0, timestamp=130000))}
        replay = ClockReplay(rows, blocks, {k: dict(heartbeat=k != "a") for k in (*blocks, "0")})
        first, second = replay.path(0, 2, {0: 1})
        cases = list(replay.cases)
        self.assertEqual(cases[first[1]][3], (130000,))
        self.assertEqual(cases[first[2]][3], ())
        self.assertEqual(cases[second[2]][3], (130000,))
        self.assertEqual(cases[second[2]][1][0][1], 1)
        with self.assertRaises(ValueError):
            replay.path(0, 1, {0: 1})

    def test_fresh_receipts_require_observation_children_even_with_a_blue_jump(self):
        def scan(panel=20, busy=(), end=33, fresh=True, jump=False):
            rows = trace(*(i if not jump or i < 10 else i+1 for i in range(end)))
            plan = dict(EXEC=dict(vssAndFreezeBlue=[1,2,3,4,5,rows[10][1]], releaseFromDaa=13, deadlineExclusiveDaa=19),
                        PANEL=dict(vssAndFreezeBlue=[1,2,3,4,5,rows[panel][1]], releaseFromDaa=22, deadlineExclusiveDaa=29))
            return intake(rows, 0, {}, plan, Counter(), {k:[1]*4 for k in plan}, 20,
                          occupied=set(busy), local_packets=True, fresh_registration=fresh)
        self.assertEqual(scan(busy=[6,7,8], jump=True, fresh=False), "timingOnly")
        self.assertEqual(scan(busy=[6,7,8], jump=True), "noJointReady")
        self.assertEqual(scan(busy=[6,7], jump=True), "timingOnly")
        self.assertEqual(scan(panel=19), "noIntakeRoom")
        self.assertEqual(scan(busy=[18]), "noIntakeRoom")
        self.assertEqual(scan(busy=[20]), "occupiedPanelClose")
        self.assertEqual(scan(end=31), "incompleteTail")
        self.assertEqual(scan(end=32), "timingOnly")

    def test_optimistic_publication_requires_the_final_child_and_original(self):
        plan = dict(EXEC=dict(vssAndFreezeBlue=[1, 2, 3, 4, 5, 10], releaseFromDaa=13, deadlineExclusiveDaa=19),
                    PANEL=dict(vssAndFreezeBlue=[1, 2, 3, 4, 5, 19], releaseFromDaa=22, deadlineExclusiveDaa=29))
        def run(n, width):
            return intake(trace(*range(n)), 0, {}, plan, Counter(), {k: [1]*4 for k in plan}, width)
        self.assertEqual(run(30, 19), "timingOnly")
        self.assertEqual(run(29, 19), "incompleteTail")
        self.assertEqual(run(30, 18), "lateFinal")
        def busy(*occupied):
            return intake(trace(*range(31)), 0, {}, plan, Counter(), {k: [1]*4 for k in plan}, 19,
                          occupied=set(occupied))
        self.assertEqual(busy(6, 7, 8, 9), "noJointReady")
        self.assertEqual(busy(14), "noIntakeRoom")
        self.assertEqual(busy(23), "lateFinal")
        self.assertEqual(busy(6, 7, 8, 15, 16, 24, 25), "timingOnly")
        # Publication 25, selected observations 26 and 28, packet slots 27 and 29.
        for occupied, expected in [({26, 28}, "timingOnly"), ({27}, "lateFinal"), ({29}, "lateFinal"),
                                   ({27, 30}, "lateFinal")]:
            with self.subTest(occupied=occupied):
                self.assertEqual(intake(trace(*range(31)), 0, {}, plan, Counter(), {k: [1]*4 for k in plan},
                                        19, occupied=occupied, local_packets=True), expected)
                self.assertEqual(busy(*occupied), "timingOnly")
        plan["EXEC"]["releaseFromDaa"] = 14
        self.assertEqual(run(29, 18), "noIntakeRoom")
        plan["EXEC"]["releaseFromDaa"] = 20
        self.assertEqual(run(29, 18), "panelBeforeExecRelease")
