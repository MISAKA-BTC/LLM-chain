"""Reconcile RPC observation clocks with selected headers and acceptance, offline."""
import gzip
from hashlib import sha256
import json
import os
from pathlib import Path
import unittest

from testnet12_audit_fixtures import read_pinned, require
from testnet12_clock45 import root_after
from testnet12_epoch35_fees import source_fees


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires span70 and clocks72")
class RpcClocks(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_EPOCH_ROOT"])
        manifest = (root / "span70/raw.sha256").read_bytes()
        require(sha256(manifest).hexdigest() == "52203247c104beb4c2bf098b4714bbc1125d248501d169910d1d9e292ba6aa97",
                "changed span70 manifest")
        cls.data = {}
        for line in manifest.decode().splitlines():
            digest, name = line.split()
            raw = (root / name).read_bytes()
            require(sha256(raw).hexdigest() == digest, name)
            if name.endswith(".gz"):
                raw = gzip.decompress(raw)
            cls.data[name] = list(map(json.loads, raw.splitlines())) if name == "span70/headers.gz" else json.loads(raw)
        cls.source = read_pinned(root / "clocks72/source.json",
                                 "d3993196c39226c0d8e86ea285ba7ca72cd553ea697f54af7770243d3d066482")
        cls.spans = read_pinned(root / "clocks72/span.json",
                                "1061e49b9e2ee4a242f8325cd6783bd90566d94c11ab4dd3fc39ae7b0061241c")

    def test_dag_and_registry_clocks_on_each_peer(self):
        self.assertEqual(self.source["commit"], "2b67d21d62e08d232139eed1afa4c9e1469e9e29")
        self.assertEqual(self.spans["commit"], self.source["commit"])
        first = self.data["span70/start-header.json"]
        headers = {first["hash"]: first}
        for block in self.data["span70/headers.gz"]:
            h = block["header"]
            headers[h["hash"]] = h
        expected = [(30720, 30721), (30722, 30722), (30723, 30723)]
        for clock, (selected, virtual) in zip(self.data["span70/clocks.json"], expected, strict=True):
            peers = self.data[clock["source"] + ".json"]
            self.assertEqual(set(peers), set("abcd"))
            self.assertEqual(headers[clock["hash"]]["daaScore"], selected)
            self.assertEqual((clock["selected"], clock["virtual"], clock["classes"]), (selected, virtual, virtual))
            self.assertEqual(clock["readiness"], [selected, selected])
            # The separate readiness capture need not refer to the same selected hash.
            another = self.data["ready55/event-" + clock["secondHash"] + ".gz"]
            self.assertIs(another["stable"], True)
            self.assertEqual(another["first"], another["last"])
            self.assertEqual(another["first"][:2], [clock["secondHash"], virtual])
            self.assertEqual(another["tip"], clock["secondTip"])
            self.assertEqual(clock["hash"] == clock["secondHash"], selected == virtual)
            for peer in peers.values():
                self.assertEqual(peer["first"], peer["last"])
                self.assertEqual(peer["first"][:2], [clock["hash"], virtual])
                self.assertEqual(peer["tip"], virtual)
                self.assertEqual(peer["status"], another["status"])
                self.assertEqual([v["tipDaa"] for v in peer["views"].values()], [selected, selected])
                if clock["hash"] == clock["secondHash"]:
                    self.assertEqual(peer["views"], another["views"])

    def test_signed_span_and_acceptance_are_different_events(self):
        result = self.data["span70/result.json"]
        change, = result["changes"]
        prev = self.data["span70/start-header.json"]
        for row, (key, daa, count), full in zip(self.data["span70/chain.gz"], result["pins"],
                                                self.data["span70/headers.gz"], strict=True):
            head, txs = row["chainBlockHeader"], row["acceptedTransactions"]
            self.assertEqual((head["hash"], head["daaScore"], len(txs)-1), (key, daa, count))
            self.assertEqual(full["header"]["hash"], key)
            self.assertEqual(full["verboseData"]["selectedParentHash"], prev["hash"])
            self.assertEqual(txs[0]["verboseData"]["blockHash"], prev["hash"])
            ids = [tx["verboseData"]["transactionId"] for tx in txs]
            self.assertEqual(root_after(prev["acceptedIdMerkleRoot"], ids), head["acceptedIdMerkleRoot"])
            self.assertEqual(full["header"]["acceptedIdMerkleRoot"], head["acceptedIdMerkleRoot"])
            prev = head
        self.assertEqual([p[2] for p in result["pins"]], [0, 0, 0, 0, 1])
        tx = txs[1]
        raw = bytes.fromhex(tx["payload"])
        self.assertEqual(raw[:3], bytes.fromhex("010032"))
        bond = raw[3:67].hex() + ":" + str(int.from_bytes(raw[67:71], "little"))
        model, span = raw[71:135].hex(), int.from_bytes(raw[135:143], "little")
        self.assertEqual((bond, model, span), (change["bond"], change["cl"], change["span"]))
        self.assertEqual(ids[1], change["tx"])
        self.assertEqual([key, daa], change["accepted"])
        self.assertEqual((span, daa), (30722, 30723))
        groups, _ = source_fees([tx], set())
        self.assertEqual(sum(groups.values()), change["fee"])
        self.assertEqual([o["value"] for o in tx["outputs"]], [change["newBalance"]])
        for peer in self.data["span70/after.json"].values():
            seat, = [s for s in peer["views"][model]["seats"] if s["seatId"] == bond]
            # This public sample uses a one-DAA span. It is not a universal width.
            self.assertEqual((seat["provedSpan"], seat["provedDaa"]), (span, change["provedDaa"]))
            self.assertEqual(seat["provedDaa"], span)
            utxos = peer["u"]
            self.assertEqual((utxos["sink"], utxos["virtualDaa"]), (key, daa))
            point, = [p for p in utxos["outpoints"] if p["outpoint"] == ids[1] + ":0"]
            self.assertTrue(utxos["available"] and point["present"])
            self.assertEqual((point["blockDaaScore"], point["amount"]), (daa, change["newBalance"]))
