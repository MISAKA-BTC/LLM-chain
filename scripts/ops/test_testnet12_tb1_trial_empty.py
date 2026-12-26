from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import tempfile
import threading
import unittest

from testnet12_tb1_trial_empty import EmptyPass
from testnet12_tb1_trial_progress import document


class Revocation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.path = Path(tmp.name).resolve()/'heartbeat-permit.json'
        self.point = dict(sink='ab'*64, virtual=201)
        self.child = 'ef'*64
        self.ctrl = EmptyPass(self.path, self.point)

    def native(self):
        # Same create_new semantics as HistoricalHeartbeatPermit::claim_empty_child.
        try:
            with self.ctrl.record.open('xb') as out:
                self.ctrl.record.chmod(0o600)
                out.write(bytes.fromhex(self.child))
        except FileExistsError:
            return False
        self.ctrl.journal.write_bytes(bytes.fromhex(self.point['sink']+self.child))
        self.ctrl.journal.chmod(0o600)
        return True

    def test_concurrent_decision_has_one_winner(self):
        barrier = threading.Barrier(2)
        def compete():
            barrier.wait()
            return self.native()
        with self.ctrl.active(), ThreadPoolExecutor(1) as pool:
            pending = pool.submit(compete)
            barrier.wait()
            won = self.ctrl.cancel()
            self.assertNotEqual(won, pending.result())
        if won:
            self.ctrl.check_cancelled()
        else:
            self.ctrl.check_submitted(self.child)

    def test_legacy_wire_cannot_be_used_as_a_cancellation(self):
        with self.ctrl.active():
            self.assertEqual(document(self.path), dict(revocableCoinbaseOnlySink=self.point['sink'], daa=201))
            self.assertTrue(self.ctrl.cancel())
        self.assertFalse(self.native())
        self.ctrl.check_cancelled()
        with self.assertRaises(ValueError), EmptyPass(self.path, self.point).active():
            self.fail('reopened cancelled parent')

    def test_native_wins_before_journal_is_visible(self):
        with self.ctrl.active():
            self.ctrl.record.touch(mode=0o600)
            self.assertFalse(self.ctrl.cancel())
        with self.assertRaises(ValueError):
            self.ctrl.check_cancelled()
        with self.assertRaises(ValueError):
            self.ctrl.check_submitted(self.child)
        self.assertEqual(self.ctrl.record.read_bytes(), b'')

    def test_native_and_journal_must_agree(self):
        with self.ctrl.active():
            self.assertTrue(self.native())
            self.assertFalse(self.ctrl.cancel())
        self.ctrl.check_submitted(self.child)
        with self.assertRaises(ValueError):
            self.ctrl.check_submitted('cd'*64)
        self.ctrl.temp.touch()
        with self.assertRaises(ValueError):
            self.ctrl.check_submitted(self.child)

    def test_restart_does_not_clear_an_old_attempt(self):
        self.ctrl.temp.touch()
        with self.assertRaises(ValueError), self.ctrl.active():
            self.fail('unreconciled submission')
        self.assertTrue(self.ctrl.temp.exists())
        self.assertFalse(self.path.exists())
