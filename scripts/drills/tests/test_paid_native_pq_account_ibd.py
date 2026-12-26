"""Synthetic evidence for empty-store account sync."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_native_pq_account_ibd as ibd


class Sync(unittest.TestCase):
    def test_genesis_is_required_only_on_fresh_peers(self):
        rows = [dict(peer=str(i), links=[], sink="tip" if i == 0 else "genesis") for i in range(4)]
        ibd.require_disconnected(rows, "genesis", "tip", False)
        with self.assertRaises(ValueError):
            ibd.require_disconnected(rows, "genesis", "tip", True)
        for r in rows:
            r["sink"] = "tip"
        ibd.require_disconnected(rows, "genesis", "tip", True)
        with self.assertRaises(ValueError):
            ibd.require_disconnected(rows, "genesis", "tip", False)
        rows[1]["links"] = ["0"]
        with self.assertRaises(ValueError):
            ibd.require_disconnected(rows, "genesis", "tip", True)

    def test_storage(self):
        row = dict(kind="palwPrunedStorage", version=1, isArchival=False, utxoIndex=True,
                   pruningPoint="genesis", pruningPointDaa=0, nowDaa=68, pruningDepth=74920)
        ibd.check_storage(row, 1, "genesis", 68)
        for diff in [dict(isArchival=True), dict(pruningPoint="tip"), dict(pruningPointDaa=False),
                     dict(utxoIndex=False), dict(pruningDepth=1), dict(nowDaa=67)]:
            with self.assertRaises(ValueError):
                ibd.check_storage(dict(row, **diff), 1, "genesis", 68)

    def test_databases(self):
        def db(names):
            return [dict(identitySha256=i) for i in names]
        ibd.check_stores(db("aefg"), db("abcd"), db("aefg"))
        for names in ("abfg", "aefb", "befg", "aefe", "aefh"):
            with self.assertRaises(ValueError):
                ibd.check_stores(db(names), db("abcd"), db("aefg"))

    def test_ibd_log(self):
        lines = [b"IBD started with peer hub", b"syncing ahead from current pruning point",
                 b"IBD: 137 missing block bodies to sync from peer hub (header sync complete; first "
                 +b"a"*128+b" DAA 0, last "+b"b"*128+b" DAA 68)",
                 b"IBD: Processed 137 block bodies (100%)", b"IBD with peer hub completed successfully"]
        def check(log):
            return ibd.ibd_log(log, "hub", dict(blue=137, daa=68, block="b"*128))

        raw = b"\n".join(lines)
        self.assertEqual(check(raw), 137)
        for i in range(len(lines)):
            with self.assertRaises(ValueError):
                check(b"\n".join(lines[:i]+lines[i+1:]))
        for invalid in (raw.replace(b"137", b"0"), raw.replace(b"Processed 137", b"Processed 136"),
                        raw.replace(b"b"*128, b"c"*128), raw.replace(b"hub completed", b"other completed"),
                        raw.replace(b"from peer hub", b"from peer other"), raw+b"\n"+raw,
                        b"\n".join(lines[:3]+[b"IBD with peer hub completed with error: stopped", lines[0]]+lines[3:])):
            with self.assertRaises(ValueError):
                check(invalid)
