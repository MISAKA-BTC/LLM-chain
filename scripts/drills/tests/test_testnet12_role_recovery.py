import io
import json
import signal
import tempfile
import sys
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import testnet12_role_recovery as recovery


class RoleRecovery(unittest.TestCase):
    def test_candidate_preview_remains_one_plan_without_starting_a_node(self):
        plan = dict(capacityGate="MEETS_SUPPLIED_BOUND", missingEvents=[])
        control = SimpleNamespace(prepare=Mock(return_value=plan))
        check = Mock(binary="/candidate", review={"tools": {"node": {"path": "/original"}}})
        with tempfile.TemporaryDirectory() as out:
            argv = ["recover", "--control-dir", out, "--destination", out, "--additional-growth-bytes", "1",
                    "--candidate-node", "/candidate", "--candidate-sha256", "b" * 64]
            with (patch.object(sys, "argv", argv), patch.object(recovery.os, "umask"),
                  patch.object(recovery, "load_controls", return_value=(control, None)),
                  patch.object(recovery, "Recovery", return_value=check),
                  patch.object(sys, "stdout", io.StringIO()) as stdout, patch.object(sys, "stderr", io.StringIO()) as stderr):
                self.assertEqual(recovery.main(), 0)
                self.assertEqual(json.loads(stdout.getvalue()), plan)
                self.assertEqual(json.loads(stderr.getvalue())["candidate"]["sha256"], "b" * 64)
                check.run.assert_not_called()

    def test_mac_stack_before_node_launch(self):
        import resource
        ceiling = 65520 * 1024
        with patch.object(recovery.sys, "platform", "darwin"), patch.object(resource, "getrlimit") as get:
            get.side_effect = [(8176 * 1024, ceiling), (ceiling, ceiling), (8192, 8192)]
            prefix = recovery.node_stack_prefix()
            self.assertEqual(prefix[0], "/bin/bash")
            self.assertEqual(recovery.node_stack_prefix(), [])
            with self.assertRaisesRegex(RuntimeError, "ceiling"):
                recovery.node_stack_prefix()

    def test_early_exit_preserves_startup_error_and_records_status(self):
        with tempfile.TemporaryDirectory() as out, patch.object(recovery, "node_stack_prefix", return_value=[]), \
                patch.object(recovery.subprocess, "Popen") as start:
            child = start.return_value
            child.poll.return_value = child.returncode = -6
            child.pid = 11
            probe = SimpleNamespace(capacity=Mock(), check_inputs=Mock(), out=Path(out), binary="fixture",
                                    routes=SimpleNamespace(PORT_FLAGS={}, assemble_argv=lambda *args: []),
                                    review=None, clock="offline", origin_ms=1,
                                    c=SimpleNamespace(digest=lambda _: "hash", no_open=Mock()))
            with self.assertRaisesRegex(RuntimeError, "startup failed"):
                with recovery.Recovery.launch(probe, "fixture", Path(out), 0, False):
                    self.fail("dead process became ready")
            record = json.loads((Path(out) / "fixture-exit.json").read_bytes())
            self.assertTrue(record["exitedBeforeStop"])
            self.assertEqual(record["exitCode"], -6)
            child.send_signal.assert_not_called()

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
