"""Synthetic eight-peer transitions. These tests never start a node or claim a natural win."""
import os
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace as NS
import unittest
from unittest.mock import patch

from testnet12_tb1_edge_worker.paid_observer import Pins
from testnet12_tb1_trial_progress import canonical, issue_once, document
from testnet12_tb1_trial_fleet import carrier
import testnet12_tb1_trial_source as source
import test_tb1_service_payments as service_fx
import test_testnet12_tb1_trial_pair as paired


def authorize(job, root, genesis, parent, ref, slot=0):
    job.session=NS(genesis=genesis,pins=Pins(),supervisor=NS(count=slot+1))
    job.award=dict(directory=str(root),max_requests=3,session_max_requests=3,expected_producer_peer='hub')
    job.job_ref=ref
    job.geometry={'class':'d1'*64}
    job.reg={'quote':{'deadline':99}}
    job.mine=dict(producer_bond=dict(transactionId='ab'*64,index=slot+6))
    key=source.blake2b(b'MISAKA/producer/source-allowance/v1'+bytes.fromhex(genesis)+ref[-64:]).hexdigest()
    packet=dict(parent=parent,extraData='MOE3SRC1'+genesis+b'MOE2REF1'.hex()+ref.hex())
    for name in (parent+'.json',f'.session-{genesis}-{slot}.json',f'.source-{key}-0.json'):
        issue_once(root/name,packet)
    return packet


def update_coinbase(body,**changes):
    tx=body['transactions'][0]
    tx.update(changes)
    tx['verboseData'].update(transactionId=carrier.transaction_hash(tx,identifier=True),hash=carrier.transaction_hash(tx))
    body['verboseData']['transactionIds'][0]=tx['verboseData']['transactionId']
    body['header']['hashMerkleRoot']=carrier.root([bytes.fromhex(t['verboseData']['hash']) for t in body['transactions']],carrier.BODY).hex()


