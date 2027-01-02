"""Synthetic receipt tests only. Never Devnet evidence."""
import unittest
from hashlib import sha256
import json
import sys
from unittest.mock import patch
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from copy import deepcopy
import devnet_court_traffic as t

def h(n):
    return f'{n:0128x}'


def frame(claim, **changes):
    values=dict.fromkeys(t.COUNTERS,0)
    values.update(window=h(17),attempts=2,contactedRoutes=2,sentBytes=16020,receivedBytes=9427,
                  reservedMs=30000,directBudgetMs=4000,verifiedItems=2,missingItems=1,byteLimit=False)
    values.update(changes)
    return f'[INFO ] [palw-tb1-holder] court-direct claim={claim} tip={h(11)} counts={json.dumps(values)}\n'.encode()


def payments(batch):
    def point(n):
        return dict(transactionId=f'{n:064x}',index=0)
    units=[]
    for i,price in enumerate([6,4]):
        units.append(dict(obligation=h(31+i),receipt=h(41+i),terms=h(51+i),payer=h(1),recipient=h(2),
                          status='fulfilled',reserved=price,paid=price,refund=0,held=0,
                          payment=point(3 if batch else i+1)))
    units.append(dict(obligation=h(33),terms=h(53),payer=h(1),recipient=h(2),status='disputed',
                      reserved=7,paid=0,refund=0,held=7))
    units.append(dict(obligation=h(34),terms=h(54),payer=h(1),recipient=h(2),status='refunded',
                      reserved=3,paid=0,refund=3,held=0,**{'return':point(4)}))
    outputs=[dict(point(tx),recipient=h(2),sompi=price)
             for tx,price in ([(3,10)] if batch else [(1,6),(2,4)])]
    outputs.append(dict(point(4),recipient=h(1),sompi=3))
    return dict(units=units,outputs=outputs,reserved=20,paid=10,refund=3,held=7)


