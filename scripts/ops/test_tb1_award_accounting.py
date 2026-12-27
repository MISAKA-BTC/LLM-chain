"""Non-deferred reward observations. No live claims or payments."""
from copy import deepcopy
from hashlib import sha3_512
from unittest import TestCase

import testnet12_tb1_award_accounting as accounting


def key(n):
    return f'{n:0128x}'


def receipt():
    return dict(block=key(1), source=key(2), work=key(3), model=key(4), reservation=key(5),
                miner=key(6)+':0', deadlineDaa=90, consumedExecSlot=dict(claim=key(7),liabilityUntilDaa='105'),
                bftAuthority=key(8), bftPaid=False, bftHeldSompi='5', serviceDisposition='heldAtSource',
                coinbaseSompi='101', purchaseSompi='71', lpSompi='20', panelSompi='5', bftSompi='5',
                marketTerminal=None, unallocatedSompi='0', grossAtoms='0', minerAtoms='0', lpAtoms='0')


def view():
    return dict(version=1, kind='palwMoe3Award', receipt=receipt(), selectedBlock=key(10), root=key(11),
                fundingOutput=dict(transactionId=key(12), index=257, outputSompi='111',
                                   sourcePolicy='original-v1'), claim=key(7), marketBurn=None,
                serviceFunding=None, marketReserveFunding=None, minimalReviewSettlement=None)


def fill(doc):
    doc['receipt'].update(marketTerminal=key(9), grossAtoms='702', lpAtoms='197', minerAtoms='505')


def debit(doc, kind, tx, index, left, **data):
    change = sha3_512(b'MISAKA/MOE3/'+kind.encode()+b'-remainder/v2'
                     + int(tx,16).to_bytes(64,'big') + index.to_bytes(4,'big')
                     + int(doc['claim'],16).to_bytes(64,'big')).hexdigest()
    data['remainder'] = dict(transactionId=change, index=0, sompi=str(left)) if left else None
    if kind == 'expiry':
        doc['marketBurn'] = dict(data, spentTransactionId=tx, spentIndex=index)
    else:
        doc['serviceFunding' if kind=='service' else 'marketReserveFunding'] = dict(
            data, sourceTransactionId=tx, sourceIndex=index, applied=True)
    return change


