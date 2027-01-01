"""Synthetic W13 allocation regressions. No live authority or transactions."""
from copy import deepcopy
from unittest import TestCase
from unittest.mock import patch

from test_tb1_direct_allocation import addr, purpose, h
from testnet12_tb1_edge_worker import direct_allocation as a, direct_original as original
from testnet12_tb1_edge_worker.job_plan import SMOL

f = a.f


def selected(book):
    receipts, outputs = [], []
    for lane in book['lanes']:
        for row in lane['rows']:
            txid = row['transactionId']
            outputs.append(f.coin(txid, 0, row['allocationTargetSompi'], row['address'], 10))
            receipts.append(dict(label=row['label'], receipt=dict(transactionId=txid, acceptingDaa=10, signedHash=h(4))))
    return dict(kind='confirmed', planSha256=f.pin(book), receipts=receipts, outputs=outputs)


def drafts(book):
    stock = book['paidPair']
    first = stock['jobs'][0]
    source = book['lanes'][0]['root']['outpoint']['transactionId']
    model = dict(limitSompi=100_000_000)
    service = dict(launch=dict(sourceProducer=0),firstModel=SMOL, pin=dict(modelJobCounts={SMOL:2}),
                   models={SMOL:model}, budgetSompi=book['budgetSompi'])
    job = dict(original=dict(maximum_fee=first['original']['capSompi']),
               review=dict(fee_maximum_sompi=first['review']['capSompi'],miner_bond=f.out(source,0)))
    orders = [dict(ordinal=i,prompt=[1,2],supplier=dict(responseFees=[10,20],reuseResponseChange=True,
                      maximumTotalFee=100000,lot=i+1,maxUntilExclusive=1000)) for i in range(2)]
    production = dict(jobs=orders,maximumSignedBytes=10000,maximumRetainedBytes=10000,
                      maximum_total_supplier_principal_sompi=2*book['supplierPrincipalSompi'],
                      maximum_total_supplier_fees_sompi=200000,maximum_total_response_fees_sompi=60)
    resident = dict(model=SMOL,publication={},operators=[dict(seat=i) for i in (5,6,7)],originalProduction=production,
                    job=dict(maximum_total_reward_sompi=1000,maximum_total_original_fees_sompi=10000000,
                             maximum_total_review_fees_sompi=10000000))
    return service, resident, job


class Pair(TestCase):
    def setUp(self):
        mandate = dict(supplier=4, producer=purpose(15), operatorCapsSompi=[10000]*3,
                       jobs=[{k:purpose(15) for k in a.PAIR_FEES} for _ in range(2)])
        addresses = [(addr(i+1),addr(i+5),addr(i+9)) for i in range(4)]
        self.native = dict(premineTxid=h(90),tb1CarriageVersion=6,
                           v5Registration=dict(postFinalPolicy=dict(miner_liability_sompi=1778248056000,
                                                                     panel_liability_sompi=1778248056000)))
        with patch.object(a.launch.local,'dev_address',return_value=addr(19)):
            routes = a._pair_routes(mandate,addresses,bytes(85812))
        spec = dict(join=purpose(12),registration=purpose(14),ready=[purpose(15)])
        lanes = [a._lane(i,self.native,dict(feeCapSompi=4000000),spec,addresses[i],20,route)
                 for i,route in enumerate(routes)]
        self.book = dict(lanes=lanes,paidPair=mandate,identity=dict(genesis=h(1)),supplierPrincipalSompi=20165333013,
                         heldSompi=dict(twoClaims=a.CEILINGS['twoClaims']),protected=[f.out(h(90),i) for i in (46,47,48)],budgetSompi=a.CEILINGS.copy())
        self.duty = dict(local_evidence=dict(concurrent_cases=2,openings_per_case=859))
        self.service,self.resident,self.job = drafts(self.book)

    def bind(self):
        return a.bind_pair(self.book,self.service,self.resident,self.job,self.duty)

    def test_pair_uses_distinct_confirmed_splits_and_preserves_ordinary_fees(self):
        before = deepcopy(self.resident)
        service, resident = self.bind()
        self.assertEqual(before,self.resident)
        rows = a._paired_rows(self.book)
        paid = {f.point(p) for p in service['models'][SMOL]['inputs']}
        self.assertEqual(len(paid),8)
        for key,row in rows.items():
            target = addr(1) if key=='producer' else addr(9) if key.startswith(('original','review')) else addr(19)
            self.assertEqual(row['address'],target)
        self.assertEqual([r['fee']['index'] for r in resident['operators']],[46,47,48])
        self.assertEqual([len(lane['ready']) for lane in self.book['lanes']],[1]*4)
        self.assertTrue(paid.isdisjoint(f.point(lane['ready'][0]) for lane in self.book['lanes']))
        self.assertEqual((service,resident),a.bind_pair(self.book,service,resident,self.job,self.duty))

    def test_only_selected_producer_coin_with_original_script_and_receipt(self):
        confirmation = selected(self.book)
        def read(data):
            return a.selected_producer(self.book,data,dict(confirmationSha256=f.pin(data),
                                        checkpoint=dict(genesis=h(1))))
        self.assertEqual(read(confirmation)['outpoint'], f.out(a._paired_rows(self.book)['producer']['transactionId'],0))
        for change in ('change','script','amount','late','order','label','missing'):
            data = deepcopy(confirmation)
            entry = data['outputs'][-1]
            if change=='change':
                entry['outpoint']['index']=1
            if change=='script':
                entry['utxoEntry']['scriptPublicKey']=f.script(addr(5))
            if change=='amount':
                entry['utxoEntry']['amount']-=1
            if change=='late':
                data['receipts'][-1]['receipt']['acceptingDaa']=16
            if change=='order':
                data['outputs'].reverse()
            if change=='label':
                data['receipts'][0]['label']='other'
            if change=='missing':
                data['outputs'].pop()
            with self.assertRaises(ValueError):
                read(data)

    def test_different_payer_or_partial_supplier_turns_rejected(self):
        supplier=self.resident['originalProduction']['jobs'][1]['supplier']
        for target,values in ((self.resident['job'],dict(review_fee_inputs=[f.out(h(1),1)]*2)),
                              (supplier,dict(bond=f.out(h(90),1))), (supplier,dict(reuseResponseChange=False)),
                              (supplier,dict(maximumTotalFee=51539)), (supplier,dict(responseFees=[0,10])),
                              (supplier,dict(responseInputs=[f.out(h(2),0)]*2)),
                              (self.job['original'],dict(maximum_fee=2000001)),
                              (self.job['review'],dict(miner_bond=f.out(h(90),4))),
                              (self.resident['operators'][0],dict(fee={})),
                              (self.service['launch'],dict(longRunLimits={}))):
            with patch.dict(target,values),self.assertRaises(ValueError):
                self.bind()

    def test_liability_and_cash_caps_are_independent(self):
        service, resident = self.bind()
        def check():
            return original._terms(self.native,resident,service,bytes(448)+original.direct_job._prompt([1,2]),
                                   bytes(194)+original.r._point(self.job['review']['miner_bond']))
        self.assertEqual(check(),(0,4))
        with patch.dict(service['budgetSompi'],twoClaims=a.CEILINGS['twoClaims']-1),self.assertRaises(ValueError):
            check()
        with patch.dict(service['models'][SMOL],limitSompi=20201059),self.assertRaises(ValueError):
            check()


