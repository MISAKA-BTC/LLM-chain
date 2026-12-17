import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from testnet12_mac_node_suite import NOTIFY, PIN, SHA, TREE, check_log, failed_remainder, partition, receipt, socket_temp


class NodeSuiteTests(unittest.TestCase):
    def test_zero_single_and_multiple_catalogs(self):
        from testnet12_mac_node_suite import listing
        for names, summary in (([], "0 tests"), (["a"], "1 test"), (["a", "b"], "2 tests")):
            body = "".join(f"{name}: test\n" for name in names) + ("\n" if names else "")
            data = (body + summary + ", 0 benchmarks\n").encode()
            with patch("subprocess.check_output", return_value=data):
                self.assertEqual(listing("test", [], hashlib.sha256(data).hexdigest()), names)
                with self.assertRaises(ValueError):
                    listing("test", [], "0"*64)
        for data in (b"a: test\n\n1 tests, 0 benchmarks\n", b"a: test\na: test\n\n2 tests, 0 benchmarks\n",
                     b"junk\n0 tests, 0 benchmarks\n", b"0 tests, 1 benchmarks\n"):
            with patch("subprocess.check_output", return_value=data), self.assertRaises(ValueError):
                listing("test", [])


    def test_short_private_socket_workspace_ignores_long_home(self):
        with tempfile.TemporaryDirectory(dir=Path("/tmp").resolve()) as root:
            base = Path(root).resolve()
            volume = base / ("x" * 95)
            volume.mkdir()
            with socket_temp(volume, parent=base) as (tmp, size):
                self.assertLess(size, 104)
                self.assertEqual(Path(tmp).stat().st_mode & 0o777, 0o700)
                self.assertEqual(list(Path(tmp).iterdir()), [])
            self.assertFalse(Path(tmp).exists())
            with self.assertRaises(OSError):
                with socket_temp(volume, parent=volume):
                    self.fail("an unbindable socket reached the tests")
            self.assertFalse(list(volume.iterdir()))

    def test_private_home_verifies_the_exact_cargo_and_default_workspace(self):
        from testnet12_mac_node_suite import isolated_test_env

        with tempfile.TemporaryDirectory(dir=Path("/tmp").resolve()) as folder:
            root = Path(folder).resolve()
            cargo = root / "cargo"
            cargo.write_bytes(b"fixture")
            workspace = Path(__file__).resolve().parents[3]
            members = [str(i) for i in range(60)]
            doc = dict(workspace_root=str(workspace), workspace_members=members, workspace_default_members=members[:-1],
                       packages=[dict(name="misaka-palw-worker", id=members[-1])])

            def run(command, **kwargs):
                env = kwargs["env"]
                self.assertEqual(str(command[0]), env["CARGO"])
                self.assertEqual(env["RUSTUP_AUTO_INSTALL"], "0")
                self.assertNotIn("RUSTUP_HOME", env)
                self.assertEqual(Path(env["HOME"]).parent, root)
                if command[1] == "--version":
                    return b"cargo 1.93.0 (fixture)"
                self.assertIn("--offline", command)
                self.assertIn("--locked", command)
                return json.dumps(doc).encode()

            with self.assertRaisesRegex(ValueError, "wrong metadata Cargo"):
                with isolated_test_env(root, workspace, cargo, parent=root):
                    self.fail("wrong Cargo accepted")
            with patch("testnet12_mac_node_suite.METADATA_CARGO_SHA", hashlib.sha256(b"fixture").hexdigest()), \
                    patch("testnet12_mac_node_suite.subprocess.check_output", side_effect=run):
                with isolated_test_env(root, workspace, cargo, parent=root) as (flags, report):
                    self.assertEqual(report["members"], 60)
                    self.assertEqual(report["defaultMembers"], 59)
                    self.assertEqual(Path(flags["HOME"]).stat().st_mode & 0o777, 0o700)
                self.assertFalse(Path(flags["HOME"]).exists())
                for bad in (members, members[:-2], members[:-2] + [members[0]]):
                    doc["workspace_default_members"] = bad
                    with self.assertRaisesRegex(ValueError, "default members"):
                        with isolated_test_env(root, workspace, cargo, parent=root):
                            self.fail("wrong default membership accepted")

    def test_failed_partition_is_pinned_and_cannot_count_as_success(self):
        with tempfile.TemporaryDirectory() as root:
            base = Path(root).resolve() / "failed"
            log = ("test " + NOTIFY + " ... FAILED\npath must be shorter than SUN_LEN\n"
                   "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n")
            base.with_suffix(".log").write_text(log)
            row = dict(source=PIN, tree=TREE, cases=[NOTIFY], ignored=[], command=["test"], exeSha256=SHA,
                       exit=101, logSha256=hashlib.sha256(log.encode()).hexdigest())
            path = base.with_suffix(".json")
            path.write_text(json.dumps(row))
            self.assertEqual(failed_remainder(base, ["test"], [NOTIFY], [])["exit"], 101)
            with self.assertRaises(ValueError):
                receipt(base, [NOTIFY], 1, [], command=["test"])
            for bad in (dict(exit=0), dict(exit=True), dict(command=[]), dict(cases=["other"]), dict(logSha256="0"*64)):
                path.write_text(json.dumps(row | bad))
                with self.assertRaises(ValueError):
                    failed_remainder(base, ["test"], [NOTIFY], [])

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