class CourtTraffic(unittest.TestCase):
    def setUp(self):
        self.peers=[h(i) for i in range(1,9)]
        self.row=dict(kind='measured',claim=h(16),window=h(17),
                      traffic={key:dict(count=0,bytes=0) for key in t.KINDS},
                      receivedBytes=dict.fromkeys(self.peers,2000000),totalReceivedBytes=16000000,
                      includesRetriesAndRelays=True,directWireBytes=30000,publicWireBytes=0,
                      privateBodiesBroadcast=0,privateFaultSlashes=0,emptyCache=True,attempts=2,contactedProviders=['p1','p2'],
                      individualBytes=30000,batchBytes=20000)
        for k in t.KINDS[:2]:
            self.row['traffic'][k]=dict(count=1,bytes=4000)

    def test_no_inferences_from_missing_or_estimated_values(self):
        t.measurement(self.row,'normal',self.peers)
        for k,v in (('privateBodiesBroadcast',1),('kind','estimated'),('privateFaultSlashes',True),
                    ('totalReceivedBytes',16000001),('attempts',1),('contactedProviders',['p1','p1']),('batchBytes',30001),('receivedBytes',{}),
                    ('directWireBytes',200),('privateBodiesBroadcast',None)):
            with self.subTest(k=k),self.assertRaises(ValueError):
                t.measurement(dict(self.row,**{k:v}),'normal',self.peers)

    def test_over_target_requires_analysis_but_preserves_valid_evidence(self):
        size=t.TARGET+1
        self.row.update(publicWireBytes=size+6000,decisionUs=1200,rulings=dict.fromkeys(self.peers,h(13)),
                        independentLocalChecks=True,witnesses=[dict(bytes=size,necessary='position',duplicateBytes=5,reducibleBytes=2)])
        self.row['traffic']['evidence']=dict(count=1,bytes=size)
        t.measurement(self.row,'mismatch',self.peers)
        for k,v in (('necessary',''),('reducibleBytes',10)):
            row=deepcopy(self.row)
            row['witnesses'][0][k]=v
            with self.assertRaises(ValueError):
                t.measurement(row,'mismatch',self.peers)
        self.row['rulings'][self.peers[0]]=h(14)
        with self.assertRaises(ValueError):
            t.measurement(self.row,'mismatch',self.peers)

    def test_balance_and_disputed_fallback(self):
        row=dict(self.row,duplicateDebits=0,heldDisputes=True,individualState=h(18),batchState=h(18))
        with self.assertRaises(ValueError):
            t.measurement(row,'restart',self.peers)
        row.update(individual=payments(False),batched=payments(True),restored=payments(True),
                   pruned=payments(True),archival=payments(True))
        for event in ('restart','reorg'):
            t.measurement(row,event,self.peers)
            with self.assertRaises(ValueError):
                t.measurement(dict(row,batchState=h(19)),event,self.peers)
        row.update(publicWireBytes=6000,onlyUnresolved=True,withinOriginalDeadline=True)
        row['traffic']['publicRequest']=dict(count=1,bytes=1000)
        for event in ('refusal','minerStopped'):
            t.measurement(row,event,self.peers)
            with self.assertRaises(ValueError):
                t.measurement(dict(row,onlyUnresolved=False),event,self.peers)

    def test_settlement_matches_individual_units_and_physical_outputs(self):
        self.assertEqual(t.settlement(payments(False))[0],t.settlement(payments(True))[0])
        for location,values in [('units',dict(obligation=h(32))),('units',dict(paid=True)),
                                ('units',dict(receipt=h(0))),('units',dict(recipient=h(1))),
                                ('outputs',dict(sompi=11)),('outputs',dict(sompi=9)),
                                ('outputs',dict(recipient=h(3))),('outputs',dict(index=2**32))]:
            view=payments(True)
            view[location][0].update(values)
            with self.assertRaises(ValueError):
                t.settlement(view)
        view=payments(True)
        view['units'][0]['status']='pending'
        with self.assertRaises(ValueError):
            t.settlement(view)
        view=payments(True)
        view['outputs'].append(view['outputs'][0])
        with self.assertRaises(ValueError):
            t.settlement(view)

    def test_private_transport_has_no_payable_amount(self):
        row=dict(self.row,directChargeSompi=0)
        t.measurement(row,'normal',self.peers,native=True)
        for n in (None,False,1):
            with self.assertRaises(ValueError):
                t.measurement(dict(row,directChargeSompi=n),'normal',self.peers,native=True)

    def test_original_case_batch_has_one_output_per_unit_and_one_debit(self):
        def native(batch):
            doc=payments(False)
            doc['contract']='CaseC/op12'
            for i,item in enumerate(doc['units']):
                item.update(request=h(10),result=h(11),terms=h(51),unit=i*2)
                if item['status']!='fulfilled':
                    continue
                point=dict(transactionId=h(50 if batch else i+1),index=i if batch else 0)
                item['payment']=point
                doc['outputs'][i].update(point)
            doc['outputs'][2]['transactionId']=doc['units'][3]['return']['transactionId']=h(4)
            return doc
        payments_a=native(False)
        payments_b=native(True)
        row=dict(self.row,directChargeSompi=0,individual=payments_a,batched=payments_b,restored=payments_b,
                 pruned=payments_b,archival=payments_b,duplicateDebits=0,heldDisputes=True,
                 individualState=h(18),batchState=h(18))
        t.measurement(row,'reorg',self.peers,native=True)
        for change in [dict(unit=0),dict(terms=h(53)),dict(receipt=h(41)),dict(request=h(20)),
                       dict(payment=payments_b['units'][0]['payment']),dict(result=h(22))]:
            with patch.dict(payments_b['units'][1],change), self.assertRaises(ValueError):
                t.measurement(row,'restart',self.peers,native=True)
        with patch.dict(payments_b['units'][2],unit=0), self.assertRaises(ValueError):
            t.measurement(row,'restart',self.peers,native=True)
        with patch.dict(payments_b['outputs'][2],transactionId=h(50),index=2), \
                patch.dict(payments_b['units'][3]['return'],transactionId=h(50),index=2), self.assertRaises(ValueError):
            t.measurement(row,'restart',self.peers,native=True)
        with self.assertRaises(ValueError):
            t.measurement(dict(row,batched=payments_a),'restart',self.peers,native=True)
        with self.assertRaises(ValueError):
            t.measurement(dict(row,archival=payments(True)),'reorg',self.peers,native=True)

    def test_matching_amounts_cannot_replace_the_original_receipt(self):
        row=dict(self.row,individual=payments(False),batched=payments(True),restored=payments(True),
                 duplicateDebits=0,heldDisputes=True,individualState=h(18),batchState=h(18))
        row['individual']['units'][0]['receipt']=h(99)
        with self.assertRaisesRegex(ValueError,'different fulfilment'):
            t.measurement(row,'restart',self.peers)

    def test_recovery_checks_receipts_and_both_ibd_views(self):
        row=dict(self.row,individual=payments(False),batched=payments(True),restored=payments(True),
                 pruned=payments(True),archival=payments(True),duplicateDebits=0,heldDisputes=True,
                 individualState=h(18),batchState=h(18))
        row['pruned']['outputs'].reverse()
        t.measurement(row,'reorg',self.peers)
        for mode in ('individual','restored','pruned','archival'):
            changed=deepcopy(row)
            changed[mode]['units'][0]['terms' if mode=='individual' else 'receipt']=h(99)
            with self.assertRaises(ValueError):
                t.measurement(changed,'reorg',self.peers)
        row['archival']['units'][2].update(status='fulfilled',held=0,paid=7,receipt=h(13))
        with self.assertRaises(ValueError):
            t.measurement(row,'reorg',self.peers)

    def test_native_frames_reject_truncation_private_data_and_invalid_counters(self):
        raw=frame(h(16))
        self.assertEqual(t.resident_frame(raw)[2]['sentBytes'],16020)
        for bad in (raw[:-1],frame(h(0)),frame(h(16),openingHex='ff'),frame(h(16),attempts=1),
                    frame(h(16),receivedBytes=0),frame(h(16),directBudgetMs=0),frame(h(16),sentBytes=True),
                    raw.replace(b'"window":',b'"attempts":2,"window":')):
            with self.assertRaises(ValueError):
                t.resident_frame(bad)

    def test_all_six_models_and_seven_scenarios_bound_to_one_ledger(self):
        root=Path(self.enterContext(TemporaryDirectory())).resolve()
        (root/'court').mkdir()
        models=[h(n) for n in range(201,207)]
        base=dict(genesis=h(7),launchSha256='1'*64,ledgerSha256='2'*64)
        source=dict(commit='3'*40,binarySha256='4'*64,session='fixture')
        data=dict(source,directGenesis=base['genesis'],sourceLedgerSha256=base['ledgerSha256'],
                  launchSha256=base['launchSha256'],courtModels=models)
        pins=[]
        def save(path,value):
            body=json.dumps(dict(base,**value)).encode()
            (root/path).write_bytes(body)
            pins.append(dict(path=path,sha256=sha256(body).hexdigest()))
        observer=SimpleNamespace(ledger=root/'ledger',digest=base['launchSha256'],
                                 plan=dict(session='fixture',sourceCommit=source['commit'],genesis=h(7),
                                           nodeBinary=dict(sha256=source['binarySha256']),directService={},
                                           longRunLimits=dict(modelJobCounts=dict.fromkeys(models,2))))
        from paid_autonomous_four import spawn_node
        output=b'x'*12000+b'\n'+b''.join(frame(h(16+i)) for i in range(len(models)))
        with t.capture(observer,0) as stream:
            log=Path(stream.name)
            self.assertFalse(log.stat().st_mode & 0o077)
            with patch('paid_autonomous_four.node_stack_prefix',return_value=[]):
                child=spawn_node([sys.executable,'-c','import sys; sys.stdout.buffer.write('+repr(output)+')'],{},stdout=stream)
        self.assertEqual(child.wait(timeout=10),0)
        with log.open('rb') as source_log:
            frames=[ref for _,_,ref,_ in t.resident_frames(source_log)]
        self.assertEqual(len(frames),6)
        pins.append(dict(path=log.name,sha256=sha256(log.read_bytes()).hexdigest()))
        paths={}
        for i,model in enumerate(models):
            paths[model]={}
            for scenario in t.SCENARIOS:
                row=deepcopy(self.row)
                row.update(model=model,scenario=scenario,claim=h(16+i))
                if scenario=='normal':
                    row.update(residentFrames=[frames[i]])
                if scenario in ('minerStopped','refusal'):
                    row.update(publicWireBytes=6000,onlyUnresolved=True,withinOriginalDeadline=True)
                    row['traffic']['publicRequest']=dict(count=1,bytes=1000)
                if scenario in ('mismatch','concurrent'):
                    row.update(publicWireBytes=7000,decisionUs=1200,rulings=dict.fromkeys(self.peers,h(13)),
                               independentLocalChecks=True,witnesses=[dict(bytes=400),dict(bytes=600)])
                    row['traffic']['evidence']=dict(count=2,bytes=1000)
                if scenario in ('concurrent','reorg','restart'):
                    row.update(individual=payments(False),batched=payments(True),restored=payments(True),
                               pruned=payments(True),archival=payments(True),duplicateDebits=0,heldDisputes=True,
                               individualState=h(18),batchState=h(18))
                path=f'court/{i}-{scenario}.json'
                paths[model][scenario]=path
                save(path,row)
        self.assertEqual(len(pins),43)
        save(t.PATH,dict(source,models=paths))
        for case in ('A05','B04','B08','B09','B10','B11','B13','B14','D11'):
            doc=dict(case=case,sources=pins)
            t.verify(root,data,dict(peers=self.peers),doc)
            with self.assertRaises(ValueError):
                t.verify(root,dict(data,session='other'),dict(peers=self.peers),doc)
        sample=dict(self.row,scenario='normal',residentFrames=frames[:1])
        for changed in (dict(claim=h(20)),dict(window=h(22)),dict(directWireBytes=25446),
                        dict(residentFrames=frames[:1]*2),dict(residentFrames=[dict(frames[0],offset=1)]),
                        dict(residentFrames=[dict(frames[0],tip=h(99))])):
            with self.assertRaises(ValueError):
                t.check_resident(root,data,{log.name:pins[0]['sha256']},set(),set(),dict(sample,**changed))
        original=log.read_bytes()
        log.write_bytes(original+b'unverified')
        with self.assertRaises(ValueError):
            t.verify(root,data,dict(peers=self.peers),doc)
        log.write_bytes(original)
        (root/paths[models[-1]]['reorg']).write_bytes(b'{}')
        with self.assertRaises(ValueError):
            t.verify(root,data,dict(peers=self.peers),doc)

    def test_scope_is_six_paid_models(self):
        from paid_model_admission_fleet import BASE
        ids=[h(i) for i in range(1,7)]
        def scope(models):
            return t.models(dict(directService={},longRunLimits=dict(modelJobCounts=dict.fromkeys(models,2))))
        self.assertEqual(scope(ids),ids)
        for wrong in [ids[:-1],ids[:-1]+[BASE]]:
            with self.assertRaises(ValueError):
                scope(wrong)
        self.assertIsNone(t.models(dict(directService={})))
