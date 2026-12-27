"""Synthetic committed books and exact selected bodies. No signer or network."""
from hashlib import blake2b, sha3_512
from unittest import TestCase

from test_testnet12_tb1_trial_progress import transaction
import testnet12_tb1_service_payments as service
from testnet12_tb1_service_payments import carrier


def h(i):
    return bytes([i])*64


def frame(data):
    return len(data).to_bytes(8,'little')+data


def proof(book, aux):
    payouts = [(k, p+v.to_bytes(8,'little')) for k,(p,v) in sorted(book.items())]
    kernel = [(b'\xd4'+len(k).to_bytes(4,'little')+k,v) for k,v in sorted(aux.items())]
    row_root = blake2b(frame(b'pending_payouts')+len(payouts).to_bytes(8,'little')
                       +b''.join(frame(k)+frame(v) for k,v in payouts),
                       key=b'misaka-palw/state-v2/collection/v1').digest()
    aux_root = blake2b(len(kernel).to_bytes(8,'little')
                       +b''.join(k+len(v).to_bytes(4,'little')+v for k,v in kernel),
                       key=b'misaka-palw/kernel-route/aux-root/v1').digest()
    pre = b'\x16\0'+bytes(7*64)+b'\0'+bytes(3*64)+row_root+b'kernel-route/v1'+bytes(64)+aux_root
    return pre, {'pending-payouts-v32':payouts,'kernel-aux-v32':kernel}


def make_block(i, parent, payloads=(), outputs=None, book=None, aux=None):
    key = h(i).hex()
    cb = transaction(coinbase=True,sequence=i)
    if outputs:
        cb['outputs'] = outputs
    txs = [cb]+[dict(transaction(),subnetworkId=service.LIFECYCLE,payload=p.hex()) for p in payloads]
    for tx in txs:
        tx['verboseData'] = dict(blockHash=key,transactionId=carrier.transaction_hash(tx,identifier=True),
                                 hash=carrier.transaction_hash(tx))
    digest = carrier.root([bytes.fromhex(tx['verboseData']['hash']) for tx in txs], carrier.BODY).hex()
    pre, collections = proof(book or {},aux or {})
    root = blake2b(pre,key=b'misaka-palw/state-v2/state-root/v1').hexdigest()
    accepted = carrier.chained(parent['header']['acceptedIdMerkleRoot'],parent['verboseData']['transactionIds']) if parent else h(7).hex()
    return dict(header=dict(hash=key,blueScore=i,daaScore=i,timestamp=i,hashMerkleRoot=digest,
                            acceptedIdMerkleRoot=accepted,palwStateRoot=root),
                verboseData=dict(hash=key,isChainBlock=True,selectedParentHash=h(i-1).hex(),
                                 transactionIds=[t['verboseData']['transactionId'] for t in txs]),
                transactions=txs), (pre,collections)


def payee(i):
    return b'TB1PAY01'+bytes([i])*2592+h(i+10)+bytes(4)+h(i+20)+b'X'*9254


def output(i,value):
    return dict(scriptPublicKey='000076c440'+h(i).hex()+'88a6',value=value)


