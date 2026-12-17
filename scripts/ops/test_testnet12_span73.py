"""Public fork receipts and virtual balances only. Worker payment is checked
at acceptance, without asserting later spendability. Internal fee reservations,
process restart and signature validation are outside these observations.
"""
import base64
import gzip
from hashlib import sha256
import json
import os
from pathlib import Path
import unittest
import zlib

from testnet12_accrual43 import point, transaction
from testnet12_clock45 import root_after
from testnet12_epoch35_fees import COINBASE, split
from testnet12_join53 import selected_history, txid
from testnet12_resume_observations import PEERS


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires public span73 snapshots")
class Span73(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_EPOCH_ROOT"])
        manifest = (root / "span73/raw.sha256").read_bytes()
        if sha256(manifest).hexdigest() != "e859d382dcf160e5a7d76fb2361baef054d100cdcbd4abcbe0af274e515d4e6d":
            raise ValueError("wrong span73 manifest")
        cls.files = {}
        for line in manifest.decode().splitlines():
            expected, name = line.split()
            if name.startswith("clocks72/"):
                continue
            raw = (root / name).read_bytes()
            if sha256(raw).hexdigest() != expected:
                raise ValueError(name)
            if name.endswith(".gz"):
                raw = gzip.decompress(raw)
            elif name.endswith(".z64"):
                raw = zlib.decompress(base64.b64decode(raw.strip(), validate=True))
            cls.files[Path(name).name.removesuffix(".json")] = json.loads(raw)
        cls.audit = cls.files["verified"]
        cls.old, cls.new = cls.audit["old"], cls.audit["new"]
        cls.before, cls.after = cls.files["chain.gz"], cls.files["post.gz"]

    def fleet(self, name):
        peers = self.files[name]
        self.assertEqual({k: v["unit"] for k, v in peers.items()}, PEERS)
        for row in peers.values():
            self.assertEqual(row["first"], row["last"])
        return peers

    def test_fork_receipts_and_one_selected_worker_output(self):
        history = self.files["verified-path.gz"]
        keys, records, extra = history["keys"], history["records"], history["extra"]
        self.assertEqual((len(keys), len(set(keys)), len(records), len(extra)), (897, 897, 896, 46))
        self.assertEqual([r["acceptingBlockHash"] for r in records], keys[1:])
        ids = [tid for r in records for tid in r["acceptedTransactionIds"]]
        self.assertEqual((len(ids), len(set(ids))), (1103, 1103))
        self.assertEqual(len(ids) - len(records), self.files["result"]["count"])
        self.assertEqual([b["header"]["hash"] for b in extra], keys[-46:])
        for parent, block, record in zip(extra[:-1], extra[1:], records[-45:], strict=True):
            self.assertIs(block["verboseData"]["isChainBlock"], True)
            self.assertEqual(block["verboseData"]["selectedParentHash"], parent["header"]["hash"])
            self.assertEqual(root_after(parent["header"]["acceptedIdMerkleRoot"], record["acceptedTransactionIds"]),
                             block["header"]["acceptedIdMerkleRoot"])

        anchor = extra[-12]["header"]
        _, _, prior, old_payments = selected_history(anchor, self.before)
        _, _, selected, payments = selected_history(anchor, self.after)
        self.assertEqual((len(prior), len(selected), len(payments)), (9, 11, 3))
        self.assertEqual(prior[:-1], selected[:8])
        self.assertEqual(selected, records[-11:])
        self.assertEqual(old_payments, payments)
        self.assertEqual(keys[-4:], [self.audit[k] for k in ("parent", "new", "child", "end")])
        self.assertNotIn(self.old, keys)
        self.assertEqual((self.old[:8], self.new[:8], txid(payments[-1])[:8]), ("d8f4fb1b", "fe7c0fb3", "82ab02d6"))
        self.assertEqual(ids.count(txid(payments[-1])), 1)
        self.assertEqual(set(self.files["both.z64"]), {self.old, self.new})
        old, new = (self.files["both.z64"][h][0] for h in (self.old, self.new))
        self.assertEqual(old["timestamp"] - new["timestamp"], self.audit["delta"])
        self.assertEqual(self.audit["delta"], 320)
        for field in ("acceptedIdMerkleRoot", "utxoCommitment", "palwStateRoot", "parentsByLevel"):
            self.assertEqual(old[field], new[field])
        self.assertEqual(new, extra[-3]["header"])
        fee = transaction(payments[-1], 30725)
        reserve, shares = split({fee["src"]: fee["fee"]})
        self.assertEqual((fee["fee"], reserve, shares[fee["src"]]), (733825, 73382, 660443))
        for h, batch in ((self.old, self.before[-1]), (self.new, self.after[8])):
            header, names, (coin,) = self.files["both.z64"][h]
            self.assertEqual((header["hash"], header["daaScore"], header["blueScore"]), (h, 30725, 125850))
            self.assertEqual(batch["chainBlockHeader"], {
                k: [[1, header[k][0]]] if k == "parentsByLevel" else header[k] for k in batch["chainBlockHeader"]
            })
            self.assertEqual(list(map(txid, batch["acceptedTransactions"])), self.audit["accepted"])
            self.assertIn(fee["src"], header["parentsByLevel"][0])
            self.assertEqual(names, [txid(coin)])
            self.assertEqual((coin["subnetworkId"], coin["verboseData"]["blockHash"]), (COINBASE, h))
            self.assertEqual(coin["verboseData"]["hash"], header["hashMerkleRoot"])
            self.assertEqual([out["value"] for out in coin["outputs"]], [shares[fee["src"]]])
            self.assertEqual(ids.count(txid(coin)), int(h == self.new))
        chosen, = self.after[9]["acceptedTransactions"]
        self.assertEqual(chosen, self.files["both.z64"][self.new][2][0])
        self.assertEqual(chosen["outputs"], self.files["both.z64"][self.old][2][0]["outputs"])

    def test_observed_switch_and_two_cursor_responses(self):
        self.assertEqual(self.audit["steps"], [["c"], list("acd"), list("acd")])
        for name, switched in zip(("branch", "again", "third"), self.audit["steps"], strict=True):
            for peer, row in self.fleet(name).items():
                sink = self.new if peer in switched else self.old
                self.assertEqual(row["first"][:2], [sink, 30725])
                for h, observed in zip((self.old, self.new), row["headers"], strict=True):
                    if h == self.new and sink == self.old:
                        self.assertEqual(observed, [h, None])
                        continue
                    header = self.files["both.z64"][h][0]
                    self.assertEqual(observed, [h, 30725, header["timestamp"], 125850, self.audit["parent"],
                                                h == sink, header["palwStateRoot"], header["utxoCommitment"],
                                                header["parentsByLevel"][0]])
        def delta(removed, rows):
            return dict(removedChainBlockHashes=removed, addedChainBlockHashes=[r["acceptingBlockHash"] for r in rows],
                        acceptedTransactionIds=rows)

        records = self.files["verified-path.gz"]["records"]
        for name in ("undo", "redo"):
            for peer, row in self.fleet(name).items():
                if name == "undo" and peer == "b":
                    self.assertEqual(row["first"][:2], [self.old, 30725])
                    unchanged, unavailable = row["answers"]
                    self.assertEqual(unchanged, delta([], []))
                    self.assertIn("cannot find header " + self.new, unavailable["error"])
                else:
                    self.assertEqual(row["first"][:2], [self.audit["child"], 30726])
                    self.assertEqual(row["answers"], [delta([self.old], records[-3:-1]), delta([], records[-2:-1])])

    def test_fleet_balances_across_both_cuts(self):
        result = self.files["result"]
        self.assertEqual(result["pins"], [[b["chainBlockHeader"]["hash"], b["chainBlockHeader"]["daaScore"],
                                           len(b["acceptedTransactions"]) - 1] for b in self.after])
        changes = result["changes"]
        self.assertEqual([r["fee"] for r in changes], [813150, 851387, 733825])
        ordinary = [(b["chainBlockHeader"], tx) for b in self.after for tx in b["acceptedTransactions"][1:]]
        expected = {}
        for (head, tx), change in zip(ordinary, changes, strict=True):
            daa = head["daaScore"]
            row = transaction(tx, daa)
            payload = bytes.fromhex(tx["payload"])
            bond = payload[3:67].hex() + ":" + str(int.from_bytes(payload[67:71], "little"))
            span = int.from_bytes(payload[135:143], "little")
            self.assertEqual(payload[:3], bytes.fromhex("010032"))
            self.assertEqual(change, dict(tx=txid(tx), span=span, bond=bond, cl=payload[71:135].hex(),
                                          accepted=[head["hash"], daa], fee=row["fee"], newBalance=row["out"],
                                          provedDaa=span))
            self.assertEqual(span, daa - 1)
            expected[row["prev"]] = point(row["prev"], 0)
            key = txid(tx) + ":0"
            expected[key] = point(key, row["out"], daa, row["script"])
        self.assertEqual(len(expected), 6)
        fee = transaction(ordinary[-1][1], 30725)
        self.assertEqual((fee["amount"], fee["out"]), (3396189178, 3395455353))
        reference = self.files["post"]["a"]["u"]["outpoints"]
        self.assertEqual(len(reference), 15)
        for name in ("after", "post"):
            for peer, obs in self.fleet(name).items():
                sink, daa = ((self.audit["end"], 30726) if name == "post"
                             else (self.new if peer == "c" else self.old, 30725))
                self.assertEqual(obs["first"][:2], [sink, daa])
                self.assertEqual(obs["ids"], [r["tx"] for r in changes])
                u = obs["u"]
                self.assertIs(u["available"], True)
                self.assertEqual((u["sink"], u["virtualDaa"]), (sink, daa))
                self.assertEqual(u["outpoints"], reference)
                points = {p["outpoint"]: p for p in u["outpoints"]}
                self.assertEqual(len(points), len(reference))
                for key, value in expected.items():
                    self.assertEqual(points[key], value)
                for change in changes:
                    bond = change["bond"]
                    self.assertIs(points[bond]["present"], True)
                    self.assertEqual(points[bond]["amount"], 93906321001040)
                    view = obs["views"][change["cl"]]
                    self.assertIs(view["available"], True)
                    self.assertIs(view["found"], True)
                    self.assertEqual(view["classId"], change["cl"])
                    seat, = [s for s in view["seats"] if s["seatId"] == bond]
                    self.assertEqual((seat["provedDaa"], seat["provedSpan"]), (change["provedDaa"], change["span"]))


if __name__ == "__main__":
    unittest.main()
