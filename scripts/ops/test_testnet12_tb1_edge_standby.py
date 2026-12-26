"""Four peers, fresh private funding only. No signature or submission."""
from copy import deepcopy
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import Mock

from test_testnet12_tb1_edge_float import fixture, wire, digest
import testnet12_tb1_edge_standby as standby
from testnet12_tb1_edge_float import CAP, ACTIONS


class Standby(TestCase):
    def setUp(self):
        self.rows = {i:fixture(i) for i in range(8)}
        self.installed = dict(network='devnet-1',genesis=digest(21),premineTxid=digest(22),bondCount=8,
            shortCourtProfile=False,build=dict(privateIntegrationConfig=True,privateIntegrationClock=True),
            tb1Generation=dict(rules=dict(genesis=digest(21),edge_commitments=[1],follow_plan=[1])))
        self.payer = dict(actions=ACTIONS,fee_cap=CAP,bytes_per_action=1<<20)
        self.coins = {}
        self.row = dict(sink=digest(70),virtual=88)
        for i,item in self.rows.items():
            if i < 4:
                src = item['source']
                item['split'] = wire(src['outpoint'],[dict(value=(10**10-CAP)//16,
                    scriptPublicKey=src['utxoEntry']['scriptPublicKey']) for _ in range(16)])
            for coin in item['split']['reads'][0]['outpoints'][1:]:
                self.coins[coin['outpoint']] = coin

        def rpc(method, args):
            if method == 'getMempoolEntries':
                return dict(mempoolEntries=[])
            self.assertEqual(method,'getPalwAcceptanceReads')
            self.assertLessEqual(len(args['outpoints']),64)
            return dict(available=True,sink=self.row['sink'],virtualDaa=88,
                        outpoints=[deepcopy(self.coins[p]) for p in args['outpoints']])
        self.ctrl = SimpleNamespace(peers=[Mock() for _ in range(4)],fleet=Mock(return_value=self.row),epochs=[0]*4)
        for peer in self.ctrl.peers:
            peer.call.side_effect = rpc

    def inventory(self):
        return standby.final_inventory(self.ctrl,self.row,self.rows,self.installed,self.payer,6)

    def test_batches(self):
        reads = self.inventory()
        self.assertEqual([len(batch[0]['outpoints']) for batch in reads],[64,64,46])
        self.assertTrue(all(len(batch)==4 for batch in reads))

    def test_spent_last_sponsor(self):
        self.coins[next(reversed(self.coins))]['present'] = False
        with self.assertRaises(ValueError):
            self.inventory()

    def test_peer_changes_after_batch_one(self):
        peer = self.ctrl.peers[-1]
        call = peer.call.side_effect
        def changed(method,args):
            result = call(method,args)
            if method == 'getPalwAcceptanceReads' and peer.call.call_count == 4:
                result['outpoints'][-1]['amount'] -= 1
            return result
        peer.call.side_effect = changed
        with self.assertRaisesRegex(ValueError,'different standby outputs'):
            self.inventory()

    def test_before_send(self):
        for i in range(4,8):
            item = self.rows[i]
            split = item['split']
            source = standby.holders.before_split(item['source'],dict(initial_assignment=digest(2),not_before_daa=10),split,CAP)
            tx = deepcopy(split['transaction'])
            meta = tx.pop('verboseData')
            packet = dict(transaction=tx,transactionId=meta['transactionId'],mass=100,feeSompi=CAP)
            args = source,split['bindingChange'],split['edgeSponsorKeys'],self.installed
            self.assertEqual(standby.review_packet(packet,*args),meta['hash'])
            with self.assertRaises(ValueError):
                standby.review_packet(dict(packet,mass=480001),*args)
            tx['outputs'][-1]['value'] -= 1
            tx['outputs'][0]['value'] += 1
            packet['transactionId'] = standby.carrier.transaction_hash(tx,identifier=True)
            with self.assertRaises(ValueError):
                standby.review_packet(packet,*args)
