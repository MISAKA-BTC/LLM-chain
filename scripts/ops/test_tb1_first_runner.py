"""The explicit idle smoke runs only in a temporary no-work directory."""
from unittest.mock import patch
import unittest
import os
from types import SimpleNamespace
from pathlib import Path
import test_tb1_paired_runner as paired
import testnet12_tb1_first_runner as runner
from testnet12_tb1_edge_worker import first_authority as first
from testnet12_tb1_trial_progress import document, issue_once, canonical


class FirstPhases(paired.PhaseFixture):
    mode = first.SINGLE
    extra = dict(scope=mode,jobs=1,paid=[1],model='SmolLM2-1.7B',network='devnet-1',public=False)
    name = 'first'
    kind = first.FirstAuthority
    turns = False
    driver = runner.DRIVER
    reviewed = staticmethod(first.review_paths)
    controller = runner.FirstRunner

    def binding(self,a,root,g):
        binding = a.ledger(g)
        issue_once(root/first.FIRST_RECORD,
                   dict(scope=self.mode,verification=binding,genesis=g))
        return binding,dict(initialScope=self.mode)

    def test_stale_plan(self):
        data=document(self.a.target)
        data['cases'][45]['plan']='changed'
        self.a.target.write_bytes(canonical(data))
        with self.assertRaises(ValueError),self.runner().heartbeat(self.watch):
            self.fail()
        self.assertFalse((self.a.control/'opening-intent.json').exists())

    def test_pair_driver_refused(self):
        with patch.dict(os.environ,RETRY_SCOPE=paired.PAIRED),self.assertRaises(ValueError):
            self.runner()

    def test_wrong_sequence(self):
        with self.assertRaises(ValueError),self.runner().heartbeat(self.watch,drive=self.drive,deadline=self.kw['deadline']):
            self.fail()

    def fake(self,argv,**kw):
        phase=paired.run.metal.PHASES[self.count]
        self.count+=1
        pid=910000+self.count
        path=Path(argv[-2])
        self.assertEqual(path,self.a.control/(phase+'-intent.json'))
        issue_once(self.a.control/(phase+'-ready.json'),dict(pid=pid,intent=argv[-1]))
        return SimpleNamespace(pid=pid,args=argv,poll=lambda:None,wait=lambda timeout:-15)

    def phases(self):
        self.count=0
        run=paired.run
        with patch.object(run.metal,'pinned'),patch.object(run.subprocess,'Popen',side_effect=self.fake), \
                patch.object(run.os,'getpgid',side_effect=lambda p:p),patch.object(run.os,'killpg'), \
                patch.object(run.runtime,'group_gone',return_value=True):
            r=self.runner()
            for phase in run.metal.PHASES:
                kw=dict(drive=self.drive,deadline=self.kw['deadline']) if phase=='drive' else {}
                with r.heartbeat(self.watch,**kw) as child:
                    if kw:
                        r.register(worker=child,**self.kw)
            self.assertTrue(r.used)
            self.assertEqual(tuple(r.completed),run.metal.PHASES)
            self.assertEqual(document(self.drive.path/'paid-drive-start.json')['heartbeat'],child.pid)
            with self.assertRaises(ValueError),r.heartbeat(self.watch):
                self.fail()

    def test_registered(self):
        self.phases()

    def test_mixed_fleet(self):
        self.drive.fleet.source_turns=True
        with self.assertRaisesRegex(ValueError,'unbound drive'):
            self.phases()

    def test_foreign_observers(self):
        path=self.a.logs/'active.json'
        path.write_bytes(canonical(dict(document(path),sourceTurns=True)))
        with self.assertRaises(ValueError):
            self.phases()


if __name__=='__main__':
    result=unittest.TextTestRunner().run(FirstPhases('idle_processes'))
    raise SystemExit(not result.wasSuccessful())
