"""Replay paid funding through the eight-client reader with no process, network or key access."""
from pathlib import Path
import sys,unittest
from unittest.mock import patch
from copy import deepcopy
import testnet12_tb1_edge_capture as audit
from test_testnet12_tb1_edge_confirmed import Trial

class Recorded:
    def __init__(self):
        self.blocks=0
    def call(self,method,params=None):
        d=self.data
        if method=='getVirtualChainFromBlock':
            path=[b['header']['hash'] for b in d['history']['blocks']]
            n=path.index(params['startHash'])
            return dict(removedChainBlockHashes=[],addedChainBlockHashes=path[n+1:],
                acceptedTransactionIds=d['history']['acceptedTransactionIds'][n:])
        if method=='getBlock':
            self.blocks+=1
            return dict(block=deepcopy(next(b for b in d['history']['blocks'] if b['header']['hash']==params['hash'])))
        if method=='getStakeBond':return d['stakes'][params['bondOutpoint']]
        if method=='getPalwAcceptanceReads':
            assert params['outpoints']==[r['outpoint'] for r in d['reads']['outpoints']]
            return d['reads']
        fields=dict(getInfo='info',getPalwNodeStatus='status',getBlockDagInfo='dag',getConnectedPeerInfo='links')
        if method in fields:return d['before'][fields[method]]
        return d[dict(getUtxosByAddresses='utxos',getPalwProducerFacts='locks',getMempoolEntries='mempool')[method]]

class Replay(unittest.TestCase):
    def setUp(self):
        t=self.t=Trial()
        t.setup['plan']['installed'].update(t.p['identity'],shortCourtProfile=False)
        self.peers=[Recorded() for _ in range(8)]
        f=self.f=audit.Fleet(self.peers,t.setup['plan']['installed'],t.p['peers'],[object() for _ in range(8)],1,lambda:None)
        f.epochs=[0]*8
        self.enterContext(patch.object(audit.gate.f,'prepare',return_value=t.p))
        self.reader=audit.Capture(f,t.setup,[],[],[1,2],t.pin)
    def update(self):
        d=self.t.inputs()
        for peer,c in zip(self.peers,d.pop('captures'),strict=True):
            peer.data=c
            peer.blocks=0
        d.pop('plan_pin')
        h=self.t.history['blocks'][-1]['header']
        self.point=dict(blue=h['blueScore'],daa=h['daaScore'],sink=h['hash'],virtual=c['before']['dag']['virtualDaaScore'])
        self.f.fleet=lambda *,synced:self.point
        return d
    def test_incremental_to_paid_cut(self):
        for n in range(3):
            self.t.add()
            d=self.update()
            self.reader.review(self.point,**d)
            self.assertTrue(all(p.blocks==(30 if n==0 else 4) for p in self.peers))
        self.t.role()
        for _ in range(46):self.t.add()
        d=self.update()
        res=self.reader.review(self.point,**d)
        self.assertEqual(res['status'],'CONFIRMED')
        self.assertEqual(len(res['receipts']),49)
        self.assertFalse(res['signingAuthorized'])
    def test_reorg_is_terminal(self):
        self.t.add()
        d=self.update()
        self.reader.review(self.point,**d)
        self.t.add()
        d=self.update()
        self.peers[7].data['history']['blocks'][-3]['header']['daaScore']+=1
        with self.assertRaises(ValueError):self.reader.review(self.point,**d)
        d=self.update()
        with self.assertRaisesRegex(ValueError,'sealed'):self.reader.review(self.point,**d)
    def test_import_rollover(self):
        d=self.update()
        self.peers[2].data['before']['status']['importSessionEpoch']=1
        with self.assertRaises(ValueError):self.reader.review(self.point,**d)
    def test_occupied(self):
        self.t.add()
        d=self.update()
        self.peers[3].data['stakes'][self.peers[3].data['reads']['outpoints'][0]['outpoint']]['available']=True
        with self.assertRaises(ValueError):self.reader.review(self.point,**d)
if __name__=='__main__':unittest.main()
