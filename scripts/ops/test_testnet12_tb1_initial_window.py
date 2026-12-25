"""MSKPDV09 initial paid observation. No grants or live processes."""
from copy import deepcopy
from hashlib import sha256
from types import SimpleNamespace as NS
from unittest import TestCase
import test_testnet12_tb1_edge_model_gate as fixture
from testnet12_tb1_edge_worker import first_window as first, paid_supervisor
from testnet12_tb1_first_exec import generation_bytes, EXEC_PRICE


class InitialWindow(TestCase):
    def setUp(self):
        n = self.native = deepcopy(fixture.PROFILE)
        n['build']['privateIntegrationConfig'] = True
        n['deferredAwardProfile'] = False
        n['deferredListing'] = dict(model=fixture.MODEL,artifact=fixture.gate.INVENTORY)
        meta = n['tb1Generation']
        meta['rules'].update(restart={'from':1}, edge_commitments=['01'*64,'02'*64,'03'*64], follow_plan='test')
        meta['firstExecV4Daa'] = 142
        meta['inputSha256'] = sha256(generation_bytes(meta)).hexdigest()
        h=fixture.h
        self.g=dict(generation=1,assignment=h(1),authority=h(2),roleRound=h(3),startBlock=h(4),
                    execWindow=dict(jointReadyBlock=None,freezeBlue=551,releaseFromDaa=277),
                    stage='AwaitingRoleFreeze',keysRegistered=4,signingAuthorized=False,roleDeadlineExclusiveDaa=457)
        self.view=dict(network='devnet-1',currentGeneration=self.g,initialRecovery=dict(generation=1,
                       state='authorized',assignment=h(1),authorizationBlock=h(4),stableAnchor=h(5),suite=h(6)))
        self.proposal=dict(stableAnchor=h(5),suite=h(6),validFromDaa=141,serviceFromDaa=157,
                           serviceUntilExclusive=457,evidenceUntilExclusive=601,rounds={})
        for purpose,lo,hi,b in (('EXEC',277,284,551),('PANEL',285,293,568),('ROLE',425,457,846)):
            self.proposal['rounds'][purpose]=dict(releaseFromDaa=lo,deadlineExclusiveDaa=hi,
                                                  vssAndFreezeBlue=[0]*5+[b])
        self.point(525)

    def point(self,b):
        self.p=fixture.point(b)
        self.view.update(selectedTip=self.p['sink'],selectedTipBlueScore=b,nowDaa=self.p['daa'])

    def allocations(self,ready=True):
        model=fixture.MODEL
        row=dict(model=model, status='reserved' if ready else 'waitingForJointReady', budgetReady=ready,
                 rewardSompi=EXEC_PRICE,fundedSompi=EXEC_PRICE,expiresExclusiveEpoch=2 if ready else None,
                 requiresSignedQuoteAndServiceChecks=True)
        pool=dict(epoch=0,count=1,models=[row],standbySompi=0,refundedSompi=0,truncated=False,planned=[],
                  ordinaryAccruedSompi=100,deductedSompi=EXEC_PRICE)
        reply=dict(kind='palwModelAllocation',nowDaa=self.p['daa']+1,tipBlock=self.p['sink'],engine=True,
                   epoch=dict(index=0,accruedSompi=EXEC_PRICE+100),allocationRollPending=False,
                   firstExecPool=pool,models=[],modelCount=0,truncated=False)
        return [deepcopy(reply) for _ in range(8)]

    def test_reserved_model_before_promotion(self):
        source,history=fixture.setup()
        history['blocks']=history['blocks'][:-2]
        history['acceptedTransactionIds']=history['acceptedTransactionIds'][:-2]
        fixture.append(history,524)
        fixture.append(history,525)
        report,pin=fixture.fixture_report()
        plan=dict(fixture.PLAN,observation=first.MODE,jobs=[dict(watchWindow=dict(latestExecCloseDaa=276))])
        gate=fixture.gate.EarlyModel(funded_point=fixture.point(308),native=self.native,plan=plan,
            peers=fixture.PEERS,opening=fixture.OPEN,report=report,report_pin=pin,
            minimum=dict(weight=2,availableSompi=20,availableBlockUnits=4))
        for name in ('records','authority','marker','deadline'):
            setattr(gate,name,deepcopy(getattr(source,name)))
        views=fixture.views(self.p,5)
        for v,row in zip(views.values(),self.allocations(),strict=True):
            v['allocation']=row
        result=gate.effective(self.p,history,views)
        self.assertEqual(result['capital']['effective'],[])
        self.assertEqual(len(result['first_allocations']),8)
        with self.assertRaises(ValueError):
            source.effective(self.p,history,views)
        for v in views.values():
            v['capital']['pendingPromotionDaa']=1449
        with self.assertRaises(ValueError):
            gate.effective(self.p,history,views)

    def test_all_observers_and_actual_budget(self):
        read=lambda rows:first.check_budget(self.native,self.p,rows,fixture.MODEL)
        rows=self.allocations()
        self.assertTrue(read(rows)['budgetReady'])
        for bad in (rows[:-1], self.allocations(False), rows[:-1]+[dict(rows[0],tipBlock=fixture.h(13))]):
            with self.assertRaises(ValueError):
                read(bad)
        self.point(554)
        with self.assertRaises(ValueError):
            read(self.allocations())

    def test_recovery_cannot_be_replaced(self):
        check=lambda:first.initial(self.native,self.view,self.proposal,self.p)
        self.assertIsNone(check())
        for data,key,value in ((self.g,'generation',2),(self.g,'keysRegistered',3),
                 (self.view['initialRecovery'],'authorizationBlock',fixture.h(33)),
                 (self.proposal['rounds']['EXEC'],'releaseFromDaa',278),
                 (self.proposal['rounds']['PANEL'],'deadlineExclusiveDaa',294),
                 (self.native,'network','testnet-12')):
            old=data[key]
            data[key]=value
            with self.assertRaises(ValueError):
                check()
            data[key]=old
        self.point(551)
        with self.assertRaises(ValueError):
            check()

    def test_fresh_joint_is_required_and_only_direct_child_can_bind(self):
        owner=object.__new__(paid_supervisor.Supervisor)
        owner.generation=1
        owner.failed=owner.bound=False
        owner.guard=lambda:True
        owner.candidate=dict(genesis=self.native['genesis'])
        fleet=NS(after=self.native,ids=fixture.PEERS,epochs=[0]*8,fleet=lambda synced:self.p)
        rounds=NS(fleet=fleet,committee=self.view,proposal=self.proposal,predecessor=None,generation=self.g)
        def advance(b):
            self.point(b)
            rounds.point=self.p
            return owner.at_cut(rounds,self.p)
        self.assertFalse(advance(523))
        rounds.joint_assignment=rounds.joint_block=None
        self.g['execWindow']['jointReadyBlock']=fixture.h(524)
        self.assertFalse(advance(524))
        self.assertFalse(hasattr(owner,'first_child'))
        rounds.joint_assignment=self.g['assignment']
        rounds.joint_block=self.g['execWindow']['jointReadyBlock']=fixture.h(524)
        self.assertTrue(advance(525))
        with self.assertRaises(ValueError):
            advance(526)
        self.assertTrue(owner.failed)

    def test_inspector_rechecks_the_approved_window_before_and_after_cli(self):
        from unittest.mock import patch
        from testnet12_tb1_edge_worker import paid_runtime as rt
        q = object.__new__(rt.Runtime)
        q.role, q.native, q.point, q.peers = True, self.native, self.p, list(fixture.PEERS)
        self.g['execWindow']['jointReadyBlock'] = fixture.h(524)
        fleet = NS(after=self.native, ids=q.peers, epochs=[0]*8, fleet=lambda synced:self.p)
        rounds = NS(point=self.p, fleet=fleet, committee=self.view, proposal=self.proposal,
                    predecessor=None, generation=self.g)
        q.owner = NS(rounds=rounds, driver=lambda:None, bound=False, count=0, guard=lambda:True)
        q.started, q.root, q.env = 1, None, {}
        q.approved_plan = dict(fixture.PLAN, observation=first.MODE)
        with patch.object(rt.w.launch, '_preflight_output', return_value=b'checked') as cli:
            self.assertEqual(q._inspect([]), b'checked')
            def changed(*args, **kwargs):
                fleet.epochs[-1] += 1
                return b'stale'
            cli.side_effect = changed
            with self.assertRaises(ValueError):
                q._inspect([])
            fleet.epochs[-1] = 0
            q.approved_plan = fixture.PLAN
            with self.assertRaises(ValueError):
                q._inspect([])
            self.assertEqual(cli.call_count, 2)

    def test_default_scope_stays_ordinary(self):
        self.assertFalse(first.enabled(fixture.PLAN))
        with self.assertRaises(ValueError):
            first.enabled(dict(fixture.PLAN,observation='public'))

    def test_one_job_never_looks_up_the_second_horizon(self):
        import time
        from unittest.mock import Mock
        from testnet12_tb1_edge_drive import EdgeDrive
        from testnet12_tb1_trial_pair import SingleJobSession
        def status(i):
            self.assertEqual(i,0,'looked up another Job')
            return NS(status='receipt-clock-fits')
        for generation in (1,5):
            owner=NS(generation=generation,started=time.monotonic(),plan={'jobs':[{'slot':0}]})
            if generation==1:
                owner.plan['observation']=first.MODE
            drive=object.__new__(EdgeDrive)
            drive.guard=Mock()
            drive.rounds=NS(generation=dict(generation=generation),point=self.p,committee=self.view)
            drive.pending=None
            drive.cuts=SingleJobSession(None,owner)
            drive.cuts.pair=NS(first_final_receipt={'generation':generation},complete=True)
            drive.horizon=NS(status=status)
            drive.balances=NS(owners=object())
            drive.finish=Mock()
            drive.result={'sessionComplete':False}
            result=drive.run(prep=NS(role_owners=drive.balances.owners),stack=None,tick=None,pace=None,room=None,
                             deadline=time.monotonic()+30,outer_guard=None,horizon_factory=None)
            self.assertFalse(result['sessionComplete'])
            drive.finish.assert_called_once_with(drive.cuts,self.p,self.view)

    def test_first_receipt_stops_only_its_own_observation(self):
        import time
        from unittest.mock import Mock
        from testnet12_tb1_edge_drive import EdgeDrive
        for status in ('blocked','receipt-clock-fits'):
            drive=object.__new__(EdgeDrive)
            drive.guard=Mock()
            drive.rounds=NS(generation=self.g,point=self.p,committee=self.view)
            drive.pending=None
            drive.cuts=NS(initial_window=True,pair=NS(first_final_receipt={'generation':1}),complete=False)
            drive.horizon=NS(status=lambda i:NS(status=status if i==0 else 'unregistered'))
            drive.balances=NS(owners=object())
            drive.finish=Mock()
            drive.finished=False
            drive.result={'sessionComplete':False}
            def run():
                return drive.run(prep=NS(role_owners=drive.balances.owners),stack=None,tick=None,pace=None,room=None,
                                 deadline=time.monotonic()+30,outer_guard=None,horizon_factory=None)
            if status=='blocked':
                with self.assertRaises(ValueError):
                    run()
                drive.finish.assert_not_called()
            else:
                self.assertFalse(run()['sessionComplete'])
                drive.finish.assert_called_once_with(drive.cuts,self.p,self.view)

    def test_first_exec_cut_requires_same_allocation_on_all_eight(self):
        from testnet12_tb1_trial_pair import PairCuts
        self.point(550)
        self.g['execWindow']['jointReadyBlock']=fixture.h(524)
        rows=self.allocations()
        fleet=NS(ids=fixture.PEERS,after=self.native,fleet=lambda synced:self.p,epochs=[0]*8,
                 _all=lambda f:rows,edge_current=None)
        rounds=NS(point=self.p,proposal=self.proposal,generation=self.g,joint_block=fixture.h(524),
                  predecessor=None,joint_assignment=self.g['assignment'])
        pair=object.__new__(PairCuts)
        pair.f=fleet
        pair.initial_window=True
        pair.cuts={1:NS(assignment=None,attempted=set(),done=set())}
        pair.last_generation=0
        self.assertEqual(pair._due(rounds,self.p),((1,'EXEC'),[(1,'EXEC')]))
        self.assertEqual(pair.expected_clock,(551,275))
        rows[-1]['tipBlock']=fixture.h(100)
        with self.assertRaises(ValueError):
            pair._due(rounds,self.p)

        self.g['generation']=2
        with self.assertRaisesRegex(ValueError,'cannot start a successor'):
            pair._due(rounds,self.p)


class ProviderWindows(TestCase):
    def test_provider_uses_original_panel_releases(self):
        from testnet12_tb1_edge_worker.paid_provider import _provider_window
        def run(initial, a, b, now=263):
            roles = [dict(window=dict(panelReleaseDaa=t)) for t in (a,b)]
            plan = dict(jobs=[dict(watchWindow=r['window']) for r in roles])
            if initial:
                plan['observation'] = first.MODE
            entries = []
            for i,r in enumerate(roles):
                entries.append(dict(watch_until_daa=_provider_window(plan,r,i,now,entries)))
        run(True,285,619)
        run(False,1567,1883)
        for args in [(True,285,601),(True,286,619),(True,285,619,285),(False,1567,1901)]:
            with self.assertRaises(ValueError):
                run(*args)
