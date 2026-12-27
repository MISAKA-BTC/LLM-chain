import ctypes
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import devnet_mac_samples as mac


class PrivateMetrics(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.runtime = Path(temp.name)
        self.active = dict(pids=list(range(50,58)), peers=list("abcdefgh"))
        for index, pid in enumerate(self.active["pids"], 1):
            self.make(index, pid, 42400 + index)

    def make(self, index, pid, port, host="127.0.0.1"):
        cfg = dict(pid=pid, argv=["/private/misaka-rfc12-private-node", "--paid-devnet-node",
                                  f"--rpclisten-json={host}:{port}"])
        (self.runtime/f"node-{index}.json").write_text(json.dumps(cfg))

    def test_only_eight_unique_local_endpoints(self):
        self.assertEqual(mac.entries(self.runtime, self.active)[-1], (57, "h", 42408))
        for pid, port, address in [(57, 42401, "127.0.0.1"), (55, 42408, "127.0.0.1"),
                                   (57, 42408, "0.0.0.0"), (57, 65536, "127.0.0.1")]:
            with self.subTest(port=port, pid=pid, address=address):
                self.make(8, pid, port, address)
                with self.assertRaises(ValueError):
                    mac.entries(self.runtime, self.active)

    def test_darwin_rusage_v2(self):
        self.assertEqual(ctypes.sizeof(mac.Usage), 160)
        self.assertEqual(mac.Usage.start.offset, 80)
        self.assertEqual(mac.Usage.diskRead.offset, 144)
        self.assertEqual(mac.Usage.diskWrite.offset, 152)

    def test_wrong_network_never_reports_counters(self):
        with patch.object(mac, "usage"), patch.object(mac, "WsRpc") as rpc:
            rpc.return_value.call.side_effect = [dict(genesisHash="other"), dict(p2pId="id")]
            row = mac.point(None, dict(genesis="this"), (33, "id", 42000))
            self.assertEqual(row, dict(issue="ValueError", pid=33))
            self.assertEqual(rpc.return_value.call.call_count, 2)
