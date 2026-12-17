from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / 'scripts/drills'))
import estimate_paid_heartbeat_cadence as timing


class PaidCadence(unittest.TestCase):
    def test_native_grace_quantizes_the_signed_clock(self):
        recovery, grace = timing.native_interval(ROOT)
        self.assertEqual((recovery, grace), (120_000, 20_000))
        for step, commands in [(62_000, 3), (47_500, 3), (35_000, 5)]:
            estimate = timing.estimate([0.01, 0.01], 340, step, 100, recovery, grace, 1)
            self.assertEqual(estimate['commandPeriodsPerSlot'], commands)
            self.assertAlmostEqual(estimate['medianSeconds'], 340 * commands * step / 100_000)

    def test_pairs_must_share_the_daa_and_adjacent_serial(self):
        def row(second, serial, held, daa):
            role = 'holds the open slot, not granted yet' if held else 'granted'
            return f'2026-12-12 10:00:{second:02}+09:00 [INFO] heartbeat #{serial} {"a"*128} — {role}: x DAA {daa}'
        lines = [row(0, 1, True, 1), row(1, 4, False, 1),
                 row(2, 5, True, 2), row(3, 6, False, 2),
                 row(5, 7, True, 3), row(7, 8, False, 3)]
        self.assertEqual(timing.merge_samples(lines, 1, 3), [1., 2.])
