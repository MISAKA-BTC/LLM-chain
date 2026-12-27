"""Private OS lifecycle smoke using seven sleeping children and fixture-only receipts."""
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch
import os
import signal
import subprocess
import sys
import time

import test_tb1_first_authority as fixture
from testnet12_tb1_edge_worker import paired_authority as auth
from testnet12_tb1_edge_worker.first_authority import FirstWatch
from testnet12_tb1_edge_worker.scope import ONE
from testnet12_tb1_edge_worker.paired_parent import lifetime
from testnet12_tb1_trial_progress import issue_once


class FirstProcesses(TestCase):
    def test_original_order_and_shutdown(self):
        fixture.First.setUpClass()
        self.addCleanup(fixture.First.doClassCleanups)
        case = fixture.First()
        self.addCleanup(case.doCleanups)
        case.setUp()
        self.enterContext(patch.object(auth,'time',time))
        self.enterContext(patch.object(fixture.paired_watch,'time',time))
        a = case.launch()
        self.addCleanup(a.close)
        w = FirstWatch(case.root,a,())
        rt = object.__new__(auth.runtime.Runtime)
        rt.processes,rt.records,rt.history = {},{},{}
        rt.shape,rt.logs,rt.entered,rt.closed,rt.state = ONE,a.worker,True,False,'running'
        rt.owner = SimpleNamespace(bound=True,failed=False)
        self.addCleanup(rt.close)
        rt._record('claim',dict(genesis=a.header['genesis'],source=case.commit,scope=a.header['scope'],
                                plan=auth.digest(case.o['plan_bytes'])))
        for i in ONE.order:
            self.assertTrue(w.guard())
            self.assertEqual(a.current(),case.expected)
            argv=[sys.executable,'-B','-c','import time; time.sleep(60)',str(i)]
            rt._record(f'intent-{i}',dict(index=i,commandSha256=auth.digest(auth.encode(argv))))
            p=subprocess.Popen(argv,stdin=subprocess.DEVNULL,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,
                               close_fds=True,start_new_session=True,cwd=case.root)
            rt.processes[i]=p
            rt.records[i]=p.pid
            self.assertEqual(os.getpgid(p.pid),p.pid)
            rt._record(f'launch-{i}',dict(index=i,pid=p.pid,argv=argv,point='e'*128,scope=a.header['scope']))
        self.assertEqual(list(rt.processes),[6,1,2,3,4,5,0])
        rt._record('started',dict(pids=[rt.records[i] for i in range(7)],qualification=False))
        self.assertTrue(w.guard())
        self.assertEqual(a.current(),case.expected)
        self.assertTrue(all(p.poll() is None for p in rt.processes.values()))
        rt.close()
        for p in rt.processes.values():
            self.assertEqual(p.returncode,-signal.SIGTERM)
            with self.assertRaises(ProcessLookupError):
                os.killpg(p.pid,0)
        heartbeat=dict(pid=case.pid,runningBeforeStop=True,exitCode=0)
        issue_once(a.logs/'drive/heartbeat-exit.json',heartbeat)
        stats=lifetime(case.root,a.header,heartbeat,ONE,expected=rt.history)
        result=dict(a.header,heartbeat=heartbeat,lifetime=stats,driveStartSha256=a.registration,
                    observation=case.observation(),workerStopSha256=auth.digest(rt.history['stopped']),
                    sessionComplete=False,firstObservationComplete=True,qualification=False,
                    settlementVerified=False,publicReproduction=False,finished=time.monotonic())
        auth.runtime.exclusive(a.logs/'paid-parent-result.json',auth.encode(result))
        a.close()
        self.assertEqual(a.verify_closed(result),a.closure)
        print('inert children only',rt.records,stats,auth.parse(rt.history['stopped']))