class Handoff(unittest.TestCase):
    def setUp(self):
        self.tmp=self.enterContext(TemporaryDirectory())
        self.root=Path(self.tmp).resolve()
        self.parent='ad'*64
        self.genesis='be'*64
        self.job=NS()
        self.ref=b'a'*232
        self.packet=authorize(self.job,self.root,self.genesis,self.parent,self.ref)

    def test_two_durable_grants_are_required_even_after_install(self):
        self.assertEqual(source.installed(self.job,self.parent)['grants'],dict(source=0,session=0))
        for k in ('source','session'):
            path=next(self.root.glob('.'+k+'-*'))
            alt=path.with_suffix('.away')
            path.rename(alt)
            with self.assertRaises(ValueError):
                source.installed(self.job,self.parent)
            alt.rename(path)
            self.job.session.pins=Pins()
            with self.subTest(k=k):
                duplicate=path.with_name(path.name[:-6]+'1.json')
                issue_once(duplicate,self.packet)
                with self.assertRaises(ValueError):
                    source.installed(self.job,self.parent)
                duplicate.unlink()
                self.job.session.pins=Pins()

    def test_changed_reference_and_disappearing_file(self):
        self.job.job_ref=b'b'+self.ref[1:]
        with self.assertRaises(ValueError):
            source.installed(self.job,self.parent)
        self.job.job_ref=self.ref
        source.installed(self.job,self.parent)
        (self.root/(self.parent+'.json')).unlink()
        with self.assertRaises(ValueError):
            source.installed(self.job,self.parent)

    def test_paired_plan_matches_session_and_all_46_criteria(self):
        from devnet_verification import create
        path=self.root/'verification.json'
        db=self.root/'db'
        commit='a'*40
        def bind():
            return source.verification_binding(path,db,self.genesis,commit)
        with self.assertRaisesRegex(ValueError,'missing verification'):
            source.verification_binding(None,db,self.genesis,commit)
        data=create('eight-peers')
        profile=dict(DB=str(db),native=commit,genesis=self.genesis,limits=[3000,7200,45,5554025],
                     jobs=2,maxRequests=3)
        for row in data['cases']:
            row['plan']=row['criterion']
        data['profile']=canonical(profile).decode()
        issue_once(path,data)
        initial=bind()
        data['cases'][0].update(status='BLOCKED',result='no worker',next='start worker')
        path.write_bytes(canonical(data))
        self.assertEqual(bind(),initial)
        data['cases'][0]['plan']+=' changed'
        path.write_bytes(canonical(data))
        self.assertNotEqual(bind(),initial)
        for change in (dict(DB='/other'),dict(jobs=1),dict(maxRequests=4),dict(native='b'*40),
                       dict(genesis='c'*128),dict(limits=[5400,7200,45,5554025])):
            data['profile']=canonical(dict(profile,**change)).decode()
            path.write_bytes(canonical(data))
            with self.assertRaisesRegex(ValueError,'different verification'):
                bind()
        data['profile']=canonical(profile).decode()
        data['cases'].pop()
        path.write_bytes(canonical(data))
        with self.assertRaisesRegex(ValueError,'missing, reordered'):
            bind()

    def test_poll_limits_and_publication_while_waiting(self):
        def simulate(*,initial=True,offer=False,wait=None,stop=20):
            now=[0.]
            request=self.root/'current'
            finish=self.root/'finish'
            request.unlink(missing_ok=True)
            finish.unlink(missing_ok=True)
            def sleep(dt):
                now[0]+=dt
                if offer and now[0]>=5 and not request.exists():
                    request.touch()
                if offer and now[0]>=8:
                    finish.touch()
            with patch.object(source,'time',NS(sleep=sleep,monotonic=lambda:now[0])):
                return source.wait_for_draw(finish,request,lambda:None,stop,initial=initial,
                                            status=lambda:dict(cadenceRemainingMs=wait))
        self.assertTrue(6000<=simulate()<=6100)
        self.assertLessEqual(simulate(initial=False),301)
        self.assertLessEqual(simulate(wait=30000),201)
        self.assertTrue(8000<=simulate(offer=True)<=8100)
        self.assertEqual(simulate(stop=1),1000)

    def test_no_win_and_late_link(self):
        gate=self.root/'floor-parent'
        self.assertFalse(source._turn(gate,self.parent,lambda finish:None))
        self.assertFalse(gate.exists())
        with self.assertRaises(FileNotFoundError):
            os.link(gate.with_suffix('.'+self.parent+'.offer'),gate.with_suffix('.'+self.parent+'.finishing'))

    def test_spurious_finish_and_previous_marker(self):
        gate=self.root/'floor-parent'
        def forged(finish):
            issue_once(finish,dict(parent=self.parent))
        with self.assertRaisesRegex(ValueError,'replaced'):
            source._turn(gate,self.parent,forged)
        with self.assertRaisesRegex(ValueError,'unresolved'):
            source._turn(gate,self.parent,forged)

    def test_exception_does_not_leave_turn_open(self):
        gate=self.root/'floor-parent'
        with self.assertRaises(TimeoutError):
            source._turn(gate,self.parent,lambda _:(_ for _ in ()).throw(TimeoutError()))
        self.assertFalse(gate.exists())


def ordinary(**kwargs):
    return dict(version=1, kind='palwMoe3Award', minimalReviewSettlement=None,
                marketBurn=None, marketReserveFunding=None, serviceFunding=None, **kwargs)


