import unittest

from testnet12_tb1_role_edges import role_edges


class RoleEdges(unittest.TestCase):
    def replay(self, scores, *, release=7, end=20, service=20, stop=20):
        rows = [[str(i), n, i, i * 1000] for i, n in enumerate(scores[:stop+1])]
        return role_edges(rows, dict(vssAndFreezeBlue=[1, 2, 3, 4, 5, 7], releaseFromDaa=release,
                                     deadlineExclusiveDaa=end), service)

    def test_exact_jump_at_flat_or_advancing_daa(self):
        scores = [0, 1, 2, 3, 4, 5, *range(7, 22)]
        a = self.replay(scores)
        self.assertEqual(a["counts"]["complete"], 1)
        for key in ("exactInTime", "missedWithRoleAnchors", "fiveMoreAndRoleAnchors"):
            self.assertEqual(a["counts"][key], 1)
        self.assertEqual(a["counts"]["holderFalsePositive"], 0)
        rows = [[str(i), n, i // 2, i * 1000] for i, n in enumerate(scores)]
        # DAA remains flat from the preceding header to the close.
        rows[6][2] = rows[5][2]
        b = role_edges(rows, dict(vssAndFreezeBlue=[1, 2, 3, 4, 5, 7], releaseFromDaa=3,
                                   deadlineExclusiveDaa=10), 10)
        self.assertEqual(b["counts"]["missedByPlusOne"], 1)

    def test_absent_and_late_are_separate(self):
        counts = self.replay([*range(7), *range(8, 22)], release=8)["counts"]
        self.assertEqual((counts["absent"], counts["holderFalsePositive"], counts["exactButLate"]), (1, 1, 0))
        counts = self.replay(range(21))["counts"]
        self.assertEqual((counts["exactButLate"], counts["holderFalsePositive"], counts["cliFalsePositive"]), (1, 0, 1))
        self.assertEqual(counts["exactInTime"], 0)

    def test_four_keys_then_certificate_before_exclusive_service_end(self):
        # Close at 7, freeze at 11, batch at 12, publication at 13.
        for end, spare in [(18, -1), (19, 0)]:
            result = self.replay(range(21), release=8, service=end, stop=end)
            self.assertEqual(result["spareSelectedAfterFive"]["min"], spare)
            self.assertEqual(result["counts"]["fiveMore"], int(spare >= 0))

    def test_no_spurious_success_on_missing_suffix_or_bad_history(self):
        self.assertEqual(self.replay(range(20))["counts"]["complete"], 0)
        with self.assertRaisesRegex(ValueError, "invalid ROLE trace"):
            self.replay([0, 1, 2, 1, 4])
