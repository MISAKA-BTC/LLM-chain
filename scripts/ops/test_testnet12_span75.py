"""Public readiness fees for two rounds of six class/bond pairs.

These snapshots do not establish mining cadence, authority, a winning Claim,
signature validity, later spendability or the disposition of the fee difference.
"""
from collections import Counter, defaultdict
import gzip
from hashlib import sha256
import json
import os
from pathlib import Path
import unittest

from testnet12_accrual43 import point, transaction
from testnet12_audit_fixtures import require
from testnet12_epoch35_fees import source_fees, split
from testnet12_epoch38_branch import check_block
from testnet12_join53 import same_tx, selected_history, txid
from testnet12_resume_observations import PEERS


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires public readiness snapshots")
class Span75(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_EPOCH_ROOT"])
        pins = {
            "quality67/chain.gz": "17acf1f97fcc31e2df591d1dce8e378486937a6d62c7c9352388a9dba0e1608b",
            "quality67/headers.gz": "648898eed2edcebdfc4017fb63a4ad0d400708c2ee126e504a7ddab8f2adaabe",
            "predict65/fee-result.json": "ba17fc8eb4e09485828fbef4d4dafc9449ac46654b13e81fd73a412b3a522916",
            "span69/baseline.json": "b37a5a566789d69e1057c64bd1f44393c81917b66577233b3b5f8ebbedc6b3a1",
            "span70/start-header.json": "a32393ee3ea3cab1e61c7e0afa8400f61fe4e36a52510f54868fd1757b6887e2",
        }
        for name, pin in (
            ("cadence76/raw.sha256", "8531f71bf01e9258563c9455c4d6d7fcd0a415b6bea0a5cc341422d6ee311450"),
            ("cadence76/more.sha256", "26574913bd1a6367d354ade4f606a1558c18e44bedbadaf2ffb5652c4d33dfd5"),
            ("span75/more.sha256", "9a85884fe6e6435da91a1c196cec7ef7389b442c0a62d091237b07d7baf7fee3"),
        ):
            manifest = (root / name).read_bytes()
            require(sha256(manifest).hexdigest() == pin, name)
            for line in manifest.decode().splitlines():
                digest, path = line.split()
                if path.startswith("span75/"):
                    pins[path] = digest
        cls.data = {}
        for name, pin in pins.items():
            raw = (root / name).read_bytes()
            require(sha256(raw).hexdigest() == pin, name)
            if name.endswith(".gz"):
                raw = gzip.decompress(raw)
            cls.data[name] = list(map(json.loads, raw.splitlines())) if name.endswith("headers.gz") else json.loads(raw)
        cls.first = cls.data["quality67/chain.gz"]
        cls.coins, cls.child, last = cls.data["span75/coin.gz"]
        cls.second = cls.data["span75/chain.gz"] + [last]
        cls.complete = cls.data["span75/complete.json"]

    def fleet(self, name, sink, daa):
        peers = self.data[name]
        self.assertEqual({k: p["unit"] for k, p in peers.items()}, PEERS)
        for p in peers.values():
            self.assertEqual(p["first"], p["last"])
            self.assertEqual(p["first"][:2], [sink, daa])
            u = p["u"]
            self.assertIs(u["available"], True)
            self.assertEqual([u["sink"], u["virtualDaa"]], [sink, daa])
            self.assertEqual(u, peers["a"]["u"])
            points = {r["outpoint"]: r for r in u["outpoints"]}
            self.assertEqual(len(points), len(u["outpoints"]))
            yield p, points

    def test_two_updates_per_pair_and_three_payment_chains(self):
        start = self.data["span70/start-header.json"]
        headers = self.data["span75/headers.gz"] + [self.child]
        for parent, batches, full in (
            (self.data["quality67/headers.gz"][1]["header"], self.first, self.data["quality67/headers.gz"][2:]),
            (start, self.second, headers),
        ):
            _, _, _, ordinary = selected_history(parent, batches)
            self.assertEqual(len(ordinary), 6)
            for batch, block in zip(batches, full, strict=True):
                h = batch["chainBlockHeader"]
                self.assertEqual((h["hash"], h["acceptedIdMerkleRoot"]),
                                 (block["header"]["hash"], block["header"]["acceptedIdMerkleRoot"]))
                self.assertEqual(block["verboseData"]["selectedParentHash"], parent["hash"])
                parent = h

        result, verified = self.data["span75/result.json"], self.data["span75/verified.json"]
        pins = [[b["chainBlockHeader"]["hash"], b["chainBlockHeader"]["daaScore"],
                 len(b["acceptedTransactions"]) - 1] for b in self.second[:-1]]
        self.assertEqual(pins, result["pins"])
        self.assertEqual([[i, *pins[i][:2]] for i in (0, 2, 4, 6, 10, 12, 14)], self.complete["events"])
        self.assertEqual([r["id"] for r in verified["rows"]], self.complete["ids"][6:])
        self.assertEqual(len(result["changes"]), 6)
        fees, spans, ids = Counter(), defaultdict(list), []
        live, prevouts, tips = {}, set(), {}
        for round_index, batches in enumerate((self.first, self.second)):
            for batch in batches:
                head = batch["chainBlockHeader"]
                for tx in batch["acceptedTransactions"][1:]:
                    key, daa = txid(tx), head["daaScore"]
                    pay = transaction(tx, daa)
                    payload = bytes.fromhex(tx["payload"])
                    self.assertEqual(payload[:3], bytes.fromhex("010032"))
                    bond = payload[3:67].hex() + ":" + str(int.from_bytes(payload[67:71], "little"))
                    model, span = payload[71:135].hex(), int.from_bytes(payload[135:143], "little")
                    self.assertEqual(daa, span + 1)
                    spans[model, bond].append(span)
                    fees[model] += pay["fee"]
                    prev = pay["prev"]
                    self.assertNotIn(prev, prevouts)
                    prevouts.add(prev)
                    if bond in tips:
                        self.assertEqual(tips[bond], prev)
                        self.assertEqual(live.pop(prev), point(prev, pay["amount"], daa - pay["age"], pay["script"]))
                    tips[bond] = key + ":0"
                    live[tips[bond]] = point(tips[bond], pay["out"], daa, pay["script"])
                    if round_index:
                        i = len(ids) - 6
                        receipt = verified["rows"][i]
                        self.assertEqual((receipt["id"], receipt["prev"], receipt["bond"], receipt["daa"], receipt["fee"]),
                                         (key, prev[:-2], bond, daa, pay["fee"]))
                        self.assertIs(receipt["linked"], i >= 3)
                        self.assertEqual(result["changes"][i], dict(tx=key, cl=model, span=span, bond=bond,
                                         accepted=[head["hash"], daa], fee=pay["fee"], newBalance=pay["out"], provedDaa=span))
                    ids.append(key)
            name, sink, clock = (("span75/after.json", pins[-1][0], 30728) if round_index
                                 else ("span69/baseline.json", start["hash"], 30721))
            for peer, points in self.fleet(name, sink, clock):
                self.assertEqual(set(points), prevouts | live.keys() | tips.keys())
                for spent in prevouts:
                    self.assertEqual(points[spent], point(spent, 0))
                for key, output in live.items():
                    self.assertEqual(points[key], output)
                for (model, bond), series in spans.items():
                    self.assertIs(points[bond]["present"], True)
                    self.assertEqual(points[bond]["amount"], 93906321001040)
                    view = peer["views"][model]
                    self.assertIs(view["available"], True)
                    self.assertIs(view["found"], True)
                    seat, = [s for s in view["seats"] if s["seatId"] == bond]
                    self.assertEqual([seat["provedSpan"], seat["provedDaa"]], [series[-1]] * 2)
                if round_index:
                    self.assertEqual(peer["ids"], ids[6:])
                    for row in verified["rows"]:
                        self.assertEqual(row["payer"], row["seat"])
                        self.assertEqual(row["payer"], peer["digests"][row["bond"]])
        self.assertEqual((len(set(ids)), len(spans), len(tips), len(fees)), (12, 6, 3, 2))
        self.assertEqual(ids, self.complete["ids"])
        self.assertEqual([b - a for a, b in spans.values()], [13] * 6)
        self.assertEqual(fees, self.complete["byClass"])
        self.assertEqual(sorted(fees.values()), [4535673, 5017048])
        self.assertEqual(sum(fees.values()), self.complete["fees"])
        self.assertEqual(sum(r["fee"] for r in verified["rows"]), verified["totalFees"])
        self.assertEqual(verified["totalFees"], 4652411)

    def test_fee_split_by_source_and_five_later_registered_outputs(self):
        totals = Counter()
        spent, outputs, balances = set(), {}, []
        sources = self.data["span75/blocks.gz"]
        coins = {b["header"]["hash"]: b for b in self.coins}
        self.assertEqual((len(coins), len(self.coins), len(sources)), (5, 5, 5))
        for later, batches, name in ((False, self.first, "predict65"), (True, self.second, "span75")):
            rows = self.data[name + "/fee-result.json"]
            pairs = [(b, child) for b, child in zip(batches, batches[1:]) if len(b["acceptedTransactions"]) > 1]
            for (batch, child), report in zip(pairs, rows, strict=True):
                head, registered = batch["chainBlockHeader"], child["chainBlockHeader"]
                h, txs = head["hash"], batch["acceptedTransactions"][1:]
                groups, members = source_fees(txs, spent)
                src, = groups
                reserve, shares = split(groups)
                fees = [transaction(tx, head["daaScore"])["fee"] for tx in txs]
                reward = child["acceptedTransactions"][0]
                self.assertEqual(reward["verboseData"]["blockHash"], h)
                out, = reward["outputs"]
                op = txid(reward) + ":0"
                self.assertEqual(out["value"], shares[src])
                individual = sum(f - f // 10 for f in fees)
                self.assertEqual(report, dict(k=h, at=head["daaScore"], source=src, child=registered["hash"],
                                              op=op, fees=fees, gross=sum(fees), actual=out["value"],
                                              ifIndividual=individual))
                totals.update(gross=sum(fees), worker=out["value"], withheld=reserve, rounding=individual-out["value"])
                if later:
                    coin = coins[h]
                    self.assertEqual(check_block(coin, h, True), reward)
                    v = coin["verboseData"]
                    self.assertIn(src, v["mergeSetBluesHashes"] + v["mergeSetRedsHashes"])
                    source, names, originals = sources[src]
                    self.assertEqual(source["hash"], src)
                    self.assertEqual(names, list(map(txid, originals)))
                    self.assertEqual(names[1:], members[src])
                    for original, tx in zip(originals[1:], txs, strict=True):
                        same_tx(original, tx)
                    payload = bytes.fromhex(originals[0]["payload"])
                    self.assertEqual(payload[16:19], bytes([0, 0, 69]))
                    self.assertEqual(out["scriptPublicKey"], "0000" + payload[19:88].hex())
                    outputs[op] = point(op, shares[src], registered["daaScore"], out["scriptPublicKey"], True)
                    balances.append(dict(blockHash=h, known=True, balanceSompi=0))
        self.assertEqual(totals, dict(gross=9552721, worker=8597453, withheld=955268, rounding=1))
        self.assertEqual((totals["gross"], totals["worker"]), (self.complete["fees"], self.complete["worker"]))
        self.assertEqual((len(spent), len(outputs)), (12, 5))
        for peer, points in self.fleet("span75/coin.json", self.child["header"]["hash"], 30729):
            self.assertEqual(points, outputs)
            self.assertEqual(peer["u"]["reserveBalances"], balances)


if __name__ == "__main__":
    unittest.main()
