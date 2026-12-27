from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from devnet_setup_samples import summarize


def row(at, *items):
    return dict(at=at, processes=[dict(pid=pid, name=name) for pid, name in items])


class TestSetupSamples(unittest.TestCase):
    def test_overlap(self):
        a, b = (1, 'cli'), (2, 'cli')
        r = summarize([row(0, a), row(2, a, b), row(5, a, b), row(7, b)], gap_limit=3)
        self.assertEqual(r['executables']['cli'], dict(newSightings=2, peakSampled=2,
                                                      matchedWallSeconds=7, matchedProcessSeconds=10))

    def test_reuse(self):
        a, b = (1, '/x/cli'), (1, '/y/cli')
        r = summarize([row(0, a), row(1, b), row(2), row(3, b)], gap_limit=1)
        self.assertEqual(r['executables']['/y/cli']['newSightings'], 2)
        self.assertTrue(all(e['matchedWallSeconds'] == 0 for e in r['executables'].values()))

    def test_window(self):
        a = (1, 'cli')
        rows = [row(t, a) for t in (2, 5, 8, 18)]
        for start, stop, covered, gap in [(3, 7, 4, 0), (1, 20, 6, 10), (7, 9, 1, 1), (3, 4, 1, 0)]:
            r = summarize(rows, start=start, stop=stop, gap_limit=3)
            self.assertEqual((r['coveredSeconds'], r['excludedGapSeconds']), (covered, gap))
            self.assertEqual(r['executables']['cli']['matchedWallSeconds'], covered)

    def test_invalid(self):
        a = (1, 'cli')
        for rows in ([row(1), row(1)], [row(2), row(1)], [row(float('nan'))],
                     [row(0, a, a)], [row(1, (True, 'cli'))], [row(1, (1, ''))]):
            with self.assertRaises(ValueError):
                summarize(rows, gap_limit=1)

    def test_no_extrapolation(self):
        for rows in ([], [row(42, (5, 'cli'))]):
            self.assertEqual(summarize(rows, gap_limit=1)['coveredSeconds'], 0)
