from copy import deepcopy
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_legacy_market as market


class PaidSeed(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.parent, self.carrying, self.accepting, self.child, self.txid, self.model, source = [f'{i:0128x}' for i in range(7)]
        self.point = dict(transactionId=source, index=3)
        key = source + ':3'
        self.before = dict(model=self.model, main=self.point, amount=1000, script='00ab', coinbase=False, daa=0,
                           present=False, openingSompi=650)
        self.tx = dict(version=0, lockTime=0, subnetworkId='00' * 20, gas=0, mass=12, payload='10',
                       inputs=[dict(previousOutpoint=self.point, signatureScript='af')], outputs=[
                           dict(value=650, scriptPublicKey='00bc'), dict(value=340, scriptPublicKey='00ab')])
        self.built = dict(model=self.model, transaction=self.tx, id=self.txid, amount=650, fee=10)
        self.reads = [(dict(), self.before), (dict(), self.built), (dict(parent=self.carrying), self.before),
                      (dict(parent=self.accepting), dict(model=self.model, present=True, seedSompi=650))]
        self.chain = dict(addedChainBlockHashes=[self.accepting], acceptedTransactionIds=[
            dict(acceptingBlockHash=self.accepting, acceptedTransactionIds=[self.txid])])
        self.views = dict(virtualSelectedParent=self.parent, pointStates={key: dict(amount=1000, scriptPublicKey='00ab',
                                                                                   isCoinbase=False, blockDaaScore=0)})
        self.body = dict(verboseData=dict(selectedParentHash=self.parent),
                         transactions=[dict(deepcopy(self.tx), verboseData=dict(transactionId=self.txid))])

    def apply(self):
        paid = SimpleNamespace(job=dict(fee_cap=12, legacy_market_seed_cap_sompi=650), check=Mock())
        peers = [Mock() for _ in range(3)]
        peers[0].call.return_value = dict(transactionId=self.txid)
        advance = Mock()
        with patch.object(market, 'common_tip', side_effect=[self.parent, self.parent, self.carrying, self.accepting, self.child]), \
             patch.object(market, 'read_state', side_effect=self.reads) as read, \
             patch.object(market, 'rfc12_state_value', return_value=self.views), \
             patch.object(market, 'block_read', return_value=self.body), patch.object(market, 'chain_read', return_value=self.chain):
            market.apply(paid, peers, self.root, self.root, self.root, advance)
        self.assertEqual([call.args[2] for call in read.call_args_list], [self.parent, self.parent, self.accepting, self.child])
        self.assertEqual([call.args[0] for call in advance.call_args_list], [self.txid, None, None])

    def test_child_commits_first_market_row_after_seed_acceptance(self):
        self.apply()
        result = json.loads((self.root / 'legacy-market.json').read_bytes())
        self.assertEqual((result['block'], result['accepted'], result['selectedChild']),
                         (self.carrying, self.accepting, self.child))

    def test_carrier_with_same_id_and_payload_but_different_signature_is_refused(self):
        self.body['transactions'][0]['inputs'][0]['signatureScript'] = 'ab'
        with self.assertRaisesRegex(ValueError, 'different transaction'):
            self.apply()

    def test_later_committed_market_cannot_stand_in_for_acceptance(self):
        self.reads[-1][0]['parent'] = self.child
        with self.assertRaisesRegex(ValueError, 'at acceptance'):
            self.apply()
