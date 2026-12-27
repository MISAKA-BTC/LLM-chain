"""Process lifecycle tests. Only inert local Python children, no nodes, keys or payments."""
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace as NS
import os
import subprocess
import sys
import time
import unittest
from unittest.mock import patch

from devnet_verification import create
from testnet12_tb1_edge_worker import paired_parent as parent
from testnet12_tb1_edge_worker.paired_parent import PAIR, PAIRED, encode, digest, runtime
from testnet12_tb1_trial_progress import document, issue_once
from testnet12_tb1_trial_limits import _profile


def key(n):
    return f'{n:0128x}'


class Driver(unittest.TestCase):
    def setUp(self):
        self.root=root=Path(self.enterContext(TemporaryDirectory())).resolve()
        self.enterContext(patch.dict(os.environ,RETRY_SCOPE=PAIRED))
        self.enterContext(patch.object(runtime,'SETUP_SECONDS',3000))
        self.start=start=time.monotonic()
        self.hb=self.spawn()
        logs=root/'runtime'
        path=logs/'drive'
        path.mkdir(parents=True,mode=0o700)
        self.point=point=dict(sink=key(70),daa=2050,blue=4100)
        self.view=view=dict(currentGeneration=dict(generation=7),selectedTip=point['sink'],nowDaa=2050,
                            selectedTipBlueScore=4100)
        self.genesis,self.commit=key(98),'e'*40
        peers=[key(n) for n in range(71,79)]
        fleet=NS(ids=peers,epochs=[0]*8,source_turns=True,fleet=lambda synced:point,
                 after=dict(genesis=self.genesis,build=dict(sourceCommit=self.commit)))
        rounds=NS(fleet=fleet,point=point,committee=view,generation=view['currentGeneration'])
        self.drive=NS(root=root,path=path,permit=root/'run/heartbeat-permit.json',
                      rounds=rounds,fleet=fleet,finished=True,failed=False)
        self.watch=NS(root=root,guard=lambda:True,authority=NS(started=start,check_setup=lambda:True))
        self.ledger=root/'verification.json'
        plan=create('fixture')
        for row in plan['cases']:
            row['plan']=row['criterion']
        plan['profile']=encode(dict(native=self.commit,genesis=self.genesis,DB=str(root),
                                    jobs=2,maxRequests=3,limits=[3000,7200,45,5554025])).decode()
        issue_once(self.ledger,plan)
        binding=parent.verification_binding(self.ledger,root,self.genesis,self.commit)
        report=encode(dict(peers=peers))
        runtime.exclusive(logs/'observer-report.json',report)
        self.active=active=dict(verification=binding,sourceTurns=True,pids=list(range(200001,200009)),
                                peers=peers,verified=digest(report),end=start+7200)
        runtime.exclusive(logs/'active.json',encode(active))
        reg=dict(started=start,driveDeadline=start+7155,stopDeadline=start+7200,driver='a'*64,pid=os.getpid(),
                 heartbeat=self.hb.pid,source=self.commit,genesis=self.genesis,initial=point,peers=peers,
                 active=digest(encode(active)),verified=active['verified'])
        runtime.exclusive(path/'paid-drive-start.json',encode(reg))
        self.controller=parent.Parent(self.drive,self.hb,self.watch,start+7155,lambda:True,active)
        self.jobs()

    def spawn(self):
        proc=subprocess.Popen([sys.executable,'-B','-c','import time; time.sleep(60)'],
                              stdin=subprocess.DEVNULL,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,
                              start_new_session=True)
        def cleanup():
            if proc.poll() is None:
                proc.kill()
            proc.wait(timeout=5)
        self.addCleanup(cleanup)
        return proc

    def jobs(self):
        fleet=self.drive.fleet
        jobs,cuts,awards={},{},{}
        for n in (5,6):
            stages={stage:key(10*n+i) for i,stage in enumerate(parent.CLOSE)}
            jobs[n]=NS(started=self.start,generation=n,assignment=key(120+n),done=stages,pending=None,
                       reviewed={},job_ref=bytes.fromhex(key(n)))
            cuts[n]=NS(complete=True,assignment=jobs[n].assignment,edges={k:(s,) for s,k in stages.items()})
            awards[n]=dict(claim=key(n),final=stages['Final'],receipt=dict(block=key(100+n)))
        owner=NS(generation=5,started=self.start,guard=lambda:True,bound=True,shape=PAIR,
                 observer=NS(jobs=list(jobs.values()),continuous=True,guard=lambda:True),
                 rounds=self.drive.rounds,accepted=[j.done for j in jobs.values()],
                 awards={i:key(i+105) for i in range(2)},count=2,requests=lambda:2,
                 total=dict(worker=1,provider=2),failed=False)
        self.session=self.drive.cuts=parent.PaidSession(fleet,owner)
        pair=object.__new__(parent.PairCuts)
        pair.f,pair.jobs,pair.cuts,pair.awards=fleet,jobs,cuts,awards
        pair.failed,pair.pending,pair.source=False,{},None
        pair.settled=set().union(*(c.edges for c in cuts.values()))
        pair.end=self.start+7155
        pair.first_final_receipt=dict(generation=5,claim=key(5),assignment=jobs[5].assignment,
             scope='isolatedSelectedReceipt',publicFinalVerified=False,matchingSyncedPeers=8,
             stages=jobs[5].done,includedBlock=jobs[5].done['Final'],acceptingBlock=key(110),acceptingDaa=1600)
        pair.terminal_accounting=[dict(claim=key(n),selected=self.point["sink"]) for n in (5,6)]
        self.session.pair=pair
        issue_once(self.drive.path/'paired-awards.json',dict(selected=self.point,requests=2,fees=owner.total,
                   jobs=list(awards.values()),terminalAccounting=pair.terminal_accounting,settlementVerified=False,publicReproduction=False))

    def workers(self,**kw):
        # The test supplies synthetic launch inputs. Use the actual Runtime.close
        # and process group checks on OS children, independent of any real worker.
        original=self.runtime_type
        self.rt=rt=object.__new__(original)
        rt.owner=self.session.owner
        rt.scope=b'fixture-approval'
        rt.started=self.start
        rt.peers=self.drive.fleet.ids
        rt.approved_plan={}
        rt.logs=self.root/'paid-worker-runtime'
        rt.logs.mkdir(mode=0o700)
        rt.processes,rt.history,rt.records={},{},{}
        rt.entered=rt.ready=True
        rt.state,rt.closed='running',False
        rt.guard=lambda: True
        rt._record('claim',dict(genesis=self.genesis,source=self.commit,scope=digest(rt.scope)))
        for i in PAIR.order:
            child=self.spawn()
            rt.processes[i]=child
            rt.records[i]=child.pid
            rt._record(f'intent-{i}',dict(index=i,commandSha256=digest(encode(child.args))))
            rt._record(f'launch-{i}',dict(index=i,pid=child.pid,argv=child.args,
                                         point=key(14),scope=digest(rt.scope)))
        rt._record('started',dict(pids=[rt.records[i] for i in range(12)],qualification=False))
        return rt

    def run_session(self,intervene=lambda:None):
        bridge=dict(static=dict(root=self.root),funding_plan=dict(peers=self.drive.fleet.ids))
        owner=dict(started=self.start,candidate=dict(genesis=self.genesis,sourceCommit=self.commit))
        prep=NS()
        self.runtime_type=runtime.Runtime
        with patch.object(runtime.Runtime,'__enter__',lambda rt:rt),patch.object(runtime,'Runtime',self.workers), \
                patch.object(parent,'paired_inputs',return_value=(bridge,owner)):
            with self.controller.attach(self.point,prep) as (_,finish,result):
                finish(self.session,self.point,self.view)
                intervene()
                self.hb.terminate()
                status=self.hb.wait(timeout=5)
                issue_once(self.controller.exit,dict(pid=self.hb.pid,runningBeforeStop=True,exitCode=status))
        return result

    def test_real_shutdown_and_publish_once(self):
        result=self.run_session()
        self.assertFalse(self.controller.target.exists())
        self.controller.publish(result)
        data=document(self.controller.target)
        self.assertTrue(data['sessionComplete'])
        self.assertFalse(data['qualification'] or data['settlementVerified'] or data['publicReproduction'])
        self.assertEqual(data['lifetime']['started'],12)
        self.assertEqual(len(data['observation']['jobs']),2)
        with self.assertRaises(FileExistsError):
            self.controller.publish(result)

    def test_cancel_after_observation(self):
        def cancel():
            raise KeyboardInterrupt()
        with self.assertRaises(KeyboardInterrupt):
            self.run_session(cancel)
        self.assertFalse(self.controller.target.exists())
        self.assertTrue(document(self.rt.logs/'stopped.json')['abnormal'])
        self.assertTrue(all(child.poll() is not None for child in self.rt.processes.values()))

    def test_stop_before_publication(self):
        result=self.run_session()
        self.watch.guard=lambda:False
        with self.assertRaisesRegex(ValueError,'incomplete or changed'):
            self.controller.publish(result)
        self.assertFalse(self.controller.target.exists())

    def test_late_shared_grant(self):
        def publish():
            self.session.owner.requests=lambda:3
        with self.assertRaisesRegex(ValueError,'late request'):
            self.run_session(publish)
        self.assertFalse(self.controller.target.exists())

    def test_plan_replaced_after_observation(self):
        def replace():
            plan=document(self.ledger)
            plan['cases'][0]['plan']='edited'
            self.ledger.write_bytes(encode(plan))
        with self.assertRaisesRegex(ValueError,'changed paired verification plan'):
            self.run_session(replace)
        self.assertFalse(self.controller.target.exists())

    def test_reject_first_scope_or_unreviewed_limits(self):
        self.assertEqual(_profile('',PAIRED),(3000,7200))
        for scope,setup in (('isolated-first-final-v1',3000),(PAIRED,5400)):
            with patch.dict(os.environ,RETRY_SCOPE=scope),patch.object(runtime,'SETUP_SECONDS',setup):
                with self.assertRaisesRegex(ValueError,'3000/7200'):
                    parent.require_profile()

    def test_missing_one_service(self):
        self.session.pair.settled.pop()
        with self.assertRaisesRegex(ValueError,'different service or award group'):
            self.run_session()
        self.assertFalse(self.controller.target.exists())


