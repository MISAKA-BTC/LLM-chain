from hashlib import sha256
import json
from pathlib import Path
from subprocess import CompletedProcess
from tempfile import TemporaryDirectory
import unittest

from testnet12_carriage_cli import check_export, check_refusal


class CarriageCli(unittest.TestCase):
    def setUp(self):
        self.target = Path(self.enterContext(TemporaryDirectory())).resolve() / "parent.bin"
        self.target.write_bytes(b"abc")
        self.cp = dict(block="a"*128, parent="b"*128, palwCommitment="c"*128, daa=9)
        self.saved = dict(checkpoint=self.cp, carriage=dict(bytes=3, sha256=sha256(b"abc").hexdigest()))
        self.report = dict(schema="misaka.palw.state-carriage.export.v1", verification="pinned-header-committed-root",
                           out=str(self.target), block=self.cp["block"], parent=self.cp["parent"], parentDaa=8,
                           stateRoot="d"*128, committedRoot=self.cp["palwCommitment"], bytes=3)

    def test_inner_and_committed_root_may_differ(self):
        report = check_export(self.saved, self.report, self.target)
        self.assertNotEqual(report["stateRoot"], report["committedRoot"])
        self.assertNotIn("out", report)

    def test_mismatched_header_or_payload(self):
        for key, value in (("block", "e"*128), ("parent", "f"*128), ("committedRoot", "d"*128),
                           ("stateRoot", "0"*128), ("parentDaa", 10), ("parentDaa", True),
                           ("bytes", 3.0), ("out", "other"), ("verification", "")):
            with self.subTest(key=key), self.assertRaises(ValueError):
                check_export(self.saved, self.report | {key: value}, self.target)
        self.target.write_bytes(b"abd")
        with self.assertRaisesRegex(ValueError, "bytes"):
            check_export(self.saved, self.report, self.target)

    def test_only_specific_json_refusal_is_accepted(self):
        inner, wrong = "a"*128, "b"*128
        message = f"state carriage: the pinned header's state has ADR-0043 root {inner}, not the caller's --state-root {wrong}"
        data = dict(ok=False, error=message, exitCode=1)
        raw = json.dumps(data).encode()
        check_refusal(CompletedProcess([], 1, b"", raw), inner, wrong)
        for code, out, err in [(0, b"", raw), (1, b"result", raw), (1, b"", b'{"ok": true,' + raw[1:]),
                               (1, b"", json.dumps(data | {"exitCode": True}).encode()),
                               (1, b"", raw.replace(b"state carriage", b"other error")),
                               (1, b"", raw.replace(wrong.encode(), inner.encode()))]:
            with self.subTest(code=code, out=out, err=err), self.assertRaises(ValueError):
                check_refusal(CompletedProcess([], code, out, err), inner, wrong)
