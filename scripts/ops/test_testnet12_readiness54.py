"""Historical readiness spend replay. No key, network or live ledger is required."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

import testnet12_readiness54 as audit


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires payment observations")
class Readiness54(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = audit.load(Path(os.environ["T12_EPOCH_ROOT"]))

    def changed(self, name):
        return {**self.data, name: deepcopy(self.data[name])}

    def test_costs_are_not_a_historical_authorization_verdict(self):
        result = audit.inspect(self.data)
        self.assertEqual(result["statusObservedAt"][1], 30693)
        self.assertEqual(result["totalFees"], 147776553)
        self.assertEqual(result["proofSpanDeltas"], {13: 186})
        self.assertEqual(sum(c["newFees"] for c in result["summary"].values()), 50583846)
        active, dormant = sorted(result["summary"].values(), key=lambda x: x["status"])
        self.assertEqual((active["status"], active["fees"], active["claims"]), ("Active", 75918815, {"voided": 1}))
        self.assertEqual((dormant["status"], dormant["fees"], dormant["claims"]),
                         ("Dormant { since_daa: 15000 }", 71857738, {}))
        for item in (active, dormant):
            self.assertEqual((item["n"], list(item["payers"].values())), (96, [32, 32, 32]))
        for key in ("historicalMiningAuthorization", "unnecessaryFees", "liveRecovery"):
            self.assertIsNone(result[key])
        self.assertFalse(result["signatureReverified"])

    def test_same_daa_different_parents_in_all_registry_reads(self):
        data = self.changed("classes.json")
        for obs in data["classes.json"].values():
            for key in ("s", "end"):
                obs[key][2] = obs[key][2][1:]
        with self.assertRaisesRegex(ValueError, "cuts differ"):
            audit.inspect(data)

    def test_unrelated_class_root_is_also_checked(self):
        data = self.changed("pq54more/refs/inputs.json")
        classes = data["pq54more/refs/inputs.json"]["classes"]
        classes[next(iter(classes.keys() - data["byclass.json"].keys()))]["artifactRoot"] = ""
        with self.assertRaisesRegex(ValueError, "roots differ"):
            audit.inspect(data)

    def test_previous_output_or_signature_reuse(self):
        for field in ("prev", "signature", "msg"):
            data = self.changed("verified.json")
            rows = data["verified.json"]["rows"]
            rows[1][field] = rows[0][field]
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "receipt"):
                audit.inspect(data)

    def test_switched_class_or_payer_and_missing_controls(self):
        name = "dag12-pay/input/inner.json"
        for field in ("classId", "key", "checked", "controls"):
            data = self.changed(name)
            row = data[name]["rows"][0]
            if field == "classId":
                row[field] = next(iter(data["byclass.json"].keys() - {row[field]}))
            elif field == "controls":
                row[field]["differentSpan"] = None
            else:
                row[field] = False
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "receipt"):
                audit.inspect(data)

    def test_fee_moved_without_changing_total(self):
        data = self.changed("dag12-pay/verified.json")
        rows = data["dag12-pay/verified.json"]["rows"]
        rows[0]["fee"] += 1
        rows[1]["fee"] -= 1
        with self.assertRaisesRegex(ValueError, "amount or script"):
            audit.inspect(data)

    def test_accepted_payload_digest_must_match(self):
        name = "pq54more/input/spends-b.json"
        data = self.changed(name)
        data[name]["txs"][0]["ref"]["payloadSHA256"] = ""
        with self.assertRaisesRegex(ValueError, "accepted payment"):
            audit.inspect(data)

    def test_four_receipts_use_the_fourth_id_in_the_sorted_tree(self):
        from testnet12_clock45 import root_after
        chain = self.data["chain.gz"]
        index, = [i for i, b in enumerate(chain) if len(b["acceptedTransactions"]) == 4]
        parent = chain[index - 1]["chainBlockHeader"]["acceptedIdMerkleRoot"]
        expected = chain[index]["chainBlockHeader"]["acceptedIdMerkleRoot"]
        ids = sorted(audit.txid(t) for t in chain[index]["acceptedTransactions"])
        self.assertEqual(root_after(parent, ids[::-1]), expected)
        self.assertNotEqual(root_after(parent, ids[:3]), expected)
        with self.assertRaisesRegex(ValueError, "invalid accepted-ID"):
            root_after(parent, ids[:3] + ids[2:3])

    def test_wrong_parent_or_peer_digest(self):
        data = self.changed("anchor")
        data["anchor"]["acceptedIdMerkleRoot"] = "0" * 128
        with self.assertRaisesRegex(ValueError, "accepted root"):
            audit.inspect(data)
        data = self.changed("fleet.json")
        data["fleet.json"]["b"]["digest"] = ""
        with self.assertRaisesRegex(ValueError, "history digest"):
            audit.inspect(data)

    def test_missing_boundary_or_wrong_closing_balance(self):
        data = self.changed("verified.json")
        data["verified.json"]["outside"].pop()
        with self.assertRaisesRegex(ValueError, "boundary"):
            audit.inspect(data)
        data = self.changed("pq54more/live.json")
        key = data["result.json"]["paths"][0]["last"] + ":0"
        for peer in data["pq54more/live.json"].values():
            row, = [o for o in peer["u"]["outpoints"] if o["outpoint"] == key]
            row["amount"] += 1
        with self.assertRaisesRegex(ValueError, "closing outpoint"):
            audit.inspect(data)
