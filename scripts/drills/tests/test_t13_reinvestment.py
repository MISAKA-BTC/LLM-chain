"""Synthetic ledger and local journal tests only. No live worker is involved."""
import hashlib
from pathlib import Path
import struct
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import t13_reinvestment as audit
from test_t13_payment_reuse import RUN, MODEL, ServiceObserver, fixtures, h, reuse


def key(n):
    return bytes.fromhex(h(n))


def u32(n):
    return struct.pack("<I", n)


def u64(n):
    return struct.pack("<Q", n)


def vector(data):
    return u32(len(data)) + data


def digest(data):
    return hashlib.blake2b(data).digest()


class WorkerTests(unittest.TestCase):
    observers = 4

    def setUp(self):
        peers = self.peers = [ServiceObserver(i) for i in range(self.observers)]
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        packet = self.root / f"resident-job-{h(93)}-2.signed"
        packet.write_bytes(fixtures.PACKET)
        income = self.root / f"autonomous-income-{h(94)}-1"
        income.write_bytes(b"earned")
        prior = reuse.collect(peers, RUN, MODEL, h(130), h(2), recipient=h(300))
        wire = b"selected signed transaction"
        for peer in peers:
            peer.height = 100
            peer.spend["signedTransactionSha256"] = hashlib.sha256(wire).hexdigest()
        self.spent = reuse.collect(peers, RUN, MODEL, h(130), h(2), recipient=h(300), offer=h(231),
                                   previous=prior, packet=packet, income_journal=income)
        self.spent["previousSha256"] = "c"*64
        trial = digest(vector(b"resident-job-trial/v1") + key(93) + u64(2))
        action = digest(vector(b"MISAKA/autonomous/funded-action/v1") + key(1) + key(50) + vector(b"job-" + trial.hex().encode()))
        rid = digest(vector(b"MISAKA/reinvestment-observation/v1") + key(94) + action)
        self.intent = self.root / f"funded-action-{action.hex()}.intent"
        self.intent.write_bytes(key(77))
        self.signed = self.root / f"funded-action-{action.hex()}.signed"
        self.signed.write_bytes(digest(wire) + wire)
        self.reservation = self.root / f"autonomous-reservation-{h(94)}-2"
        source = key(710) + u32(2)
        self.reservation.write_bytes(action + key(77) + u32(1) + source + b"\x03" + u64(1) + u64(4)
                                     + u64(len(wire)) + key(40) + u64(1) + u64(41))
        self.receipt = self.root / f"autonomous-reinvested-{rid.hex()}"
        self.receipt.write_bytes(b"\x01\x00" + key(94) + action + key(301) + source + key(720)
                                 + u64(1) + key(720) + u32(0) + u64(3) + key(100) + key(7101) + u64(1))
        for peer in peers:
            peer.height = 101

    def verify(self, peer="0"):
        return audit.verify(self.peers, RUN, self.spent, self.root, h(50), peer, 2, h(101))

    def test_later_child_confirms_worker_record_without_live_change(self):
        result = self.verify()
        self.assertEqual(result["workerRecord"]["policy"], h(94))
        self.assertEqual(result["workerRecord"]["observedAt"], h(100))
        self.assertEqual(result["unattended"], "not_checked")
        self.assertEqual(result["signingAuthority"], "not_checked")

    def test_unknown_worker_and_mixed_import_epoch(self):
        with self.assertRaises(ValueError):
            self.verify("unrelated")
        self.peers[0].epoch += 1
        with self.assertRaises(ValueError):
            self.verify()

    def test_witness_replacement_even_with_valid_local_checksum(self):
        wire = b"other signed transaction"
        self.signed.write_bytes(digest(wire) + wire)
        with self.assertRaisesRegex(ValueError, "complete selected"):
            self.verify()

    def test_invalid_journals(self):
        for path, offsets in ((self.intent, [0]), (self.reservation, [0, 64, 128, 132, 196, 200, 201, 209, 217, 289]),
                              (self.receipt, [0, 2, 66, 130, 194, 258, 262, 326, 334, 398, 402, 410, 474, 538])):
            original = path.read_bytes()
            for offset in offsets:
                with self.subTest(path=path.name, offset=offset):
                    changed = bytearray(original)
                    changed[offset] ^= 1
                    path.write_bytes(changed)
                    with self.assertRaises(ValueError):
                        self.verify()
            path.write_bytes(original)

    def test_reorg_detaches_original_spend(self):
        self.peers[2].orphan = h(235)
        with self.assertRaises(ValueError):
            self.verify()

    def test_unrelated_reimbursement_is_rejected(self):
        self.spent["source"] = "expense_refund"
        with self.assertRaisesRegex(ValueError, "earned-service"):
            self.verify()


class EightWorkerTests(WorkerTests):
    observers = 8

    def test_historical_fleet_cannot_shrink(self):
        result = self.verify()
        self.assertEqual(len(result["nodes"]), 8)
        self.peers = self.peers[:4]
        with self.assertRaises(ValueError):
            self.verify()

    def test_last_peer_drift(self):
        self.peers[-1].epoch += 1
        with self.assertRaises(ValueError):
            self.verify()


if __name__ == "__main__":
    unittest.main()
