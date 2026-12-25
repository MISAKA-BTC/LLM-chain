"""In-memory synthetic eight-peer trials using native Python permit and receipt code."""
import time, unittest
from types import SimpleNamespace
from unittest.mock import patch

import testnet12_tb1_trial_pair as pair
import testnet12_tb1_trial_rounds as rounds
import test_testnet12_tb1_trial_pass as passes
import test_testnet12_tb1_trial_fleet as fx

from testnet12_tb1_trial_progress import document

class Worker:
    def __init__(self,g,start):
        self.generation,self.started=g,start
        self.stages,self.reviewed,self.received={},{},[]
        self.open,self.review_ok,self.confirm_ok=True,True,True
    def guard(self):
        if not self.open:raise RuntimeError('closed')
    def stage_at(self,purpose,point):
        return self.stages.get((purpose,point['sink']))
    def review(self,purpose,point,stage):
        assert self.stage_at(purpose,point)==stage
        self.reviewed[point['sink']]=stage
        return self.review_ok
    def reconcile(self,old,row,result):
        assert old['sink']==row['parent']==result['includedBlock']
        txs=self.reviewed[old['parent']]['transactions']
        assert {t['verboseData']['transactionId'] for t in txs}==set(result['included'])
        assert not result['notIncluded'] and result['matchingSyncedPeers']==8
        self.received.append(result)
        return self.confirm_ok

