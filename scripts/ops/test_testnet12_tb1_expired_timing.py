"""T12 public selected-clock regression only. No valid headers, admission or signing.
Four peers agreed on 692 hashes. One supplied the linked Blue/DAA values.
SHA256 of compact JSON rows [hash,blue,daa,parent] from 2026-12-27:
6f913223f8874116987231aad348fc08f40df3f1e78cab5ca36c3f258d5e18fc
"""
import unittest
from collections import Counter
from itertools import pairwise

from testnet12_tb1_carrier_audit import ADOPTED_STAGE_POLICY_ID, POLICY, document, reviewed_stage_policy
from testnet12_tb1_cut_bodies import intake
from testnet12_tb1_edge_review import Lane, project
from testnet12_tb1_ready_room import stage_rates

# 2 * (change in Blue - 1) + change in DAA. No wall-clock forecast.
STEPS = (
    "101010101010103010101010101010101010101010101010101010101010101010101010101010101010101010"
    "101010101010101010101010101010101010101010101010101010101010101010101010101010101010101010"
    "101010101010101010101010101010101010101010101010101010101030101010101210101010101010101010"
    "101010101010101010101010101010101010101010101010101010101010101010101010101010101010101010"
    "101010101010101010101012101010101010101010101010101010101010101010101010101010101010101010"
    "101010101010101010101010101010101010101010101010101010101010101010101010101010101010101010"
    "101010101010101010101010101010101010101010101010101010101010101010101010101010101010101010"
    "1010101010101010101010101010101010101010101010101010101010101"
)

# RFC-0006 EDGE-316 first paid pair. The fixed schedule is never shifted.
PAID = {
    "EXEC": ((135, 189, 206, 224, 240, 269), 136, 143),
    "PANEL": ((36, 85, 101, 119, 135, 286), 144, 152),
}


def outcome(rows, rates, delay=None):
    """Hypothetical windows only. No occupancy, inference or voter latency."""
    _, blue, daa, _, _ = rows[0]
    plan = {}
    scores = {row[1] - blue for row in rows}
    for name, (cuts, lo, hi) in PAID.items():
        if delay is None:
            if not set(cuts) <= scores:
                return "missingCut"
            positions = cuts
        else:
            # Four registrations plus start, then a child observing start.
            # A later observation NEVER moves the original DAA bounds or
            # changes the agreed number of edges needed by any VSS phase.
            if delay < 6 or delay >= len(rows) or rows[delay-1][2] >= daa+16:
                return "outsideEnrollment"
            widths = tuple(b-a for a, b in pairwise(cuts[:5]))
            lane = Lane(cuts[0]-6, widths, daa+lo-2, daa+lo, daa+hi, 400,
                        min_blue=tuple(blue+x for x in cuts))
            result = project(rows[delay:], rows[delay][0], lane, rates[name])
            if result["status"] != "timingOnly":
                return result["status"]
            indices = result["phaseEdges"] + [result["freezeEdge"]]
            positions = [rows[delay+i][1]-blue for i in indices]
        plan[name] = dict(vssAndFreezeBlue=positions, releaseFromDaa=lo, deadlineExclusiveDaa=hi)
    record = Counter()
    status = intake([r[:4] for r in rows], 0, {}, plan, record, rates, 16,
                    local_packets=True, fresh_registration=True)
    if status == "timingOnly" and not record["fits_independentMaxima"]:
        return "stageCapacity"
    return status


class ExpiredTiming(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        profile = document(POLICY.read_bytes())
        reviewed_stage_policy(profile, ADOPTED_STAGE_POLICY_ID, 3300)
        cls.rates = {k: stage_rates(profile["phases"][k]) for k in PAID}
        cls.rows = [(1, 139342, 36221, 0, 0)]
        for n, code in enumerate(STEPS, 1):
            _, b, d, _, _ = cls.rows[-1]
            jump, delta = divmod(int(code), 2)
            cls.rows.append((n+1, b+1+jump, d+delta, 0, n))
        cls.starts = [i for i, r in enumerate(cls.rows) if cls.rows[-1][2]-r[2] >= 155]

    def census(self, delay):
        return Counter(outcome(self.rows[i:], self.rates, delay) for i in self.starts)

    def test_actual_first_term_did_not_skip_a_cut(self):
        self.assertEqual((len(self.rows), self.rows[-1][1:3]), (692, (140037, 36567)))
        gaps = {a[1]+1 for a,b in pairwise(self.rows) if b[1] != a[1]+1}
        self.assertEqual(gaps, {139357, 139582, 139594, 139729})
        cuts = set((287, 341, 358, 375, 391, 564))
        for points, _, _ in PAID.values():
            cuts.update(points)
        self.assertTrue({139340+x for x in cuts} <= {r[1] for r in self.rows})

    def test_exact_blue_and_conservative_phase_capacity_are_separate(self):
        self.assertEqual(len(self.starts), 383)
        self.assertEqual(self.census(None), {"timingOnly": 216, "missingCut": 28, "stageCapacity": 139})

    def test_edge_count_does_not_cancel_the_original_deadline(self):
        self.assertEqual(self.census(6), {"timingOnly": 383})
        self.assertEqual(self.census(30), {"timingOnly": 383})
        self.assertEqual(self.census(31), {"timingOnly": 258, "noJointReady": 125})
        self.assertEqual(self.census(34), {"outsideEnrollment": 383})
