import json
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from palw_isolated_peer_history import RESERVE, observe_removal


class PeerHistoryTest(unittest.TestCase):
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
