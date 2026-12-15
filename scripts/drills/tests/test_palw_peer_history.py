import json
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from palw_isolated_peer_history import RESERVE, observe_removal, stop_owned


class PeerHistoryTest(unittest.TestCase):
    def test_shutdown_checks_real_exit_and_process_group(self):
        with tempfile.TemporaryDirectory() as tmp:
            record = Path(tmp) / "receiver-exit.json"
            child = subprocess.Popen([sys.executable, "-c",
                                      "import signal,sys;signal.signal(signal.SIGTERM,lambda *_:sys.exit(0));"
                                      "print('ready',flush=True);signal.pause()"],
                                     stdout=subprocess.PIPE, start_new_session=True)
            with child:
                self.assertEqual(child.stdout.readline(), b"ready\n")
                stop_owned(child, record)
            self.assertEqual(json.loads(record.read_text()),
                             dict(pid=child.pid, requested=True, returncode=0, groupRemaining=False))

    def test_late_crash_surviving_group_or_unrequested_exit_fails(self):
        for first, code, remaining in [(None, -11, False), (None, 0, True), (0, 0, False)]:
            with self.subTest(code=code, remaining=remaining), tempfile.TemporaryDirectory() as tmp:
                proc = Mock(pid=73)
                proc.poll.return_value = first
                proc.wait.return_value = code
                record = Path(tmp) / "receiver-exit.json"
                with patch("palw_isolated_peer_history.os.killpg", side_effect=None if remaining else ProcessLookupError):
                    with self.assertRaisesRegex(ValueError, "node shutdown failed"):
                        stop_owned(proc, record)
                self.assertEqual(json.loads(record.read_text())["returncode"], code)

    def test_requires_live_removal_of_original_selected_block(self):
        client = Mock(buf=b"frames")
        events = [
            {"removedChainBlockHashes": [], "addedChainBlockHashes": ["x"]},
            {"removedChainBlockHashes": ["x", "original"], "addedChainBlockHashes": ["canonical"]},
        ]
        client._recv_frame.side_effect = [
            (1, json.dumps({"method": "virtualChainChangedNotification", "params": {"VirtualChainChanged": e}}).encode())
            for e in events
        ]
        with tempfile.TemporaryDirectory() as tmp, patch("palw_isolated_peer_history.shutil.disk_usage", return_value=Mock(free=2*RESERVE)):
            root = Path(tmp)
            observe_removal(client, "original", [], root, time.monotonic()+5)
            self.assertEqual(json.loads((root/"observed-removal.json").read_text()), events[1])

    def test_disconnected_subscription_cannot_pass(self):
        client = Mock(buf=b"frame")
        client._recv_frame.return_value = 8, b""
        with tempfile.TemporaryDirectory() as tmp, patch("palw_isolated_peer_history.shutil.disk_usage", return_value=Mock(free=2*RESERVE)):
            root = Path(tmp)
            with self.assertRaisesRegex(ValueError, "subscription closed"):
                observe_removal(client, "original", [], root, time.monotonic()+5)
            self.assertFalse((root/"observed-removal.json").exists())
