from contextlib import contextmanager
from hashlib import sha256
import os
import shutil
from pathlib import Path
import tempfile
import time
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import testnet12_tb1_edge_runtime as rt
from testnet12_mad2_payments import retained, canonical


class RuntimeTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.run = self.root/'run'
        self.run.mkdir(mode=0o700)
        self.logs = self.root/'runtime'
        self.logs.mkdir(mode=0o700)

    def test_restarted_clock_distinguishes_shutdown_generations(self):
        (self.root/'readers').mkdir(mode=0o700)
        retained(self.root/'stopped.json',canonical(dict(connected=True,exits=[0]*4)))
        retained(self.root/'readers/stopped.json',canonical(dict(exits=[0]*4,issues=[])))
        initial = dict(version=1,genesis='g',timestampMs=100)
        retained(self.run/'clock',canonical(initial))
        after = dict(genesis='g',network='devnet-1',shortCourtProfile=False,
                     build=dict(privateIntegrationClock=True,privateIntegrationConfig=True),
                     tb1Generation=dict(rules=dict(edge_commitments={})))
        control = rt.Controller(self.root,after,100,initial,lambda:None)
        for d in (self.root,self.run,self.logs):
            for name in ('STOP','STOP-DRIVE','stopped.json'):
                path = d/name
                if path == self.root/'stopped.json':
                    continue
                retained(path,b'{}')
                with self.assertRaisesRegex(ValueError,'stopped or changed'):
                    control.check()
                path.unlink()
        for d in (self.root,self.root/'readers'):
            path = d/'stopped.json'
            raw = path.read_bytes()
            path.write_bytes(b'{}')
            with self.assertRaisesRegex(ValueError,'predecessor'):
                control.check()
            path.write_bytes(raw)
        control.check()

    def test_ports(self):
        cfg = rt.local.topology(self.root,41670)
        expanded = rt.eight_ports(cfg,41770)
        self.assertEqual(len(cfg['ports']),4)
        self.assertEqual(len(expanded['ports']),8)
        for base in (41670,41710,65533):
            with self.assertRaises(ValueError):
                rt.eight_ports(cfg,base)

    def test_lock(self):
        with rt.single_writer(self.run) as check:
            with self.assertRaises(BlockingIOError),rt.single_writer(self.run):
                self.fail()
            check()
            (self.run/'progress.lock').unlink()
            with self.assertRaises(ValueError):
                check()

    def test_opening_cut(self):
        pace = rt.ExchangePace()
        row = dict(blue=527)
        rounds = SimpleNamespace(generation=dict(generation=1),predecessor=None,point=row,
                                 proposal=dict(rounds=dict(PANEL=dict(vssAndFreezeBlue=[540]))))
        pace.before(rounds,row,True,Mock(),time.monotonic()+200)
        self.assertEqual(pace.active[:2],(527,540))
        row['blue']+=1
        rounds.proposal['rounds']['PANEL']['vssAndFreezeBlue'][0]+=1
        with self.assertRaisesRegex(ValueError,'changed PANEL'):
            pace.before(rounds,row,True,Mock(),time.monotonic()+200)

    def test_selected_opening_anchors_allowance_without_a_panel_blue(self):
        pace = rt.ExchangePace()
        pace.generation = 1
        row = dict(blue=1100, sink='11'*64)
        duty = dict(generation=2, assignment='22'*64)
        rounds = SimpleNamespace(point=row, opening_child=row['sink'], generation=duty,
                                 predecessor=None, fleet=SimpleNamespace(edge_current=duty))
        with patch.object(rt.time, 'monotonic', return_value=10):
            pace.before(rounds,row,None,Mock(),200)
        self.assertEqual(pace.opening_limit(2),90)
        row.update(blue=1700,sink='33'*64)
        with patch.object(rt.time,'monotonic',return_value=55):
            pace.before(rounds,row,None,Mock(),200)
        self.assertEqual(pace.opening_limit(2),90)
        rounds.opening_child = '44'*64
        row['blue'] += 1
        with self.assertRaisesRegex(ValueError,'changed or expired'):
            pace.before(rounds,row,None,Mock(),200)
        rounds.fleet.edge_current = None
        row['blue'] += 1
        with self.assertRaisesRegex(ValueError,'lost selected'):
            pace.before(rounds,row,None,Mock(),200)

    def test_runtime_order(self):
        events = []
        observed = dict(peers=list(range(8)),origin=1,initial={})
        raw = canonical(observed)
        retained(self.logs/'observer-report.json',raw)
        start = time.monotonic()
        active = dict(peers=observed['peers'],pids=list(range(30,38)),verified=sha256(raw).hexdigest(),end=start+7300)
        retained(self.logs/'active.json',canonical(active))
        watch = Mock(root=self.root, aggregate=None)
        watch.authority.started = start
        watch.guard.return_value = watch.authority.check_setup.return_value = True
        result = {}
        @contextmanager
        def connection(*args,**kwargs):
            kwargs['guard']()
            yield Mock()
        @contextmanager
        def worker(d,deadline):
            self.assertEqual(deadline,start+7155)
            yield Mock()
            events.append('stopped')
        @contextmanager
        def audit():
            yield
            self.assertEqual(events,['registered','stopped'])
            result['sessionComplete']=True
        def run(**kwargs):
            kwargs['stack'].enter_context(audit())
            return result
        args = dict(commit='a',genesis='b',extra_base=42000,funded_sha256='c',duties_sha256='d',
                    watch=watch,worker_context=worker,prepare=Mock(),register=lambda **kw:events.append('registered'),
                    room=Mock(),horizon_factory=Mock())
        with patch.object(rt,'bind_nodes'),patch.object(rt,'connected',connection),patch.object(os,'kill'),patch('testnet12_tb1_edge_drive.EdgeDrive') as driver:
            driver.return_value.run.side_effect = run
            driver.return_value.finished = True
            self.assertTrue(rt.supervise(self.root,**args)['sessionComplete'])
            watch.authority.started = start-5401
            with self.assertRaises(ValueError):
                rt.supervise(self.root,**args)
            retained(self.run/'diagnostic.json',b'{}')
            with self.assertRaisesRegex(ValueError,'diagnostic'):
                rt.supervise(self.root,**args)
            driver.assert_called_once()

    @unittest.skipUnless(shutil.which('lsof'), 'lsof required')
    def test_loopback_listener_pid(self):
        import socket
        with socket.socket() as listener:
            listener.bind(('127.0.0.1',0))
            listener.listen()
            rt.check_listener(os.getpid(),listener.getsockname()[1])

    def test_listener_identity(self):
        cfg = rt.local.topology(self.root,41670)
        retained(self.root/'start.json',canonical(cfg))
        retained(self.root/'connected.json',canonical(dict(originMs=10,heartbeatNode=0,genesis='g',ports=cfg['ports'])))
        active = dict(pids=list(range(301,309)))
        for i,pid in enumerate(active['pids']):
            args = ['node','--palw-tb1-custody-dir='+str(self.root/f'holder-{i}')]
            retained(self.logs/f'node-{i+1}.json',canonical(dict(pid=pid,argv=args)))
        obs = dict(origin=10,initial=dict(genesis='g'))
        with patch.object(rt.local,'launch_settings',side_effect=lambda *_:(['node'],{})),patch('subprocess.run') as lsof:
            lsof.side_effect = lambda args,**kw:SimpleNamespace(stdout=(args[4]+'\n').encode())
            rt.bind_nodes(self.root,active,41770,obs)
            self.assertEqual(lsof.call_count,16)
            lsof.side_effect = None
            lsof.return_value.stdout = b'302\n'
            with self.assertRaisesRegex(ValueError,'foreign local listener'):
                rt.bind_nodes(self.root,active,41770,obs)