class Payment(TestCase):
    def setUp(self):
        self.award = dict(claim=h(30).hex(),exec=h(1).hex(),original=h(2).hex(),g14=h(3).hex(),
                          acceptingBlock=h(5).hex(),fundingOutput=dict(sourceDaa='3'),
                          receipt=dict(miner=h(99).hex()+':0',source=h(3).hex(),block=h(4).hex(),
                                       panelSompi='5',bftSompi='5',bftPaid=False,bftHeldSompi='5',bftAuthority=h(19).hex()))
        self.blocks,self.proofs = {},{}
        self.add(1,payloads=[payee(i) for i in (1,2,3)])
        key=bytes([2])*2592
        actor=sha3_512(b'MISAKA/private/TB1/PANEL/actor/v1'+key).digest()
        lot=b'G14LOT01'+bytes(128)+h(30)+h(2)+bytes(256)+actor+h(12)+bytes(28)+key+b'Y'*9254
        self.add(3,payloads=[b'TB1RPL01'+key+b'X'*4627,lot])
        self.add(4)
        self.k=service.payout_key(h(22).hex())
        self.add(5,book={self.k:(h(22),5)},outputs=[output(22,5)])
        self.add(6)
        self.award['root']=self.blocks[h(6).hex()]['header']['palwStateRoot']
        self.point=dict(sink=h(6).hex(),daa=6,blue=6,virtual=7)
        self.outpoint=self.blocks[h(5).hex()]['verboseData']['transactionIds'][0]+':0'
        self.utxo=dict(outpoint=self.outpoint,amount=5,present=True,isCoinbase=True,
                       blockDaaScore=6,scriptVersion=0,scriptHex=output(22,5)['scriptPublicKey'][4:])
        self.settlement=dict(available=True,settled=True,daaScore=6,sinkDaa=6,safeFrontierBlueScore=6,safeFrontierDaa=6)

    def add(self,i,**kw):
        self.blocks[h(i).hex()],self.proofs[h(i).hex()]=make_block(i,self.blocks.get(h(i-1).hex()),**kw)

    def call(self,method,params):
        if method=='getBlock':
            return dict(block=self.blocks[params['hash']])
        if method=='getVirtualChainFromBlock':
            ids=[h(i).hex() for i in range(5,self.point['blue']+1)]
            return dict(removedChainBlockHashes=[],addedChainBlockHashes=ids,acceptedTransactionIds=[
                dict(acceptingBlockHash=k,acceptedTransactionIds=self.blocks[self.blocks[k]['verboseData']['selectedParentHash']]
                     ['verboseData']['transactionIds']) for k in ids])
        if method=='getPalwStateProof':
            k=params['blockHash']
            pre,rows=self.proofs[k]
            return dict(**params,available=True,header=self.blocks[k]['header'],statePreimage=pre.hex(),
                        rows=[dict(key=a.hex(),value=b.hex()) for a,b in rows[params['collection']]])
        if method=='getPalwAcceptanceReads':
            self.assertEqual(params,dict(reserveBlocks=[],outpoints=[self.outpoint]))
            return dict(available=True,sink=self.point['sink'],virtualDaa=self.point['virtual'],outpoints=[self.utxo])
        if method=='getPalwSettlement':
            self.assertEqual(params,dict(daaScore=6))
            return self.settlement
        self.fail(method)

    def observe(self):
        return service.payments(self,self.point,self.award)

    def test_delivery_separate_from_held_balance_and_overall_settlement(self):
        row=self.observe()
        self.assertTrue(row['allocatedOutputsPresent'] and row['allocatedOutputsCovered'])
        self.assertEqual(row['plan']['bftHeldSompi'],5)
        self.assertFalse(row['settlementVerified'] or row['signingAuthorized'])
        self.assertEqual(row['outputs'][self.outpoint]['acceptingBlock'],h(6).hex())
        self.assertEqual(len(row['openings']),2)

    def test_not_accepted_until_payment_child(self):
        self.point.update(sink=h(5).hex(),daa=5,blue=5,virtual=6)
        row=self.observe()
        self.assertFalse(row['allocatedOutputsPresent'])
        self.assertEqual(row['awaitingAcceptance'][0]['creditSompi'],5)

    def test_missing_output_does_not_certify_spending(self):
        self.utxo=dict(outpoint=self.outpoint,present=False)
        self.assertFalse(self.observe()['allocatedOutputsPresent'])

    def test_wrong_source_clock_or_prior_root(self):
        self.award['fundingOutput']['sourceDaa']='4'
        with self.assertRaisesRegex(ValueError,'source changed'):
            self.observe()
        self.award['fundingOutput']['sourceDaa']='3'
        self.award['root']=h(33).hex()
        with self.assertRaisesRegex(ValueError,'retained award state'):
            self.observe()

    def test_wrong_utxo_at_same_tip(self):
        for field,value in [('amount',6),('scriptHex','ab'),('scriptVersion',False),('isCoinbase',False),('blockDaaScore',5)]:
            saved=self.utxo[field]
            self.utxo[field]=value
            with self.assertRaisesRegex(ValueError,'wrong service UTXO'):
                self.observe()
            self.utxo[field]=saved

    def test_mismatched_direction_or_approval(self):
        self.award['original']=h(55).hex()
        with self.assertRaisesRegex(ValueError,'wrong G14'):
            self.observe()
        self.award['original']=h(2).hex()
        self.award['receipt']['miner']=h(12).hex()+':0'
        with self.assertRaisesRegex(ValueError,'self-payment'):
            self.observe()

    def test_opening_or_acceptance_changed(self):
        pre,rows=self.proofs[h(5).hex()]
        rows['pending-payouts-v32'].clear()
        with self.assertRaisesRegex(ValueError,'collection mismatch'):
            self.observe()
        self.add(5,book={self.k:(h(22),5)},outputs=[output(22,5)])
        self.blocks[h(6).hex()]['header']['acceptedIdMerkleRoot']=h(22).hex()
        with self.assertRaisesRegex(ValueError,'broken service'):
            self.observe()

    def test_single_rogue_payee_and_ambiguous_batch(self):
        for payee_id in (22,23):
            self.add(5,book={self.k:(h(payee_id),5)},outputs=[output(22,5)]*2)
            self.add(6)
            with self.assertRaisesRegex(ValueError,'ambiguous'):
                self.observe()

    def test_equal_daa_needs_blue_coverage(self):
        self.settlement['safeFrontierBlueScore']=5
        self.assertFalse(self.observe()['allocatedOutputsCovered'])

    def test_retired_uses_strictly_newer_native_safe(self):
        self.settlement.update(dnsRetiredAt=4,settled=False,nativeSettlement=dict(
            generation=h(6).hex(),policyId=h(10).hex(),retirementDaa=4,safe=h(6).hex()))
        self.assertFalse(self.observe()['allocatedOutputsCovered'])
        self.settlement['settled']=True
        with self.assertRaisesRegex(ValueError,'native safe'):
            self.observe()
        self.add(7)
        self.point.update(sink=h(7).hex(),daa=7,blue=7,virtual=8)
        self.settlement.update(sinkDaa=7)
        self.settlement['nativeSettlement'].update(generation=h(7).hex(),safe=h(7).hex())
        self.assertTrue(self.observe()['allocatedOutputsCovered'])
        self.settlement['nativeSettlement']['generation']=h(6).hex()
        with self.assertRaisesRegex(ValueError,'generation'):
            self.observe()

    def test_bft_source_period_and_ordered_remainder(self):
        panel=dict(payload=h(22).hex())
        self.award['receipt'].update(bftPaid=True,bftHeldSompi='0')
        raw=h(19)+h(42)+bytes(8)+(3).to_bytes(4,'little')+h(22)+h(24)+h(24)
        plan=service.service_plan(self.award,{b'MOE3f'+bytes(8):raw},{},panel)
        self.assertEqual([s['sompi'] for s in plan['bft']],[2,2,1])
        second=service.payout_key(h(24).hex())
        rows={self.k:(h(22).hex(),7),second:(h(24).hex(),3)}
        self.assertEqual(service.credits(plan,{},rows)[second]['creditSompi'],3)
        prefix=b'BMR1/QF1/1/'
        binding={prefix+b'\x0f'+h(30):h(18)+(9).to_bytes(8,'little')}
        source={prefix+b'\x0a'+h(18)+(9).to_bytes(8,'big'):raw[:128]+(9).to_bytes(8,'little')+raw[136:]}
        self.assertEqual(service.service_plan(self.award,source,binding,panel)['period'],9)
        self.award['receipt']['bftAuthority']=h(20).hex()
        with self.assertRaisesRegex(ValueError,'authority'):
            service.service_plan(self.award,source,binding,panel)
        with self.assertRaisesRegex(ValueError,'plan differs'):
            service.service_plan(self.award,{},binding,panel)

    def test_requeue_and_unpaid_carry(self):
        plan=self.observe()['plan']
        queued={self.k:(h(22).hex(),5)}
        self.assertEqual(service.credits(plan,queued,queued)[self.k]['carriedSompi'],0)
        earlier={h(i):(h(22).hex(),1) for i in range(8)}
        old={**earlier,**queued}
        with self.assertRaisesRegex(ValueError,'service credit'):
            service.credits(plan,old,queued)
        self.assertEqual(service.credits(plan,old,{self.k:(h(22).hex(),10)})[self.k]['carriedSompi'],5)

    def test_shared_output_never_credited_twice(self):
        row=self.observe()
        one=dict(outputs=[],servicePayments=row)
        with self.assertRaisesRegex(ValueError,'reused'):
            service.compare_services([one,one])
        row['outputs'][self.outpoint]['value']=10
        service.compare_services([one,one])
        with self.assertRaisesRegex(ValueError,'inconsistent'):
            service.compare_services([one,dict(one,outputs=[dict(outpoint=self.outpoint)])])
