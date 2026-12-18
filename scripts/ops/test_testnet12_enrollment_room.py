from unittest import TestCase
from unittest.mock import Mock, patch

import testnet12_enrollment_room as room
from test_testnet12_mad2_room import block, payment
from testnet12_mad2_room import FIRST, LIFECYCLE


class EnrollmentRoom(TestCase):
    def read(self, body, *, synced=True, moved=False, score=8):
        cut = dict(sink="a"*128, virtualDaa=8, parents=["a"*128], importState=dict(importSessionEpoch=4))
        after = dict(cut, importState=dict(importSessionEpoch=5)) if moved else cut
        body['header'].update(parentsByLevel=[cut['parents']], daaScore=score)
        rpc = Mock()
        rpc.call.return_value = dict(isSynced=synced, block=body)
        with patch.object(room, "boundary", side_effect=[cut, after]):
            result = room.sample(rpc)
        rpc.call.assert_called_once_with("getBlockTemplate", dict(payAddress=room.ADDRESS, extraData=[]))
        return result

    def test_occupation_is_only_a_hint(self):
        self.assertEqual(self.read(block(payment(subnet=LIFECYCLE))), "occupied")
        self.assertEqual(self.read(block(payment())), "start_preflight")

    def test_changed_import_or_clock(self):
        self.assertEqual(self.read(block(), moved=True), "moved")
        self.assertEqual(self.read(block(), score=9), "moved")

    def test_invalid_template_or_inputs_must_stop(self):
        self.assertRaisesRegex(ValueError, "unsynced", self.read, block(), synced=False)
        self.assertRaisesRegex(ValueError, "conflict", self.read, block(payment(FIRST[0])))
        self.assertRaisesRegex(ValueError, "Mass", self.read, block(payment(size=42024)))
        body = block(payment(subnet=LIFECYCLE))
        body["header"]["hashMerkleRoot"] = "0"*128
        self.assertRaisesRegex(ValueError, "body root", self.read, body)
