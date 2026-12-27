"""Only local synthetic transaction dictionaries and a stub peer."""
from pathlib import Path
from types import SimpleNamespace as NS
from unittest.mock import Mock
from tempfile import TemporaryDirectory
import unittest
import testnet12_tb1_paired_setup as dispatch
import testnet12_tb1_paired_selection as selected
from copy import deepcopy
from hashlib import blake2b
import struct
from testnet12_tb1_edge_lane import identity

class Check(unittest.TestCase):
    def setUp(self):
        d=TemporaryDirectory()
        self.addCleanup(d.cleanup)
        stage='proposal'
        self.packets=[dict(version=0,subnetworkId='4b'+'00'*19,lockTime=0,mass=0,gas=0,payload=s.hex(),
          inputs=[dict(previousOutpoint=dict(transactionId=str(i+1)*128,index=0),sequence=0,
                  sigOpCount=1,signatureScript='0011')],outputs=[dict(value=12,scriptPublicKey='0000')],verboseData=None)
          for i,s in enumerate(dispatch.model_gate.GROUPS[stage].values())]
        self.ids=dict(identity(tx,False) for tx in self.packets)
        self.bundle=dict(kind='model',stage=stage,packets=self.packets)
        self.point=dict(sink='e'*128)
        self.hub=Mock()
        self.hub.call.side_effect=[dict(transactionId=k) for k in self.ids]
        root=Path(d.name).resolve()
        model_dir=root/'runtime/setup-model'
        model_dir.mkdir(mode=0o700,parents=True)
        doc=dict(network='devnet-1',build=dict(privateIntegrationClock=True,privateIntegrationConfig=True,
                  sourceCommit=dispatch.model_gate.PIN),genesis='f'*128)
        fleet=NS(source_turns=True,after=doc,ids=list(range(8)),epochs=[0]*8,peers=[self.hub]+[object() for _ in range(7)],
                 fleet=Mock(return_value=self.point),pending=Mock(return_value=None))
        active=dict(parent=self.point,block=None,kind='model',stage=stage,ids=self.ids)
        market=NS(pins={stage:'a'*64},originals=Mock(return_value={i:dict(transactionId=t,signedHash=s)
                                                    for i,(t,s) in enumerate(self.ids.items())}))
        self.prep=NS(check=lambda:True,watch=NS(root=root),capture=NS(fleet=fleet,native=deepcopy(doc)),
             driver=NS(doc=doc,r=root,loc=NS(HOST='127.0.0.1')),lane=NS(active=active,sealed=False),
             hook=NS(gate=NS(active=(self.point,{}))),market=market,model_dir=model_dir,
             report_pin='b'*64,resources=NS(consume_model=Mock(return_value=True)))
    def send(self):
        dispatch.submit(self.prep,self.point,'proposal',self.bundle)
    def test_single_attempt(self):
        self.send()
        with self.assertRaises(ValueError):self.send()
        self.assertEqual(self.hub.call.call_count,2)
        self.prep.resources.consume_model.assert_called_once()
        self.assertFalse(self.prep.lane.sealed)
    def test_lost_response(self):
        self.hub.call.side_effect=[dict(transactionId=next(iter(self.ids))),TimeoutError()]
        with self.assertRaises(TimeoutError):self.send()
        with self.assertRaises(ValueError):self.send()
        self.assertTrue(self.prep.lane.sealed)
        self.assertEqual(self.hub.call.call_count,2)
    def test_no_grant(self):
        self.prep.resources.consume_model.return_value=False
        with self.assertRaises(ValueError):self.send()
        self.hub.call.assert_not_called()
    def test_mixed(self):
        self.packets[1]['inputs'][0]['signatureScript']='ff'
        with self.assertRaises(ValueError):self.send()
        self.hub.call.assert_not_called()
    def test_wrong_network(self):
        self.prep.capture.fleet.after['network']='testnet-12'
        with self.assertRaises(ValueError):self.send()
        self.hub.call.assert_not_called()

    def test_changed_epoch(self):
        self.prep.capture.fleet.epochs[7]=1
        with self.assertRaises(ValueError):
            self.send()
        self.hub.call.assert_not_called()

    def test_duplicate_reader(self):
        self.prep.capture.fleet.peers[6]=self.hub
        with self.assertRaises(ValueError):
            self.send()
        self.hub.call.assert_not_called()

    def test_parent_moves_before_second_packet(self):
        def first(*args):
            self.prep.capture.fleet.fleet.return_value=dict(sink='b'*128)
            return dict(transactionId=next(iter(self.ids)))
        self.hub.call.side_effect=first
        with self.assertRaises(ValueError):
            self.send()
        self.assertTrue(self.prep.lane.sealed)
        self.assertEqual(self.hub.call.call_count,1)
        self.assertFalse((self.prep.model_dir/'proposal.submitted.json').exists())


