import json
import unittest
from bisect import bisect_left
from copy import deepcopy

import testnet12_tb1_clock_limits as limits
from testnet12_tb1_cut_bodies import role_publication
from testnet12_tb1_generation import preview, repeat_scores

tb = limits.tb


def direct_witness(steps, delta, x, y, rounds):
    """No bit packing: run the ordinary edge functions on actual repeated rows."""
    base = [(None, 1, 1, 0)]
    for b, d, _ in steps:
        base.append((None, base[-1][1]+b, base[-1][2]+d, len(base)))
    rows, _, span = repeat_scores(base, 368, rounds+2)
    scores = {row[1]: i for i, row in enumerate(rows)}
    daa = [row[2] for row in rows]
    busy = {i for i in range(1, len(rows)) if steps[(i-1) % len(steps)][2]}

    def usable(pub, release):
        if pub is None:
            return False
        e = release + delta
        start = scores.get(rows[pub][1]+x)
        stop = scores.get(rows[pub][1]+y)
        if start is None or stop is None or stop-start < 9 or daa[start] >= e or not e <= daa[stop] < e+8:
            return False
        if tb.original_intake_room(rows, start, stop, e, e+7, occupied=busy, local_packets=True) is None:
            return False
        panel = tb.earliest_publication(rows, stop, e+8, e+16, len(rows), occupied=busy)
        final = tb.earliest_paid_final(rows, panel, occupied=busy)
        return final is not None and daa[final] <= daa[start]+16

    def feasible(release):
        pos = bisect_left(daa, release)
        return any(all(usable(role_publication(rows, close, release, release+32, busy, lag), release)
                       for lag in (0, 1)) for close in range(pos-4, pos))
    return any(all(feasible(first+368*g) for g in range(rounds)) for first in range(32, 32+span))


class Bounds(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = json.loads((preview.E/"tb1-calendar-1220.json").read_bytes())

    def test_five_successors_exclude_current_trial_family(self):
        r = limits.exclude(self.data)
        self.assertEqual((r["overlapCompute"], r["partitionCompute"]), (117112, 100000))
        self.assertEqual((r["vssEdges"], r["minimumBlueWidths"]["registration"]), (192, 198))
        self.assertEqual((r["earliestExecClose"], r["minimumExecRelease"]), (206, 104))
        self.assertEqual((r["minimumSeparation"], r["maximumSeparation"], r["deficit"]), (160, 157, 3))
        self.assertEqual([v["intersections"][-1]["maximum"] for v in r["gaps"].values()],
                         [128, 157, 142, 106, 87, None])
        self.assertTrue(r["excluded"])
        self.assertFalse(r["accepted"] or r["signingAuthorized"])

    def test_direct_edge_witnesses_are_only_relaxed_bounds(self):
        r = limits.exclude(self.data, rounds=4)
        self.assertFalse(r["excluded"] or r["accepted"] or r["signingAuthorized"])
        self.assertEqual(r["maximumSeparation"], 170)
        for n, delta, x in [(4, 170, 335), (5, 157, 309)]:
            for h in [*self.data["histories"].values(), dict(steps=[[1, 0, False], [1, 1, False]])]:
                mask = dict(limits.Trace(h["steps"]).survivors(8, [delta], n))[delta]
                self.assertTrue(mask & (1 << (x*limits.BLUE_STRIDE + 16)))
                self.assertTrue(direct_witness(h["steps"], delta, x, x+16, n))

    def test_guard_assumptions(self):
        for invalid in (0, 6, True):
            with self.assertRaises(ValueError):
                limits.exclude(self.data, rounds=invalid)
        for steps in ([[1, 0, False]], [[1, 0, False]]*5 + [[1, 1, False]]*5):
            with self.assertRaises(ValueError):
                limits.Trace(steps)
        data = deepcopy(self.data)
        data["histories"]["registration"]["snapshot"]["rows"] = {"bad": "bad"}
        with self.assertRaisesRegex(ValueError, "external reservations"):
            limits.exclude(data)
