"""Private wallet only. The Rust snapshot format test consumes the same file."""
from copy import deepcopy
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import t13_owner_notices as wallet

FIXTURE = Path(__file__).resolve().parents[2] / "consensus/src/model/stores/isolated_recovery_v2/notice.json"


def h(n):
    return f"{n:0128x}"


def resolution(outcome, daa):
    return dict(outcome=outcome, at=dict(daa=daa, block=h(91), txid=h(92), index=1))


class Notices(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.source = Path(folder.name) / "snapshot"
        self.cursor = Path(folder.name) / "cursor"
        self.selected = Path(folder.name) / "selected"
        self.data = json.loads(FIXTURE.read_text())
        self.requests = self.data["history"]["requests"]
        self.r = self.requests[0]
        self.identity = {key: self.data["history"][key] for key in ("network", "genesis", "owner")}

    def poll(self, daa, tip=None, sink=None):
        self.data.update(daa=daa, tip=h(tip or daa))
        self.source.write_text(json.dumps(self.data))
        self.selected.write_text(json.dumps(dict(tip=self.data["tip"], daa=daa)))
        output = sink or io.StringIO()
        wallet.notify(self.source, self.cursor, output, identity=self.identity, selected=self.selected)
        self.events = [json.loads(x) for x in output.getvalue().splitlines()]
        return [e["status"] for e in self.events]

    def test_restart_and_inclusive_deadline(self):
        self.assertEqual(self.poll(84), ["waiting"])
        self.assertEqual(self.events[0]["request"], self.r)
        self.assertEqual(self.cursor.stat().st_mode & 0o777, 0o600)
        self.assertEqual(self.poll(84), [])
        self.assertEqual(self.poll(86), [])
        self.assertEqual(self.poll(87), ["eligible"])
        self.assertEqual(self.poll(96), [])
        self.assertEqual(self.poll(97), ["expired"])
        self.assertEqual(self.poll(96), ["retracted", "eligible"])

    def test_same_tx_sibling_and_empty_branch(self):
        self.poll(87)
        self.r["accepted"].update(block=h(17), daa=86)
        self.r["earliest"] = 89
        self.assertEqual(self.poll(87, tip=30), ["retracted", "waiting"])
        self.assertEqual([e["request"]["earliest"] for e in self.events], [87, 89])
        self.assertEqual(self.poll(89), ["eligible"])
        self.requests.clear()
        self.assertEqual(self.poll(80), ["retracted"])
        self.assertEqual(self.poll(81), [])
        self.requests.append(self.r)
        self.assertEqual(self.poll(86), ["waiting"])

    def test_cancel_finalize_and_rollback(self):
        self.poll(84)
        self.r["resolution"] = resolution("cancelled", 85)
        self.assertEqual(self.poll(85), ["cancelled"])
        self.r["resolution"] = resolution("finalized", 96)
        self.assertEqual(self.poll(96), ["retracted", "finalized"])
        self.assertEqual(self.poll(97), [])
        self.r["resolution"] = None
        self.assertEqual(self.poll(98), ["retracted", "expired"])

    def test_nonce_and_expiry_between_applications(self):
        self.poll(84)
        later = deepcopy(self.r)
        later.update(nonce=8, id=h(38), earliest=100, expires=100)
        later["accepted"].update(daa=97, txid=h(39), block=h(40))
        self.requests.append(later)
        self.assertEqual(self.poll(99), ["expired", "waiting"])
        later.update(nonce=7)
        with self.assertRaises(ValueError):
            self.poll(100)

    def test_bad_input_preserves_cursor(self):
        self.poll(84)
        saved = self.cursor.read_bytes()
        for field, value in [
            ("nonce", True), ("id", "ff"), ("earliest", 88), ("expires", 86), ("expires", 97),
            ("resolution", resolution("finalized", 86)), ("resolution", resolution("cancelled", 97)),
            ("resolution", resolution("other", 88)), ("secret", "absent"),
        ]:
            with self.subTest(field=field, value=value):
                self.requests[0] = dict(self.r, **{field: value})
                with self.assertRaises(ValueError):
                    self.poll(100)
                self.assertEqual(saved, self.cursor.read_bytes())
        self.source.write_text('{"daa":1,"daa":2}')
        with self.assertRaises(ValueError):
            wallet.notify(self.source, self.cursor, io.StringIO(), identity=self.identity, selected=self.selected)
        self.assertEqual(saved, self.cursor.read_bytes())

    def test_scope_and_tip_consistency(self):
        self.poll(84)
        with self.assertRaises(ValueError):
            self.poll(85, tip=84)
        for key in ("network", "genesis", "owner"):
            with patch.dict(self.data["history"], {key: h(44)}), self.assertRaises(ValueError):
                self.poll(85)
        with self.assertRaises(ValueError):
            self.poll(83)
        self.assertEqual(self.poll(87), ["eligible"])

    def test_failed_output_and_replace_retry(self):
        self.poll(84)
        old = self.cursor.read_bytes()
        broken = io.StringIO()
        with patch.object(broken, "flush", side_effect=OSError), self.assertRaises(OSError):
            self.poll(87, sink=broken)
        self.assertEqual(old, self.cursor.read_bytes())
        with patch.object(wallet.os, "replace", side_effect=OSError), self.assertRaises(OSError):
            self.poll(87)
        self.assertEqual(old, self.cursor.read_bytes())
        self.assertEqual(self.poll(87), ["eligible"])
        self.assertEqual(self.poll(87), [])

    def test_stale_export_cannot_retract_newer_branch(self):
        self.poll(84)
        old = self.source.read_bytes()
        self.poll(87)
        saved = self.cursor.read_bytes()
        self.source.write_bytes(old)
        for header in (dict(tip=h(87), daa=87), dict(tip=h(84), daa=87), dict(tip=h(85), daa=84), None):
            self.selected.write_text(json.dumps(header))
            out = io.StringIO()
            with self.assertRaises(ValueError):
                wallet.notify(self.source, self.cursor, out, identity=self.identity, selected=self.selected)
            self.assertEqual(out.getvalue(), "")
            self.assertEqual(saved, self.cursor.read_bytes())
        # A genuine rollback with a matching pinned header must still work.
        self.assertEqual(self.poll(84), ["retracted", "waiting"])

    def test_wrong_first_source(self):
        for key in self.identity:
            out = io.StringIO()
            with patch.dict(self.identity, {key: h(45)}), self.assertRaises(ValueError):
                self.poll(84, sink=out)
            self.assertEqual(out.getvalue(), "")
            self.assertFalse(self.cursor.exists())

    def test_incomplete_and_duplicate_history(self):
        self.poll(84)
        saved = self.cursor.read_bytes()
        second = deepcopy(self.r)
        second.update(nonce=8, earliest=100, expires=103)
        second["accepted"].update(daa=97, txid=h(45), block=h(46))
        for invalid in (second, {}, None):
            self.requests[:] = [self.r, invalid]
            out = io.StringIO()
            with self.assertRaises(ValueError):
                self.poll(98, sink=out)
            self.assertEqual(out.getvalue(), "")
            self.assertEqual(saved, self.cursor.read_bytes())

    def test_interrupted_replacement_repeats_retraction_then_same_phase(self):
        self.poll(84)
        saved = self.cursor.read_bytes()
        self.r["accepted"].update(block=h(33), daa=86)
        self.r["earliest"] = 89
        out = io.StringIO()
        write = out.write
        with patch.object(out, "write", side_effect=lambda s: 0 if out.tell() else write(s)), self.assertRaises(OSError):
            self.poll(86, sink=out)
        self.assertEqual(json.loads(out.getvalue())["status"], "retracted")
        self.assertEqual(saved, self.cursor.read_bytes())
        self.assertEqual(self.poll(86), ["retracted", "waiting"])
        self.assertEqual(self.events[0], json.loads(out.getvalue()))
        self.assertEqual(self.poll(86), [])

    def test_near_maximum_score(self):
        start = wallet.MAX - 3
        self.r["accepted"]["daa"] = start
        self.r.update(earliest=wallet.MAX, expires=wallet.MAX)
        self.assertEqual(self.poll(wallet.MAX), ["eligible"])
        self.r["accepted"]["daa"] += 1
        with self.assertRaises(ValueError):
            self.poll(wallet.MAX)


if __name__ == "__main__":
    unittest.main()