class Ancestry(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from test_testnet12_tb1_edge_confirmed import Trial
        t=Trial()
        for _ in range(49):
            t.add()
        cls.args=(t.p,t.inventory,t.records,t.sealed,t.inspect(final=True))

    def test_chain(self):
        held,paid,inputs,end=selected.ancestry(*self.args)
        self.assertEqual([len(x) for x in (held,paid,inputs)],[50,49,49])
        self.assertEqual(held-inputs,{end})
        self.assertTrue(held.isdisjoint(paid))

    def test_missing_or_mutated_payment(self):
        for case in range(6):
            with self.subTest(case=case),self.assertRaises(ValueError):
                plan,ids,records,sealed,report=deepcopy(self.args)
                if case==0: ids[3]=ids[0]
                if case==1: sealed.pop()
                if case==2: records[2]['quote']['exactOutpoint']['index']=0
                if case==3: report['remaining']['outpoint']['index']=0
                if case==4: report['confirmed']['outputs'].reverse()
                if case==5: records[3]['label']=records[2]['label']
                selected.ancestry(plan,ids,records,sealed,report)

    def test_foreign_change_and_double_spend(self):
        initial={('a',0):0,('b',0):1}
        batches={i:[] for i in range(8)}
        batches[0]=[(('a',0),('c',0),'operation')]
        self.assertEqual(selected.role_sources(initial,{('c',0):0},batches),set(initial)|{('c',0)})
        for key in [('a',0),('b',0),('absent',0)]:
            batches[0][1:]=[(key,('d',0),'second')]
            with self.assertRaises(ValueError):
                selected.role_sources(initial,{},batches)


class Views(unittest.TestCase):
    def setUp(self):
        sink,prev,assignment,authority,genesis,premine=[str(i)*128 for i in range(1,7)]
        raw_key=b'TB1COA01'+bytes.fromhex(assignment)
        self.key=raw_key
        value=bytes.fromhex(authority)
        key=bytes([212])+struct.pack('<I',len(raw_key))+raw_key
        aux=blake2b(struct.pack('<Q',1)+key+struct.pack('<I',len(value))+value,key=selected.AUX).digest()
        state=b'\x16\x00'+bytes(21*64+1)+selected.ROUTE+bytes(64)+aux
        root=blake2b(state,key=selected.STATE).hexdigest()
        self.point=p=dict(sink=sink,parent=prev,parents=[prev],parentRoot=root,blue=42,daa=21,virtual=22,timestamp=100)
        header=dict(hash=sink,palwStateRoot=root,parentsByLevel=[[prev]],blueScore=42,daaScore=21,timestamp=100)
        self.page=dict(collection=selected.PAGE+'1/1/d4'+raw_key.hex(),available=True,reason='',blockHash=sink,
                       header=header,statePreimage=state,rows=[dict(key=key,value=value)])
        block=dict(header=header,verboseData=dict(hash=sink,isChainBlock=True,selectedParentHash=prev))
        peers=[Mock() for _ in range(8)]
        self.blocks=[deepcopy(block) for _ in peers]
        for i,peer in enumerate(peers):
            peer.call.side_effect=lambda method,args,i=i:dict(block=self.blocks[i]) if method=='getBlock' else self.page
        ids=list(range(8))
        native=dict(genesis=genesis,premineTxid=premine)
        self.fleet=f=NS(ids=ids,peers=peers,epochs=[0]*8,after=native,source_turns=True,
                        _all=lambda fn:list(map(fn,peers)),fleet=Mock(return_value=p))
        watch=NS(root=Path('/fixture'))
        rounds=NS(point=p,committee=dict(currentGeneration=dict(assignment=assignment,authority=authority)))
        plan=dict(identity=dict(genesis=genesis),peers=ids)
        capture=NS(fleet=f,native=native,plan=plan,expected=selected.pin(plan))
        owners={}
        d=NS(root=watch.root,fleet=f,rounds=rounds,balances=NS(owners=owners))
        d.paired_parent=NS(live=Mock(),watch=watch,drive=d,reg=dict(peers=ids),root=d.root,used=False)
        originals=NS(expected={},files={},roots=[watch.root/f'holder-{i}' for i in ids])
        prep=NS(drive=d,watch=watch,rounds=rounds,resources=NS(),lane=NS(owners=owners),bound=False,
                role_owners=owners,originals=originals,capture=capture)
        self.item=prep.resources.selected_inputs=selected.SelectedInputs(prep)

    def test_eight(self):
        self.assertEqual(self.item.get_aux(self.point),{self.key:bytes.fromhex('4'*128)})

    def reject(self):
        with self.assertRaises(ValueError):
            self.item.get_aux(self.point)
        with self.assertRaisesRegex(ValueError,'sealed'):
            self.item.get_aux(self.point)

    def test_partial_then_retry(self):
        self.fleet._all=lambda fn:list(map(fn,self.fleet.peers[:-1]))
        self.reject()

    def test_duplicate_then_retry(self):
        self.fleet._all=lambda fn:[fn(self.fleet.peers[0])]*8
        self.reject()

    def test_replaced_endpoint(self):
        self.fleet.peers[4]=Mock()
        self.reject()

    def test_wrong_header(self):
        self.blocks[-1]['header']['hash']='a'*128
        self.reject()

    def test_aba_epoch(self):
        def moved(fn):
            rows=list(map(fn,self.fleet.peers))
            self.fleet.epochs[3]=1
            return rows
        self.fleet._all=moved
        self.reject()

    def test_changed_table(self):
        self.page['rows'][0]['value']=bytes(64)
        self.reject()

    def test_wrong_assignment(self):
        self.item.drive.rounds.committee['currentGeneration']['assignment']='b'*128
        self.reject()

    def test_wrong_cursor(self):
        self.page['collection']=selected.PAGE+'1/1/ff'
        self.reject()

    def test_selection_moved(self):
        self.fleet.fleet.side_effect=[self.point,dict(self.point,blue=43)]
        self.reject()

    def test_interrupted_drive(self):
        obj=NS(failed=False,check=Mock())
        operation=Mock(side_effect=TimeoutError())
        @dispatch.step
        def update(prep):
            operation()
        with self.assertRaises(TimeoutError):
            update(obj)
        with self.assertRaises(ValueError):
            update(obj)
        operation.assert_called_once()


class Handoff(unittest.TestCase):
    def setUp(self):
        path=Path(self.enterContext(TemporaryDirectory())).resolve()
        native=dict(genesis='a'*128,build=dict(sourceCommit='c'*40))
        records=self.records={}
        pins={}
        reviews={}
        n=0
        for i,(stage,roles) in enumerate(dispatch.model_gate.GROUPS.items()):
            rows={}
            for role in roles:
                n+=1
                rows[role]=dict(transactionId=f'{n:0128x}',signedHash=f'{n+10:0128x}')
            point=dict(sink=f'{i+30:0128x}',blue=3*i)
            review=reviews[stage]=dict(rows=rows,point=point,sourceCommit='c'*40)
            pins[stage]=selected.pin(review)
            ids={v['transactionId']:v['signedHash'] for v in rows.values()}
            intent=dict(version=1,genesis=native['genesis'],block=point['sink'],stage=stage,
                        review=pins[stage],funding='d'*64,ids=ids)
            submitted=dict(intent=selected.pin(intent),submitted=list(ids),accepted=False)
            records[stage]=dict(blue=3*i+1,daa=i+100,originals=rows)
            for suffix,data in [('dispatch',intent),('submitted',submitted),('accepted',records[stage])]:
                dispatch.issue_once(path/f'{stage}.{suffix}.json',data)
        self.market=NS(pins=pins,directory=path,report_pin='d'*64,session=NS(native=native),
                       retained=lambda stage,p:reviews[stage],originals=lambda stage:reviews[stage]['rows'])

    def test_five_stages(self):
        self.assertEqual(len(dispatch.retained_model(self.market,self.records)),7)

    def test_changed_confirmation(self):
        self.records['capital']['daa']+=1
        with self.assertRaises(ValueError):
            dispatch.retained_model(self.market,self.records)

    def test_missing_dispatch(self):
        (self.market.directory/'vote.dispatch.json').unlink()
        with self.assertRaises((ValueError,FileNotFoundError)):
            dispatch.retained_model(self.market,self.records)

    def test_lost_response(self):
        path=self.market.directory/'proposal.submitted.json'
        path.write_text('{}')
        with self.assertRaises(ValueError):
            dispatch.retained_model(self.market,self.records)