class Admission(unittest.TestCase):
    """Use the funding fixture, a real empty grant directory and the original fee wrapper."""
    def setUp(self):
        from test_testnet12_tb1_edge_worker import fixture, c
        from testnet12_tb1_edge_paid_inputs import pin
        from unittest.mock import Mock
        root=Path(self.enterContext(TemporaryDirectory())).resolve()
        args=fixture(root)
        bridge,owner=c.connection(**args)
        plan=bridge['static']['plan']
        plan['maximumRequestsTotal']=3
        owner['plan_bytes']=encode(plan)
        owner['candidate']['approvedPlanSha256']=digest(owner['plan_bytes'])
        queue=root/'claim-worker-launch/producer-requests'
        queue.mkdir(mode=0o700,parents=True)
        self.point=point=args['point']
        p=args['funding_plan']
        fleet=NS(source_turns=True,fleet=lambda synced:point,peers=[object() for _ in range(8)],
                 after=args['static']['native'])
        owner['requests']=c.RequestCount(root,queue,plan['genesis'])
        owner['funds']=c.FeeViews(fleet,p,args['report'],args['report_pin'])
        self.owner=owner
        holders={f'{key(i+10400)}:0':i//16 for i in range(128)}
        rounds=NS(fleet=fleet,point=point)
        self.drive=NS(root=root,fleet=fleet,rounds=rounds,balances=NS(owners=holders))
        self.watch=NS(authority=NS(started=owner['started'],bind=Mock()),guard=lambda:True)
        capture=NS(fleet=fleet,expected=pin(p),plan=p)
        resources=NS(plan=plan,connection=Mock(return_value=(bridge,owner,root/'grant','d'*64)))
        hook=NS(gate=NS(records=dict(capital=dict(child=point['sink']))),observe=Mock())
        self.prep=prep=NS(failed=False,drive=self.drive,watch=self.watch,rounds=rounds,capture=capture,resources=resources,
            lane=NS(sealed=True),bound=False,report_pin=args['report_pin'],report=args['report'],
            role_owners=holders,hook=hook,check=Mock())
        prep.inputs=resources.selected_inputs=NS(prep=prep,get_aux=Mock(),other_reservations=Mock())

    def test_interrupted_preparation(self):
        self.prep.failed=True
        with self.assertRaises(ValueError):
            self.bind()
        self.prep.resources.connection.assert_not_called()
        self.watch.authority.bind.assert_not_called()

    def bind(self):
        return parent.paired_inputs(self.prep,self.drive,self.watch,self.point)

    def test_bound_exactly_once(self):
        from testnet12_tb1_edge_worker.fee_overlap import FeeGuard
        bridge,owner=self.bind()
        self.assertIs(type(owner['funds']),FeeGuard)
        self.assertEqual(len(owner['funds'].phases),12)
        self.assertEqual(owner['requests'](),0)
        self.assertIs(bridge['funding_plan'],self.prep.capture.plan)
        self.assertIs(self.watch.authority.bind.call_args.kwargs['owner'],owner)
        with self.assertRaisesRegex(ValueError,'unconfirmed admission'):
            self.bind()
        self.watch.authority.bind.assert_called_once()

    def test_reject_detached_request_counter_before_binding(self):
        self.owner['requests']=lambda:0
        with self.assertRaisesRegex(ValueError,'source monitor'):
            self.bind()
        self.watch.authority.bind.assert_not_called()
