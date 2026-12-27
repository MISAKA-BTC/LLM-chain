"""Public T12 timing sensitivity. Nothing here signs or selects a future contract.

870 selected blocks, 2026-12-27. SHA256 of compact JSON with each row
[hash,blue,daa,timestamp,selectedParent,transactionCount,powAlgoId] on four hosts
e380c4dea88f3869aeab9a05e3935c82f163d3f39277f324b87e60db91ce691b.
Counts cannot tell whether a competing transaction uses the same partition.
"""
import unittest
from collections import Counter
from itertools import pairwise

from test_testnet12_tb1_expired_timing import PAID, STEPS
from testnet12_tb1_carrier_audit import ADOPTED_STAGE_POLICY_ID, POLICY, document, reviewed_stage_policy
from testnet12_tb1_carrier_screen import screen
from testnet12_tb1_edge_review import Lane, project
from testnet12_tb1_ready_room import LOADS, stage_rates

# Extend the prior prefix. Each bit marks a block with more than Coinbase.
BUSY = (
    '110110101010000100001010001100001000000000110010100010100100000000001001010000000000100000'
    '000110001010000000010000000000100011000000000010000000001001010000000000100000000010001010'
    '000000001000000000111011100000000100000000101100110000000001000000000011011100000000001000'
    '001001100011000000000010000000011000110000000000100000000011011010000000010000000001100010'
    '100000000010110000011001110000000000100000000010010010000000010000000000100011000000000010'
    '000000011000110000000000100000000110001010000000010000000000100100110000100100000000011000'
    '101010001001000000100010001111111100001000000000100010110000100010000000011000101100010000'
    '100000001010010101000010010000000000100011010000100010000000011000110100001000100000000010'
    '010100100010010000000000100100101000100100000000011000101100001000100000000110010101000100'
    '001000000001100101001001000010000000011001001100001000100000'
)


# Only for VSS, assume the remaining room of readiness-only blocks is
# usable. Keep all other traffic and the three over-limit blocks exclusive.
# Original aggregate mass was recomputed from 190 Merkle-checked bodies.
# All 12 phase envelopes produce the same exclusion set for this capture.
VSS_BUSY = frozenset((0, 3, 4, 8, 10, 146, 222, 272, 276, 372, 373, 558, 562, 567, 569, 570, 572, 638))


def fixture():
    rows = [(1, 139342, 36221, 0, 0)]
    for i, code in enumerate(STEPS + '01' * 89, 1):
        _, b, d, _, _ = rows[-1]
        jump, delta = divmod(int(code), 2)
        rows.append((i+1, b+1+jump, d+delta, 0, i))
    return rows


def review(rows, occupied, rates, edges, *, slots=None, vss_busy=None):
    # One new submission after observing the child of each earlier one.
    if slots is None:
        submitted = []
        for i in range(2, len(rows)):
            if rows[i][2] >= rows[0][2]+16 or rows[i][1] > rows[0][1]+34:
                break
            if i not in occupied and (not submitted or i >= submitted[-1]+2):
                submitted.append(i)
                if len(submitted) == 5:
                    break
        if len(submitted) != 5:
            return 'enrollmentCapacity'
        slots = tuple(submitted)
    _, b, d, _, _ = rows[0]
    by_score = {r[1]-b: i for i, r in enumerate(rows)}
    cuts, windows = {}, {}
    observed = slots[-1]+1
    for name, (offsets, lo, hi) in PAID.items():
        windows[name] = (d+lo, d+hi)
        if edges:
            # Compare an unsigned rule using the observed child, not the
            # original plan plus a late correction. Keep all DAA windows.
            lane = Lane(offsets[0]-6, tuple(y-x for x,y in pairwise(offsets[:5])),
                        d+lo-2, d+lo, d+hi, 400, min_blue=tuple(b+x for x in offsets))
            trial = project(rows[observed:], rows[observed][0], lane, rates[name])
            if trial['status'] != 'timingOnly':
                return trial['status']
            cuts[name] = [observed+j for j in trial['phaseEdges'] + [trial['freezeEdge']]]
        else:
            if not set(offsets) <= by_score.keys():
                return 'missingCut'
            cuts[name] = [by_score[x] for x in offsets]
    # Never release the prior ROLE reservation in order to fit a paid Job.
    # Count only the first phase, protecting the entire later suffix.
    if not {287, 341} <= by_score.keys():
        return 'missingRoleCut'
    start, stop = by_score[287]+1, by_score[341]+1
    rate = rates['ROLE'][0]
    need = (LOADS['independentMaxima'][0]+rate-1)//rate
    partial = None if vss_busy is None else {name: [vss_busy]*4 for name in ('EXEC', 'PANEL', 'ROLE')}
    report = screen(rows, cuts, rates, windows, occupied=occupied, protected=set(range(stop, len(rows))),
                    final_width=16, role_phases=((start, stop, need),), replacement_slots=slots, stage_blocks=partial)
    assert not report['reserved'] and not report['signingAuthorized']
    return report['status']


