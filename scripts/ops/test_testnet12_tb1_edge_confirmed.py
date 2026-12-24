"""Synthetic offline packets. Fake scripts. No RPC or key material."""
from copy import deepcopy
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

import testnet12_tb1_edge_confirmed as adapter
from test_testnet12_tb1_edge_paid_inputs import f,h,addr,plan,blank,packet,record,Fixture
from testnet12_tb1_trial_local import dev_address

class Trial(Fixture):
    def block(self, tx=None, omit=False):
        header = super().block(tx, omit)
        n = len(self.history['blocks']) - 1
        header.update(blueScore=282+n, parentsByLevel=[[h(99+n)]], powAlgoId=8)
        if n <= 26:
            header['daaScore'] = 154
        return header

    def __init__(self):
        super().__init__()
        self.originals = {}
        self.roles = []
        self.bonds = [f.coin(h(9), j, 10**6, addr(1), 0) for j in range(8)]
        build = dict(sourceCommit=adapter.COMMIT, privateIntegrationClock=True, privateIntegrationConfig=True)
        plan = dict(proposal=dict(seats=[dict(index=j) for j in range(4)]), candidates=[],
                    installed=dict(build=build), virtualDaa=154)
        self.setup = dict(opening=dict(point=dict(blue=282, virtual=141, sink=h(100)),
                                       observations=dict(rows=self.bonds)),
                          ready=dict(blue=308, virtual=154, sink=h(126)), plan=plan,
                          sourceCommit=adapter.COMMIT, manifest=b'synthetic', receipts={})
        for n, label in enumerate([0, 1, 2, 3, 'recovery', 'bond-0', 'bond-1', 'bond-2', 'bond-3', 4, 5, 6, 7]):
            split = type(label) is int
            address = addr(2+label) if split else addr(1)
            keys = {}
            extra_outputs = []
            if split:
                for gen in {4:(2,4),5:(3,7),6:(5,),7:(6,)}.get(label,()):
                    keys[str(gen)] = bytes([gen+30]).hex()*2592
                    extra_outputs.extend([addr(gen+30)]*(5 if label<6 else 13))
                if label==4:
                    extra_outputs.append(addr(2))
                per, extra = divmod(10**10 - 10**6 - len(extra_outputs)*155000000 - (652062 if label >= 4 else 0), 16)
                amounts = [per+extra] + [per]*15
            else:
                amounts = [10**16 if label == 'recovery' else 10**10 - 652062]
            src = f.out(h(9), 50+n)
            if split and label >= 4:
                prev = self.setup['receipts'][f'bond-{label-4}']['receipt']['transaction']
                src = f.out(prev['verboseData']['transactionId'], 0)
            tx = dict(blank(), inputs=[dict(previousOutpoint=src, signatureScript='01', sigOpCount=1, sequence=f.MAX)],
                      outputs=[dict(value=v, scriptPublicKey=f.script(address)) for v in amounts])
            tx['outputs'].extend(dict(value=155000000,scriptPublicKey=f.script(a)) for a in extra_outputs)
            parent, child = self.block(tx), self.block()
            tid = tx['verboseData']['transactionId']
            if split:
                self.roles.extend(f.coin(tid, j, v, address, 154) for j, v in enumerate(amounts))
                self.roles.extend(f.coin(tid,j+16,155000000,a,154) for j,a in enumerate(extra_outputs))
                chosen = h(108) if label < 4 else child['hash']
                body = dict(edgeSponsorKeys=keys,selected=chosen, transaction=tx, reads=[dict(outpoints=[{}]+[dict(blockDaaScore=154)]*len(tx["outputs"]))])
                plan['candidates'].append(dict(source=dict(address=address), split=body))
            else:
                self.setup['receipts'][label] = dict(receipt=dict(inclusionBlock=parent['hash'], transaction=tx),
                                                     child=dict(header=child))
                if label == 'recovery':
                    self.p.update(anchor=child['hash'], recoveryAcceptedRoot=child['acceptedIdMerkleRoot'])
                    self.p['root']['outpoint'] = f.out(tid, 0)
                    self.utxos = [dict(self.p['root'], address=self.p['payer'])]
        self.p['cut'] = dict(sink=h(126),virtual=154)
        self.protected = [c['outpoint'] for j,c in enumerate(self.roles) if j!=90]
        self.p['protected'] = sorted(map(f.point, self.protected))
        self.pin = f.pin(self.p)

    def role(self):
        c = self.roles[0]
        tx = dict(blank(), subnetworkId='4b'+'00'*19, payload=b'TB1VSP03'.hex(),
                  inputs=[dict(previousOutpoint=c['outpoint'], signatureScript='02', sigOpCount=1, sequence=f.MAX)],
                  outputs=[dict(value=c['utxoEntry']['amount']-123, scriptPublicKey=c['utxoEntry']['scriptPublicKey'])])
        self.block(tx)
        child = self.block()
        tid = tx['verboseData']['transactionId']
        self.originals[tid] = dict(owner=0, action='funded-action-'+h(900), intentHex=h(901),
                                   signedHex=adapter.signed_record(tx).hex())
        self.roles[0] = f.coin(tid, 0, tx['outputs'][0]['value'], c['address'], child['daaScore'])

    def inputs(self):
        ids = self.p['peers']
        ident = self.p['identity']
        sink = self.history['blocks'][-1]['header']['hash']
        virtual = 154 + len(self.history['blocks'])
        ledger = dict(block=sink, planSha256=self.pin, inventory=self.inventory,
                      protected=self.protected, reserved=[])
        reads = []
        for c in self.utxos:
            u = c['utxoEntry']
            reads.append(dict(outpoint=adapter._token(c['outpoint']), present=True, amount=u['amount'],
                              isCoinbase=False, blockDaaScore=u['blockDaaScore'], scriptVersion=0,
                              scriptHex=u['scriptPublicKey'][4:]))
        captures = []
        for i, peer in enumerate(ids):
            view = dict(status=dict(importSessionPhase='idle', importSessionAvailable=True, pruningImportStable=True,
                                    importSessionEpoch=0, genesisHash=ident['genesis'], consensusParamsId='1'*64,
                                    consensusScheduleId='2'*64),
                        info=dict(p2pId=peer, isSynced=True, isUtxoIndexed=True),
                        dag=dict(network='devnet-1', virtualParentHashes=[sink], sink=sink, virtualDaaScore=virtual),
                        links=dict(peerInfo=[dict(id=t) for t in (ids[1:] if i == 0 else ids[:1])]))
            captures.append(dict(before=view, after=deepcopy(view), history=deepcopy(self.history),
                                 locks=dict(available=True, chainPoint=sink, daaScore=virtual, lockedBondOutpoints=[]),
                                 mempool=dict(mempoolEntries=[]), utxos=dict(entries=deepcopy(self.bonds+self.roles+self.utxos)),
                                 reads=dict(available=True, sink=sink, virtualDaa=virtual, outpoints=deepcopy(reads)),
                                 stakes={r['outpoint']: dict(available=False) for r in reads}))
        return dict(plan_pin=self.pin, inventory=self.inventory, records=self.records, sealed=self.sealed,
                    captures=captures, holder_originals=self.originals, reservations=ledger, reservation_pin=f.pin(ledger))

    def inspect(self, data=None, final=False):
        # Only the preexisting manifest/mandate validator is stubbed. Native journal replay,
        # both selected branches, holder witnesses, balances and all snapshots are checked.
        with patch.object(f, 'prepare', return_value=self.p):
            return (adapter.confirm if final else adapter.review)(
                self.setup, self.p['peers'], [], [], [1, 2], **(self.inputs() if data is None else data))


