import unittest

from t13_exec_capacity import Grant, bounds, calendar_protected


class Capacity(unittest.TestCase):
    def test_mask_phase_and_protected_slots(self):
        mask = (1 << 64) - 2
        self.assertEqual(calendar_protected(mask, 63, 66), {1, 65})
        self.assertEqual(calendar_protected(mask, 0, 120), {0, 64})
        self.assertEqual(calendar_protected(mask, 1, 120), {63})
        for bad in [0, True, -1, (1 << 64) - 1, 1 << 64]:
            with self.assertRaises(ValueError):
                calendar_protected(bad, 0, 1)
        with self.assertRaises(ValueError):
            calendar_protected(mask, (1 << 64) - 1, 2)

    def test_two_anchors_do_not_free_all_other_control_slots(self):
        protected = calendar_protected(0xffff7fffff7fffff, 0, 1200)
        report = bounds(1200, [Grant('A', 0, 1200), Grant('B', 600, 1800)], 600,
                        protected, {599, 1199})
        self.assertEqual((report['free'],report['generated_max'],report['included_max']), (1162,1162,16))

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
