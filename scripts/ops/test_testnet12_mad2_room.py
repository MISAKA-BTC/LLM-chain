from unittest import TestCase

import testnet12_mad2_room as room
from smol_admission_carriers import SCRIPT


def payment(key="23"*64+":0", size=0, subnet=room.NATIVE):
    txid, index = key.split(":")
    return dict(version=0, lockTime=0, mass=0, subnetworkId=subnet, gas=0, payload="ab"*size,
                inputs=[dict(previousOutpoint=dict(transactionId=txid, index=int(index)),
                             sequence=1, signatureScript="11"*7226, sigOpCount=1)],
                outputs=[dict(value=1_000_000_000, scriptPublicKey=SCRIPT)])


def block(*transactions):
    rows = [dict(payment(subnet=room.COINBASE), inputs=[]), *transactions]
    merkle = room.root([bytes.fromhex(room.transaction_hash(tx)) for tx in rows], room.BODY)
    return dict(header=dict(hashMerkleRoot=merkle.hex()), transactions=rows)


class HeartbeatRoom(TestCase):
    def test_exact_native_quotes_and_signed_mass(self):
        for stage, sizes in (("enrollment", [20980, 39524]), ("proposal", [2915, 604]), ("vote", [24346])):
            sources = room.FIRST[:len(sizes)]
            txs = [payment(src, size, room.LIFECYCLE) for src, size in zip(sources, sizes, strict=True)]
            projection = room.check(block(), stage, sources)
            self.assertEqual(room.check(block(), stage, sources, txs), projection)
            txs[0]["mass"] = 500001
            self.assertRaisesRegex(ValueError, "Mass", room.check, block(), stage, sources, txs)
            txs[0]["inputs"][0]["previousOutpoint"]["index"] += 1
            self.assertRaisesRegex(ValueError, "inputs", room.check, block(), stage, sources, txs)

    def test_one_payment_then_exact_transient_boundary(self):
        self.assertEqual(room.check(block(payment()))["combinedMass"], [115107, 331908, 0])
        self.assertEqual(room.check(block(payment(size=42023)))["combinedMass"][1], 500000)
        self.assertRaisesRegex(ValueError, "Mass", room.check, block(payment(size=42024)))

    def test_competing_lane_or_duplicate_inputs(self):
        for key in room.FIRST:
            self.assertRaisesRegex(ValueError, "conflict", room.check, block(payment(key)))
        self.assertRaisesRegex(ValueError, "conflict", room.check, block(payment(), payment(size=10)))
        for subnet in (room.LIFECYCLE, "45"+"00"*19, room.COINBASE):
            self.assertRaisesRegex(ValueError, "specialized", room.check, block(payment(subnet=subnet)))

    def test_each_mass_column_independent(self):
        tx = payment()
        tx["inputs"][0]["sigOpCount"] = 50
        self.assertRaisesRegex(ValueError, "Mass", room.check, block(tx))
        tx = payment()
        tx["mass"] = 500000
        self.assertEqual(room.check(block(tx))["combinedMass"][2], 500000)
        tx["mass"] += 1
        self.assertRaisesRegex(ValueError, "Mass", room.check, block(tx))

    def test_body_commitment_and_non_coinbase_identity(self):
        body = block(payment())
        original = room.check(body)
        body["transactions"][1]["inputs"][0]["signatureScript"] = "22"*7226
        self.assertRaisesRegex(ValueError, "body root", room.check, body)
        changed = room.check(block(body["transactions"][1]))
        self.assertEqual(changed["combinedMass"], original["combinedMass"])
        self.assertNotEqual(changed["ordinarySha256"], original["ordinarySha256"])
