"""Synthetic receipt tests only. Never Devnet evidence."""
import unittest
from copy import deepcopy
import devnet_court_traffic as t

def h(n):
    return f'{n:0128x}'


class CourtTraffic(unittest.TestCase):
    def setUp(self):
        self.peers=[h(i) for i in range(1,9)]
        self.row=dict(kind='measured',claim=h(16),window=h(17),
                      traffic={key:dict(count=0,bytes=0) for key in t.KINDS},
                      receivedBytes=dict.fromkeys(self.peers,2000000),totalReceivedBytes=16000000,
                      includesRetriesAndRelays=True,directWireBytes=30000,publicWireBytes=0,
                      privateBodiesBroadcast=0,privateFaultSlashes=0,emptyCache=True,attempts=2,
                      individualBytes=30000,batchBytes=20000)
        for k in t.KINDS[:2]:
            self.row['traffic'][k]=dict(count=1,bytes=4000)

    def test_no_inferences_from_missing_or_estimated_values(self):
        t.measurement(self.row,'normal',self.peers)
        for k,v in (('privateBodiesBroadcast',1),('kind','estimated'),('privateFaultSlashes',True),
                    ('totalReceivedBytes',16000001),('attempts',1),('batchBytes',30001),('receivedBytes',{}),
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
