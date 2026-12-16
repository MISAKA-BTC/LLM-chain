import hashlib
import json
from pathlib import Path
import tempfile
import unittest

from testnet12_mac_node_suite import PIN, SHA, TREE, check_log, partition, receipt


class NodeSuiteTests(unittest.TestCase):
    def test_disjoint_catalog_with_original_ignores_only(self):
        names = ["a", "b", "c"]
        partition(names, ["c"], [["a"], ["b", "c"]])
        for groups in ([["a"], ["c"]], [["a"], ["a", "c"]], [["a", "c"], ["b"]], [["a"], ["b", "d"]]):
            with self.assertRaises(ValueError):
                partition(names, ["c"], groups)

    def test_nested_replays_do_not_replace_outer_case(self):
        start = "running 1 test\ntest frame::replay ... "
        end = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; finished in 1.2s\n"
        child = start + "ok\n" + end
        single = start + "\n" + child + "ok\n" + end
        check_log(single, ["frame::replay"], 3)
        check_log(start + "\n" + single + "ok\n" + end, ["frame::replay"], 3)
        for bad in (start + "\n" + child, start + "\n" + child + end, child + child,
                    single.replace("1 passed", "0 passed", 1), single.replace("2 filtered", "1 filtered"),
                    single.replace("replay", "other", 1), single.replace("ok\ntest result", "FAILED\ntest result")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                check_log(bad, ["frame::replay"], 3)

    def test_count_alone_cannot_cover_wrong_ignored_case(self):
        text = ("running 2 tests\ntest a ... ok\ntest b ... ignored, benchmark\n"
                "test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 3 filtered out; finished in 0.01s\n")
        check_log(text, ["a", "b"], 5, ["b"])
        for change in (text.replace("test a", "test b"), text.replace("test b", "test d"),
                       text.replace("ok\n", "ignored\n"), text.replace("ignored, benchmark", "ok")):
            with self.assertRaises(ValueError):
                check_log(change, ["a", "b"], 5, ["b"])
        with self.assertRaises(ValueError):
            check_log(text, ["a", "b"], 5, ["a"])

    def test_receipt_binds_command_to_successful_invocation(self):
        with tempfile.TemporaryDirectory() as temp:
            base = Path(temp).resolve() / "batch"
            log = (b"running 1 test\ntest a ... ok\n"
                   b"test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.1s\n")
            base.with_suffix(".log").write_bytes(log)
            row = dict(source=PIN, tree=TREE, cases=["a"], ignored=[], command=["test"], exeSha256=SHA,
                       exit=0, logSha256=hashlib.sha256(log).hexdigest())
            path = base.with_suffix(".json")
            path.write_text(json.dumps(row))
            self.assertEqual(receipt(base, ["a"], 3, [], command=["test"])["passed"], 1)
            for bad in (dict(exit=False), dict(exit=1), dict(command=[]), dict(logSha256="0"*64),
                        dict(exeSha256="0"*64), dict(source="0"*40), dict(ignored=["a"])):
                path.write_text(json.dumps(row | bad))
                with self.subTest(bad=bad), self.assertRaises(ValueError):
                    receipt(base, ["a"], 3, [], command=["test"])
