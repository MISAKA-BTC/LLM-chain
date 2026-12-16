"""Compare public fee observations by accepting block, source and coinbase outpoint."""
from collections import Counter
import gzip
from hashlib import sha256
import json
import os
from pathlib import Path
import unittest

from testnet12_clock45 import root_after
from testnet12_epoch35_fees import COINBASE, reader, source_fees, split, wallet_age


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires public audit snapshots")
class PublicFees(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.root = Path(os.environ["T12_EPOCH_ROOT"])
        files = {}
        for path, digest in (
            ("quality67/sha256", "9f107648fe0ee303efed318991bf1d876e99e4e8ff007d083a0e4a86612924d4"),
            ("quality67/raw.sha256", "9360be9ea2d94276824d8090bcb784a90a7167e70a089345ecdb6a6843bd3518"),
            ("predict65/sha256", "3b2dadc9f02a8f8675ede280221c7c851c3d6e2f5420215cf345635691583142"),
        ):
            manifest = (cls.root / path).read_bytes()
            if sha256(manifest).hexdigest() != digest:
                raise ValueError(path)
            for line in manifest.decode().splitlines():
                expected, name = line.split()
                raw = (cls.root / name).read_bytes()
                if sha256(raw).hexdigest() != expected:
                    raise ValueError(name)
                files[name] = gzip.decompress(raw) if name.endswith(".gz") else raw
        cls.files = files
        cls.audit = json.loads(files["quality67/checked.json"])
        cls.chain = json.loads(files["quality67/chain.gz"])
        cls.headers = [json.loads(line) for line in files["quality67/headers.gz"].splitlines()]

    def test_ordered_worker_outputs_and_registration(self):
        read = reader(self.root / "epoch35")
        records = {r["hash"]: r for r in read("fees.gz")["rows"]}
        scripts = {(block, source): script for block, source, _, _, _, script, *_ in read("sources.json")["groups"]}
        peers = json.loads(self.files["quality67/live.json"])
        self.assertEqual(set(peers), set("abcd"))
        rows = self.audit["rows"]
        self.assertEqual([r["daa"] for r in rows], [30100, 30101, 30103, 30112, 30113])
        expected = {}
        for row in rows:
            key = row["hash"]
            block = json.loads(self.files[f"quality67/{key}.gz"])
            self.assertEqual((block["header"]["hash"], block["header"]["daaScore"]), (key, row["daa"]))
            cb, = block["transactions"]
            self.assertEqual(cb["subnetworkId"], COINBASE)
            txid = cb["verboseData"]["transactionId"]
            self.assertEqual(txid, records[key]["cb"])
            groups = records[key]["fees"]
            pool, shares = split(groups)
            self.assertEqual((sum(groups.values()), pool, sum(shares.values())),
                             (row["gross"], row["feePool"], row["paid"]))
            order = [src for src in block["verboseData"]["mergeSetBluesHashes"] if src in shares]
            self.assertCountEqual(order, shares.keys())
            self.assertEqual([shares[src] for src in order], row["ordered"])
            for i, (src, output) in enumerate(zip(order, cb["outputs"], strict=True)):
                self.assertEqual((output["value"], output["scriptPublicKey"]), (shares[src], scripts[key, src]))
                expected[f"{txid}:{i}"] = (row["daa"], output)
        self.assertEqual(rows[2]["ordered"], [1595554, 699300])
        self.assertEqual(len(expected), 6)
        for peer in peers.values():
            self.assertEqual(peer["first"], peer["last"])
            self.assertEqual(peer["first"], peers["a"]["first"])
            self.assertEqual(peer["first"][1], 30718)
            self.assertTrue(all(s["available"] is False for s in peer["status"]))
            points = peer["u"]["outpoints"]
            self.assertCountEqual([p["outpoint"] for p in points], expected.keys())
            for point in points:
                daa, output = expected[point["outpoint"]]
                registered = point["blockDaaScore"]
                if daa == 30103:
                    self.assertEqual(registered, 30104)
                self.assertEqual(wallet_age(point, daa, registered, 30718, output), "pending")

    def test_accepted_ids_and_thresholds(self):
        self.assertEqual((len(self.headers), len(self.chain)), (28, 26))
        seen = set()
        for i, block in enumerate(self.chain, 2):
            prev, current = self.headers[i-1:i+1]
            head, txs = block["chainBlockHeader"], block["acceptedTransactions"]
            self.assertEqual(head["hash"], current["header"]["hash"])
            self.assertEqual(head["daaScore"], 30704 + i // 2)
            self.assertEqual(current["verboseData"]["selectedParentHash"], prev["header"]["hash"])
            self.assertEqual(txs[0]["subnetworkId"], COINBASE)
            self.assertEqual(txs[0]["verboseData"]["blockHash"], prev["header"]["hash"])
            ids = [tx["verboseData"]["transactionId"] for tx in txs]
            self.assertEqual(len(ids), len(set(ids)))
            self.assertTrue(seen.isdisjoint(ids))
            seen.update(ids)
            root = root_after(prev["header"]["acceptedIdMerkleRoot"], ids)
            self.assertEqual(root, head["acceptedIdMerkleRoot"])
            self.assertEqual(root, current["header"]["acceptedIdMerkleRoot"])
        for edge in self.audit["boundaries"]:
            # The last header has no child in this capture to show its payment.
            pair = [x["header"]["hash"] for x in self.headers if x["header"]["daaScore"] == edge["t"]]
            self.assertEqual(len(set(pair)), 2)
            self.assertEqual(edge["h"], pair[0])
            steps = [s for s in self.audit["steps"] if s["daa"] == edge["t"]]
            self.assertEqual([s["h"] for s in steps], pair[:1] if edge["t"] == 30717 else pair)
            self.assertEqual(edge["origin"], sum(r["feePool"] for r in self.audit["rows"]
                                                 if r["threshold"] == edge["t"]))
            self.assertEqual(edge["outs"], [])
            if edge["t"] == 30707:
                self.assertEqual((edge["origin"], steps[0]["paid"], steps[1]["paid"]), (254983, [], []))

    def test_round_once_per_source(self):
        forecast = json.loads(self.files["predict65/result.json"])
        checks = {row["tx"]: row for row in forecast["checks"]}
        self.assertEqual(len(checks), 6)
        self.assertEqual(len(forecast["checks"]), 6)
        spent, totals, payments = set(), Counter(), []
        for i, (block, child) in enumerate(zip(self.chain, self.chain[1:]), 2):
            head, txs = block["chainBlockHeader"], block["acceptedTransactions"][1:]
            key, daa = head["hash"], head["daaScore"]
            groups, members = source_fees(txs, spent)
            pool, shares = split(groups)
            cb = child["acceptedTransactions"][0]
            self.assertEqual(cb["verboseData"]["blockHash"], key)
            paid = [o["value"] for o in cb["outputs"]]
            self.assertEqual(self.audit["steps"][i], dict(h=key, daa=daa, fees=groups, paid=paid))
            self.assertEqual(paid, list(shares.values()))
            if not txs:
                continue
            src, = groups
            fees = []
            for tx, txid in zip(txs, members[src], strict=True):
                entry = checks.pop(txid)
                fee = source_fees([tx], set())[0][src]
                self.assertEqual((entry["accepted"], entry["hash"], entry["fee"]), (daa, key, fee))
                totals[entry["series"][-1][2]] += fee
                fees.append(fee)
            payments.append(dict(k=key, source=src, at=daa, child=child["chainBlockHeader"]["hash"],
                                 fees=fees, gross=sum(fees), actual=sum(fees)-pool,
                                 ifIndividual=sum(v-v//10 for v in fees),
                                 op=cb["verboseData"]["transactionId"] + ":0"))
        self.assertFalse(checks)
        self.assertEqual(totals, forecast["totals"])
        self.assertEqual(payments, json.loads(self.files["predict65/fee-result.json"]))
        self.assertEqual([(p["at"], p["actual"], p["ifIndividual"]) for p in payments
                          if p["actual"] != p["ifIndividual"]], [(30715, 1394977, 1394978)])
