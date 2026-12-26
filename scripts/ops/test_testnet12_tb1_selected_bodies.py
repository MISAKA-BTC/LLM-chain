"""Synthetic service pins and bounded streams, no public RPC."""
from copy import deepcopy
import gzip
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from test_testnet12_tb1_freeze_occupancy import capture, raw
import testnet12_tb1_selected_bodies as bodies


class BodyAuditTests(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        history = capture()
        self.trace = raw(history)
        self.digest = sha256(self.trace).hexdigest()
        who, point = history["pins"][0]
        self.snapshot = dict(traceHash=self.digest,
                             observations=[[dict(who, peer=str(i)), point.copy(), []] for i in range(4)],
                             services=[dict(ActiveState="active", MainPID=str(i+9), InvocationID=f"{i:032x}",
                                            unit="node", boot=f"{i:064x}", service="1"*64, cmdline="2"*64,
                                            exe="3"*64) for i in range(4)])
        for name in ("begin", "end"):
            (self.root / (name+".json")).write_bytes(raw(self.snapshot))

    def test_observer_changes_rejected(self):
        for field, value in (("MainPID", "12"), ("exe", "b"*64), ("boot", "1".zfill(64)), ("ActiveState", "failed")):
            end = deepcopy(self.snapshot)
            end["services"][0][field] = value
            (self.root / "end.json").write_bytes(raw(end))
            with self.subTest(field=field), self.assertRaises(ValueError):
                bodies.bracket(self.root, self.digest)
        self.snapshot["observations"][3][1]["blue"] += 1
        (self.root / "end.json").write_bytes(raw(self.snapshot))
        with self.assertRaises(ValueError):
            bodies.bracket(self.root, self.digest)

    def test_matching_rows_are_only_diagnostics(self):
        def stream(i, data):
            (self.root / f"{i}.jsonl.gz").write_bytes(gzip.compress(data))
        rows = b'{"id":"a"}\n'*3
        for i in range(4):
            stream(i, rows)
        with patch.object(bodies, "bind", side_effect=lambda row, block: [(bodies.COINBASE, block["id"], None)]):
            result = bodies.audit(self.trace, self.root)
            self.assertEqual(result["observed"], 3)
            self.assertFalse(result["closeAdmissionProven"] or result["signingAuthorized"])
            for altered in (rows[:-11], rows*2, rows.replace(b'"a"', b'"b"')):
                stream(3, altered)
                with self.assertRaises(ValueError):
                    bodies.audit(self.trace, self.root)