class Admission(TestCase):
    def setUp(self):
        self.nodes = [dict(peer=str(i),genesis=h(1),sink=h(2)) for i in range(8)]
        self.peers = list(range(8))
        self.native = dict(network='devnet-1',genesis=h(1))
        self.anchor = dict(block=h(2),daa_score=12)
        self.parent = dict(anchor=self.anchor,nodes=self.nodes)
        self.first = dict(checkpoint=dict(block=h(2),daa=12),nodes=[dict(n,virtualDaa=13) for n in self.nodes])
        self.parent['nodes'] = self.first['nodes']
        self.seed = dict(status='observed',model=dict(effectiveAdmissionYes=True,effectiveAdmissionBlock=h(9)))
        self.last = deepcopy(self.first)
        self.confirmed = []

    def observe(self,change=lambda r:None):
        from testnet12_tb1_edge_worker import direct_bootstrap as b
        def confirm(group,block,pin):
            self.assertEqual(pin['modelDecisions'],{SMOL:h(9)})
            self.assertTrue(pin['requireSelectedEconomics'])
            self.confirmed.append(group)
            result = deepcopy(dict(point=dict(block=block),models={SMOL:[{},self.seed]},
                                   nodes=[self.first['nodes'][n] for n in group]))
            if group[0]==4:
                change(result)
            return result
        with patch('paid_model_admission_fleet.admission_pin',side_effect=[self.first,self.last]), \
                patch('paid_model_admission_fleet.read_admission',return_value=self.seed), \
                patch('paid_autonomous_four.confirm_decisions',confirm):
            return b.pair_admission(self.peers,self.native,self.parent,lambda:None)

    def test_pin_all_peers_and_derive_decision_only_from_p2(self):
        from testnet12_tb1_edge_worker import direct_activation as stage
        from types import SimpleNamespace
        clock=SimpleNamespace(prep=dict(session='fresh'))
        observation=self.observe()
        self.assertEqual(self.confirmed,[self.peers[:4],self.peers[4:]])
        self.assertEqual(observation['nodes'],self.first['nodes'])
        prefix=dict(self.parent,admission=observation,preparationSha256=f.pin(clock.prep))
        installed=dict(self.native,minimalGc2Activation=dict(adoptionAnchor=self.anchor,minimalProfileId=h(71)))
        def draft():
            return dict(service=dict(launch={},models={SMOL:{}},pin={}),resident={},job=dict(request={}))
        prepared=draft()
        from pathlib import Path
        with patch.object(stage.pay,'_read',return_value=prefix),patch('paid_autonomous_four.resident_pair_inventory'):
            stage._attach_selection(Path('/fixture'),prepared,dict(installed=installed),clock)
            self.assertEqual(prepared['job']['request']['accepted'],h(9))
            self.assertEqual(prepared['resident']['profile'],h(71))
            self.assertEqual(prepared['service']['pin']['modelDecisions'],{SMOL:h(9)})
            with self.assertRaises(ValueError):
                stage._attach_selection(Path('/fixture'),prepared,dict(installed=installed),clock)
            prefix['preparationSha256']='b'*64
            with self.assertRaises(ValueError):
                stage._attach_selection(Path('/fixture'),draft(),dict(installed=installed),clock)

    def test_no_decision_substitution_or_peer_drift(self):
        for change in (lambda r:r['nodes'].reverse(),
                       lambda r:r['models'][SMOL][1]['model'].update(effectiveAdmissionBlock=h(10)),
                       lambda r:r['point'].update(block=h(11))):
            with self.assertRaises(ValueError):
                self.observe(change)
        with patch.dict(self.seed['model'],effectiveAdmissionYes=False), self.assertRaises(ValueError):
            self.observe()
        self.last['nodes'][-1]['peer']='changed'
        with self.assertRaises(ValueError):
            self.observe()
