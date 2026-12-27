"""Toy 46-case ledger and private process records. No node or nonce requests."""
from types import SimpleNamespace as NS
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch
import os
import signal
import unittest
import time

import testnet12_tb1_paired_runner as run
from testnet12_tb1_edge_worker import paired_authority as auth
from testnet12_tb1_edge_worker.scope import PAIRED
from testnet12_tb1_trial_progress import issue_once,canonical,document
from devnet_verification import create


class PhaseFixture(unittest.TestCase):
    mode = PAIRED
    extra = {}
    kind = auth.Authority
    name = 'paired'
    turns = True
    driver = run.DRIVER
    reviewed = staticmethod(auth.review_paths)
    controller = run.Runner

    def binding(self,a,root,g):
        return auth.verification_binding(a.target,root,g,run.SOURCE),dict(sourceTurns=True)

    def setUp(self):
        self.enterContext(patch.dict(os.environ,RETRY_SCOPE=self.mode))
        self.enterContext(patch.object(auth.runtime,'SETUP_SECONDS',3000))
        home=Path(self.enterContext(TemporaryDirectory())).resolve()
        root=home/'db'
        plan=home/'plan.json'
        data=create('idle-helper')
        profile=dict(DB=str(root),native=run.SOURCE,genesis=None,jobs=2,maxRequests=3,limits=[3000,7200,45,5554025])
        profile.update(self.extra)
        data['profile']=canonical(profile).decode()
        for row in data['cases']:
            row['plan']=row['criterion']
        issue_once(plan,data)
        opening=dict(build=dict(commit=run.SOURCE),plan=auth.digest(canonical(data)))
        issue_once(home/(self.name+'-start.json'),opening)
        paths=self.reviewed()
        self.review=review=dict(root=str(root),openingSha256=auth.digest(canonical(opening)),driver=str(self.driver),
                         files={str(p):auth.digest(p.read_bytes()) for p in paths})
        a=self.a=self.kind(plan,root,review)
        self.addCleanup(a.close)
        g='b'*128
        issue_once(a.target,dict(data,profile=canonical(dict(profile,genesis=g)).decode()))
        self.watch=NS(root=root,authority=a,guard=lambda:True)
        for path in (root,root/'run',root/'standby',a.logs,a.logs/'drive'):
            path.mkdir(mode=0o700)
        issue_once(root/'run/clock',dict(genesis=g))
        point=dict(sink='1'*128)
        issue_once(root/'standby/accepted-7.json',dict(child=point))
        ids=[str(i) for i in range(8)]
        peers=dict(peers=ids)
        issue_once(a.logs/'observer-report.json',peers)
        binding,mode=self.binding(a,root,g)
        issue_once(a.logs/'active.json',dict(peers=ids,pids=list(range(900000,900008)),**mode,
            verified=auth.digest(canonical(peers)),verification=binding,
            end=a.started+7200))
        build=dict(commit=run.SOURCE,sourceCommit=run.SOURCE)
        f=NS(ids=ids,source_turns=self.turns,after=dict(network='devnet-1',genesis=g,build=build),
             fleet=lambda synced:point,epochs=[0]*8)
        rounds=NS(fleet=f,directory=a.logs/'drive',point=point,generation=dict(generation=1))
        self.drive=NS(root=root,path=rounds.directory,rounds=rounds,fleet=f,cfg=dict(build=build),
                      session=NS(manifest=b'MSKPDV09-fixture'))
        self.kw=dict(started=a.started,fleet=f,rounds=rounds,guard=lambda:True,deadline=a.started+7155)

    def runner(self):
        with patch.object(run.metal,'pinned'):
            return self.controller(self.review)

    def idle_processes(self):
        """Explicit local smoke only, with no work.json or running nodes."""
        r=self.controller(self.review)
        d=self.drive
        for p in run.metal.PHASES:
            drive=p=='drive'
            kw=dict(drive=d,deadline=self.kw['deadline']) if drive else {}
            with r.heartbeat(self.watch,**kw) as child:
                self.assertIsNone(child.poll())
                if drive:
                    r.register(worker=child,**self.kw)
                    record=document(d.path/'paid-drive-start.json')
                    self.assertEqual(record['heartbeat'],child.pid)
                    self.assertEqual(record['driver'],r.owner)
                    with self.assertRaises(ValueError):
                        r.register(worker=child,**self.kw)
            self.assertFalse((self.a.root/'run/nonce').exists())
            status=document(self.a.control/(p+'-stop.json'))
            self.assertEqual(status,dict(pid=child.pid,runningBeforeStop=True,exitCode=-signal.SIGTERM))
            print(p,child.pid,child.returncode,'group closed')
        self.assertTrue(r.used)
        self.assertEqual(tuple(r.completed),run.metal.PHASES)
        self.assertEqual(document(d.path/'heartbeat-exit.json'),status)
        print('kernel',auth.digest((self.a.root/'run/devnet-heartbeat.metal').read_bytes()),
              'elapsed',round(time.monotonic()-self.a.started,3))


class Phases(PhaseFixture):
    def test_phase_order(self):
        r=self.runner()
        with self.assertRaises(ValueError),r.heartbeat(self.watch,drive=self.drive,deadline=self.kw['deadline']):
            self.fail()

    def test_mismatched_driver(self):
        self.review['files'][str(self.driver)]='2'*64
        with self.assertRaises(ValueError):
            self.runner()

    def test_heartbeat_wrong_clock(self):
        r=self.runner()
        (self.a.root/'run/clock').write_bytes(canonical(dict(genesis='a'*128)))
        with self.assertRaises(ValueError),r.heartbeat(self.watch):
            self.fail()
        self.assertFalse((self.a.control/'opening-intent.json').exists())

    def test_stop_timeout(self):
        w=NS(pid=os.getpid()+100,poll=lambda:None)
        with patch.object(run.os,'killpg') as killed,patch.object(run.runtime,'group_gone',return_value=True):
            with patch.object(w,'wait',create=True,side_effect=[run.subprocess.TimeoutExpired([],6),-9]):
                self.assertEqual(run.stop(w)['exitCode'],-9)
            self.assertEqual([x.args[1] for x in killed.call_args_list],[signal.SIGTERM,signal.SIGKILL])


if __name__=='__main__':
    result=unittest.TextTestRunner().run(Phases('idle_processes'))
    raise SystemExit(not result.wasSuccessful())
