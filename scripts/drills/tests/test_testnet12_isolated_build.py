import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from testnet12_isolated_build import check_recipe


class BuildRecipe(unittest.TestCase):
    def test_isolated_target_must_match_commit_flags_and_capacity(self):
        row = dict(cmd=["cargo", "build", "--locked", "--offline", "--timings", "--features",
                        "misaka-cli/paid-devnet,kaspad/private-integration-clock,kaspad/evm", "--bin", "misaka"],
                   pin="a"*40, tree="b"*40, free=10, flags=dict(RUSTY_KASPA_EXPECTED_COMMIT="a"*40,
                   CARGO_INCREMENTAL="0", CARGO_PROFILE_DEV_DEBUG="0"))
        expected = (row["pin"], row["tree"], [("--bin", "misaka")], 10)
        check_recipe(row, *expected)
        for update in (dict(pin="e"*40), dict(tree="c"*40), dict(free=9),
                       dict(flags=dict(row["flags"], RUSTY_KASPA_EXPECTED_COMMIT="d"*40)),
                       dict(cmd=row["cmd"][:-1]+["kaspad"]), dict(cmd=row["cmd"][:3]+row["cmd"][4:]),
                       dict(cmd=row["cmd"][:6]+["kaspad/evm"]+row["cmd"][7:])):
            with self.subTest(update=update), self.assertRaises(ValueError):
                check_recipe(row | update, *expected)

    def test_combined_resource_samples(self):
        from testnet12_isolated_build import check_combined_history
        first = dict(at=1, free=11)
        last = dict(at=2, free=10)
        self.assertEqual(check_combined_history([first, last], 10), 10)
        for bad in ([], [last, first], [first, first], [first, dict(last, free=9)],
                    [dict(last, at=False)], [dict(last, free=10.5)]):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                check_combined_history(bad, 10)