class Tests(unittest.TestCase):
    def test_all_receipts_with_role_change(self):
        t = Trial()
        t.add()
        t.role()
        for _ in range(48):
            t.add()
        result = t.inspect(final=True)
        self.assertEqual(result['status'], 'CONFIRMED')
        self.assertEqual(result['receipts'], t.sealed)
        self.assertEqual(result['remaining'], t.utxos[-1])
        self.assertEqual(result['views'], [t.utxos[:-1]]*4)
        self.assertEqual(len(result['confirmed']['outputs']), 49)
        self.assertFalse(any(result[k] for k in f.SAFE))
        t.sealed.pop()
        self.assertEqual(t.inspect()['status'], 'SEAL_RECEIPT')
        with self.assertRaises(ValueError):
            t.inspect(final=True)

    def test_changed_reserve_or_pending_spend(self):
        t = Trial()
        data = t.inputs()
        last = data['captures'][-1]
        reserve = t.roles[90]
        with patch.dict(last['mempool'],mempoolEntries=[dict(transaction=dict(inputs=[dict(previousOutpoint=reserve['outpoint'])]))]):
            with self.assertRaisesRegex(ValueError,'source-only'):
                t.inspect(data)
        last['utxos']['entries'].remove(reserve)
        with self.assertRaisesRegex(ValueError,'unaccounted'):
            t.inspect(data)

    def test_wallet_original_and_read_targets(self):
        t = Trial()
        data = t.inputs()
        data['quote'] = t.quote()
        prefix = t.inspect(data)
        t.add()
        tx = deepcopy(t.history['blocks'][-2]['transactions'][1])
        observed = deepcopy(tx)
        matched = adapter.wallet_match(t.p, t.pin, prefix, t.records[0], observed, template_tx=tx)
        self.assertEqual(matched['transactionId'], t.sealed[0]['transactionId'])
        self.assertEqual(adapter.queries(t.setup, t.p, t.records)['outpoints'],
                         [adapter._token(c['outpoint']) for c in t.utxos])
        tx['inputs'][0]['signatureScript'] = '01'*7226
        tx['verboseData']['hash'] = f.transaction_hash(tx)
        self.assertEqual(f.transaction_hash(tx, identifier=True), matched['transactionId'])
        with self.assertRaises(ValueError):
            adapter.wallet_match(t.p, t.pin, prefix, t.records[0], tx)
        with self.assertRaises(ValueError):
            adapter.wallet_match(t.p, t.pin, prefix, t.records[0], observed, template_tx=tx)

    def test_prefix_and_missing_acceptance(self):
        t = Trial()
        self.assertEqual(t.inspect()['status'], 'QUOTE_REQUIRED')
        t.add('omitted')
        with self.assertRaises(ValueError):
            t.inspect()

    def test_detached_setup_or_wrong_witness(self):
        t = Trial()
        t.add()
        t.role()
        self.assertEqual(t.inspect()['status'], 'QUOTE_REQUIRED')
        t.setup['plan']['candidates'][0]['split']['selected'] = h(109)
        with self.assertRaises(ValueError):
            t.inspect()
        t.setup['plan']['candidates'][0]['split']['selected'] = h(108)
        next(iter(t.originals.values()))['signedHex'] = '00'
        with self.assertRaises(ValueError):
            t.inspect()

    def test_mixed_peer_and_conflicts(self):
        t = Trial()
        t.add()
        data = t.inputs()
        last = data['captures'][-1]
        first = t.utxos[0]['outpoint']
        for obj, key, value in [
            (last['after']['status'], 'importSessionEpoch', 1),
            (last['history']['blocks'][0]['header'], 'daaScore', 152),
            (last['locks'], 'lockedBondOutpoints', [adapter._token(first)]),
            (last['stakes'][adapter._token(first)], 'available', True),
            (last['reads']['outpoints'][0], 'amount', 1),
            (last['mempool'], 'mempoolEntries', [dict(transaction=dict(inputs=[dict(previousOutpoint=first)]))]),
            (last['utxos'], 'entries', last['utxos']['entries'][1:]),
            (data, 'reservation_pin', '0'*64),
            (t.sealed[0], 'signedHash', h(123)),
        ]:
            with self.subTest(key=key), patch.dict(obj, {key:value}), self.assertRaises(ValueError):
                t.inspect(data)
        data['reservations']['reserved'] = [first]
        data['reservation_pin'] = f.pin(data['reservations'])
        with self.assertRaises(ValueError):
            t.inspect(data)


if __name__ == '__main__':
    unittest.main()