class ReplacementCarriers(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        policy = document(POLICY.read_bytes())
        reviewed_stage_policy(policy, ADOPTED_STAGE_POLICY_ID, 3300)
        cls.rates = {name: stage_rates(policy['phases'][name]) for name in (*PAID, 'ROLE')}
        cls.rows = fixture()
        cls.starts = [i for i,r in enumerate(cls.rows) if (not i or r[2] != cls.rows[i-1][2])
                      and cls.rows[-1][1]-r[1] >= 341 and cls.rows[-1][2]-r[2] >= 155]

    def census(self, edges, mode):
        assert mode in ('empty', 'exclusive', 'enrollment', 'mass')
        results = Counter()
        for i in self.starts:
            busy = {j for j,x in enumerate(BUSY[i:i+400]) if x == '1' and
                    (mode in ('exclusive', 'mass') or (mode == 'enrollment' and self.rows[i+j][2] < self.rows[i][2]+16))}
            vss = {j for j in busy if i+j in VSS_BUSY} if mode == 'mass' else None
            results[review(self.rows[i:i+400], busy, self.rates, edges, vss_busy=vss)] += 1
        return results

    def test_five_originals_before_service(self):
        rows = self.rows[-400:]
        slots = (2, 4, 6, 8, 10)
        def run(s, busy=frozenset()):
            return review(rows, busy, self.rates, False, slots=s)

        self.assertEqual(run(slots), 'carrierRoomOnly')
        for i in slots:
            self.assertEqual(run(slots, {i}), 'occupied')
        self.assertEqual(run(slots, {0, 1, 3, 5, 7, 9}), 'carrierRoomOnly')
        self.assertEqual(run((2, 4, 6, 8, 9)), 'replacementWindow')
        self.assertEqual(run((2, 4, 6, 8, 32)), 'replacementWindow')
        with self.assertRaises(ValueError):
            run((2, 4, 6, 8, 8))
        self.assertEqual(review(rows, set(range(2, 32)), self.rates, False), 'enrollmentCapacity')

    def test_public_history_alignment(self):
        self.assertEqual((len(self.rows), self.rows[-1][1:3]), (870, (140215, 36656)))
        self.assertEqual((len(BUSY), BUSY.count('1'), len(VSS_BUSY)), (870, 205, 18))
        self.assertEqual(len(self.starts), 265)
        self.assertTrue(all(BUSY[j] == '1' for j in VSS_BUSY))
        # The 152-DAA paid horizon is distinct from the longer ROLE screen.
        starts = [i for i,r in enumerate(self.rows) if (not i or self.rows[i-1][2] != r[2])
                  and self.rows[-1][2]-r[2] >= 152]
        markers = {v for cuts, _, _ in PAID.values() for v in cuts[:5]}
        missing = [i for i in starts if not markers <= {r[1]-self.rows[i][1] for r in self.rows[i:i+300]}]
        self.assertEqual((len(starts), len(markers), len(missing)), (284, 9, 11))

    def test_reserving_only_enrollment_does_not_repair_missing_cuts(self):
        fixed = dict(carrierRoomOnly=180, stageCapacity=72, missingCut=12, missingRoleCut=1)
        projected = dict(carrierRoomOnly=263, missingRoleCut=2)
        for mode in ('empty', 'enrollment'):
            self.assertEqual(self.census(False, mode), fixed)
            self.assertEqual(self.census(True, mode), projected)

    def test_mixed_traffic_is_not_free_space_for_control_packets(self):
        self.assertEqual(self.census(False, 'mass'),
                         dict(stageCapacity=131, occupied=107, missingCut=12, carrierRoomOnly=11,
                              approvalCapacity=3, missingRoleCut=1))
        self.assertEqual(self.census(True, 'mass'),
                         dict(stageCapacity=134, occupied=103, carrierRoomOnly=17, originalCapacity=3,
                              approvalCapacity=3, missingRoleCut=2, panelPublication=2, execPublication=1))
        for edges in (False, True):
            self.assertNotIn('carrierRoomOnly', self.census(edges, 'exclusive'))
