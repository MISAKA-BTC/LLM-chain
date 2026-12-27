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

    def test_runtime_order(self):
        from testnet12_tb1_edge_worker.scope import PAIRED
        self.enterContext(patch.dict(os.environ,RETRY_SCOPE=''))
        events = []
        observed = dict(peers=list(range(8)),origin=1,initial={})
        raw = canonical(observed)
        retained(self.logs/'observer-report.json',raw)
        start = time.monotonic()
        active = dict(peers=observed['peers'],pids=list(range(30,38)),verified=sha256(raw).hexdigest(),end=start+7300)
        retained(self.logs/'active.json',canonical(active))
        watch = Mock(root=self.root)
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
            with patch.dict(os.environ,RETRY_SCOPE=PAIRED),self.assertRaisesRegex(ValueError,'scope changed'):
                rt.supervise(self.root,**args)
            driver.assert_not_called()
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


class PairedClockTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        for name in ('run','runtime','readers'):
            (self.root/name).mkdir(mode=0o700)
        retained(self.root/'stopped.json',canonical(dict(connected=True,exits=[0]*4)))
        retained(self.root/'readers/stopped.json',canonical(dict(exits=[0]*4,issues=[])))
        initial = dict(version=1,genesis='g',timestampMs=1000000)
        retained(self.root/'run/clock',canonical(initial))
        after = dict(genesis='g',network='devnet-1',shortCourtProfile=False,
                     build=dict(privateIntegrationClock=True,privateIntegrationConfig=True),
                     tb1Generation=dict(rules=dict(edge_commitments={})))
        with patch.object(rt.local, 'space'):
            self.c = rt.Controller(self.root,after,1000000,initial,lambda:None)
        space=patch.object(rt.local,'space')
        space.start()
        self.addCleanup(space.stop)
        self.c.fleet = SimpleNamespace(source_turns=True, barrier=Mock())
        self.pt = dict(sink='a'*128,parent='b'*128,parents=['b'*128],timestamp=1004003,
                       daa=153,virtual=153,algo=8)

    def test_align_to_header_then_one_interval(self):
        c=self.c
        calls=[]
        def verify(target):
            self.assertEqual(c.path.read_bytes(),c.command(target))
            calls.append(target)
        c.fleet.barrier.side_effect=verify
        c.paired_tick(lambda:False,self.pt)
        self.assertEqual(calls,[1120000])
        c.paired_tick(lambda:False,self.pt)
        self.assertEqual(calls,[1120000,1124003])
        c.paired_tick(lambda:False,self.pt)
        self.assertEqual(calls[-1],1244003)

    def slot_paths(self):
        root = self.root/'run'
        return (root/'heartbeat-permit.json', root/f"heartbeat-slot-{self.pt['sink']}-153.request",
                root/'heartbeat-slot.json')

    def receive_slot(self, **updates):
        permit, request, reply = self.slot_paths()
        retained(permit,canonical(dict(revocableCoinbaseOnlySink=self.pt['sink'],daa=153)))
        record = dict(sink=self.pt['sink'],daa=153,opensMs=1144003)
        record.update(updates)
        def respond(target):
            self.assertEqual(target,1120000)
            self.assertEqual(request.read_bytes(),b'')
            with rt.progress.staged(reply,canonical(record)) as tmp:
                os.replace(tmp,reply)
            request.unlink()
        self.c.fleet.barrier.side_effect=respond
        self.c.paired_tick(lambda:False,self.pt)
        self.c.fleet.barrier.side_effect=None
        return permit,reply

    def test_native_slot_once_and_only_on_same_permit(self):
        self.receive_slot()
        self.c.paired_tick(lambda:False,self.pt)
        self.c.paired_tick(lambda:False,self.pt)
        self.assertEqual([c.args[0] for c in self.c.fleet.barrier.call_args_list],[1120000,1144003,1264003])
        self.assertEqual([self.c.setup_clock[k] for k in ('slotRequests','slotReports','slotSteps')],[1,1,1])

    def test_reissued_empty_permit_cannot_reuse_slot(self):
        permit,_ = self.receive_slot()
        with rt.progress.staged(permit,permit.read_bytes()) as tmp:
            os.replace(tmp,permit)
        self.c.paired_tick(lambda:False,self.pt)
        self.assertEqual(self.c.stamp,1124003)
        self.assertEqual(self.c.setup_clock['slotSteps'],0)

    def test_cancellation_before_slot_write_discards_hint(self):
        self.receive_slot()
        self.c.paired_tick(Mock(side_effect=[False,True]),self.pt)
        self.assertEqual(self.c.stamp,1120000)
        self.c.paired_tick(lambda:False,self.pt)
        self.assertEqual(self.c.stamp,1124003)

    def test_report_replaced_during_final_stop(self):
        _,reply = self.receive_slot()
        def replace():
            with rt.progress.staged(reply,reply.read_bytes()) as tmp:
                os.replace(tmp,reply)
            return False
        with self.assertRaisesRegex(ValueError,'changed slot'):
            self.c.paired_tick(replace,self.pt)
        self.assertEqual(self.c.stamp,1120000)

    def test_unconsumed_request_and_old_reply_do_not_grant_slot(self):
        permit,request,reply = self.slot_paths()
        retained(permit,canonical(dict(revocableCoinbaseOnlySink=self.pt['sink'],daa=153)))
        retained(reply,canonical(dict(sink=self.pt['sink'],daa=153,opensMs=1144003)))
        self.c.paired_tick(lambda:False,self.pt)
        self.assertFalse(request.exists())
        self.c.paired_tick(lambda:False,self.pt)
        self.assertEqual(self.c.stamp,1124003)
        self.assertEqual(self.c.setup_clock['slotReports'],0)

    def test_prior_request_is_never_replaced(self):
        permit,request,_ = self.slot_paths()
        retained(permit,canonical(dict(revocableCoinbaseOnlySink=self.pt['sink'],daa=153)))
        request.write_bytes(b'prior')
        with self.assertRaises(FileExistsError):
            self.c.paired_tick(lambda:False,self.pt)
        self.assertEqual(request.read_bytes(),b'prior')
        self.assertEqual(self.c.stamp,1000000)

    def test_unrelated_slot_report_is_rejected(self):
        with self.assertRaisesRegex(ValueError,'unrelated'):
            self.receive_slot(daa=154)
        self.assertIsNone(self.c._slot)

    def test_native_slot_must_fit_in_next_interval(self):
        self.receive_slot(opensMs=1240001)
        self.c.paired_tick(lambda:False,self.pt)
        self.assertEqual(self.c.stamp,1124003)
        self.assertEqual(self.c.setup_clock['slotSteps'],0)

    def test_transaction_permit_does_not_request_a_slot(self):
        permit,request,_ = self.slot_paths()
        retained(permit,canonical(dict(sink=self.pt['sink'],daa=153,transactionId='c'*128)))
        self.c.fleet.barrier.side_effect=lambda target:self.assertFalse(request.exists())
        self.c.paired_tick(lambda:False,self.pt)
        self.assertEqual(self.c.setup_clock['slotRequests'],0)

    def test_native_slot_with_revocable_pass_and_eight_clock_logs(self):
        from contextlib import ExitStack
        from testnet12_tb1_trial_empty import EmptyPass
        from testnet12_tb1_trial_fleet import Fleet
        permit,request,reply = self.slot_paths()
        files = [self.root/f'clock-{i}.log' for i in range(8)]
        for file in files:
            file.write_text('[test-clock] isolated simulated wall clock starts at 1000000; monotonic timers remain real\n')
        with ExitStack() as stack:
            empty = EmptyPass(permit,self.pt)
            stack.enter_context(empty.active())
            logs = [rt.progress.ClockLog(stack,p) for p in files]
            fleet = self.c.fleet
            fleet.logs, fleet.check, fleet.origin = logs, self.c.check, self.c.stamp
            def ack(target):
                self.assertEqual(permit.read_bytes(),empty.wire)
                if request.exists():
                    retained(reply,canonical(dict(sink=self.pt['sink'],daa=153,opensMs=1144003)))
                    request.unlink()
                for i,file in enumerate(files):
                    with file.open('a') as stream:
                        print(f'[private-historical-clock] requested_ms={target} observed_ms={target+i}',file=stream)
                Fleet.barrier(fleet,target)
            fleet.barrier.side_effect = ack
            self.c.paired_tick(lambda:False,self.pt)
            self.c.paired_tick(lambda:False,self.pt)
            self.assertEqual([log.current for log in logs],[1144003]*8)
            self.assertEqual(self.c.setup_clock['slotSteps'],1)
            self.assertTrue(empty.cancel())
        empty.check_cancelled()

    def test_slot_cannot_override_regressed_wall_ceiling(self):
        self.receive_slot()
        self.c.limit = Mock(side_effect=[1300000,1300000,1300000,1145003])
        with self.assertRaisesRegex(ValueError,'ceiling regressed'):
            self.c.paired_tick(lambda:False,self.pt)
        self.assertEqual(self.c.stamp,1120000)
        self.assertEqual(self.c.setup_clock['slotSteps'],0)

    def test_one_wake_per_held_slot_then_fallback(self):
        self.pt.update(virtual=154)
        for expected in (1000001,1120001):
            self.c.paired_tick(lambda:False,self.pt)
            self.assertEqual(self.c.stamp,expected)
        self.pt.update(sink='c'*128)
        self.c.paired_tick(lambda:False,self.pt)
        self.assertEqual(self.c.stamp,1120002)

    def test_cancel_before_commit_does_not_consume_wake(self):
        self.pt.update(virtual=154)
        self.c.paired_tick(Mock(side_effect=[False,True]),self.pt)
        self.c.fleet.barrier.assert_not_called()
        self.assertEqual(self.c.path.read_bytes(),self.c.command(1000000))
        self.c.paired_tick(lambda:False,self.pt)
        self.assertEqual(self.c.stamp,1000001)

    def test_strict_ceiling_and_ack_failure(self):
        self.c.limit=lambda:1121000
        self.c.paired_tick(lambda:True,self.pt)
        self.c.fleet.barrier.assert_not_called()
        self.assertEqual(self.c.stamp,1000000)
        self.c.limit=lambda:1121001
        self.c.fleet.barrier.side_effect=TimeoutError('partial clock acknowledgement')
        with self.assertRaises(TimeoutError):
            self.c.paired_tick(lambda:False,self.pt)
        self.assertEqual(self.c.path.read_bytes(),self.c.command(1120000))

    def test_invalid_clock_or_non_linear_tip(self):
        for patch_row in (dict(parents=[]),dict(parent='c'*128),dict(sink='b'*128),
                          dict(virtual=155),dict(virtual=152),dict(daa=True),
                          dict(timestamp=1.5),dict(timestamp=2**64-1)):
            with self.subTest(change=patch_row), self.assertRaises(ValueError):
                self.c.paired_tick(lambda:False,dict(self.pt,**patch_row))
        self.c.fleet.barrier.assert_not_called()

    def test_keep_existing_steps_after_setup_and_on_work(self):
        self.c.paired_tick(lambda:False,dict(self.pt,daa=1454,virtual=1455))
        self.c.paired_tick(lambda:False,dict(self.pt,algo=6,virtual=154))
        self.assertEqual(self.c.stamp,1240000)
        self.c.fleet.source_turns=False
        with self.assertRaises(ValueError):
            self.c.paired_tick(lambda:False,self.pt)

    def test_bounded_steps_for_both_daa_phases(self):
        for stamp in (900000,1004002,1004003,1004004,1124002,1124003,1124004):
            for v in (153,154):
                target,partial=rt.heartbeat_step(dict(self.pt,virtual=v),stamp,first=True)
                self.assertTrue(stamp<target<=stamp+120000)
                self.assertEqual(partial, v==153 and target<1124003)
                if v==153 and stamp<1124003:
                    self.assertEqual(target,min(stamp+120000,1124003))

    def test_recheck_wall_ceiling_before_atomic_commit(self):
        self.c.limit = Mock(side_effect=[1200000,1200000,1200000,1121000])
        with self.assertRaisesRegex(ValueError,'ceiling regressed'):
            self.c.paired_tick(lambda:False,self.pt)
        self.assertEqual(self.c.stamp,1000000)
        self.assertEqual(self.c.setup_clock['commands'],0)
        self.c.fleet.barrier.assert_not_called()

    def test_actual_fleet_barrier_checks_eight_variable_acknowledgements(self):
        from contextlib import ExitStack
        from testnet12_tb1_trial_fleet import Fleet
        with ExitStack() as stack:
            paths=[self.root/f'node-{i}.log' for i in range(8)]
            for file in paths:
                file.write_text('[test-clock] isolated simulated wall clock starts at 1000000; monotonic timers remain real\n')
            fleet=SimpleNamespace(source_turns=True,origin=self.c.stamp,check=self.c.check,
                                  logs=[rt.progress.ClockLog(stack,p) for p in paths])
            def respond(target):
                for i,path in enumerate(paths):
                    with path.open('a') as out:
                        print(f'[private-historical-clock] requested_ms={target} observed_ms={target+i}',file=out)
                Fleet.barrier(fleet,target)
                self.assertEqual([reader.current for reader in fleet.logs],[target]*8)
            fleet.barrier=respond
            self.c.fleet=fleet
            for p in (self.pt,self.pt,dict(self.pt,sink='c'*128,virtual=154)):
                self.c.paired_tick(lambda:False,p)
            counts=self.c.setup_clock
            self.assertEqual((counts['commands'],counts['advanceMs'],counts['intermediate'],counts['wakeups']),
                             (3,124004,1,1))
            self.assertGreater(counts['barrierNs'],0)
            with paths[-1].open('a') as last:
                print('[private-historical-clock] update refused: test',file=last)
            with self.assertRaisesRegex(ValueError,'refused'):
                self.c.paired_tick(lambda:False,self.pt)
            self.assertEqual(counts['commands'],3)
