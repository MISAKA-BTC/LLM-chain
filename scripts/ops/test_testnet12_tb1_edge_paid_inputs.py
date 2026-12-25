"""Synthetic RPC and journal structures. Fake scripts, no real transactions, keys or I/O."""
from copy import deepcopy
from unittest.mock import patch
import unittest
import testnet12_tb1_edge_paid_inputs as f
SOURCE='a'*40
from testnet12_tb1_trial_local import dev_address
from testnet12_selected_carrier import root,BODY

def h(n):
    return f'{n:0128x}'

def addr(n):
    return dev_address(bytes([n])*2592)

def plan():
    identity=dict(network='devnet-1',genesis=h(1),consensusParamsId='1'*64,
                  consensusScheduleId='2'*64,sourceCommit=SOURCE)
    source=f.coin(h(10),0,10**16,addr(1),154)
    source.pop('address')
    protected={(h(i),j) for i in range(20,28) for j in range(16 if i<24 else 26 if i<26 else 29)}
    models=[dict(label='model.'+k,stage=k,address=addr(1 if k=='committeeEnrollment' else 3),
                 allocationTargetSompi=416625000,feeCapSompi=cap) for k,cap in f.treasury.BOOT.items()]
    workers=[]
    for label,money in f.treasury.worker_amounts([1,2]).items():
        who,stage,num=label.split('.')
        owner=int(who[-1])
        cap=(650000,325000)[int(num)] if stage=='supplierResponse' else 5000000
        workers.append(dict(label=label,address=addr(owner+3),owner=owner,stage=stage,
                            allocationTargetSompi=money,feeCapSompi=cap))
    return f.build(identity,dict(hash=h(100),daaScore=154,acceptedIdMerkleRoot=h(31)),[f'node{i}' for i in range(8)],addr(1),(source,protected,addr(2)),models,workers,[1,2],dict(sink=h(100),virtual=154))

def blank():
    return dict(version=0,inputs=[],outputs=[],subnetworkId='00'*20,lockTime=0,gas=0,payload='',mass=0)

def packet(q):
    return dict(blank(),inputs=[dict(previousOutpoint=q['exactOutpoint'],signatureScript='00'*7226,
                sigOpCount=1,sequence=f.MAX)],mass=q['storageMass'],
                outputs=[dict(value=q['amountSompi'],scriptPublicKey=f.script(q['to'])),
                         dict(value=q['changeSompi'],scriptPublicKey=f.script(q['from']))])

def record(q,tx,tid):
    scope=f.jd(['ordinary-wallet-send-v1',q['genesis'],q['exactOutpoint']],False)
    intent=dict(version=1,binding=scope,request=f.json_bytes(f.encoded(q)))
    payload=dict(nativeTransactionHex=f.packet_bytes(tx).hex(),transactionId=tid)
    end=dict(version=1,binding=scope,request=f.jd(intent,False),payload=payload,payload_digest=f.jd(payload))
    return {'scope.json':dict(version=1,binding=scope),'wallet-send.intent.json':intent,
            'wallet-send.completed.json':end}

