"""Synthetic discovery cases. They do not count as a Devnet observation."""
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import t12_final_discovery as discovery


def h(n):
    return f"{n:0128x}"


def row(marker=24, daa=9):
    claim = bytes.fromhex(h(20))
    return {discovery.PREFIX + bytes.fromhex(h(marker)):
            discovery.FINAL.pack(claim, claim, claim, claim, claim, 0, claim, daa)}


class Discovery(unittest.TestCase):
    def setUp(self):
        self.headers = {h(i): dict(block=h(i), parent=h(i-1), blue=i, daa=8 + (i >= 2) + (i >= 5),
                                   palwCommitment=h(i+7)) for i in range(1, 8)}
        self.rows = {h(i): (row() if i >= 4 else {}) for i in range(1, 8)}
        for name, fn in (("selected", lambda peer, tip: self.headers[tip]),
                         ("read_committed_court_rows", lambda peer, cp: self.rows[cp["block"]])):
            stub = patch.object(discovery, name, side_effect=fn)
            stub.start()
            self.addCleanup(stub.stop)

    def test_first_committing_child_at_repeated_daa(self):
        for i in range(2, 8):
            self.assertEqual(discovery.locate(None, h(i), h(20)),
                             None if i < 4 else dict(child=h(4), marker=h(24)))
        with self.assertRaisesRegex(ValueError, "bound"):
            discovery.locate(None, h(7), h(20), limit=3)

    def test_inconsistent_history(self):
        for invalid in (row(25), {**row(), **row(25)}, {discovery.PREFIX: b""}, row(24, 8)):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                self.rows[h(4)] = invalid
                discovery.locate(None, h(5), h(20))
        self.headers[h(4)]["blue"] = 5
        with self.assertRaisesRegex(ValueError, "ancestry"):
            discovery.locate(None, h(5), h(20))

    def test_pin_observers_and_stop_on_reimport_or_timeout(self):
        peers = [Mock() for _ in range(4)]
        for p in peers:
            p.call.return_value = dict(sink=h(7), network="devnet-1")
        fleet = [dict(peer=i, genesis=h(30), params="a", schedule="b", importEpoch=1) for i in range(4)]
        with (patch.object(discovery, "identity") as identity,
              patch.object(discovery, "journal_target", return_value=(h(20), "aa"*32)),
              patch.object(discovery.time, "monotonic", return_value=100)):
            def run(until=101):
                return discovery.discover(peers, {}, "devnet-1", h(30), until=until)
            identity.side_effect = fleet * 2
            self.assertEqual(run()["child"], h(4))
            identity.side_effect = fleet + [dict(n, importEpoch=2) for n in fleet]
            with self.assertRaisesRegex(ValueError, "changed"):
                run()
            identity.side_effect = [fleet[0]] * 4
            with self.assertRaisesRegex(ValueError, "duplicate"):
                run()
            with self.assertRaisesRegex(ValueError, "timed out"):
                run(100)

    def test_ordinary_worker_handoff(self):
        with tempfile.TemporaryDirectory() as d:
            producer, panel = Path(d)/"miner", Path(d)/"panel"
            producer.mkdir()
            panel.mkdir()
            def read():
                return discovery.worker_files(producer, panel, h(3), h(4), 0)
            self.assertIsNone(read())
            def write(path, header):
                path.write_text(json.dumps(dict(header, attempt="aa"*32))+"\n{}\n"+json.dumps(dict(claim=h(20)))+"\n")
            write(producer/f"original-{h(20)}.jsonl", dict(slot=0))
            self.assertIsNone(read())
            replay = panel/f"panel-{h(20)}.jsonl"
            write(replay, dict(claim=h(20)))
            evidence = read()
            self.assertEqual(discovery.journal_target(evidence), (h(20), "aa"*32))
            write(replay, dict(claim=h(21)))
            with self.assertRaisesRegex(ValueError, "digest"):
                discovery.journal_target(evidence)
            with self.assertRaisesRegex(ValueError, "targets"):
                read()
            write(producer/f"original-{h(21)}.jsonl", dict(slot=0))
            with self.assertRaisesRegex(ValueError, "ambiguous"):
                read()
