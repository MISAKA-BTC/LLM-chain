"""The paid rehearsal can reopen the same two canonical FreePrompt evidence slots."""
import json
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_live_launch import recover_paid_captures


class PaidCanonicalRecovery(TestCase):
    def test_reoffers_exact_signed_carrier_and_reuses_original_inode(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            slot = root / 'paid-freeprompt/earlier'
            slot.mkdir(parents=True)
            claim, txid = 'a' * 128, 'b' * 128
            tx = dict(version=1, payload='0123')
            (slot / 'claim').write_text(claim)
            (slot / 'signed-transaction.json').write_text(json.dumps(dict(id=txid, transaction=tx)))
            original = slot / (claim + '.material')
            original.write_bytes(b'FPC1fixture')
            seen = []
            def call(method, data):
                if method == 'getPalwClaimDetail':
                    return dict(available=True, found=False)
                if method == 'getMempoolEntry':
                    if seen:
                        return dict(mempoolEntry=dict(transaction=dict(verboseData=dict(transactionId=txid))))
                    raise RuntimeError('not found')
                self.assertEqual((method, data), ('submitTransaction', dict(transaction=tx, allowOrphan=False)))
                seen.append(txid)
                return dict(transactionId=txid)
            peer = Mock()
            peer.call.side_effect = call
            for _ in range(2):
                recover_paid_captures(SimpleNamespace(data_root=root), peer)
            self.assertEqual(seen, [txid])
            self.assertTrue(original.samefile(root / 'db-0/misaka-testnet-12/palw-retention' / original.name))

    def test_accepted_carrier_does_not_republish_reclaimed_material(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            slot = root / 'paid-freeprompt/earlier'
            slot.mkdir(parents=True)
            claim = 'a' * 128
            (slot / 'claim').write_text(claim)
            (slot / (claim + '.material')).write_bytes(b'FPC1fixture')
            peer = Mock()
            peer.call.return_value = dict(available=True, found=True)
            recover_paid_captures(SimpleNamespace(data_root=root), peer)
            peer.call.assert_called_once_with('getPalwClaimDetail', {'claimHex': claim})
            self.assertFalse((root / 'db-0').exists())
