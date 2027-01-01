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
