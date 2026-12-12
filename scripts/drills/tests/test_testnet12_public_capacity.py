"""Capacity calculations only. These inputs are not ledger qualification."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import testnet12_public_capacity as cap


class CalendarPressure(unittest.TestCase):
    def test_window_edges_include_repeated_daa_and_arbitrary_start_ms(self):
        blocks = [(n, (0, 0), 0) for n in range(45, -1, -1) for _ in range(2)]
        fits = [i % 3 != 1 for i in range(len(blocks))]
        expected = [sum(ok for (daa, _, _), ok in zip(blocks, fits) if s <= daa < s + 42)
                    for s in range(1, 4)]
        self.assertEqual(cap.complete_daa_windows(blocks, fits), expected)
        result = cap.time_capacity([0, 0, 600001, 600002, 1200000], 0, 1200001)
        self.assertEqual((result['minimumPositionsIn600s'], result['firstWorstStartMs']), (0, 1))
        self.assertEqual(result['bursts'][0]['shortCycles'], 0)
        self.assertEqual(result['bursts'][1]['endUnserved'], 4)
        self.assertEqual(result['excludedTailMs'], 1)
        result = cap.time_capacity([0, 10000, 20001, 30002], 0, 1200000)
        self.assertEqual(result['interiorGapsOver10s'], 2)
        self.assertEqual(result['bursts'][0]['endUnserved'], 2)  # no banking prior unused positions
        self.assertIsNone(cap.time_capacity([], 0, 600000)['maxInteriorGapMs'])

    def test_protected_positions_cannot_be_spent_twice(self):
        shape = cap.minimal_final_mass(1)
        self.assertEqual(shape, (54863, 90932))
        self.assertEqual(cap.minimal_final_mass(3), (54871, 90964))
        self.assertGreater(cap.TB1[1] + cap.COURT[1] + shape[1], cap.BLOCK_LIMIT[1])
        slots = [(i, (0, 0)) for i in range(3)]
        r = cap.separate_positions(slots, 0, 600000, shape)
        self.assertEqual(r['minimumCountsIn600s'], dict(final=3, court=3, union=3))
        self.assertEqual(r['minimumCompleteGroupsIn600s'], {'1': 1, '2': 1})
        # Individually both sets of two fit. They compete for three positions.
        self.assertEqual(r['concurrentPressure'][1]['constraintViolations'], dict(final=0, court=0, union=1))
        self.assertEqual(r['concurrentPressure'][1]['lowerBoundUnservedCarriers'], 1)
        self.assertEqual(r['concurrentPressure'][-1]['peakShortfall'], 93)
        # Earlier idle capacity and the excluded tail cannot absorb later obligations.
        split = cap.separate_positions(sorted(slots*2) + [(1200000, (0, 0))], 0, 1200001, shape)
        self.assertEqual(split['concurrentPressure'][1]['cyclesWithInsufficientRoom'], 1)
        self.assertEqual(split['concurrentPressure'][1]['lowerBoundUnservedCarriers'], 4)
        limited = [(0, (0, 0)), (1, (0, 50000)), (2, (0, 50000))]
        r = cap.separate_positions(limited, 0, 600000, shape)
        self.assertEqual(r['minimumCountsIn600s'], dict(final=3, court=1, union=3))
        self.assertEqual(r['minimumCompleteGroupsIn600s'], {'1': 1, '2': 0})
        self.assertEqual(r['concurrentPressure'][1]['lowerBoundUnservedCarriers'], 1)
        self.assertEqual(r['concurrentPressure'][1]['constraintViolations'], dict(final=0, court=1, union=1))
        for invalid in (0, True, 8193):
            with self.assertRaises(ValueError):
                cap.minimal_final_mass(invalid)

    def test_whole_calendar_requires_chain_boundaries_and_mass_evidence(self):
        rows = [dict(block=f'{i:0128x}', parent=f'{i-1:0128x}', daa=i, timestampMs=1000*i,
                     massMissing=[], txMassInputs=[], bodyCount=1, txs=[]) for i in range(722, 0, -1)]
        row = rows[4]
        row.update(bodyCount=2, txs=[['a'*128, '4b'+'00'*19, 18201, 29964]],
                   txMassInputs=[dict(payloadBytes=0, estimatedSize=7491, signatureScriptBytes=[7226],
                                      scriptPublicKeyBytes=[69], sigOpCounts=[1], rpcComputeMass=18201)])
        result = cap.calendar_pressure(rows, 2, cap.minimal_final_mass(1), 1)
        self.assertFalse(result['qualification'])
        self.assertEqual(result['observed']['positions'], 720)
        self.assertEqual(result['scenarios'][1]['positions'], 0)
        for cut in (rows[:-1], rows[1:]):
            with self.assertRaises(ValueError):
                cap.calendar_pressure(cut, 2, (0, 0))
        for obj, key, bad in [(row, 'parent', '1'*128), (row, 'timestampMs', 1),
                              (row, 'massMissing', ['missing']), (row, 'bodyCount', 1),
                              (row['txMassInputs'][0], 'payloadBytes', 5),
                              (row['txMassInputs'][0], 'rpcComputeMass', 1),
                              (row['txs'][0], 3, 0)]:
            old, obj[key] = obj[key], bad
            with self.assertRaises(ValueError):
                cap.calendar_pressure(rows, 2, (0, 0))
            obj[key] = old