class Fixture:
    def __init__(self):
        self.p=plan()
        self.pin=f.pin(self.p)
        self.history=dict(blocks=[],acceptedTransactionIds=[])
        self.records=[]
        self.inventory=[]
        self.sealed=[]
        self.utxos=[dict(self.p['root'],address=self.p['payer'])]
        self.block()

    def block(self,tx=None,omit=False):
        blocks=self.history['blocks']
        n=len(blocks)
        b=h(100+n)
        cb=dict(blank(),payload=f'{n:04x}',subnetworkId='01'+'00'*19,
                outputs=[dict(scriptPublicKey='0000',value=0)])
        txs=[cb]+([tx] if tx else [])
        for t in txs:
            t['verboseData']=dict(blockHash=b,hash=f.transaction_hash(t),transactionId=f.transaction_hash(t,identifier=True))
        ids=[t['verboseData']['transactionId'] for t in txs]
        body=root([bytes.fromhex(t['verboseData']['hash']) for t in txs],BODY).hex()
        accepted=h(31)
        if n:
            prev=blocks[-1]
            terms=prev['verboseData']['transactionIds'][:1 if omit else None]
            self.history['acceptedTransactionIds'].append(dict(acceptingBlockHash=b,acceptedTransactionIds=terms))
            accepted=f.chained(prev['header']['acceptedIdMerkleRoot'],terms)
        header=dict(hash=b,daaScore=154+n,blueScore=308+n,acceptedIdMerkleRoot=accepted,hashMerkleRoot=body)
        blocks.append(dict(header=header,transactions=txs,verboseData=dict(hash=b,isChainBlock=True,
                           selectedParentHash=h(99+n),transactionIds=ids)))
        return header

    def quote(self):
        utxo=self.utxos[-1]
        src=utxo['outpoint']
        amount=utxo['utxoEntry']['amount']
        row=self.p['chain']['requirements'][len(self.records)]
        sent=row['allocationTargetSompi']
        return dict({k:self.p['identity'][k] for k in ('genesis','consensusParamsId','consensusScheduleId')},
             version=1,purpose='ordinary-wallet-unsigned-send',checkpoint=self.history['blocks'][-1]['header']['hash'],
             virtualDaaScore=154+len(self.history['blocks']),to=row['address'],amountSompi=sent,
             exactOutpoint=src,maximumFeeSompi=500000,coinbaseOnly=False,inputs=[dict(outpoint=src,utxoEntry=utxo['utxoEntry'])],
             feeSompi=250000,changeSompi=amount-sent-250000,computeMass=18998,transientMass=30312,
             storageMass=4*10**12//sent,maxBlockMass=500000,**{'from':self.p['payer']})

    def peers(self):
        changes=f.pin(self.history)
        return [dict(identity=self.p['identity'],peer=peer,sink=self.history['blocks'][-1]['header']['hash'],
                virtual=154+len(self.history['blocks']),prefixSha256=changes,synced=True,stable=True,
                epochBefore='A',epochAfter='A',entries=deepcopy(self.utxos),pendingInputs=[],reserved=[],locked=[])
                for peer in self.p['peers']]

    def review(self,quote=None,peers=None):
        return f.resume(self.p,self.pin,self.history,self.peers() if peers is None else peers,
                        self.records,self.inventory,self.sealed,quote)

    def add(self,state='sealed',alter=False):
        q=self.quote()
        label=self.p['chain']['purposes'][len(self.records)]
        key=q['genesis']+'/'+q['exactOutpoint']['transactionId']+'-'+str(q['exactOutpoint']['index'])
        r=dict(label=label,planSha256=self.pin,journalId=key,quote=q,quoteSha256=f.pin(q),journal={})
        self.inventory.append(key)
        self.records.append(r)
        if state=='reserved':return
        tx=packet(q)
        if alter:tx['outputs'][0]['value']+=1
        tid=f.transaction_hash(tx,identifier=True)
        r['journal']=record(q,tx,tid)
        if state=='intent':
            r['journal'].pop('wallet-send.completed.json')
            return
        if state=='completed':return
        block=self.block(tx)
        if state=='tip':return
        child=self.block(omit=state=='omitted')
        daa=child['daaScore']
        self.utxos[-1:]=[f.coin(tid,0,q['amountSompi'],q['to'],daa),f.coin(tid,1,q['changeSompi'],q['from'],daa)]
        if state=='sealed':
            self.sealed.append(dict(label=label,transactionId=tid,signedHash=f.transaction_hash(tx),
                includedBlock=block['hash'],acceptingBlock=child['hash'],acceptedRoot=child['acceptedIdMerkleRoot'],
                acceptingDaa=daa,quoteSha256=f.pin(q),journalSha256=f.pin(r['journal'])))

class Tests(unittest.TestCase):
    def test_prepare_from_bound_change(self):
        a=Fixture()
        p=a.p
        rows=p['chain']['requirements']
        meta=dict(p['identity'],manifestSha256=f.sha256(b'synthetic').hexdigest(),build=dict(sourceCommit=SOURCE))
        original=[f.coin(h(50),40,10**16,addr(1),0),f.coin(h(50),41,10**8,addr(2),0)]
        rc=dict(recovery=dict(child=a.history['blocks'][0]))
        worker_rows=[dict(v,owner=int(v['label'][5])) for v in rows[9:]]
        args=(b'synthetic',dict(installed=meta,virtualDaa=154,candidates=[dict(bond=7,split=dict(selected=h(100),virtualDaa=154))]),original,rc,p['peers'],rows[1:9],worker_rows,[1,2],SOURCE)
        with patch.object(f.treasury,'change_root',return_value=(p['root'],set(p['protected']),addr(2))):
            built=f.prepare(*args)
            self.assertEqual(built,dict(p,manifestSha256=meta['manifestSha256']))
            original[1]['address']=addr(4)
            with self.assertRaises(ValueError):f.prepare(*args)

    def test_early_or_wrong_cut(self):
        a=Fixture()
        a.history['blocks'][0]['header']['daaScore']=155
        with self.assertRaises(ValueError):a.review()

    def test_cut_reorg_and_blue_jump(self):
        a=Fixture()
        a.history['blocks'][0]['header']['blueScore']=711
        self.assertEqual(a.review()['status'],'QUOTE_REQUIRED')
        a.p['cut']['sink']=h(500)
        a.pin=f.pin(a.p)
        with self.assertRaisesRegex(ValueError,'funding child not selected'):
            a.review()

    def test_sponsor_not_replaceable_by_other_output(self):
        a=Fixture()
        a.p['protected'][-1]=(h(27),29)
        a.pin=f.pin(a.p)
        with self.assertRaisesRegex(ValueError,'wrong protected roots'):
            a.review()

    def test_sponsor_quote_rejected(self):
        a=Fixture()
        q=a.quote()
        q['exactOutpoint']=q['inputs'][0]['outpoint']=f.out(h(27),28)
        with self.assertRaises(ValueError):
            a.review(q)

    def test_first_and_resume(self):
        a=Fixture()
        q=a.quote()
        self.assertEqual(a.review()['quoteArgs'][0:2],['wallet','quote-send'])
        result=a.review(q)
        self.assertEqual(result['walletFields']['amount'],'0.10000000')
        self.assertEqual(result['walletFields']['outpoint'],h(10)+':0')
        self.assertFalse(result['signingAuthorized'])
        a.add('reserved')
        self.assertEqual(result['reservation'],a.records[0])
        self.assertEqual(a.review()['status'],'RECONCILE_ONLY')

    def test_stages_never_resend(self):
        for state in ('intent','completed','tip'):
            a=Fixture()
            a.add(state)
            result=a.review()
            self.assertEqual(result['status'],'RECONCILE_ONLY')
            self.assertNotIn('walletFields',result)
            self.assertFalse(result['resendAuthorized'])

    def test_missing_reply_recovered_and_replay(self):
        a=Fixture()
        a.add('accepted')
        result=a.review()
        self.assertEqual(result['status'],'SEAL_RECEIPT')
        self.assertNotIn('quoteArgs',result)
        a.sealed=result['receipts']
        self.assertTrue(a.review(a.quote())['walletFields']['outpoint'].endswith(':1'))
        a.sealed[0]['acceptingBlock']=h(44444)
        with self.assertRaises(ValueError):a.review()

    def test_49(self):
        a=Fixture()
        for i in range(49):a.add()
        result=a.review()
        self.assertEqual(result['status'],'CONFIRMED')
        self.assertEqual(result['feeSompi'],12250000)
        self.assertEqual(result['remaining']['utxoEntry']['amount'],10**16-38341500000-12250000)
        for purposes,n in [(['providerCloseBlue','providerCloseGreen'],2),(list(f.treasury.STAGES),40),(['modelBinding'],1)]:
            confirmed,views=f.subset(result,purposes)
            self.assertEqual([len(v) for v in views],[n]*4)
            self.assertEqual(len(confirmed['outputs']),n)
        with self.assertRaises(ValueError):f.subset(result,['unknown'])

    def test_wrong_quote(self):
        a=Fixture()
        for k,v in [('feeSompi',500001),('computeMass',19000),('storageMass',0),('transientMass',True),
                    ('maximumFeeSompi',600000),('checkpoint',h(2345)),('virtualDaaScore',156),
                    ('exactOutpoint',f.out(h(20),0)),('genesis',h(23)),('to',addr(8)),('inputs',[])]:
            with self.subTest(k=k),self.assertRaises(ValueError):a.review(dict(a.quote(),**{k:v}))

    def test_stale_peers_or_competing_writer(self):
        a=Fixture()
        a.add()
        for k,v in [('entries',[]),('epochAfter','B'),('stable',False),('sink',h(777)),('prefixSha256','0'*64),
                    ('pendingInputs',[a.utxos[-1]['outpoint']]),('locked',[a.utxos[0]['outpoint']]),
                    ('reserved',[a.utxos[-1]['outpoint']]),('entries',a.utxos+a.utxos)]:
            views=a.peers()
            views[-1][k]=v
            with self.subTest(k=k),self.assertRaises(ValueError):a.review(peers=views)
        with self.assertRaises(ValueError):a.review(peers=a.peers()[:-1])

    def test_orphan_and_duplicate(self):
        a=Fixture()
        a.inventory.append('unknown')
        with self.assertRaises(ValueError):a.review()
        a=Fixture()
        a.add()
        a.inventory*=2
        with self.assertRaises(ValueError):a.review()

    def test_unconfirmed_or_changed_child(self):
        a=Fixture()
        a.add('omitted')
        with self.assertRaises(ValueError):a.review()
        a=Fixture()
        a.add()
        a.history['blocks'][-1]['header']['acceptedIdMerkleRoot']=h(900)
        with self.assertRaises(ValueError):a.review()

    def test_changed_payload_or_tx(self):
        a=Fixture()
        a.add('accepted',alter=True)
        with self.assertRaises(ValueError):a.review()
        a=Fixture()
        a.add('accepted')
        done=a.records[0]['journal']['wallet-send.completed.json']
        done['payload']['nativeTransactionHex']='ff'+done['payload']['nativeTransactionHex'][2:]
        done['payload_digest']=f.jd(done['payload'])
        with self.assertRaises(ValueError):a.review()

    def test_recovery_and_prior_spend_conflicts(self):
        a=Fixture()
        a.history['blocks'][0]['header']['acceptedIdMerkleRoot']=h(432)
        with self.assertRaises(ValueError):a.review()
        a=Fixture()
        a.add()
        a.block(packet(a.quote()))
        with self.assertRaises(ValueError):a.review()
        a=Fixture()
        a.add()
        peers=a.peers()
        peers[1]['entries'].append(dict(a.p['root'],address=a.p['payer']))
        with self.assertRaises(ValueError):a.review(peers=peers)

    def test_corrupt_unconfirmed_wallet_packet(self):
        a=Fixture()
        a.add('completed')
        done=a.records[0]['journal']['wallet-send.completed.json']
        done['payload']['nativeTransactionHex']='00'*64
        done['payload_digest']=f.jd(done['payload'])
        with self.assertRaises(ValueError):a.review()

    def test_bad_reply_journal_or_pin(self):
        a=Fixture()
        a.add('accepted')
        r=a.records[0]
        q=r['quote']
        r['reply']=dict(ok=True,dryRun=False,inputs=1,alreadyInMempool=False,txid=h(567),
                        **{k:q[k] for k in ('from','to','amountSompi','feeSompi','changeSompi')})
        with self.assertRaises(ValueError):a.review()
        r['reply']['txid']=a.utxos[-1]['outpoint']['transactionId']
        self.assertEqual(a.review()['status'],'SEAL_RECEIPT')
        r['journal']['scope.json']['binding']=h(789)
        with self.assertRaises(ValueError):a.review()
        a=Fixture()
        a.p['root']['outpoint']=f.out(h(20),0)
        with self.assertRaises(ValueError):a.review()

if __name__=='__main__':unittest.main()


class WorkerFundingTests(unittest.TestCase):
    def test_full_opening_and_funded_checkpoint_are_distinct(self):
        from testnet12_tb1_edge_worker import paid_provider as provider
        a = Fixture()
        for _ in range(26):
            a.block()
        p = a.p
        p['identity']['sourceCommit'] = provider.COMMIT
        p['anchor'] = h(110)
        p['recoveryAcceptedRoot'] = a.history['blocks'][10]['header']['acceptedIdMerkleRoot']
        p['root']['utxoEntry']['blockDaaScore'] = 164
        p['cut'] = dict(sink=h(126), virtual=180)
        a.pin = f.pin(p)
        for _ in range(49):
            a.add()
        suffix = {k: rows[10:] for k, rows in a.history.items()}
        views = [dict(v, prefixSha256=f.pin(suffix)) for v in a.peers()]
        report = f.resume(p, a.pin, suffix, views, a.records, a.inventory, a.sealed)
        self.assertEqual(report['status'], 'CONFIRMED')
        tip = a.block()
        cut = dict(sink=tip['hash'], parent=report['block'], blue=tip['blueScore'],
                   daa=tip['daaScore'], virtual=a.peers()[0]['virtual'])
        peers = a.peers()

        def check(observations, receipt=report, opening=h(100)):
            return provider.reselect(p, receipt, f.pin(receipt), a.history, observations, cut, opening=opening)

        result = check(peers)
        self.assertEqual([len(row['outputs']) for row,_ in result], [40,2])
        for row, observations in result:
            self.assertEqual(row['block'], cut['sink'])
            self.assertEqual(len(observations), 4)
        with self.assertRaisesRegex(ValueError, 'wrong start'):
            check(peers, opening=report['block'])
        with self.assertRaisesRegex(ValueError, 'checkpoint moved'):
            check(peers, dict(report, block=cut['sink'], confirmed=dict(report['confirmed'], block=cut['sink'])))
        for k in ('acceptedRoot','acceptingBlock','signedHash'):
            moved = deepcopy(report)
            moved['receipts'][0][k] = h(999)
            with self.subTest(field=k), self.assertRaisesRegex(ValueError, 'receipt left'):
                check(peers, moved)
        with self.assertRaisesRegex(ValueError, 'partial peer'):
            check([*peers[:-1], dict(peers[-1], prefixSha256=f.pin(suffix))])
        with self.assertRaisesRegex(ValueError, 'pending spend'):
            check([*peers[:-1], dict(peers[-1], pendingInputs=[a.utxos[8]['outpoint']])])
