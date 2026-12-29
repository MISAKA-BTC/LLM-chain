import unittest
from t13_recovery_argv import check, example


class RecoveryInventory(unittest.TestCase):
    def test_real_profiles_and_distinct_predecessor_quorum(self):
        rows, paths = example()
        check(rows, paths)
        for i in range(2):
            j = paths.index("mining authorize-tb1-recovery")
            del rows[j], paths[j]
            if i == 0:
                check(rows, paths)
        with self.assertRaises(ValueError):
            check(rows, paths)

    def test_mixed_or_incomplete_rows(self):
        for action, flag, replacement in [
            ("approve-tb1-enrollment", "--network", "testnet-12"),
            ("approve-tb1-enrollment", "--approval-out", "payer.approval"),
            ("approve-tb1-enrollment", "--role", "payer"),
            ("approve-tb1-enrollment", "--mandate", "another"),
            ("authorize-tb1-recovery", "--readiness", "other"),
            ("authorize-tb1-recovery", "--approved-assignment", "34" * 64),
            ("bind-tb1-keys", "--seat", "3"),
            ("submit-paid-hex64", "--packet", "another"),
        ]:
            rows, paths = example()
            row = rows[paths.index("mining " + action)]
            row[row.index(flag) + 1] = replacement
            with self.subTest(action=action, flag=flag), self.assertRaises(ValueError):
                check(rows, paths)


if __name__ == "__main__":
    unittest.main()
