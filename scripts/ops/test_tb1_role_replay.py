"""Offline UTXO accounting, restart boundaries and pre-reconnect checks."""
from copy import deepcopy
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import Mock

from testnet12_tb1_role_replay import check_acceptance, fee_ledger, isolated_prefix, read_coins


def point(n):
    return dict(transactionId=f'{n:0128x}', index=0)


def label(n):
    return point(n)['transactionId']+':0'


class Fees(TestCase):
    def setUp(self):
        entry = dict(amount=100, isCoinbase=False, blockDaaScore=4, scriptPublicKey='000076aa')
        self.coins = [dict(outpoint=point(1), utxoEntry=entry)]
        self.chain = SimpleNamespace(rows={}, transactions={}, accepted={}, blue=int, daa=lambda b: b//2)
        for i in (2, 3):
            identifier = point(i)['transactionId']
            self.chain.rows[identifier] = dict(inputs=[label(i-1)], transactionId=identifier, fee=5, bond=2)
            tx = dict(inputs=[dict(previousOutpoint=point(i-1))],
                      outputs=[dict(value=110-5*i-5, scriptPublicKey='000076aa')])
            self.chain.transactions[identifier] = (i*5, tx)
            self.chain.accepted[identifier] = i*5+1

    def test_child_not_inclusion_and_original_inventory_unchanged(self):
        saved = deepcopy(self.coins)
        first, report = fee_ledger(self.coins,self.chain,5,15)
        self.assertEqual(report['spent'], 1)
        self.assertIsNone(first[label(1)])
        self.assertEqual(first[label(2)]['blockDaaScore'], 5)
        self.assertNotIn(label(3), first)
        last, totals = fee_ledger(self.coins,self.chain,10,16)
        self.assertEqual((totals['confirmedChangeUses'],totals['remainingSompi']), (1,90))
        self.assertEqual(last[label(3)]['blockDaaScore'], 8)
        self.assertIsNone(last[label(2)])
        self.assertEqual(self.coins,saved)

    def test_acceptance_is_unique_and_at_next_selected_block(self):
        hashes = list(range(10, 17))
        rows = [dict(acceptingBlockHash=h, acceptedTransactionIds=[]) for h in hashes]
        for tid, child in self.chain.accepted.items():
            rows[hashes.index(child)]['acceptedTransactionIds'].append(tid)
        self.assertEqual(check_acceptance(dict(hashes=hashes, accepted=rows), self.chain), 2)
        for destination in (None, 0, 1, 2):
            changed = deepcopy(rows)
            tid = changed[1]['acceptedTransactionIds'].pop()
            if destination is not None:
                changed[destination]['acceptedTransactionIds'].append(tid)
            if destination == 1:
                changed[1]['acceptedTransactionIds'].append(tid)
            with self.subTest(destination=destination), self.assertRaises(ValueError):
                check_acceptance(dict(hashes=hashes, accepted=changed), self.chain)

    def test_wrong_change_owner_and_duplicate_or_unconfirmed_input(self):
        tid = point(3)['transactionId']
        for scenario in ('amount','recipient','duplicate','input','premature','badFee'):
            h = deepcopy(self.chain)
            tx = h.transactions[tid][1]
            if scenario == 'amount':
                tx['outputs'][0]['value'] += 1
            if scenario == 'recipient':
                tx['outputs'][0]['scriptPublicKey'] = '000077aa'
            if scenario == 'duplicate':
                h.rows[tid]['inputs'] = [label(1)]
                tx['inputs'][0]['previousOutpoint'] = point(1)
            if scenario == 'input':
                tx['inputs'][0]['previousOutpoint'] = point(9)
            if scenario == 'premature':
                h.accepted[point(2)['transactionId']] = 15
            if scenario == 'badFee':
                h.rows[tid]['fee'] = True
            with self.subTest(scenario=scenario), self.assertRaises(ValueError):
                fee_ledger(self.coins,h,10,16)

    def test_balance_reads_include_spent_outputs_and_pin_every_batch(self):
        stamp = dict(sink='ab'*64,virtual=73)
        item = self.coins[0]['utxoEntry']
        ledger = {label(n):item for n in range(1,66)}
        ledger[label(65)] = None
        def read(method,params):
            self.assertEqual(method,'getPalwAcceptanceReads')
            batch = params['outpoints']
            self.assertLessEqual(len(batch),64)
            rows = [dict(outpoint=k,present=k!=label(65),amount=100,blockDaaScore=4,
                         scriptHex='76aa',scriptVersion=0,isCoinbase=False) for k in batch]
            return dict(available=True,sink=stamp['sink'],virtualDaa=73,outpoints=rows)
        peer = Mock()
        peer.call.side_effect = read
        self.assertEqual(len(read_coins(peer,stamp,ledger)),65)
        self.assertEqual(peer.call.call_count,2)
        for field,value in [('amount',101),('scriptHex','01'),('blockDaaScore',5),
                            ('isCoinbase',True),('scriptVersion',True),('outpoint',label(9)),
                            ('present',True),('virtualDaa',74),('sink','bc'*64),('missing',None)]:
            def changed(method,params):
                reply = read(method,params)
                if field == 'missing':
                    reply['outpoints'].pop()
                elif field in ('sink','virtualDaa'):
                    if len(reply['outpoints']) == 1:
                        reply[field] = value
                else:
                    reply['outpoints'][-1][field] = value
                return reply
            peer.call.side_effect = changed
            with self.subTest(field=field), self.assertRaises(ValueError):
                read_coins(peer,stamp,ledger)


class Prefix(TestCase):
    def setUp(self):
        self.history = dict(hashes=['a','b','c'],accepted=[dict(acceptingBlockHash=h,acceptedTransactionIds=[h]) for h in 'abc'])
        self.stamp = dict(os=dict(epoch=43),counters=dict(nodeBodiesProcessedCount=0,nodeChainBlocksProcessedCount=1,
                                                         p2pBytesRx=0,p2pBytesTx=0))
        self.bodies = [[h,'ac'*32] for h in 'abc']

    def check(self,n,resolution=False):
        rows = {k:v[:n] for k,v in self.history.items()}
        return isolated_prefix(self.history,rows,self.bodies[:n],self.stamp,42,resolution=resolution)

    def test_partial_and_local_application_require_different_evidence(self):
        self.assertEqual(self.check(2)['missing'],1)
        self.assertEqual(self.check(3,True)['missing'],0)
        for n,mode in [(0,False),(3,False),(2,True)]:
            with self.assertRaises(ValueError):
                self.check(n,mode)
        self.stamp['counters']['nodeChainBlocksProcessedCount']=0
        with self.assertRaises(ValueError):
            self.check(3,True)

    def test_observer_rejects_mixed_epochs_traffic_and_different_receipts(self):
        for key in ('p2pBytesRx','p2pBytesTx','nodeBodiesProcessedCount'):
            self.stamp['counters'][key]=1
            with self.assertRaises(ValueError):
                self.check(2)
            self.stamp['counters'][key]=0
        with self.assertRaises(ValueError):
            isolated_prefix(self.history,self.history,self.bodies,self.stamp,43,resolution=True)
        changed=deepcopy(self.history)
        changed['accepted'][-1]['acceptedTransactionIds']=[]
        with self.assertRaises(ValueError):
            isolated_prefix(self.history,changed,self.bodies,self.stamp,42,resolution=True)
        self.bodies[0][0]='b'
        with self.assertRaises(ValueError):
            self.check(2)