def funding_rpc(p, method, params):
    if method == 'getPalwSettlement':
        return dict(available=True, sinkDaa=p.x.daa, daaScore=params['daaScore'], settled=False)
    if method == 'getPalwAcceptanceReads':
        label, = params['outpoints']
        for body in p.x.blocks.values():
            coin = body['transactions'][0]
            if coin['verboseData']['transactionId']+':0' == label:
                script = coin['outputs'][0]['scriptPublicKey']
                accepted, = [child['header']['daaScore'] for child in p.x.blocks.values()
                             if child['verboseData'].get('selectedParentHash')==body['header']['hash']]
                entry = dict(outpoint=label, present=True, isCoinbase=True, amount=3010, blockDaaScore=accepted,
                             scriptVersion=0, scriptHex=script[4:])
                return dict(available=True, sink=p.x.sink, virtualDaa=p.x.virtual, outpoints=[entry])
        raise AssertionError(label)


class PaidPath(unittest.TestCase):
    def setUp(self):
        self.setup_path(5)

    def setup_path(self,first):
        p=self.p=paired.PairTest('test_single_saved_receipts_use_the_accepted_child_for_each_stage'
                                 if first==1 else 'test_both_primaries_rejected')
        self.addCleanup(p.doCleanups)
        p.setUp()
        for node in p.x.nodes:node.epoch=0
        p.x.fleet.epochs=[0]*8
        self.final(first)
        x=p.x
        base=p.p.path.parent
        (base/'run').mkdir(mode=0o700)
        (base/'runtime').mkdir(mode=0o700)
        self.log=base/'runtime/node-1.log'
        self.log.touch(mode=0o600)
        p.p.path=base/'run/heartbeat-permit.json'
        x.journal=x.journal.rename(p.p.path.with_suffix('.submitted-child'))
        x.fleet.source_turns=True
        queue=base/'claim-worker-launch/producer-requests'
        queue.mkdir(mode=0o700,parents=True)
        self.queue=queue
        self.install()

    def final(self, number):
        self.number=number
        p=self.p
        stage=p.stage
        def with_directions(g,kind):
            txs=stage(g,kind)
            if kind=='EXEC':
                txs[2:]=[p.tx('TB1PAY01',service_fx.payee(i)[8:].hex()) for i in (1,2,3)]
            return txs
        with patch.object(p,'stage',side_effect=with_directions):
            p.run_to_panel(number)
        txs=p.stage(number,'G14')
        original,=(k for k,v in p.c.cuts[number].edges.items() if v[0]=='Original')
        key=bytes([2])*2592
        actor=source.sha3_512(b'MISAKA/private/TB1/PANEL/actor/v1'+key).digest()
        lot=(bytes(128)+bytes.fromhex(p.refs[number][:128]+original)+bytes(256)+actor
             +service_fx.h(12)+bytes(28)+key+b'Y'*9254)
        txs[0]=p.tx('TB1RPL01',(key+b'X'*4627).hex())
        txs[2]=p.tx('G14LOT01',lot.hex())
        p.step(txs)
        p.step()
        p.step([p.tx('TB1CRF01')])
        p.step(p.stage(number,'Final'))
        p.step()
        self.job=p.jobs[number]
        self.job.done={v[0]:k for k,v in p.c.cuts[number].edges.items()}
        self.job.award_block=None
        self.before=p.r.point

    def install(self):
        p=self.p
        x=p.x
        self.packet=authorize(self.job,self.queue,x.after['genesis'],self.before['sink'],
                              bytes.fromhex(p.refs[self.number]),slot=self.number-p.first)
        claim=self.job.job_ref[:64].hex()
        self.job.pre_award=dict(claim=claim,genesis=x.after['genesis'],observers=list(x.fleet.ids),
                                selected=self.before['sink'],receiptPresent=False,fundingPresent=False)
        issue_once(p.p.directory/f'pre-award-{claim}.json',self.job.pre_award)
        self.script=source.dedicated_script(dict(request=self.packet))
        self.before_journal=x.journal.read_bytes()

    def win(self,*,authentic=True,algo=6,skip=None):
        p=self.p
        x=p.x
        def submit(_):
            gate=p.p.path.parent/'floor-parent'
            self.assertEqual(gate.read_text(),self.before['sink'])
            self.assertFalse(p.p.path.exists())
            off=gate.with_suffix('.'+gate.read_text()+'.offer')
            os.link(off,off.with_suffix('.finishing'))
            x.child([])
            claim=self.job.job_ref[:64].hex()
            key=self.job.job_ref[-64:].hex()
            with self.log.open('a') as f:
                for phase in ('read','funding_checked','draw_won','submitting','submitted'):
                    if phase==skip:continue
                    block='Some('+x.sink+')' if phase.startswith('submit') else 'None'
                    bucket='None' if phase in ('read','funding_checked') else 'Some(42)'
                    print(f"[palw-producer] award_source phase={phase} parent={self.before['sink']} claim={claim} "
                          f"reservation={key} contract=Legacy bucket={bucket} block={block}",file=f)
            body=x.blocks[x.sink]
            body['header']['powAlgoId']=algo
            body['header']['nonce']=42 << 22
            payload=x.blue.to_bytes(8,'little')+(3000).to_bytes(8,'little')+b'\x00\x00\x45'+self.script
            update_coinbase(body,payload=(payload if authentic else payload[:-1]+b'x').hex())
        with patch.object(source,'time',NS(sleep=submit,monotonic=paired.time.monotonic)):
            point=p.step()
        self.assertEqual(x.journal.read_bytes(),self.before_journal)
        self.assertTrue(p.c.source)
        self.assertNotIn(self.number,p.c.awards)
        return point

    def award(self,*,producer='hub'):
        p=self.p
        point=p.r.point
        txs=[p.tx('MOE3PAY1',''),p.tx('MOE2REF2',p.refs[self.number]+'ff'),p.tx('TB1QFW01','01000000')]
        self.job.stages[('Award',point['sink'])]=dict(genesis=p.x.after['genesis'],pinned_block=point['sink'],
                source_parent=point['parent'],expected_producer_peer=producer,transactions=txs)
        block=p.step(txs)
        self.job.award_block=block['sink']
        self.assertNotIn(self.number,p.c.awards)
        body=p.x.blocks[block['sink']]
        update_coinbase(body,outputs=[dict(value=3010,scriptPublicKey='0000'+self.script.hex())])
        return block

    def accept(self,*,alter=None):
        p=self.p
        block=p.r.point
        ref=self.job.job_ref
        claim,slot=ref[:64].hex(),ref[-64:].hex()
        txid=p.x.blocks[block['sink']]['verboseData']['transactionIds'][0]
        def reader(peer,i):
            call=peer.call
            def rpc(method,params=None):
                if method in ('getPalwSettlement', 'getPalwAcceptanceReads'):
                    return funding_rpc(p, method, params)
                if method!='getPalwFenceSchedule':
                    return call(method,params)
                self.assertEqual(params,dict(view='moe3-award',key=claim))
                doc=ordinary(claim=claim,root=source.blake2b(service_fx.proof({},{})[0],
                         key=b'misaka-palw/state-v2/state-root/v1').hexdigest(),selectedBlock=p.x.sink,
                         receipt=dict(reservation=slot,work=ref[64:96].hex()*2,workConsumed=True,model=self.job.geometry['class'],
                                      coinbaseSompi='3000',purchaseSompi='2100',lpSompi='600',bftSompi='150',
                                      panelSompi='150',bftPaid=False,bftHeldSompi='150',bftAuthority='ab'*64,
                                      miner='ab'*64+':'+str(self.number-p.first+6), deadlineDaa=99, marketTerminal=None,
                                      grossAtoms='0',minerAtoms='0',lpAtoms='0',unallocatedSompi='0',
                                      serviceDisposition='heldAtSource',source=block['parent'],block=block['sink'],
                                      consumedExecSlot=dict(reservation=slot,claim=claim,liabilityUntilDaa='123')),
                         fundingOutput=dict(transactionId=txid,index=0,outputSompi='3010',sourcePolicy='original-v1',
                                            attempt=ref[64:96].hex(),sourceDaa=str(self.before['virtual'])))
                if alter:alter(doc,i)
                return dict(available=True,found=True,nowDaa=p.x.virtual,viewJson=canonical(doc).decode())
            return rpc
        for i,peer in enumerate(p.x.nodes):
            self.enterContext(patch.object(peer,'call',reader(peer,i)))
        return p.step()

    def test_work_award_and_accepting_child(self):
        step=self.win()
        award=self.award()
        child=self.accept()
        record=self.p.c.awards[self.number]
        self.assertEqual(record['acceptingBlock'],child['sink'])
        self.assertEqual(record['receipt']['source'],step['sink'])
        self.assertEqual(record['receipt']['block'],award['sink'])
        self.assertFalse(record['settlementVerified'])
        self.assertEqual(self.p.c.cuts[self.number].done, set(paired.pair.CLOSE))
        self.assertEqual(self.p.c.award_blocks,{award['sink']})
        self.assertEqual(self.p.c.settled,set(self.job.done.values()))
        self.assertFalse(self.p.c.complete)
        self.assertEqual(record,document(self.p.p.directory/f"award-{record['claim']}.json"))

    def test_reject_heartbeat_disguised_as_work(self):
        with self.assertRaisesRegex(ValueError,'native work child'):
            self.win(algo=8)

    def test_missing_native_win(self):
        with self.assertRaisesRegex(ValueError,'native draw'):
            self.win(skip='draw_won')

    def test_no_second_handoff(self):
        point=self.win()
        step=self.p.c.source
        args=(self.p.x.fleet,self.p.p.directory,self.p.p.path,point)
        self.assertEqual(step.prior(*args),self.before_journal.hex())
        with self.assertRaisesRegex(ValueError,'unconfirmed'):
            step.prior(*args)

    def test_last_grant_can_still_win(self):
        for kind in ('session','source'):
            path=next(self.queue.glob('.'+kind+'-*-0.json'))
            path.rename(path.with_name(path.name[:-6]+'2.json'))
            for slot in range(2):
                issue_once(path.with_name(path.name[:-6]+str(slot)+'.json'),
                           dict(self.packet,parent=f'{slot+1:0128x}'))
        self.job.session.supervisor.count=3
        self.win()
        self.assertEqual(self.p.c.source.publication['grants'],dict(session=2,source=2))

    def test_no_win_records_only_observed_status(self):
        p=self.p
        status=dict(peer='hub',state='holding',draws=0,sourceWait=True)
        with patch.object(source,'_turn',return_value=False), patch('testnet12_tb1_producer_snapshot.status_row',
                                                                  return_value=status):
            point=p.step()
        row=document(p.p.directory/f"source-turn-{self.before['sink']}.closed")
        storage = row.pop('retention')
        self.assertEqual((storage['coverage'],storage['length'],storage['reservationWarnings']),('complete',0,0))
        self.assertFalse(storage['jobAttributed'])
        self.assertEqual(row,dict(parent=self.before['sink'],selected=False,producer=status,
                                  requestPresent=True,waitMs=0,publicationProbe=True))
        self.assertEqual(point['algo'],8)
        self.assertIsNone(p.c.source)
        self.assertFalse(p.c.awards)

    def test_no_win_keeps_producer_pressure_separate(self):
        from test_tb1_retention import warning
        self.log.write_bytes(warning(free=0))
        def close(*args):
            with self.log.open('ab') as stream:
                stream.write(warning(free=1))
            return False
        with patch.object(source,'_turn',side_effect=close), patch('testnet12_tb1_producer_snapshot.status_row',
                    return_value=dict(peer='hub',state='holding',retentionUnavailable=True)):
            self.p.step()
        row=document(self.p.p.directory/f"source-turn-{self.before['sink']}.closed")
        self.assertFalse(row['selected'])
        self.assertFalse(row['retention']['jobAttributed'])
        self.assertEqual(row['retention']['reservationWarnings'],1)
        self.assertEqual(row['retention']['peak']['freeBytes'],1)
        self.assertFalse(self.p.c.awards)

    def test_wrong_coinbase(self):
        with self.assertRaisesRegex(ValueError,'dedicated'):
            self.win(authentic=False)

    def test_no_award_no_empty_heartbeat(self):
        self.win()
        with self.assertRaises(TimeoutError):
            self.p.step()
        self.assertEqual(self.p.x.journal.read_bytes(),self.before_journal)

    def test_wrong_producer(self):
        self.win()
        with self.assertRaisesRegex(ValueError,'wrong producer'):
            self.award(producer='leaf1')

    def test_changed_journal(self):
        self.win()
        self.p.x.journal.write_bytes(b'x'*128)
        with self.assertRaisesRegex(ValueError,'submission'):
            self.award()

    def test_changed_final_baseline(self):
        self.win()
        self.award()
        self.job.pre_award['receiptPresent']=True
        with self.assertRaisesRegex(ValueError,'baseline'):
            self.accept()

    def test_all_peers_agree_on_wrong_allocation(self):
        self.win()
        self.award()
        with self.assertRaisesRegex(ValueError,'unbalanced'):
            self.accept(alter=lambda d,i:d['receipt'].update(panelSompi='151'))

    def test_one_wrong_ticket(self):
        self.win()
        self.award()
        with self.assertRaisesRegex(ValueError,'different work'):
            self.accept(alter=lambda d,i:d['receipt']['consumedExecSlot'].update(claim='aa'*64) if i==7 else None)
        self.assertFalse(self.p.c.awards)


    def test_terminal_pair_requires_retained_records_on_all_eight_peers(self):
        p=self.p
        for number in (5,6):
            if number==6:
                p.arm(6)
                self.final(6)
                self.install()
            self.win()
            self.award()
            self.accept()
            update_coinbase(p.x.blocks[p.x.sink],outputs=[service_fx.output(22,150)])
        self.assertTrue(p.c.complete)
        owner=NS(rounds=p.r,awards={i:j.award_block for i,j in enumerate(p.jobs.values())},
                 count=2,pending={},reserved=dict(worker=0,provider=0),blocks=p.c.settled,
                 refs=[j.job_ref for j in p.jobs.values()],accepted=[j.done for j in p.jobs.values()],
                 total=dict(worker=100,provider=200))
        session=NS(pair=p.c,owner=owner,f=p.x.fleet,complete=p.c.complete,first=5,guard=p.c.guard)
        claims={row['claim']:row for row in p.c.awards.values()}
        def finish():
            source.finish_pair(session,p.p.directory,p.r.point)
        with self.assertRaisesRegex(ValueError,'unreconciled'):
            finish()
        p.arm(7)
        proofs={}
        payload=service_fx.h(22)
        for row in claims.values():
            for block,book in [(row['receipt']['block'],{}),
                               (row['acceptingBlock'],{source.services.payout_key(payload.hex()):(payload,150)})]:
                proofs[block]=service_fx.proof(book,{})
        paid=p.c.awards[5]['acceptingBlock']
        accepted,=[k for k,v in p.x.blocks.items() if v['verboseData']['selectedParentHash']==paid]
        proofs[accepted]=service_fx.proof({},{})
        for block,(pre,_) in proofs.items():
            p.x.blocks[block]['header']['palwStateRoot']=source.blake2b(pre,key=b'misaka-palw/state-v2/state-root/v1').hexdigest()
        label=p.x.blocks[paid]['verboseData']['transactionIds'][0]+':0'
        def reader(peer,i):
            call=peer.call
            def rpc(method,params=None):
                if method=='getPalwStateProof':
                    key=params['blockHash']
                    pre,rows=proofs[key]
                    return dict(**params,available=True,header=p.x.blocks[key]['header'],statePreimage=pre.hex(),
                                rows=[dict(key=k.hex(),value=v.hex()) for k,v in rows[params['collection']]])
                if method=='getPalwSettlement':
                    return dict(funding_rpc(p,method,params),safeFrontierBlueScore=0,safeFrontierDaa=0)
                if method=='getPalwAcceptanceReads':
                    if params['outpoints']==[label]:
                        utxo=dict(outpoint=label,present=True,amount=150,isCoinbase=True,scriptVersion=0,
                                  scriptHex=service_fx.output(22,150)['scriptPublicKey'][4:],
                                  blockDaaScore=p.x.blocks[accepted]['header']['daaScore'])
                        if bad_payment and i==7:
                            utxo['present']=False
                        return dict(available=True,sink=p.x.sink,virtualDaa=p.x.virtual,outpoints=[utxo])
                    return funding_rpc(p,method,params)
                if method!='getPalwFenceSchedule':
                    return call(method,params)
                if params['view'] == 'fence-schedule':
                    policy = dict(genesis=p.x.fleet.after['genesis'], baseDaa=10, longDaa=0, withoutAnchorDaa=10)
                    doc = dict(kind='palwFenceSchedule', version=1, network='devnet-1',
                               nowDaa=p.x.virtual, coinbaseSpendPolicy=policy)
                    return dict(available=True, found=True, nowDaa=p.x.virtual, viewJson=canonical(doc).decode())
                row=claims[params['key']]
                doc=ordinary(claim=row['claim'],root='45'*64,selectedBlock=p.x.sink,
                         receipt=dict(row['receipt']),fundingOutput=row['fundingOutput'])
                if bad and i==7 and row==p.c.awards[5]:
                    doc['receipt']['workConsumed']=False
                return dict(available=True,found=True,nowDaa=p.x.virtual,viewJson=canonical(doc).decode())
            return rpc
        for i,peer in enumerate(p.x.nodes):
            self.enterContext(patch.object(peer,'call',reader(peer,i)))
        bad,bad_payment=True,False
        path=p.p.directory/'paired-awards.json'
        with self.assertRaisesRegex(ValueError,'not retained'):
            finish()
        self.assertFalse(path.exists())
        bad,bad_payment=False,True
        with self.assertRaisesRegex(ValueError,'terminal award observations'):
            finish()
        self.assertFalse(path.exists())
        bad_payment=False
        finish()
        result=document(path)
        delivered,waiting=[r['servicePayments'] for r in result['terminalAccounting']]
        self.assertTrue(delivered['allocatedOutputsPresent'])
        self.assertFalse(delivered['allocatedOutputsCovered'])
        self.assertEqual(waiting['awaitingAcceptance'][0]['creditSompi'],150)
        observed, pending = [r['serviceAge'] for r in result['terminalAccounting']]
        self.assertEqual(observed['latestDaa'], delivered['outputs'][label]['acceptingDaa'] + 10)
        self.assertFalse(pending['allPresentAndOldEnough'])
        self.assertIsNone(pending['latestDaa'])
        self.assertEqual(result['jobs'],[p.c.awards[5],p.c.awards[6]])
        self.assertEqual([row['market'] for row in result['terminalAccounting']], ['pending']*2)
        self.assertTrue(all(row['selected']==p.x.sink for row in result['terminalAccounting']))
        self.assertFalse(result['settlementVerified'])
        self.assertFalse(result['publicReproduction'])
        row0,row1=result['jobs']
        for field in ('work','source','block','reservation'):
            with self.subTest(field=field), self.assertRaisesRegex(ValueError,'reused'):
                source.distinct_awards([row0,dict(row1,receipt=dict(row1['receipt'],**{field:row0['receipt'][field]}))])
        with self.assertRaisesRegex(ValueError,'funding output'):
            source.distinct_awards([row0,dict(row1,fundingOutput=dict(row1['fundingOutput'],
                transactionId=row0['fundingOutput']['transactionId']))])
