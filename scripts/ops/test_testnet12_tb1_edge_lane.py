import unittest,sys
from pathlib import Path
from copy import deepcopy
from types import SimpleNamespace
import testnet12_tb1_edge_lane as lane
import test_testnet12_tb1_edge_confirmed as fixture
f=fixture.f
h=fixture.h
def meta(tx):
    tid,signed=lane.identity(tx,False)
    tx['verboseData']=dict(transactionId=tid,hash=signed)
    return tx
class Test(unittest.TestCase):
    def setUp(self):
        self.t=fixture.Fixture()
        p=self.t.p
        p['identity']['sourceCommit']=lane.PIN
        self.t.pin=f.pin(p)
        self.f=object.__new__(lane.Fleet)
        self.f.ids=p['peers']
        self.f.epochs=[0]*8
        self.f.after=dict(network='devnet-1',genesis=p['identity']['genesis'],build=dict(sourceCommit=lane.PIN,
                     privateIntegrationConfig=True,privateIntegrationClock=True))
        self.amounts={lane.key(self.t.utxos[0]['outpoint']):self.t.utxos[0]}
        self.roles={f'{t}:{i}':0 for t,i in p['protected'] if i<16}
        self.l=lane.Lane(self.f,p,self.t.pin,[p['payer'],fixture.addr(2)],self.roles)
        self.row=dict(blue=308,virtual=154,transactions=1,sink=h(10))
    def issue(self):
        q=self.t.quote()
        tx=meta(fixture.packet(q))
        self.t.add()
        return dict(kind='wallet',stage=self.t.records[-1]['label'],packets=[tx])
    def step(self,bundle,*,bad=False):
        l=self.l
        l.arm(self.row,bundle)
        txs=bundle['packets']
        rows=[self.f.pool_transaction(t) for t in txs]
        l.template(self.row,dict(transactions=rows),txs)
        b=self.row['blue']+1
        block=dict(blue=b,daa=self.row['virtual'],parent=self.row['sink'],sink=h(b))
        l.carried(block,txs,self.amounts)
        self.row=dict(blue=b+1,parent=block['sink'],daa=b//2,virtual=b//2+1,sink=h(b+1),transactions=1)
        report=dict(includedBlock=block['sink'],matchingSyncedPeers=7 if bad else 8,resendAuthorized=False,
              included=list(l.active['ids']),notIncluded=[],transactions=[dict(item,state='Accepted',
              receipt=dict(parent=block['sink'],acceptingBlock=self.row['sink'])) for item in rows])
        l.accepted(self.row,report)
    def waves(self):
        for i in range(49):self.step(self.issue())
    def packet(self,stage):
        txs=[]
        for role,tag in lane.GROUPS[stage].items():
            tx=fixture.blank()
            tx.update(payload=tag.hex(),subnetworkId=lane.progress.LIFECYCLE,
                inputs=[dict(previousOutpoint=dict(transactionId=self.l.outputs[role].split(':')[0],index=0),
                      sequence=f.MAX,signatureScript='01',sigOpCount=1)],
                outputs=[dict(scriptPublicKey='0000',value=1)])
            txs.append(meta(tx))
        return dict(kind='model',stage=stage,packets=txs)
    def test_all(self):
        self.waves()
        for stage in lane.GROUPS:self.step(self.packet(stage))
        self.l.detach()
        self.assertIs(self.f.transaction,lane._transaction)
        self.assertEqual(len(self.l.spent),56)
        with self.assertRaises(ValueError):self.l.detach()
    def test_cli_review_follows_accepting_child(self):
        self.waves()
        self.assertTrue(self.l.review_ready(self.row))
        for stage in lane.GROUPS:
            self.step(self.packet(stage))
            cut=self.row
            self.assertFalse(self.l.review_ready(cut))
            with self.assertRaises(ValueError):
                self.l.review_ready(dict(cut,sink=h(5000)))
            self.row=dict(cut,blue=cut['blue']+1,parent=cut['sink'],sink=h(cut['blue']+1))
            with self.assertRaises(ValueError):
                self.l.review_ready(dict(self.row,parent=h(5000)))
            self.assertTrue(self.l.review_ready(self.row))

    def test_accepted_model_uses_real_parent_even_when_blue_jumps(self):
        self.waves()
        self.step(self.packet('binding'))
        cut = self.row
        child = dict(cut, blue=cut['blue']+6, parent=cut['sink'], sink=h(9100))
        with self.assertRaisesRegex(ValueError, 'detached'):
            self.l.review_ready(dict(child, parent=h(5000)))
        self.assertTrue(self.l.review_ready(child))
        self.assertTrue(self.l.review_ready(child))
        with self.assertRaisesRegex(ValueError, 'detached'):
            self.l.review_ready(dict(child, blue=child['blue']+1, sink=h(9101)))
        self.assertTrue(self.l.review_ready(dict(child, blue=child['blue']+2, parent=child['sink'], sink=h(9102))))

    def test_partial(self):
        self.waves()
        self.step(self.packet('binding'))
        group=self.packet('enroll')
        self.l.arm(self.row,group)
        with self.assertRaises(ValueError):
            self.l.template(self.row,dict(transactions=[self.f.transaction(t) for t in group['packets']]),group['packets'][:1])
    def test_conflict(self):
        self.roles[self.l.source]=2
        with self.assertRaises(ValueError):self.step(self.issue())
        self.assertTrue(self.l.sealed)
    def test_changed(self):
        bundle=self.issue()
        self.l.arm(self.row,bundle)
        tx=deepcopy(bundle['packets'][0])
        tx['inputs'][0]['signatureScript']='ff'
        del tx['verboseData']
        with self.assertRaises(ValueError):self.f.transaction(meta(tx))
    def test_wrong_origin(self):
        with self.assertRaises(ValueError):self.step(self.issue(),bad=True)
        self.assertTrue(self.l.sealed)
    def test_quiet(self):
        proposed={'rounds':{k:{'vssAndFreezeBlue':v} for k,v in
          zip(('EXEC','PANEL','ROLE'),([417,471,488,506,522,551],[318,367,383,401,417,568],[569,623,640,657,673,846]))}}
        rounds=SimpleNamespace(point=self.row,proposal=proposed,generation={'generation':1},predecessor=None)
        cuts=[]
        for blue in range(308,650):
            self.row['blue']=blue
            if lane.room(self.row,rounds) and (not cuts or blue>=cuts[-1]+2):cuts.append(blue)
            if len(cuts)==54:break
        self.assertEqual(len(cuts),54)
        self.assertFalse(set(cuts)&set(range(392,422)))
        self.assertLess(cuts[-1],490)
if __name__=='__main__':unittest.main()
