from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock

import testnet12_signed_action as action


class SignedActionTest(TestCase):
    def setUp(self):
        self.base = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.path = self.base/"attempt.json"
        self.intent = dict(original="one", cap=50, members=["a", "b"])
        self.ack = dict(inboxInstalled=True, acceptanceConfirmed=False)

    def test_crash_before_or_after_signature_requires_original(self):
        root = self.base/"custody"
        check = Mock()
        self.assertIsNone(action.signing(root, self.intent, check, recover=False, mismatch="conflict"))
        for name in ("intent.json", "packet.json"):
            if name == "packet.json":
                action.exclusive(root/name, {"signed": True})
            with self.assertRaises(action.SigningStateUncertain):
                action.signing(root, self.intent, check, recover=True, mismatch="conflict")
        action.exclusive(root/"completed.json", {"digest": "saved"})
        self.assertEqual(action.signing(root, self.intent, check, recover=True, mismatch="conflict"), {"digest":"saved"})
        with self.assertRaisesRegex(ValueError, "conflict"):
            action.signing(root, dict(self.intent, cap=51), check, recover=True, mismatch="conflict")
        check.assert_called_once()

    def test_parallel_handoff_and_response_loss(self):
        sent = Mock()
        def disconnected():
            self.assertEqual(action.read_record(self.path), self.intent)
            with self.assertRaises(FileExistsError):
                action.handoff(self.path, self.intent, sent, self.ack, "mismatch")
            raise ConnectionError()
        with self.assertRaises(ConnectionError):
            action.handoff(self.path, self.intent, disconnected, self.ack, "mismatch")
        with self.assertRaises(FileExistsError):
            action.handoff(self.path, self.intent, sent, self.ack, "mismatch")
        sent.assert_not_called()

    def test_saved_response_cannot_replenish_budget(self):
        sent = Mock(return_value=self.ack)
        action.handoff(self.path, self.intent, sent, self.ack, "mismatch")
        row = action.read_record(self.base/"attempt.json.ack.json")
        self.assertEqual(row["reply"], self.ack)
        self.path.unlink()
        with self.assertRaises(ValueError):
            action.handoff(self.path, self.intent, sent, self.ack, "mismatch")
        sent.assert_called_once()

    def test_reorg_and_partial_group(self):
        source = Mock(side_effect=[{"a":1}, {"b":1}, None, {"b":1}, None, None])
        for tip, phase in enumerate(("SelectedAcceptance","PartialAcceptance","AcceptanceUnknown")):
            result = action.observe_group(None, 0, tip, [("a","hash1"), ("b","hash2")], verify=source)
            self.assertEqual(result["phase"], phase)
            self.assertFalse(result["resendAuthorized"])
        with self.assertRaises(ValueError):
            action.observe_group(None, 0, 1, [("a","hash1"),("a","hash2")], verify=source)
        with self.assertRaisesRegex(ValueError, "signed"):
            action.observe_group(None, 0, 1, [("a","bad")], verify=Mock(side_effect=ValueError("different signed hash")))

    def test_branch_observations_preserve_signed_hash(self):
        def observed(sink, signed_hash, accepted):
            row = dict(transactionId="21"*64, signedHash=signed_hash) if accepted else None
            group = action.observe_group(None, "11"*64, sink, [("21"*64, signed_hash)], verify=Mock(return_value=row))
            return [(dict(peer=str(i), genesis="51"*64, params="52"*32, schedule="53"*32, importEpoch=1), group)
                    for i in range(4)]
        first = action.checkpoint(self.base, observed("31"*64, "41"*64, True))
        second = action.checkpoint(self.base, observed("32"*64, "41"*64, False))
        self.assertEqual(first, second)
        self.assertEqual(len(list(self.base.glob("*.json"))), 3)
        with self.assertRaises(ValueError):
            action.checkpoint(self.base, observed("33"*64, "42"*64, True))
        with self.assertRaises(ValueError):
            action.checkpoint(self.base, observed("33"*64, "41"*64, False)[:3])
