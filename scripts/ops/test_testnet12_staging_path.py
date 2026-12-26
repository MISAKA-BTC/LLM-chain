from hashlib import sha256
from unittest import TestCase
from unittest.mock import patch

import testnet12_staging_path as staging


class Path(TestCase):
    def setUp(self):
        self.reader = dict(peerSha256=sha256(b"reader").hexdigest(), importEpoch=3)
        self.who = dict(peer="reader", importEpoch=3)
        self.a = dict(block="a", parent="p", daa=7, blue=10)
        self.b = dict(block="b", parent="a", daa=7, blue=11)
        self.c = dict(block="c", parent="b", daa=8, blue=13)

    def run_trace(self, start, end, epoch=3):
        points = {p["block"]: p for p in (self.a, self.b, self.c)}
        with patch.object(staging, "identity", side_effect=[self.who, dict(self.who, importEpoch=epoch)]), \
             patch.object(staging, "selected", side_effect=lambda rpc, key: points[key]):
            return staging.trace(None, self.reader, start, end)

    def test_same_block_same_daa_child_and_longer_path(self):
        self.assertEqual(self.run_trace(self.a, self.a)["edges"], 0)
        self.assertEqual(self.run_trace(self.a, self.b)["edges"], 1)
        self.assertEqual(self.run_trace(self.a, dict(self.c, parentDaa=7))["edges"], 2)

    def test_same_daa_sibling(self):
        self.assertRaisesRegex(ValueError, "ancestor", self.run_trace, dict(self.a, block="other"), self.b)

    def test_state_or_reader_changed(self):
        self.assertRaisesRegex(ValueError, "checkpoint", self.run_trace, dict(self.a, daa=6), self.c)
        self.assertRaisesRegex(ValueError, "parent DAA", self.run_trace, self.a, dict(self.c, parentDaa=8))
        self.assertRaisesRegex(ValueError, "unstable", self.run_trace, self.a, self.c, 4)
