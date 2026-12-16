"""Use T12_EPOCH_ROOT and cryptography with ML-DSA support."""
import os
from pathlib import Path
import unittest
from unittest.mock import patch

import testnet12_parent46_signatures as sig


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "external parent46 observations required")
class Attempts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from testnet12_parent46 import load
        cls.data = load(Path(os.environ["T12_EPOCH_ROOT"]))[1]
        name, cls.claim, _, cls.model, cls.bond, *_ = cls.data["signatures.json"]["items"][0]
        cls.raw = bytes(cls.data[f"tx-{name}.gz"]["header"]["palwCommitment"])
        cls.pk = cls.data["bond.json"]["b"]["bond"][cls.bond]

    def test_entire_capture(self):
        result = sig.verify(self.data)
        self.assertEqual(result["verified_attempts"], 21)
        self.assertIsNone(result["authorization_at_inference_start"])
        self.assertFalse(result["selected_claims_verified"])

    def test_changed_unsigned_tail_with_recomputed_id_or_changed_signature(self):
        for offset in (3265, 3270, -1):
            raw = bytearray(self.raw)
            raw[offset] ^= 1
            claim = sig.attempt_id(raw[4:3266]).hex()
            with self.assertRaisesRegex(ValueError, "invalid attempt signature"):
                sig.verify_witness(bytes(raw), self.pk, claim, self.model, self.bond)

    def test_wrong_context_or_bond_key(self):
        with patch.object(sig, "CONTEXT", b"misaka-palw/audit-receipt/mldsa87/v1"):
            with self.assertRaisesRegex(ValueError, "invalid attempt signature"):
                sig.verify_witness(self.raw, self.pk, self.claim, self.model, self.bond)
        other = next(key for key in self.data["bond.json"]["a"]["bond"].values() if key != self.pk)
        with self.assertRaisesRegex(ValueError, "registered key"):
            sig.verify_witness(self.raw, other, self.claim, self.model, self.bond)

    def test_peer_divergence(self):
        fleet = dict(self.data["bond.json"])
        fleet["c"] = dict(fleet["c"], rows=fleet["c"]["rows"][:-1])
        with self.assertRaisesRegex(ValueError, "peer mismatch"):
            sig.verify({**self.data, "bond.json": fleet})
