"""Offline-only synthetic predecessor seat and interrupted archive checks."""
import hashlib
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_predecessor_keys as audit


class TestPublicMatch(unittest.TestCase):
    def setUp(self):
        work = TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.seeds = []
        self.public = [bytes([i]) * 2592 for i in range(1, 5)]
        self.plan = dict(planBorshHex=(bytes(64) + b"".join(self.public) + bytes(88)).hex())
        for i in range(1, 5):
            p = self.root
            for name in (f"node-{i}", "keys", "tb1-predecessor"):
                p = p / name
                p.mkdir(mode=0o700)
            seed = p / "signing.seed"
            seed.write_bytes(bytes([i]) * 32)
            seed.chmod(0o600)
            self.seeds.append(seed)
        self.enterContext(patch.object(audit, "check_genesis_openssl", return_value="unused"))
        self.derive = self.enterContext(patch.object(audit, "_derive_public_key", side_effect=lambda _, s: s * 81))

    def test_all_ordered_public_entries(self):
        self.assertEqual(audit.match_seats(self.root, self.plan), [hashlib.sha256(x).hexdigest() for x in self.public])
        self.assertEqual(self.derive.call_count, 4)

    def test_position_is_not_a_set(self):
        a, b = self.seeds[:2]
        a.write_bytes(bytes([2])*32)
        b.write_bytes(bytes([1])*32)
        with self.assertRaisesRegex(ValueError, "seat 1"):
            audit.match_seats(self.root, self.plan)

    def test_missing_never_recreated(self):
        self.seeds[0].unlink()
        with self.assertRaises(FileNotFoundError):
            audit.match_seats(self.root, self.plan)
        self.assertFalse(self.seeds[0].exists())
        self.derive.assert_not_called()

    def test_multiple_or_redirected_access(self):
        seed = self.seeds[0]
        other = seed.parent / "other"
        os.link(seed, other)
        with self.assertRaises(ValueError):
            audit.match_seats(self.root, self.plan)
        seed.unlink()
        seed.symlink_to(other)
        with self.assertRaises(ValueError):
            audit.match_seats(self.root, self.plan)
        seed.unlink()
        other.rename(seed)
        moved = seed.parent.with_name("moved")
        seed.parent.rename(moved)
        seed.parent.symlink_to(moved, target_is_directory=True)
        with self.assertRaises(OSError):
            audit.match_seats(self.root, self.plan)
        self.derive.assert_not_called()

    def test_replaced_during_derivation(self):
        def change(_, content):
            original = self.seeds[0]
            updated = original.with_suffix(".tmp")
            updated.write_bytes(content)
            updated.chmod(0o600)
            updated.replace(original)
            return content * 81
        self.derive.side_effect = change
        with self.assertRaisesRegex(ValueError, "changed during derivation"):
            audit.match_seats(self.root, self.plan)

    def test_permissions_and_multiple_layouts(self):
        seed = self.seeds[0]
        seed.chmod(0o644)
        with self.assertRaises(ValueError):
            audit.match_seats(self.root, self.plan)
        seed.chmod(0o600)
        (seed.parent / "committee-seat.json").touch()
        with self.assertRaises(ValueError):
            audit.match_seats(self.root, self.plan)
        self.derive.assert_not_called()


class TestResumedArchive(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home, self.origin = Path(temp.name)/"resume", Path(temp.name)/"original"
        self.prefix = dict(sha256="a"*64, epochs=[0]*4)
        self.snapshot = dict(isolatedNativeCrossing=dict(interruptedPrefix=self.prefix))
        for parent in (self.home, self.origin):
            parent.mkdir()
            for name in ("inspection.json", "paid-genesis-short-court.borsh", "predecessor-plan.json", "paid-native-pq.json"):
                (parent/name).write_bytes(b"stub")
        self.history = self.enterContext(patch.object(audit, "interrupted_history",
                                         return_value=dict(self.prefix, terminal={}, checkpoint={})))

    def test_original_is_explicit_and_prefix_specific(self):
        self.assertEqual(audit.original_source(self.home, self.origin, self.snapshot, {}), self.origin)
        for source, archive in ((None, self.snapshot), (self.home, self.snapshot), (self.origin, {})):
            with self.assertRaises(ValueError):
                audit.original_source(self.home, source, archive, {})
        self.history.return_value["sha256"] = "b"*64
        with self.assertRaisesRegex(ValueError, "history differs"):
            audit.original_source(self.home, self.origin, self.snapshot, {})

    def test_local_custody_is_ambiguous_on_resumed_node(self):
        (self.home/"node-1/keys/tb1-predecessor").mkdir(parents=True)
        with self.assertRaisesRegex(ValueError, "mixed"):
            audit.original_source(self.home, self.origin, self.snapshot, {})
        self.history.assert_not_called()

    def test_mismatched_trial_stops_before_key_read(self):
        (self.origin/"paid-native-pq.json").write_bytes(b"other")
        with self.assertRaisesRegex(ValueError, "trial material"):
            audit.original_source(self.home, self.origin, self.snapshot, {})
        self.history.assert_not_called()

    def test_blocked_never_opens_a_seat(self):
        (self.home/"inspection.json").write_text('{"manifest":{}}')
        (self.home/"predecessor-plan.json").write_text('{}')
        with patch.object(audit, "readback", return_value={}), patch.object(audit, "assess", return_value=dict(
                status="BLOCKED", signingAuthorized=False)), patch.object(audit, "match_seats") as match:
            result = audit.verify(self.home)
        self.assertFalse(result["publicKeysMatched"] or result["signingAuthorized"])
        match.assert_not_called()