class Award(TestCase):
    def setUp(self):
        self.doc = view()
        self.point = dict(sink=key(10), daa=90, virtual=91)
        self.header = 90
        self.coin = key(12)+':257'
        self.balance = 111
        self.script = b'coin'
        self.corrupt = None

    def call(self, method, request):
        if method == 'getBlock':
            return dict(block=dict(header=dict(hash=request['hash'], daaScore=self.header),
                                   verboseData=dict(isChainBlock=True)))
        if method == 'getPalwAcceptanceReads':
            rows = [dict(outpoint=k, present=k==self.coin, amount=self.balance if k==self.coin else 0,
                         isCoinbase=True, blockDaaScore=self.point["daa"], scriptVersion=0, scriptHex=self.script.hex()) for k in request['outpoints']]
            if self.corrupt:
                self.corrupt(rows)
            return dict(available=True, sink=self.point['sink'], virtualDaa=self.point['virtual'], outpoints=rows)
        self.assertEqual(method,'getPalwSettlement')
        self.assertEqual(request['daaScore'],70)
        return dict(available=True, sinkDaa=self.point['daa'], daaScore=70, settled=True)

    def observe(self, prior=None):
        return accounting.observe(self,self.point,self.doc,b'coin',70,prior=prior)

    def service(self):
        self.doc['fundingOutput']['sourcePolicy'] = 'market-expiry-burn-v2'
        change = debit(self.doc,'service',key(12),257,106,amountSompi='5',awardBlock=key(1))
        self.coin, self.balance = change+':0', 106
        return change

    def test_final_cut_requires_stable_eight_and_explicit_absence(self):
        from types import SimpleNamespace
        from json import dumps
        doc = dict(self.doc, receipt=None, fundingOutput=None)
        claim = doc['claim']
        peers = list(range(8))
        def peer(i):
            def read(method, query):
                self.assertEqual((method,query),('getPalwFenceSchedule',dict(view='moe3-award',key=claim)))
                return dict(nowDaa=91,available=True,found=True,viewJson=dumps(views[i]))
            return SimpleNamespace(call=read)
        views=[deepcopy(doc) for i in peers]
        f=SimpleNamespace(ids=peers,epochs=[0]*8,after=dict(genesis=key(14)),
                          fleet=lambda synced:self.point, _all=lambda read:[read(peer(i)) for i in peers])
        baseline=accounting.final_cut(f,self.point,claim)
        self.assertEqual(baseline['observers'],peers)
        self.assertFalse(baseline['receiptPresent'] or baseline['fundingPresent'])
        for bad in [dict(root=key(33)),dict(receipt=receipt()),dict(claim=key(42)),dict(marketBurn={})]:
            views[6]=dict(doc,**bad)
            with self.subTest(bad=bad),self.assertRaises(ValueError):
                accounting.final_cut(f,self.point,claim)
        views[6]=doc
        def restart(read):
            result=[read(peer(i)) for i in peers]
            f.epochs[-1]+=1
            return result
        f._all=restart
        with self.assertRaises(ValueError):
            accounting.final_cut(f,self.point,claim)

    def test_contract_and_slot_horizon_cannot_be_reclassified(self):
        for key in ('gc2Reward','deferredCustody','fundingEvidence','currentCustodyOutput','workerForfeiture'):
            self.doc=dict(view(), **{key:{}})
            with self.subTest(key=key),self.assertRaisesRegex(ValueError,'ordinary'):
                self.observe()
            self.doc.update(receipt=None,fundingOutput=None)
            with self.assertRaises(ValueError):
                accounting.before_award(self.doc,self.doc['claim'],self.point)
        self.doc=view()
        prior=dict(deepcopy(self.doc),accounting=self.observe())
        self.assertEqual(prior['accounting']['liabilityUntilDaa'],105)
        for value in (False,'0105',str(2**64),'90'):
            self.doc['receipt']['consumedExecSlot']['liabilityUntilDaa']=value
            with self.subTest(value=value),self.assertRaises(ValueError):
                self.observe(prior)

    def test_frontier_alone_never_settles(self):
        obs = self.observe()
        self.assertTrue(obs['frontier']['settled'])
        self.assertEqual(obs['market'],'pending')
        self.assertFalse(obs['settlementVerified'] or obs['payoutVerified'])

    def test_exact_split_zero_and_large(self):
        r=self.doc['receipt']
        for c in (1,19,20,2**64-1):
            r.update(coinbaseSompi=str(c), purchaseSompi=str(c-c//5-2*(c//20)), lpSompi=str(c//5),
                     panelSompi=str(c//20), bftSompi=str(c//20), bftHeldSompi=str(c//20),
                     serviceDisposition='heldAtSource' if c>=20 else 'noAllocation')
            self.assertEqual(accounting.allocation(self.doc,90)[1:],(c//20,c-2*(c//20)))
        g=2**128-1
        lp=g*int(r['lpSompi'])//int(r['purchaseSompi'])
        r.update(marketTerminal=key(1), grossAtoms=str(g), lpAtoms=str(lp),minerAtoms=str(g-lp))
        self.assertEqual(accounting.allocation(self.doc,90)[0],'filled')

    def test_reject_malformed_numbers_and_other_contracts(self):
        for field, value in [('grossAtoms',str(2**128)),('lpSompi','020'),('panelSompi','５'),
                             ('bftSompi',5),('purchaseSompi','+71'),('coinbaseSompi',str(2**64)),
                             ('deadlineDaa',True),('bftPaid',0),('bftHeldSompi','0'),('purchaseSompi','72')]:
            self.doc=view()
            self.doc['receipt'][field]=value
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.observe()
        self.doc=view()
        self.doc['minimalReviewSettlement']={}
        with self.assertRaises(ValueError):
            self.observe()

    def test_filled_at_deadline_and_service_change(self):
        tx=self.service()
        prior=dict(deepcopy(self.doc),accounting=self.observe())
        fill(self.doc)
        final=debit(self.doc,'reserve',tx,0,15,marketFillBlock=key(9),reserveSompi='91')
        self.coin,self.balance=final+':0',15
        self.assertEqual(self.observe(prior)['market'],'filled')
        self.header=91
        self.point.update(daa=91,virtual=92)
        self.doc['receipt']['serviceDisposition']='closedHeldAtSource'
        with self.assertRaisesRegex(ValueError,'signed window'):
            self.observe(prior)

    def test_burn_after_expiry(self):
        tx=self.service()
        self.header=91
        self.point.update(daa=91,virtual=92)
        self.doc['receipt'].update(marketTerminal=key(9),serviceDisposition='closedHeldAtSource')
        final=debit(self.doc,'expiry',tx,0,15,block=key(9),deadlineDaa='90',burnedSompi='91')
        self.coin,self.balance=final+':0',15
        self.assertEqual(self.observe()['market'],'burned')
        self.doc['receipt']['unallocatedSompi']='91'
        with self.assertRaisesRegex(ValueError,'burn'):
            self.observe()

    def test_change_keeps_funding_acceptance_daa(self):
        tx = self.service()
        prior = dict(deepcopy(self.doc), accounting=self.observe())
        fill(self.doc)
        final = debit(self.doc,'reserve',tx,0,15,marketFillBlock=key(9),reserveSompi='91')
        self.coin,self.balance = final+':0',15
        self.point.update(daa=91,virtual=92)
        self.doc['receipt']['serviceDisposition']='closedHeldAtSource'
        for daa in [91, True, '90', 89]:
            self.corrupt=lambda rows: [row.update(blockDaaScore=daa) for row in rows]
            with self.subTest(daa=daa), self.assertRaisesRegex(ValueError,'funding acceptance DAA'):
                self.observe(prior)
        self.corrupt=lambda rows: [row.update(blockDaaScore=90) for row in rows]
        self.assertEqual(self.observe(prior)['fundingAcceptedDaa'],90)

    def test_reject_unanimous_bad_debits_and_replayed_change(self):
        self.service()
        svc=self.doc['serviceFunding']
        for field, value in [('amountSompi','6'),('sourceIndex',1),('applied',False),
                            ('remainder',dict(svc['remainder'],transactionId=key(8)))]:
            old=svc[field]
            svc[field]=value
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.observe()
            svc[field]=old
        self.corrupt=lambda rows: [row.update(present=True) for row in rows]
        with self.assertRaisesRegex(ValueError,'duplicated'):
            self.observe()

    def test_market_terminal_cannot_regress(self):
        fill(self.doc)
        prior=dict(deepcopy(self.doc),accounting=self.observe())
        self.doc=view()
        with self.assertRaisesRegex(ValueError,'changed accepted'):
            self.observe(prior)
        fill(self.doc)
        self.doc['receipt'].update(lpAtoms='198',minerAtoms='504')
        with self.assertRaisesRegex(ValueError,'POSITION'):
            self.observe()

    def test_legacy_unallocated_no_burn(self):
        self.point.update(daa=91,virtual=92)
        self.header=91
        self.doc['receipt'].update(marketTerminal=key(9), unallocatedSompi='91',
                                   serviceDisposition='closedHeldAtSource')
        self.assertEqual(self.observe()['market'],'unallocated')
        self.script=b'changed'
        with self.assertRaisesRegex(ValueError,'destination'):
            self.observe()

    def test_zero_remainder_is_absent(self):
        tx=self.service()
        fill(self.doc)
        self.doc['fundingOutput']['outputSompi']='101'
        self.doc['receipt'].update(bftPaid=True,bftHeldSompi='0',serviceDisposition='allocatedToPayout')
        self.doc['serviceFunding']['amountSompi']='10'
        self.doc['serviceFunding']['remainder']['sompi']='91'
        debit(self.doc,'reserve',tx,0,0,marketFillBlock=key(9),reserveSompi='91')
        self.coin=None
        self.assertEqual(self.observe()['market'],'filled')
        self.doc['marketReserveFunding']['remainder']={}
        with self.assertRaisesRegex(ValueError,'zero-value'):
            self.observe()
