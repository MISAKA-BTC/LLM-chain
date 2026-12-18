"""Recheck the exact model change outputs after registration without forwarding arbitrary RPC."""
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_mad2_index as fixture
import testnet12_mad2_recheck as rc
import testnet12_mad2_recheck_worker as worker
import smol_admission_carriers as c


class ModelIndex(TestCase):
    def setUp(self):
        self.current = worker.follow.gate.IDENTITY
        self.identity = dict(self.current, params="ab"*32, schedule="bc"*32)
        self.stage = dict(genesis=self.current["genesis"])
        self.models = [f"{i+1:02x}"*64 for i in range(7)]
        self.binding = rc.BINDING+":0"
        self.second = "34"*64+":0"
        self.points = sorted([self.binding, self.second])

    def config(self, points, *, registered=True, unit=rc.IBM, ordinary=False):
        return rc.config("aa"*32, rc.PORTS[unit], self.current if ordinary else self.identity,
                         None if ordinary else self.stage, self.models, registered=registered, model_points=points)

    def test_registered_change_or_ordinary_binding_only(self):
        for points in (self.points, [self.second]):
            self.assertEqual(self.config(points)["model_points"], points)
            self.assertRaises(ValueError, self.config, points, registered=False)
            self.assertRaises(ValueError, self.config, points, ordinary=True)
            other = next(k for k in rc.PORTS if k != rc.IBM)
            self.assertRaises(ValueError, self.config, points, unit=other)
        self.assertEqual(self.config([self.binding], ordinary=True)["model_points"], [self.binding])
        for bad in ([], [self.binding], [self.second]*2, [self.second[:-1]+"1"],
                    list(reversed(self.points)), [self.second, "56"*64+":0"]):
            self.assertRaises(ValueError, self.config, bad)

    def test_original_reservation_sources(self):
        rows = dict(binding=rc.BINDING, enrollment=self.second[:-2], proposal="78"*64)
        with patch.object(rc, "lookup", side_effect=lambda db, k: dict(txid=rows[k])):
            self.assertEqual(rc.model_points(None, "proposal"), self.points)
            self.assertEqual(rc.model_points(None, "vote"), [rows["proposal"]+":0"])
            rows["binding"] = "44"*64
            self.assertRaises(ValueError, rc.model_points, None, "proposal")

    def test_transport_fresh_and_limited_to_two_reads_per_confirmation(self):
        f = fixture.Index()
        self.addCleanup(f.doCleanups)
        f.setUp()
        f.keys = self.points
        for key, row, coin in zip(f.keys, f.rows[::2], f.coins, strict=True):
            row["outpoint"] = dict(transactionId=key[:-2], index=0)
            coin["outpoint"] = key
        with patch.object(worker.window.Reader, "__init__", return_value=None):
            reader = worker.Reader(f.remote, self.config(f.keys))
        reader.rpc, reader.who = f.remote, f.who
        reader.confirmed = (dict(sink=f.sink, virtualDaa=1500), dict(block=f.sink))
        channel = object.__new__(rc.ReceiptChannel)
        channel.points, channel.read = f.keys, reader.read
        f.peer = rc.model_peer(channel, SimpleNamespace(call=f.call))
        self.assertRaises(ValueError, f.spendable)
        with patch.object(worker.window.Reader, "read", return_value=reader.confirmed[0]):
            reader.read("confirm", f.sink)
        self.assertRaises(ValueError, f.peer.fetch, rc.canonical(dict(outpoints=[self.binding], sink=f.sink)))
        self.assertEqual(set(f.spendable()), set(self.points))
        f.coins[0]["amount"] += 1
        self.assertRaisesRegex(ValueError, "differs from virtual", f.spendable)
        self.assertRaisesRegex(ValueError, "no confirmed", f.spendable)
        self.assertEqual(f.reads, 2)
