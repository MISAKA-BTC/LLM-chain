from collections import Counter
from unittest import TestCase

import testnet12_tb1_successor_trace as s


class Successor(TestCase):
    def setUp(self):
        self.rounds = {
            "PANEL": dict(vssAndFreezeBlue=[6, 8, 9, 10, 12, 30], releaseFromDaa=34, deadlineExclusiveDaa=40),
            "EXEC": dict(vssAndFreezeBlue=[13, 14, 15, 16, 17, 19], releaseFromDaa=22, deadlineExclusiveDaa=28),
            "ROLE": dict(vssAndFreezeBlue=[41, 89, 105, 121, 137, 140], releaseFromDaa=144, deadlineExclusiveDaa=152),
        }
        self.trace = [(str(i), 100+i, 10+i, 1000*i) for i in range(169)]
        self.rates = {k: [48, 16, 16, 16] for k in self.rounds}
        self.next = [162, 164, 165, 166, 168]

    def evaluate(self, *, width=20, start=0):
        self.stats = Counter()
        trial = (self.rounds, "full", (156, 160), self.next)
        return s.evaluate(self.trace, start, {}, trial, self.stats, self.rates, width, record_slots=True)

    def test_first_successor_and_final_share_the_same_origin(self):
        self.trace.insert(0, ("prior", 99, 9, -5000))
        self.assertEqual(self.evaluate(start=1), "timingOnly")
        self.assertEqual(self.stats["windows"], [dict(originIndex=1, originalMs=3000, approvalMs=1000, finalDaaSpare=0)])
        self.assertEqual(self.evaluate(width=19, start=1), "lateFinal")
        self.assertFalse(self.stats["windows"])

    def test_first_generation_fit_does_not_cover_short_successor_interval(self):
        self.rates["PANEL"][0] = 24
        self.next[1] -= 1
        self.assertEqual(self.evaluate(), "timingOnly")
        self.assertEqual(self.stats["initial_independentMaxima"], 1)
        self.assertEqual(self.stats["fits_independentMaxima"], 0)
        self.assertFalse(self.stats["windows"])

    def test_only_complete_origins_count_and_missing_tail_is_not_failure(self):
        def trial(n):
            return s.successor_window(self.trace, [(0, False, True)]*(len(self.trace)-1), None,
                                      self.rounds, 156, 160, n)
        self.assertEqual(trial(0)["complete"], 9)
        self.assertEqual(trial(5)["complete"], 1)
        self.trace.pop()
        self.assertEqual(trial(5)["complete"], 0)
        for n in (True, -1, 6):
            self.assertRaises(ValueError, trial, n)

    def test_no_successor_credit_for_late_activation(self):
        self.trace[160] = ("160", 261, 170, 160000)
        del self.trace[161]
        self.assertEqual(self.evaluate(), "noActivationLead")
        self.assertFalse(self.stats["windows"])

    def test_unaccounted_deferral_and_duplicate_origins_rejected(self):
        self.assertEqual(self.evaluate(), "timingOnly")
        self.stats.update(dict(clockConsistentWithDeferral=1, timingOnly=1))
        self.assertRaises(ValueError, s.summarize, self.stats)
        self.stats["projectedWithDeferral"] = 1
        self.assertEqual(s.summarize(self.stats)["headroom"]["approvalMs"]["min"], 1000)
        self.stats["windows"] *= 2
        self.assertRaises(ValueError, s.summarize, self.stats)
