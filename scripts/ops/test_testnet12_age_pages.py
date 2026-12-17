import os
from pathlib import Path
import unittest

from testnet12_age_pages import age_group, check_sdk, group_summary, inspect, validate_pages


def page(index, count, token, following):
    return [index, 0, 0, count, 1, token, following, "a" * 64]


class AgePages(unittest.TestCase):
    def setUp(self):
        self.pages = [page(0, 2, "", "next"), page(1, 1, "next", "")]
        self.rows = [[f"{n:0128x}:0", 42, 29000, True] for n in range(3)]

    def test_order_independent_full_outpoints(self):
        first = validate_pages(self.pages, self.rows)
        second = validate_pages([page(0, 3, "", "")], self.rows[::-1])
        self.assertEqual(first, second)
        self.assertEqual(group_summary(first), group_summary(second))
        self.assertEqual(len(first), 3)
        with self.assertRaises(ValueError):
            validate_pages(self.pages, self.rows[:2] + self.rows[:1])

    def test_reject_early_end_gap_loop_and_truncation(self):
        for pages in [
            self.pages[:1], [page(0, 3, "", "next")],
            [page(0, 2, "", ""), self.pages[1]],
            [self.pages[0], page(1, 1, "wrong", "")],
            [self.pages[0], page(1, 1, "next", "next"), page(2, 1, "next", "")],
            [page(0, 2, "", "")],
        ]:
            with self.assertRaises(ValueError):
                validate_pages(pages, self.rows)

    def test_sdk_age_boundaries_and_mismatched_daa(self):
        self.assertEqual([age_group(30625, 30625 - d, True) for d in (499, 500, 999, 1000)],
                         ["stasis", "pending", "pending", "mature"])
        self.assertEqual([age_group(30625, 30625 - d, False) for d in (99, 100)], ["pending", "mature"])
        entries = {"1" * 128 + ":0": (3, 29626, True)}
        sdk = dict(first=[0, "sink", "30625"], all=dict(group_summary(entries), normal=[]),
                   mature=dict(group_summary({}), normal=[]), pending=dict(group_summary(entries), normal=[]))
        check_sdk(entries, sdk)
        sdk["first"][2] = "30626"
        with self.assertRaises(ValueError):
            check_sdk(entries, sdk)

    @unittest.skipUnless(os.getenv("T12_AGE_ROOT"), "requires external age34 and balances33 directories")
    def test_public_pages(self):
        result = inspect(Path(os.environ["T12_AGE_ROOT"]))
        self.assertEqual(result["pages"], [67, 63])
        self.assertEqual(result["outputsPerRun"], 61887)
        self.assertEqual(result["pairedMature"], 1582)
        self.assertEqual(result["pairedAfterRecordedLocksSompi"], 233_193_271_732_808)
