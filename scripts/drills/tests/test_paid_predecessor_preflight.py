"""Synthetic archive inputs only. No signatures or active nodes."""
import hashlib
import os
from pathlib import Path
import struct
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_predecessor_preflight as probe
from mac_paid_devnet_genesis import smollm2_opening


class TestPreflight(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.home = Path(directory.name)
        self.seats = []
        for i in range(1, 5):
            seat = self.home / f"node-{i}" / "keys" / "tb1-predecessor"
            seat.mkdir(parents=True, mode=0o700)
            path = seat / "signing.seed"
            path.write_bytes(bytes(32))
            path.chmod(0o600)
            self.seats.append(path)
        self.manifest = dict(network="devnet-1", genesis="a", consensusParamsId="b", consensusScheduleId="c",
                             build=dict(privateIntegrationConfig=True), fullDaa=16, recoveryDaa=40)
        self.snapshot = dict(comparedShutdownIdentities=True,
                             checkpoint=dict(genesis="a", params="b", schedule="c", block="d", daa=40, parentDaa=39))
        self.encode([1, 2, 3, 4])

    def encode(self, values):
        remaining = [bytes([k])*2592 for k in range(5, 34)]
        raw, terms = probe.genesis_terms(bytes([1])*64, [bytes([i])*2592 for i in range(1, 5)], remaining[0],
                                        remaining[1:17], remaining[17:21], remaining[21:25], remaining[25:29])
        raw = raw[:64] + b"".join(bytes([v])*2592 for v in values) + raw[-88:]
        self.genesis = (struct.pack("<8sIQQ", b"MSKPDV04", 1, 16, 40)
                        + terms[:96] + raw + terms[96+10520:] + smollm2_opening())
        digest = hashlib.sha3_512(b"MISAKA/private/TB1/isolated-bootstrap/v1"+raw).hexdigest()
        self.plan = dict(planId=digest, planBorshHex=raw.hex())
        self.manifest.update(manifestSha256=hashlib.sha256(self.genesis).hexdigest(), predecessorPlan=digest)

    def assess(self):
        with patch.object(Path, "open", side_effect=AssertionError("opened custody file")):
            return probe.assess(self.home, self.snapshot, self.manifest, self.plan, self.genesis)

    def test_exact_selected_boundary_never_approves(self):
        for score in (39, 40, 41):
            self.snapshot["checkpoint"]["daa"] = score
            result = self.assess()
            self.assertEqual(result["status"], "BLOCKED" if score < 40 else "LIVE_CHECKS_REQUIRED")
            for key in ("signingAuthorized", "originalJournalsVerified", "gc2BootstrapVerified", "liveEligibilityChecked"):
                self.assertIs(result[key], False)
        self.snapshot["comparedShutdownIdentities"] = False
        self.assertEqual(self.assess()["reasons"], ["shutdown-identities-not-pinned"])

    def test_plan_binding_even_with_consistent_alternative_digests(self):
        self.plan["planBorshHex"] = "aa"*10520
        with self.assertRaisesRegex(ValueError, "plan"):
            self.assess()
        for values in ([1, 2, 1, 4], [0, 2, 3, 4]):
            self.encode(values)
            with self.assertRaisesRegex(ValueError, "public key"):
                self.assess()

    def test_mixed_legacy_and_missing(self):
        (self.seats[0].parent.parent / "predecessor.seed").touch()
        (self.seats[1].parent / "committee-seat.json").touch()
        self.seats[2].unlink()
        self.seats[3].chmod(0o644)
        self.assertEqual(self.assess()["seatLayout"],
                         ["legacy-or-mixed-layout", "ambiguous-seat", "missing-seat", "invalid-seat"])

    def test_links_and_incorrect_file_size(self):
        self.seats[0].unlink()
        self.seats[0].symlink_to(self.seats[1])
        self.seats[2].unlink()
        self.seats[2].hardlink_to(self.seats[1])
        self.seats[3].write_bytes(bytes(33))
        self.assertEqual(self.assess()["seatLayout"], ["invalid-seat"] * 4)

    def test_changed_terms_even_if_rehashed(self):
        for start, end in [(12, 20), (60, 124), (10644, 13236), (85812, 99814)]:
            self.encode([1, 2, 3, 4])
            self.genesis = self.genesis[:start] + bytes(end-start) + self.genesis[end:]
            self.manifest["manifestSha256"] = hashlib.sha256(self.genesis).hexdigest()
            with self.subTest(start=start), self.assertRaises(ValueError):
                self.assess()

    def test_entry_rejects_linked_inspection_before_open(self):
        member = self.home / "inspection.json"
        for create in (member.symlink_to, member.hardlink_to):
            create(self.seats[0])
            with patch.object(os, "fdopen", side_effect=AssertionError("read linked input")):
                with self.assertRaisesRegex(ValueError, "regular archive member"):
                    probe.preflight(self.home)
            member.unlink()

    def test_nested_directory_link_rejected(self):
        link = self.home / "data"
        link.symlink_to(self.seats[0].parent)
        with patch.object(os, "fdopen", side_effect=AssertionError("read via directory link")):
            with self.assertRaises(OSError):
                probe.read_public(self.home, "data/signing.seed", 64)
