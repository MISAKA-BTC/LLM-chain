import unittest

from t13_exec_capacity import Grant, bounds


class Capacity(unittest.TestCase):
    def test_ordinary_anchors_limit_inclusion(self):
        anchors = {599, 1199}
        for n, expected in [(100, 200), (600, 1198), (1200, 1198)]:
            report = bounds(1200, [Grant('A', 0, 1200), Grant('B', 600, 1800)], n,
                            anchors, anchors)
            self.assertEqual(report['generated_max'], expected)
            self.assertEqual(report['included_max'], 16)

    def test_drought_and_late_visibility(self):
        report = bounds(1200, [Grant('A', 0, 1200), Grant('B', 900, 2100)], 600,
                        {599, 1199}, {599, 1199})
        self.assertEqual(report['generated_max'], 899)
        self.assertEqual(bounds(10, [], 10, set(), set())['generated_max'], 0)

    def test_no_backfill_after_expiry_or_anchor(self):
        report = bounds(9, [Grant('A', 1, 5)], 100, {0, 2, 3}, {0})
        self.assertEqual((report['generated_max'], report['included_max']), (2, 0))

    def test_earliest_expiry(self):
        report = bounds(5, [Grant('A', 0, 4), Grant('B', 0, 2)], 2, {4}, {4})
        self.assertEqual(report['included_max'], 4)

    def test_reject_reissue_and_double_use_of_slot(self):
        grant = Grant('A', 0, 8)
        with self.assertRaises(ValueError):
            bounds(8, [grant, grant], 8, set(), set())
        with self.assertRaises(ValueError):
            bounds(8, [grant], 8, set(), {7})


if __name__ == '__main__':
    unittest.main()
