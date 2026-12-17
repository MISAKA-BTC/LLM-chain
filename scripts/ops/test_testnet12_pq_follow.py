"""Synthetic public-header observations. No live cut or signing."""
from hashlib import sha3_512, sha256
import json
import unittest
from unittest.mock import Mock, patch

import testnet12_pq_follow as pq


def word(n):
    return bytes([n]) * 64


def le(value):
    return value.to_bytes(8, "little")


def fence(data):
    return sha3_512(b"MISAKA/testnet-12/pq-fence/v1" + data).hexdigest()


class Follow(unittest.TestCase):
    def setUp(self):
        self.rpc = Mock()
        self.head = b"\x01\x00" + bytes.fromhex(pq.NETWORK + pq.gate.IDENTITY["genesis"]) + le(200)
        point = word(1) + le(198) + le(300) + word(2)
        rights = word(3) + word(4) + word(5) + le(4) + b"".join(map(word, range(6, 11)))
        close = b"\x01" + word(11) + le(0)*4
        self.ids = b"".join(word(n)[:32] for n in range(15, 19))
        self.raw = (self.head + point + rights + close + word(12) + word(13) + word(14)
                    + self.ids + word(19) + word(20) + le(5) + le(1))
        self.cut = pq.descriptor(self.raw, fence(self.raw))
        self.old = dict(block=word(1).hex(), daa=198, blue=300, utxoCommitment=word(3).hex())
        self.child = dict(block=word(21).hex(), parent=self.old["block"], daa=202, blue=301, palwCommitment=word(2).hex())
        self.tip = dict(block=word(22).hex(), daa=202, blue=302, parent=self.child["block"])
        self.receipt = bytes.fromhex(pq.NETWORK + self.cut["id"]) + le(200) + word(1) + word(2) + word(21)

    def test_independent_digest_and_exact_layout(self):
        self.assertEqual(self.cut["params"], "11"*32)
        self.assertEqual(self.cut["evm"], word(4).hex())
        self.assertEqual(len(self.receipt), 328)
        with self.assertRaisesRegex(ValueError, "descriptor_id"):
            pq.descriptor(self.raw, "aa"*64)
        for data in (self.raw[:-1], self.raw+b"x", b"\x02"+self.raw[1:], self.raw.replace(word(7), bytes(64)),
                     self.raw.replace(word(11)+le(0), word(11)+le(1)), self.raw[:-16]+le(6)+le(1),
                     self.raw.replace(le(198), le(201)), self.raw.replace(word(19), word(5))):
            with self.subTest(size=len(data)), self.assertRaises(ValueError):
                pq.descriptor(data, fence(data))

    def test_native_output_is_separately_pinned(self):
        d = dict(pq.gate.IDENTITY, identity=pq.first.PRIOR_IDENTITY, network="testnet-12")
        raw = json.dumps(d).encode()
        self.assertEqual(pq.profile(raw, sha256(raw).hexdigest(), None), pq.gate.IDENTITY)
        with self.assertRaisesRegex(ValueError, "wrong_live_profile"):
            pq.profile(raw, sha256(raw).hexdigest(), self.cut)
        d.update(params=self.cut["params"], schedule=self.cut["schedule"])
        raw = json.dumps(d).encode()
        with self.assertRaisesRegex(ValueError, "native_receipt"):
            pq.profile(raw, "00"*32, self.cut)
        prior = dict(d, params=self.cut["priorParams"], schedule=self.cut["priorSchedule"])
        def check(previous, digest=None):
            encoded = json.dumps(previous).encode()
            return pq.profile(raw, sha256(raw).hexdigest(), self.cut, encoded, digest or sha256(encoded).hexdigest())
        self.assertEqual(check(prior)["params"], self.cut["params"])
        with self.assertRaisesRegex(ValueError, "prior_native"):
            pq.profile(raw, sha256(raw).hexdigest(), self.cut)
        with self.assertRaisesRegex(ValueError, "prior_native"):
            check(prior, "00"*32)
        for field in ("network", "genesis", "identity", "params", "schedule"):
            with self.assertRaisesRegex(ValueError, "prior_profile"):
                check(dict(prior, **{field: "ff"*32}))

    def test_pre_cut_only_while_exact_anchor_is_still_possible(self):
        def read(tip, evm=word(4).hex()):
            with patch.object(pq, "evm_header", return_value=evm):
                return pq.inspect(self.rpc, tip, dict(blue=298), {}, self.cut)["phase"]
        self.assertEqual(read(self.old), "awaiting_child_of_anchor")
        self.assertEqual(read(dict(self.old, block=word(20).hex(), blue=299)), "pre_cut")
        for tip in [dict(self.old, block=word(20).hex()), dict(self.old, utxoCommitment=word(9).hex()),
                    dict(self.child, daa=199)]:
            with self.assertRaises(ValueError):
                read(tip)
        with self.assertRaises(ValueError):
            read(self.old, word(8).hex())

    def test_header_must_commit_evm(self):
        h = dict(hash=self.old["block"], version=2, utxoCommitment=self.old["utxoCommitment"],
                 evmCommitmentRoot=word(4).hex())
        self.rpc.call.return_value = dict(block=dict(header=h, verboseData=dict(hash=h["hash"], isChainBlock=True)))
        self.assertEqual(pq.evm_header(self.rpc, self.old), word(4).hex())
        h["version"] = 1
        with self.assertRaises(ValueError):
            pq.evm_header(self.rpc, self.old)

    def test_first_header_is_not_a_receipt_even_on_a_daa_jump(self):
        with patch.object(pq, "evm_header", return_value=word(4).hex()), patch.object(pq, "read_edge", return_value=self.child):
            result = pq.inspect(self.rpc, self.child, self.old, {}, self.cut)
            self.assertEqual(result["phase"], "awaiting_child_of_crossing")
            self.assertFalse(result["receiptMatched"])
            rows = {pq.ADOPTION: self.receipt}
            with self.assertRaises(ValueError):
                pq.inspect(self.rpc, self.child, self.old, rows, self.cut)
            with self.assertRaises(ValueError):
                pq.inspect(self.rpc, self.tip, self.child, rows, None)
            observed = pq.inspect(self.rpc, self.tip, self.child, rows, self.cut)
            self.assertTrue(observed["receiptMatched"])
            self.assertFalse(observed["executionVerified"] or observed["inventoryVerified"])
            for index in [0, 64, 128, 136, 200, 264]:
                altered = bytearray(self.receipt)
                altered[index] ^= 1
                with self.assertRaisesRegex(ValueError, "receipt"):
                    pq.inspect(self.rpc, self.tip, self.child, {pq.ADOPTION: bytes(altered)}, self.cut)
            with self.assertRaises(ValueError):
                pq.inspect(self.rpc, self.tip, self.child, {}, self.cut)
            with self.assertRaises(ValueError):
                pq.inspect(self.rpc, self.tip, dict(self.child, block=word(23).hex()), rows, self.cut)

    def test_selected_crossing_checks_the_original_parent(self):
        self.rpc.call.return_value = dict(removedChainBlockHashes=[], addedChainBlockHashes=[self.child["block"]])
        def read(old, child, rows=None):
            with patch.object(pq, "evm_header", return_value=word(4).hex()), \
                    patch.object(pq, "selected", side_effect=[old, child]), \
                    patch.object(pq, "read_committed_court_rows", return_value=rows or {}):
                return pq.read_edge(self.rpc, self.cut)
        self.assertEqual(read(self.old, self.child), self.child)
        for key, value in (("parent", word(8).hex()), ("daa", 199), ("blue", 300), ("palwCommitment", word(8).hex())):
            with self.assertRaises(ValueError):
                read(self.old, dict(self.child, **{key: value}))
        with self.assertRaises(ValueError):
            read(dict(self.old, utxoCommitment=word(99).hex()), self.child)
        with self.assertRaises(ValueError):
            read(self.old, self.child, {pq.ADOPTION: self.receipt})
        self.rpc.call.return_value["removedChainBlockHashes"] = [self.old["block"]]
        with self.assertRaises(ValueError):
            read(self.old, self.child)
