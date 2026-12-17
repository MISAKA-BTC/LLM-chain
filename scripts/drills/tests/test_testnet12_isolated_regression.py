import unittest
from unittest.mock import patch
from pathlib import Path

import testnet12_isolated_regression as checks


class MacRegressionTests(unittest.TestCase):
    def test_pq_success_requires_the_complete_qualified_names(self):
        lines = [f"test {name} ... ok" for name in sorted(checks.PQ_NAMES)]
        summary = "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 40 filtered out; finished in 0.12s"
        good = "\n".join(lines + [summary])
        self.assertEqual(set(checks.pq_result(good)), checks.PQ_NAMES)
        for bad in (good.replace("::tests::", "::other::", 1), good.replace("3 passed", "4 passed"),
                    good.replace("0 ignored", "1 ignored"), good.replace(" ... ok", " ... ignored", 1),
                    good.replace(lines[0], lines[1]), good + "\n" + summary):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                checks.pq_result(bad)

    def test_partial_runner_never_qualifies(self):
        with patch.object(checks, "digest", return_value="changed"), patch.object(checks.node, "audit") as node:
            with self.assertRaisesRegex(ValueError, "runner"):
                checks.audit(*(Path("/") for _ in range(4)))
            node.assert_not_called()