class PairTest(unittest.TestCase):
    def setUp(self):
        p=self.p=passes.PassTest()
        self.addCleanup(p.doCleanups)
        p.setUp()
        self.x=p.fx
        self.x.after['deferredAwardProfile']=False
        self.start=time.monotonic()
        self.first = 1 if self._testMethodName in ('test_development_pair_without_capital_wait', 'test_first_final_without_handover') else 5
        single = self._testMethodName.startswith('test_single_')
        if single:
            self.first = 1
            class One(dict):
                def __missing__(self, key):
                    raise AssertionError('another Job was consulted')
            self.jobs = One({1:Worker(1,self.start)})
        else:
            self.jobs={g:Worker(g,self.start) for g in (self.first,self.first+1)}
        if self._testMethodName.startswith('test_lazy_'):
            self.bound=[]
            def bind(rounds,point):
                self.assertEqual(point,rounds.point)
                self.bound.append(point['sink'])
                return SimpleNamespace(jobs=tuple(self.jobs.values()))
            def at_cut(rounds,pt):
                if rounds.generation['startBlock']!=pt['parent']:raise ValueError('direct accepting child')
                return True
            self.owner=SimpleNamespace(generation=5,started=self.start,guard=lambda:True,bind=bind,at_cut=at_cut)
            self.c=pair.PaidSession(self.x.fleet,self.owner)
        elif single:
            self.c=pair.SingleJobCuts(self.x.fleet,self.jobs[1])
        else:
            self.c=pair.PairCuts(self.x.fleet,self.jobs.values())
        self.r=SimpleNamespace(point=p.row,predecessor=None)
        self.arm(self.first)
        self.x.fleet.check=self.guarded
        self.wires=[]
        self.pending=None
        self.serial=3
        self.allowed=time.monotonic()+10
        self.enterContext(patch.object(pair,'PROPAGATION_SECONDS',0))
        self.refs={}
    def guarded(self):
        if time.monotonic()>self.allowed:raise TimeoutError('test ceiling')
    def arm(self,g):
        key=('%02x'%g)*64
        self.r.generation=dict(generation=g,assignment=key)
        self.r.joint_assignment=key
        b=self.r.point['blue']
        self.r.proposal=dict(rounds={name:dict(vssAndFreezeBlue=[0]*5+[b+i],releaseFromDaa=100,deadlineExclusiveDaa=110) for name,i in [('EXEC',1),('PANEL',11),('ROLE',21)]})
        self.x.fleet.role_freeze_cut=(b+21,100)
    def tx(self,tag,raw=None,i=None):
        if i is None:
            self.serial+=1
            i=self.serial
        t=fx.transaction(i,tag=tag)
        if raw is not None:
            t['payload']=tag.encode().hex()+raw
            t['verboseData']=dict(hash=pair.carrier.transaction_hash(t),
                                     transactionId=pair.carrier.transaction_hash(t,identifier=True))
        return t
    def stage(self,g,kind):
        c=None if kind=='EXEC' else self.c.cuts[g]
        row=self.r.point
        extra={}
        if kind=='EXEC':
            txs=[self.tx(t) for t in ('TB1EXC01','FOW1MP01','TB1PAY01')]
            if isinstance(self.c, pair.SingleJobCuts):
                txs.extend(self.tx('TB1PAY01') for _ in range(2))
        elif kind=='PANEL':
            txs=[self.tx('TB1PNC01')]
            extra['common_panel_close']=c.exec_close
        else:
            if kind=='Original':
                self.refs[g]=('%02x'%g)*64+('%02x'%(g+2))*32+c.exec_close+('%016x'%(g-self.first))+('%02x'%(g+10))*64
                txs=[self.tx('TB1ORG01'),self.tx('MOE2REF2',self.refs[g]+'ff'),self.tx('FOW1PR01'),self.tx('G14SUP02')]
            else:
                terms=dict(claim=self.refs[g][:128],marker='e'*128,deadlineExclusive=99)
                txs=[self.tx(pair.CLOSE[kind]),self.tx('MOE2REF1',self.refs[g])]
                if kind=='G14':
                    txs.append(self.tx('G14LOT01'))
                    extra['g14_approval']=terms
                else:
                    txs.append(self.tx('TB1QFW01'))
                    extra['public_final']=terms
        self.jobs[g].stages[(kind,row['sink'])]=dict(genesis=self.x.after['genesis'],pinned_block=row['sink'],
                    source_parent=row['parent'],transactions=txs,**extra)
        return txs
    def step(self,body=(),*,others=(),actual=None,late=None,alter=None,delayed=None):
        old=self.r.point
        chosen=list(body)
        def pool(txs):
            for node in self.x.nodes:
                node.pool=[dict(transaction=t,fee=1,is_orphan=False) for t in txs]
        def proposal(point,paid=False):
            if delayed and not chosen and delayed[0] == 0:
                chosen.extend(self.stage(1,delayed[1]))
                pool(chosen)
            elif delayed and not chosen:
                delayed[0]-=1
            req=self.x.fleet.pending(point)
            if req and chosen:
                req['transactionId']=chosen[0]['verboseData']['transactionId']
            ids={t['verboseData']['transactionId']:t['verboseData']['hash'] for t in chosen}
            return (req,ids) if paid else req
        def tick(stop):
            self.wires.append(document(self.p.path))
            if late is not None and not chosen:
                chosen.extend(late())
                pool(chosen)
                self.assertTrue(stop())
                return
            self.assertFalse(stop())
            if not chosen:
                self.p.gate=passes.passes.EmptyPass(self.p.path,old)
            self.p.submit(chosen if actual is None else actual)
            pool([])
        pool([*body,*others])
        child,req=self.c.advance(self.p.directory,self.p.path,old,rounds=self.r,
                                 proposal=proposal,tick=tick,guard=self.guarded)
        self.r.point=child
        if self.pending:
            result=self.x.fleet.receipts(*self.pending,child)
            captured=dict(selected=old,block=self.x.blocks[old['sink']])
            rounds.accepted_records(captured,result,child,self.x.fleet.transaction)
            if alter:alter(result)
            self.c.accepted(old,child,result)
            self.last=(old,child,result)
        self.pending=(old,child,req) if req else None
        return child
    def run_to_panel(self,g):
        self.step(self.stage(g,'EXEC'))
        for panel in [False,True]:
            if panel:self.step(self.stage(g,'PANEL'))
            for _ in range(3):self.step()
            for tag in ('TB1SFR01','TB1REL03','TB1PCF01' if panel else 'TB1CRT01'):
                if tag=='TB1PCF01' and isinstance(self.c,pair.SingleJobCuts):
                    close=next(k for k,v in self.c.cuts[g].edges.items() if v[0]=='PANEL')
                    block=self.step([self.tx(tag,close+'ac'*64)])
                else:
                    self.step([self.tx(tag)])
            child=self.step()
            if panel and isinstance(self.c,pair.SingleJobCuts):
                self.c.observe_certificate(dict(selected=block,block=self.x.blocks[block['sink']]),self.last[2],child)
            if not panel:
                self.step(self.stage(g,'Original'))
                self.step()
        self.assertEqual(self.c.cuts[g].done,{'EXEC','Original','PANEL'})
    def role(self):
        for _ in range(2): self.step()
        self.step([self.tx('TB1CRF01')])
        for _ in range(3): self.step()
        for tag in ('TB1SFR01','TB1REL03','TB1CRA01','TB1KEY02','TB1KEY02','TB1KEY02','TB1KEY02','TB1HCR01','TB1CHO01'):
            self.step([self.tx(tag)])
        self.step()
    def opening(self):
        self.arm(5)
        pt=self.r.point
        self.r.generation.update(authority='e'*128,startBlock=pt['parent'],keysRegistered=4,
                                 stage='AwaitingRoleFreeze',signingAuthorized=False,
                                 execWindow=dict(freezeBlue=pt['blue']+1,releaseFromDaa=100,jointReadyBlock=None))
        self.r.committee=dict(currentGeneration=self.r.generation,selectedTip=pt['sink'],
                             selectedTipBlueScore=pt['blue'],nowDaa=pt['daa'])
    def test_selected_closes_require_native_due_even_across_blue_gaps(self):
        f, r = self.x.fleet, self.r
        f.edge_current = r.generation
        clock = dict(blue=r.point['blue']+7, daa=r.point['virtual'], due=False)
        r.selected_exec_clock = lambda pt: clock
        self.assertEqual(self.c._due(r,r.point), (None, []))
        clock['due'] = True
        self.assertEqual(self.c._due(r,r.point)[0], (5,'EXEC'))
        self.assertEqual(self.c.expected_clock, (clock['blue'],clock['daa']))
        cut = self.c.cuts[5]
        cut.attempted.add('EXEC')
        cut.done.add('EXEC')
        cut.exec_close = 'aa'*64
        r.selected_panel_clock = lambda pt,close: clock
        with self.assertRaisesRegex(ValueError, 'missing current Original'):
            self.c._due(r,r.point)
        clock['due'] = False
        self.assertEqual(self.c._due(r,r.point), (None, [(5,'Original')]))
        cut.attempted.add('Original')
        cut.done.add('Original')
        clock['due'] = True
        self.assertEqual(self.c._due(r,r.point)[0], (5,'PANEL'))
        f.edge_current = None
        f.after['tb1Generation'] = dict(rules=dict(edge_commitments={}))
        with self.assertRaisesRegex(ValueError, 'missing selected'):
            self.c._due(r,r.point)

    def test_edge_receipt_requires_accepted_child_and_original_due_clock(self):
        f, r = self.x.fleet, self.r
        self.enterContext(patch('testnet12_tb1_trial_edge.freeze_required', return_value=False))
        f.edge_current = r.generation
        key = r.generation['assignment']
        r.selected_exec_clock = lambda pt: dict(blue=pt['blue']+1, daa=pt['virtual'], due=True)
        block = self.step(self.stage(5,'EXEC'))
        read = self.c.verified_close
        with self.assertRaises(ValueError):
            read(5,'EXEC',block['sink'],key)
        self.step()
        self.assertEqual(read(5,'EXEC',block['sink'],key), (block['blue'],block['daa']))
        for args in ((6,'EXEC',key),(5,'PANEL',key),(5,'EXEC','ae'*64)):
            with self.assertRaises(ValueError):
                read(*args[:2],block['sink'],args[2])
        self.c.cuts[5].edges[block['sink']][2]['blue'] += 1
        with self.assertRaisesRegex(ValueError,'changed accepted'):
            read(5,'EXEC',block['sink'],key)

    def test_fixed_blue_receipt_cannot_substitute_for_a_native_edge(self):
        block = self.step(self.stage(5,'EXEC'))
        self.step()
        with self.assertRaisesRegex(ValueError, 'unverified native'):
            self.c.verified_close(5,'EXEC',block['sink'],self.r.generation['assignment'])

    def test_lazy_start_after_accepted_open(self):
        self.arm(4)
        self.step([self.tx('TB1CHO01')])
        self.arm(5)
        self.r.predecessor={'generation':4}
        self.step()
        self.assertFalse(self.bound)
        self.r.predecessor=None
        self.opening()
        sink=self.r.point['sink']
        self.step(self.stage(5,'EXEC'))
        self.step()
        self.assertEqual(self.bound,[sink])
        self.assertEqual([len(j.received) for j in self.jobs.values()],[1,0])
    def test_lazy_invalid_open(self):
        self.opening()
        self.r.generation['startBlock']='8'*128
        with self.assertRaisesRegex(ValueError,'direct accepting'):self.step()
        self.assertFalse(self.bound or self.wires)
    def test_lazy_no_budget_reset(self):
        self.opening()
        self.owner.started=time.monotonic()
        with self.assertRaisesRegex(ValueError,'changed paid start'):self.step()
        self.assertFalse(self.bound or self.wires)
    def test_lazy_missed_open(self):
        self.arm(6)
        with self.assertRaisesRegex(ValueError,'missed initial'):self.step()
        self.assertFalse(self.bound or self.wires)
    def test_lazy_supervisor_refusal_before_open(self):
        self.arm(4)
        self.owner.guard=lambda:False
        with self.assertRaisesRegex(ValueError,'supervisor refused'):self.step()
        self.assertFalse(self.bound or self.wires)
    def test_both_primaries_rejected(self):
        self.run_to_panel(5)
        self.arm(6)
        with self.assertRaisesRegex(ValueError,'competing paid'):
            self.step(self.stage(5,'G14')+self.stage(6,'EXEC'))
        self.assertFalse(self.jobs[6].received)
    def test_paid_plus_role_key_cannot_downgrade(self):
        with self.assertRaisesRegex(ValueError,'key choice'):
            self.step(self.stage(5,'EXEC'),others=[self.tx('TB1KEY02')])
        self.assertFalse(self.wires)
    def certificate_child(self, tag='TB1CRT01', close=None, *, confirm=True):
        if tag=='TB1CRT01':
            self.step(self.stage(1,'EXEC'))
            self.step()
            close = close or self.c.cuts[1].exec_close
        block=self.step([self.tx(tag,close+'ac'*64)])
        self.assertFalse(self.c.waits)
        child=self.step()
        args=(dict(selected=block,block=self.x.blocks[block['sink']]),self.last[2],child)
        if confirm:
            self.c.observe_certificate(*args)
        return args

    def test_single_initial_publication_uses_depth_and_parent_clock(self):
        self.c.initial_window=True
        cut=self.c.cuts[1]
        cut.assignment=self.r.generation['assignment']
        for name, purpose, blue, daa, start, end in (
                ('EXEC','Original',551,275,277,284),('PANEL','G14',568,283,285,293)):
            self.r.proposal['rounds'][name]=dict(vssAndFreezeBlue=[0]*5+[blue],
                                                 releaseFromDaa=start,deadlineExclusiveDaa=end)
            cut.edges[name]=(name,{},dict(blue=blue,daa=daa),None)
            cut.done.add(name)
            def eligible(**changes):
                row=dict(blue=blue+4,daa=start,virtual=start,transactions=1)
                return self.c.worker_window([(1,purpose)],dict(row,**changes),self.r)
            self.assertIsNone(eligible(blue=blue+2))
            self.assertIsNone(eligible(daa=start-1))
            self.assertIsNone(eligible(transactions=2))
            window=eligible()
            self.assertEqual(window[0],name+' publication')
            self.assertEqual(eligible(blue=blue+8,daa=start+1,virtual=start+2),window)
            self.assertIsNone(eligible(virtual=end,transactions=2))
            with self.assertRaisesRegex(ValueError,'publication expired'):
                eligible(virtual=end)
            self.c.waits[purpose]=self.c.end
            self.assertEqual(eligible(),(purpose,self.c.end))

    def test_single_publication_missing_stops_without_advancing(self):
        close=self.step(self.stage(1,'EXEC'))
        self.step()
        self.step()
        point=self.step()
        self.c.initial_window=True
        self.r.generation['execWindow']=dict(jointReadyBlock='ab'*64)
        self.r.joint_block='ab'*64
        self.r.proposal['rounds']['EXEC']['releaseFromDaa']=point['daa']
        self.assertGreater(point['daa'],close['daa'])
        issued=len(self.wires)
        with patch.object(pair,'WORKER_SECONDS',0):
            with self.assertRaisesRegex(TimeoutError,'EXEC publication'):
                self.step()
        self.assertEqual(len(self.wires),issued)

    def test_single_slow_original_holds_only_empty_permit(self):
        self.certificate_child()
        old=self.r.point
        issued=len(self.wires)
        with patch.object(pair.time,'sleep',lambda _:None):
            child=self.step(delayed=[4,'Original'])
        self.assertEqual(len(self.wires),issued+1)
        self.assertEqual(child['parent'],old['sink'])
        self.assertGreater(child['transactions'],1)
        self.step()
        self.assertIn('Original',self.c.cuts[1].done)

    def test_single_no_output_expires_without_permit(self):
        with patch.object(pair,'WORKER_SECONDS',0):
            self.certificate_child()
        issued=len(self.wires)
        with self.assertRaisesRegex(TimeoutError,'Original'):
            self.step()
        self.assertTrue(self.c.failed)
        self.assertEqual(len(self.wires),issued)

    def test_single_foreign_certificate_does_not_hold(self):
        self.certificate_child(close='cd'*64)
        self.assertFalse(self.c.waits)
        self.assertEqual(self.step()['transactions'],1)

    def test_single_forged_certificate_child_rejected(self):
        body,result,child=self.certificate_child(confirm=False)
        with self.assertRaises(ValueError):
            self.c.observe_certificate(body,result,dict(child,sink='ab'*64))
        self.assertFalse(self.c.waits)

    def test_single_service_before_timeout_no_renewal(self):
        args=self.certificate_child()
        end=self.c.waits['Original']
        self.step([self.tx('TB1REL03')])
        self.assertEqual(self.c.waits['Original'],end)
        with self.assertRaisesRegex(ValueError,'repeated worker'):
            self.c.observe_certificate(*args)

    def test_single_changed_parent_aborts_before_empty(self):
        self.certificate_child()
        issued=len(self.wires)
        def move(_):
            self.x.fleet.fleet=lambda **kw:dict(self.r.point,sink='aa'*64)
        with patch.object(pair.time,'sleep',move):
            with self.assertRaisesRegex(ValueError,'paid parent moved'):
                self.step()
        self.assertEqual(len(self.wires),issued)

    def test_single_guard_checked_while_computing(self):
        self.certificate_child()
        issued=len(self.wires)
        with patch.object(pair.time,'sleep',lambda _:setattr(self.jobs[1],'open',False)):
            with self.assertRaisesRegex(RuntimeError,'closed'):
                self.step()
        self.assertEqual(len(self.wires),issued)

    def test_single_delayed_replay_and_final_keep_role(self):
        self.run_to_panel(1)
        self.assertIn('G14',self.c.waits)
        with patch.object(pair.time,'sleep',lambda _:None):
            self.step(delayed=[2,'G14'])
            self.step()
            self.step([self.tx('TB1CRF01')])
            self.step(delayed=[2,'Final'])
            self.assertFalse(self.c.complete)
            self.step()
        self.assertTrue(self.c.complete)

    def test_single_accepts_only_after_final_child(self):
        self.run_to_panel(1)
        self.step(self.stage(1,'G14'))
        self.step()
        self.step([self.tx('TB1CRF01')])
        self.step(self.stage(1,'Final'))
        self.assertFalse(self.c.complete)
        self.assertIsNone(self.c.first_final_receipt)
        child = self.step()
        self.assertTrue(self.c.complete)
        self.assertEqual(set(self.c.jobs),{1})
        self.assertEqual(self.c.first_final_receipt['acceptingBlock'],child['sink'])
        self.assertEqual(self.c.first_final_receipt['claim'],self.refs[1][:128])
        self.assertFalse(self.c.first_final_receipt['publicFinalVerified'])

    def test_single_saved_receipts_use_the_accepted_child_for_each_stage(self):
        from testnet12_tb1_edge_worker import receipts as proof
        from testnet12_mad2_payments import retained, canonical
        from testnet12_tb1_edge_worker.scope import ONE
        gen = self.x.fleet.after['genesis']
        approved = 'f'*64
        owner = SimpleNamespace(candidate=dict(genesis=gen,approvedPlanSha256=approved), accepted=[{}])
        session = SimpleNamespace(pair=self.c, owner=owner, shape=ONE)
        accept = self.c.accepted
        selected = {}
        root = self.p.directory
        def save(block,child,receipt):
            accept(block,child,receipt)
            block_id = block['sink']
            if block_id in self.c.settled:
                selected[block_id] = child['sink']
                name = self.c.cuts[1].edges[block_id][0]
                owner.accepted[0][name] = block_id
                retained(root/f"receipts-{block['blue']}.json",canonical(receipt))
                retained(root/f"body-{block['blue']}.json",canonical(dict(
                    selected=block,block=self.x.blocks[block_id])))
                proof.capture(root,session,block,child,receipt)
                path = root/f'first-job-{name}.json'
                status = proof.replay(path,session.checkpoint_sha,genesis=gen,plan_sha=approved,selected=selected)
                self.assertEqual(status['observed'],name)
                if name == 'G14':
                    from hashlib import sha256
                    for defect in ('missing', 'count', 'root', 'alias', 'claim', 'body'):
                        record = document(path)
                        step = record['steps'][-1]
                        mapping = dict(selected)
                        def body(blue):
                            packet = document(root/f'body-{blue}.json')
                            if defect == 'body' and blue == step['blue']:
                                packet['block']['transactions'][1]['payload'] += 'ff'
                            return packet
                        batch = document(root/f"receipts-{block['blue']}.json")
                        change = batch['transactions'][0]['receipt']
                        if defect == 'missing':
                            step['members'].popitem()
                        elif defect == 'claim':
                            record['claim'] = '77'*64
                        elif defect == 'count':
                            change['acceptedCount'] = 1
                        elif defect == 'root':
                            change['acceptedRoot'] = 'ee'*64
                        elif defect == 'alias':
                            step['child'] = mapping[block_id] = record['steps'][0]['child']
                            for item in batch['transactions']:
                                item['receipt']['acceptingBlock'] = step['child']
                        step['receiptSha256'] = sha256(canonical(batch)).hexdigest()
                        def receipt_at(blue):
                            return batch if blue == step['blue'] else document(root/f'receipts-{blue}.json')
                        with self.subTest(defect=defect), self.assertRaises(ValueError):
                            proof.verify(record,receipt_at,body=body,genesis=gen,plan_sha=approved,selected=mapping)
                self.assertFalse(status['signingAuthorized'] or status['publicFinalVerified'])
                with self.assertRaisesRegex(ValueError,'forked'):
                    proof.replay(path,session.checkpoint_sha,genesis=gen,plan_sha=approved,
                                 selected={**selected,block_id:'0'*128})
        self.c.accepted=save
        self.run_to_panel(1)
        self.step(self.stage(1,'G14'))
        self.step()
        self.step([self.tx('TB1CRF01')])
        self.step(self.stage(1,'Final'))
        self.assertEqual(len(selected),4)
        self.step()
        self.assertEqual(list(owner.accepted[0]),list(proof.STAGES))
        self.assertEqual(len(selected),5)

    def test_single_missing_reconciliation_stops_before_final(self):
        self.run_to_panel(1)
        self.step(self.stage(1,'G14'))
        self.jobs[1].confirm_ok=False
        with self.assertRaisesRegex(ValueError,'accounting'):
            self.step()
        self.assertTrue(self.c.failed)
        self.assertFalse(self.c.complete)
        self.assertIsNone(self.c.first_final_receipt)

    def test_single_no_downgrade_of_pair_authority(self):
        owner=SimpleNamespace(plan=dict(jobs=[dict(slot=0),dict(slot=1)]),generation=1,started=self.start)
        with self.assertRaisesRegex(ValueError,'separately authorized'):
            pair.SingleJobSession(self.x.fleet,owner)
        with self.assertRaises(ValueError):
            pair.PairCuts(self.x.fleet,self.jobs.values())

    def test_first_final_without_handover(self):
        # Synthetic funded worker only. The ROLE singleton keeps its original slot.
        self.run_to_panel(1)
        self.step(self.stage(1,'G14'))
        self.step()
        self.step([self.tx('TB1CRF01')])
        self.step(self.stage(1,'Final'))
        self.assertIsNone(self.c.first_final_receipt)
        child = self.step()
        event = self.c.first_final_receipt
        self.assertEqual(event['generation'], 1)
        self.assertEqual(event['claim'], self.refs[1][:128])
        self.assertEqual(event['acceptingBlock'], child['sink'])
        self.assertEqual(set(event['stages']), pair.CLOSE.keys())
        self.assertFalse(event['publicFinalVerified'])
        self.assertFalse(self.c.cuts[2].done or self.c.complete)
        self.assertEqual(self.r.generation['generation'], 1)

    def test_development_pair_without_capital_wait(self):
        # Synthetic funded jobs only. No key, live committee or network Final.
        self.assertEqual(tuple(self.jobs),(1,2))
        self.exercise_pair()

    def test_full_pair_late_g5_and_role(self):
        self.assertEqual(tuple(self.jobs),(5,6))
        self.exercise_pair()

    def exercise_pair(self):
        first,second = self.jobs
        self.run_to_panel(first)
        self.role()
        self.arm(second)
        self.run_to_panel(second)
        self.assertNotIn('Final',self.c.cuts[first].done)
        self.step(self.stage(second,'G14')+[self.tx('TB1VSP03')])
        self.step()
        self.assertEqual((len(self.jobs[first].received),len(self.jobs[second].received)),(3,4))
        self.step([self.tx('TB1CRF01')])
        self.step(late=lambda:self.stage(first,'G14'))
        self.assertIn('revocableCoinbaseOnlySink',self.wires[-2])
        self.assertIn('transactionId',self.wires[-1])
        self.step()
        self.step(self.stage(second,'Final'))
        self.step()
        self.assertTrue(self.c.cuts[second].complete and not self.c.complete)
        self.assertEqual(self.c.first_final_receipt['generation'], second)
        for tag in ('TB1SFR01','TB1REL03','TB1CRA01','TB1KEY02','TB1KEY02','TB1KEY02','TB1KEY02','TB1HCR01','TB1CHO01'):
            self.step([self.tx(tag)])
        self.step()
        self.arm(second+1)
        self.step(self.stage(first,'Final'))
        self.step()
        self.assertTrue(self.c.complete)
        self.assertEqual(self.c.first_final_receipt['generation'], second)
        self.assertEqual([len(j.received) for j in self.jobs.values()],[5,5])
    def test_overlapping_jobs_select_only_current_exact(self):
        self.run_to_panel(5)
        self.role()
        self.arm(6)
        late=self.stage(5,'G14')
        self.step(self.stage(6,'EXEC'),others=late)
        self.step()
        self.assertNotIn('G14',self.c.cuts[5].attempted)
        self.assertIn('EXEC',self.c.cuts[6].done)
        with self.assertRaisesRegex(ValueError,'another parent'):
            self.step(late)
    def test_reused_input_across_generations(self):
        self.run_to_panel(5)
        self.arm(6)
        batch=self.stage(6,'EXEC')
        batch[1]=self.tx('FOW1MP01',i=4)
        with self.assertRaisesRegex(ValueError,'fee source'):self.step(batch)
    def test_only_actual_role_accepted_on_mixed_pool(self):
        self.run_to_panel(5)
        self.step()
        self.step()
        self.step([self.tx('TB1CRF01')],others=self.stage(5,'G14'))
        self.step()
        self.assertEqual(len(self.jobs[5].received),3)
    def test_partial_or_singleton_rejected_before_permit(self):
        with self.assertRaisesRegex(ValueError,'singleton'):self.step(self.stage(5,'EXEC')+[self.tx('TB1SFR01')])
        self.assertFalse(self.wires)
    def test_partial_actual_seals_trial(self):
        group=self.stage(5,'EXEC')
        with self.assertRaisesRegex(ValueError,'partial'):self.step(group,actual=group[:1])
        with self.assertRaisesRegex(ValueError,'sealed'):self.step()
        self.assertEqual(len(self.wires),1)
    def test_refuse_repeated_acceptance(self):
        self.step(self.stage(5,'EXEC'))
        self.step()
        with self.assertRaisesRegex(ValueError,'repeated'):self.c.accepted(*self.last)
        self.assertEqual(len(self.jobs[5].received),1)
    def test_other_worker_cannot_review(self):
        self.jobs[5].review_ok=False
        with self.assertRaisesRegex(ValueError,'review'):self.step(self.stage(5,'EXEC'))
        self.assertFalse(self.jobs[6].reviewed)
        self.assertFalse(self.wires)
    def test_failed_reconciliation_seals(self):
        self.jobs[5].confirm_ok=False
        self.step(self.stage(5,'EXEC'))
        with self.assertRaisesRegex(ValueError,'accounting'):self.step()
        self.assertFalse(self.c.cuts[5].done)
    def test_direct_child_requires_all_eight(self):
        self.step(self.stage(5,'EXEC'))
        with self.assertRaisesRegex(ValueError,'peer count'):self.step(alter=lambda x:x.update(matchingSyncedPeers=7))
        self.assertFalse(self.jobs[5].received)
    def test_guard_limits(self):
        self.c.end=time.monotonic()
        with self.assertRaisesRegex(ValueError,'exhausted'):self.step()
    def test_no_generation_rebinding(self):
        self.step(self.stage(5,'EXEC'))
        self.r.generation['assignment']='d'*128
        with self.assertRaisesRegex(ValueError,'assignment'):self.step()
    def test_first_job_cannot_authorize_second(self):
        self.arm(6)
        self.stage(5,'EXEC')
        with self.assertRaisesRegex(TimeoutError,'required worker'):self.step()
        self.assertFalse(self.wires)
