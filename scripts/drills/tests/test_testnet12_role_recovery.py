import signal
import sys
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import testnet12_role_recovery as recovery


class RoleRecovery(unittest.TestCase):
    def test_last_attempt_requires_matching_complete_lines(self):
        peer = "127.0.0.1:40800"
        start = f"IBD started with peer {peer}\n"
        done = f"IBD with peer {peer} completed successfully\n"
        failed = f"IBD with peer {peer} completed with error: retry\n"
        check = lambda *lines: recovery.check_ibd(lines, peer)
        self.assertIsNone(check(start, done, start, failed))
        self.assertIsNone(check(start, done.rstrip()))
        self.assertEqual(check(start, failed, start, done), [start.strip(), done.strip()])
        observed = recovery.ibd_attempt([start, done], peer)
        recovery.verify_closed_ibd([start, done, "shutdown complete\n"], peer, observed)
        for tail in ([start], [start, failed], [start, done], [start.rstrip()]):
            with self.assertRaises(RuntimeError):
                recovery.verify_closed_ibd([start, done, *tail], peer, observed)
        for lines in [(done,), (start, failed, done), (start, done.replace("40800", "40801"))]:
            with self.assertRaises(RuntimeError):
                check(*lines)

    def test_require_only_original_donor(self):
        receiver = SimpleNamespace(rpc=Mock())
        peer = SimpleNamespace(peer="expected")
        row = dict(id=peer.peer, address=dict(ip="127.0.0.1", port=41800))
        for peers in [[row, row], [dict(row, id="other")], [dict(row, address=dict(ip="::1", port=41800))], None]:
            receiver.rpc.call.return_value = dict(peerInfo=peers)
            with self.assertRaises(RuntimeError):
                recovery.adjacency(receiver, peer, 41800)
        receiver.rpc.call.return_value = dict(peerInfo=[row])
        self.assertEqual(recovery.adjacency(receiver, peer, 41800), row)

    def test_exit_zero_before_signal_is_not_a_verified_shutdown(self):
        process = Mock()
        process.poll.return_value = 0
        with self.assertRaises(RuntimeError):
            recovery.stop(process)
        process.send_signal.assert_not_called()
        process.poll.return_value = None
        process.wait.return_value = 0
        self.assertEqual(recovery.stop(process), 0)
        process.send_signal.assert_called_once_with(signal.SIGINT)
