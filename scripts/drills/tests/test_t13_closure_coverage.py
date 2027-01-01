from pathlib import Path
import re
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import t13_closure_coverage as ledger


class ClosureCoverage(unittest.TestCase):
    def test_separate_implementation_recovery_and_restore_denominators(self):
        result = ledger.audit()
        self.assertEqual(sum(result["implementation"].values()), 99)
        self.assertEqual(sum(result["restoration"].values()), 20)
        self.assertEqual(result["test_ids"], 46)
        self.assertEqual(sum(sum(c.values()) - c["対象外"] for c in result["requirements"].values()), 686)

    def test_minimal_projection_requires_explicit_absence_and_preserves_shared_work(self):
        rows = dict.fromkeys(ledger.EXPECTED, "実装確認")
        for row in (*ledger.CONDITIONAL["assignment"], *ledger.CONDITIONAL["gc2crt03"], "R30", "R05"):
            rows[row] = "要修正"
        rows["R19"] = rows["R63"] = "承認・外部入力待ち"
        rows["R66"] = "検証のみ"
        self.assertEqual(ledger.minimal_projection(rows)["in_scope"], 99)
        self.assertEqual(ledger.minimal_projection(rows, assignment_absent=True)["in_scope"], 91)
        self.assertEqual(ledger.minimal_projection(rows, gc2crt03_absent=True)["in_scope"], 93)
        self.assertEqual(ledger.minimal_projection(rows, assignment_absent="unknown")["in_scope"], 99)
        view = ledger.minimal_projection(rows, assignment_absent=True, gc2crt03_absent=True)
        self.assertEqual(view["in_scope"], 85)
        self.assertEqual(view["remaining"], ["R05", "R30"])
        self.assertEqual(view["statuses"], {"実装確認": 80, "要修正": 2, "検証のみ": 1, "承認・外部入力待ち": 2})
        self.assertEqual(len(view["conditionally_deferred"]), 14)
        self.assertEqual(ledger.minimal_projection(rows)["statuses"]["要修正"], 16)

    def test_initial_scope_cannot_award_a_pass_or_drop_unrelated_work(self):
        rows = dict.fromkeys(ledger.EXPECTED, "実装確認")
        rows["R30"] = rows["R05"] = rows["R07"] = "要修正"
        funds = "| R30 | 検証のみ | a | b | c | d |\n"
        recovery = "| R05 | 承認・外部入力待ち | a | b | c | d |\n"
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "scope.md"
            path.write_text(funds + recovery, encoding="utf-8")
            view = ledger.initial_mainnet_projection(rows, path)
            self.assertEqual(view["remaining"], ["R07"])
            self.assertEqual(view["statuses"]["実装確認"], 82)
            self.assertEqual(rows["R30"], "要修正")
            for invalid in (funds, funds + recovery * 2, funds.replace("検証のみ", "実装確認") + recovery,
                            funds + recovery + funds.replace("R30", "R07")):
                path.write_text(invalid, encoding="utf-8")
                with self.assertRaises(ValueError):
                    ledger.initial_mainnet_projection(rows, path)

    def test_stale_recovery_link_cannot_replace_a_different_requirement(self):
        with tempfile.TemporaryDirectory() as directory:
            docs = Path(directory)
            for suffix in (*ledger.SOURCES, "matrix"):
                path = ledger.DOCS / f"t13-recovery-closure-{suffix}.md"
                (docs / path.name).symlink_to(path)
            fixed = ledger.DOCS / "t13-remaining-implementation-rows.md"
            (docs / fixed.name).symlink_to(fixed)
            path = ledger.DOCS / "t13-implementation-finish92.md"
            changed, count = re.subn(r"(t13-recovery-closure-\d{4}\.md#L)\d+", r"\g<1>1",
                                     path.read_text(encoding="utf-8"), count=1)
            self.assertEqual(count, 1)
            (docs / path.name).write_text(changed, encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "stale requirement"):
                ledger.audit(docs)
