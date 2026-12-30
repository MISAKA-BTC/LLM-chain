"""Synthetic read-only RPC sampling and post-stop accounting."""
from concurrent.futures import Future
from hashlib import sha256
import json
from pathlib import Path
from types import SimpleNamespace
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import devnet_shared_trace as trace
import devnet_suites
from devnet_market_clock import MarketWindow
import test_tb1_session as fixture
from test_devnet_tb1_handover import h


class Peer:
    def __init__(self, port, timeout):
        self.port = port

    def close(self):
        pass

    def call(self, method, args=None):
        if method == 'getBlockDagInfo':
            return dict(network='devnet-1', sink=h(6), virtualDaaScore=134)
        if method == 'getInfo':
            return dict(isSynced=True, p2pId=str(self.port))
        if method == 'getPalwVesting':
            return dict(available=True, tipDaa=134, nextDaa=135, settledAnchors=0, secondClockDepth=3,
                        secondClockEscapedDepth=3, halted=True)
        if method == 'getPalwNodeStatus':
            return dict(genesisHash=h(2), consensusParamsId='1'*64, consensusScheduleId='2'*64,
                        importSessionAvailable=True, pruningImportStable=True, importSessionPhase='idle',
                        importSessionEpoch=1)
        assert method == 'getPalwFenceSchedule'
        doc = {
            'tb1-committee':dict(kind='palwTb1Committee', selectedTip=h(6), selectedTipBlueScore=300,
                                  importEpoch='1', network='devnet-1', nowDaa=134, currentGeneration=dict(
                                      signingAuthorized=False, generation=1, assignment=h(3), authority=h(4),
                                      keysRegistered=4, roleDeadlineExclusiveDaa=457, stage='AwaitingRoleFreeze')),
            'model-allocation':dict(kind='palwModelAllocation', engine=True, truncated=False, nowDaa=135,
                                    tipBlock=h(6), epoch=dict(index=0, sumA='0'), allocationRollPending=False,
                                    nextAllocationEpochDaa=732, models=[]),
            'claim-budget':dict(kind='palwClaimBudget', nowDaa=135, claimId=h(9), row=dict(liabilitySompi='7')),
            'moe3-market':dict(kind='palwMoe3Market', nowDaa=135, selectedBlock=h(6), model=h(8),
                               authorized=True, tradingAuthorized=False, market=None),
            'moe3-award':dict(kind='palwMoe3Award', nowDaa=135, selectedBlock=h(6), claim=h(9),
                              receipt=None, fundingOutput=None, root=h(7)),
            'moe3-listing-v1':dict(selected=h(6), daa=134, root=h(7), paramsId='1'*64,
                                   market=dict(model=h(8), openedMs=1, elapsedMs=2, settledRounds=0))
        }[args['view']]
        return dict(available=True, found=True, nowDaa=doc.get('daa', doc.get('nowDaa')), viewJson=json.dumps(doc))


class Shared(unittest.TestCase):
    def setUp(self):
        f = self.f = fixture.Session()
        f.setUp()
        self.addCleanup(f.doCleanups)
        f.data['launchSha256'] = 'f'*64
        f.audit(ready=True)
        self.w = SimpleNamespace(ledger=f.path, output=f.root/'first-paid-final', live_peers=list(map(str,range(8))),
                                 digest='f'*64, plan=dict(session='unit'), live_claim=h(9), stop=float('inf'),
                                 stopped_ns=100, node_exits=[0]*8, worker_exits=[0])
        self.pin = dict(network='devnet-1', genesis=h(2), consensusParamsId='1'*64, consensusScheduleId='2'*64,
                        chainClockMode='wall', modelDecisions={h(8): h(5)})
        self.nodes = [dict(ports=dict(json=i)) for i in range(8)]
        fake = patch.object(trace, 'WsRpc', Peer)
        fake.start()
        self.addCleanup(fake.stop)

    def test_parallel_samples_preserve_one_raw_file_and_no_pass(self):
        job = trace.Trace(self.w, self.pin, self.nodes)
        try:
            job.tick()
            for task in job.batch:
                task.result(timeout=3)
            job.tick()
        finally:
            result = job.close()
        self.assertEqual(result['counts'], {case: 1 for case in trace.ROWS})
        out = self.f.root/'closed.json'
        report = devnet_suites.collect(self.f.path, out, trace=result)
        self.assertEqual(set(report['groups']['PARTIAL']), set(trace.ROWS))
        self.assertFalse(report['groups']['PASS'])
        data = json.loads(out.read_bytes())
        for name in report['suites']:
            self.assertTrue(set(report['suites'][name]['cases']).intersection(trace.ROWS))
        clock = report['marketClockObservation']
        self.assertEqual(clock['longest']['startMs'], 3)
        self.assertEqual(clock['longest']['fullPeriods'], 0)
        self.assertFalse(clock['qualification'])
        self.assertEqual(fixture.session.audit(out, close=True), report)
        data['marketClockObservation']['longest']['fullPeriods'] = 360
        wrong = self.f.root/'wrong-clock.json'
        wrong.write_text(json.dumps(data))
        with self.assertRaisesRegex(ValueError, 'changed market clock'):
            fixture.session.audit(wrong, close=True)
        job.path.write_bytes(b'changed')
        with self.assertRaises(ValueError):
            fixture.session.audit(out, close=True)
        with self.assertRaises(FileExistsError):
            trace.Trace(self.w, self.pin, self.nodes)

    def test_selection_and_independent_views(self):
        samples = [trace.read_local(i,self.pin,h(8),h(9)) for i in range(8)]
        samples[7][1]['allocation']['epoch']['sumA'] = '1'
        obs = trace.common(samples, self.w.live_peers)
        self.assertNotIn('allocation', obs['values'])
        self.assertIn('committee', obs['values'])
        samples[6][1]['tip'] = h(17)
        with self.assertRaises(ValueError):
            trace.common(samples, self.w.live_peers)

    def test_refuse_wrong_fleet(self):
        with self.assertRaises(ValueError):
            trace.read_local(0, dict(self.pin, genesis=h(88)), h(8), None)
        with self.assertRaises(ValueError):
            trace.Trace(self.w, dict(self.pin, chainClockMode='accelerated'), self.nodes)

    def long_trace(self, key):
        self.w.output = self.f.root/key
        self.w.stop = 43_210
        self.w.stopped_ns = self.w.stop*trace.NS+500
        self.w.clock = SimpleNamespace(long=True, seconds=43_200, until=self.w.stop,
            operation=dict(monotonicNs=10*trace.NS, wallNs=100*trace.NS), wall_stop=43_300*trace.NS)
        return trace.Trace(self.w, self.pin, self.nodes)

    def measured(self, job, at, market, *, wall_delta=0, late_delta=0):
        # All clocks below are fixed observations from a synthetic record.
        # The last peer can finish later than the other seven.
        job.started = (10+at)*trace.NS-1 if at else 10*trace.NS
        job.wall_started = (100+at)*trace.NS-1 if at else 100*trace.NS
        job.endpoint = 'closing' if at == 43200 else 'opening' if not at else None
        for i in range(8):
            peer = dict(peer=str(i), genesis=h(2), importEpoch=1)
            result = dict(tip=h(at+1), listing=dict(model=h(8),openedMs=0,elapsedMs=market))
            task = Future()
            task.set_result(((peer,result), (10+at)*trace.NS+(late_delta if i == 7 else 0),
                             (100+at)*trace.NS+(wall_delta if i == 7 else 0)))
            job.batch.append(task)

    def test_elapsed_boundary_drains_validated_pre_stop_results_and_no_new_period(self):
        for final_ms, expected in [(43_200_000,360), (43_199_999,359)]:
            job = self.long_trace(f'window-{expected}')
            for sec in range(0,43_200,30):
                self.measured(job,sec,sec*1000)
                job._collect()
            self.measured(job,43_200,final_ms)
            # No further tick after the supervisor observes the 12h cap.
            result = job.close()
            report = devnet_suites.collect(self.f.path,self.f.root/f'out-{expected}.json',trace=result)
            observation = report['marketClockObservation']
            self.assertEqual(observation['longest']['fullPeriods'], expected)
            self.assertEqual(observation['longest']['durationMs'], final_ms)
            self.assertFalse(observation['qualification'])
            self.assertIn('D05', report['groups']['PARTIAL'])
            self.assertNotIn('C05', report['groups']['PARTIAL'])
            self.assertFalse(report['groups']['PASS'])

    def test_late_wall_steady_cancelled_or_after_shutdown_are_discarded(self):
        for key, kwargs in [('wall',dict(wall_delta=1)), ('steady',dict(late_delta=1)),
                            ('cancelled',{}), ('early-stop',{})]:
            job = self.long_trace(key)
            self.measured(job,43_200,43_200_000,**kwargs)
            if key == 'cancelled':
                job.batch[0] = Future()
                job.batch[0].cancel()
            elif key == 'early-stop':
                self.w.stopped_ns = job.window[0]-1
            self.assertEqual(job.close()['counts']['D05'],0)
            self.assertTrue(json.loads(job.path.read_bytes().splitlines()[-1])['discardedBatch'])

    def test_opening_and_closing_reads_skip_optional_work_and_do_not_start_after_limit(self):
        job = self.long_trace('bounded')
        try:
            for elapsed in (0,43_199.75):
                with patch.object(trace.time,'monotonic_ns',return_value=int((elapsed+10)*trace.NS)), \
                     patch.object(trace.time,'time_ns',return_value=int((elapsed+100)*trace.NS)):
                    job.tick()
                    for task in job.batch:
                        task.result(timeout=3)
                    self.assertEqual(job.endpoint,'opening' if not elapsed else 'closing')
                    if elapsed:
                        self.assertLess(job.delay(1),.25)
            with patch.object(trace.time,'monotonic_ns',return_value=job.window[0]), \
                 patch.object(trace.time,'time_ns',return_value=job.window[1]):
                job.tick()
                self.assertFalse(job.batch)
        finally:
            result = job.close()
        self.assertEqual(result['counts']['D05'],2)
        self.assertEqual(result['counts']['A09'],0)

    def test_no_partial_from_unread_or_foreign_trace(self):
        job = trace.Trace(self.w, self.pin, self.nodes)
        record = job.close()
        output = self.f.root/'result2.json'
        result = devnet_suites.collect(self.f.path, output, trace=record)
        self.assertFalse(result['groups']['PARTIAL'])
        job.path.write_bytes(job.path.read_bytes().replace(b'unit', b'else'))
        record['sha256'] = sha256(job.path.read_bytes()).hexdigest()
        report = devnet_suites.collect(self.f.path, self.f.root/'other.json', trace=record)
        self.assertEqual(set(report['groups']['BLOCKED']), set(trace.ROWS))
        self.assertEqual(len(report['groups']['NOT_RUN']), 46-len(trace.ROWS))


class MarketProgress(unittest.TestCase):
    def setUp(self):
        self.clock = MarketWindow(dict(models=[h(1), h(2)]))

    def observe(self, tip, now, *, epoch=1, model=1):
        opened = 0 if model == 1 else 200
        self.clock.observe(dict(
            observers=[dict(peer=str(i), importEpoch=epoch if not i else 1) for i in range(8)],
            values=dict(tip=h(tip), listing=dict(model=h(model), openedMs=opened, elapsedMs=now-opened))))

    def test_360_boundaries_need_a_full_twelve_hours(self):
        self.observe(1, 119999)
        for i in range(1, 361):
            self.observe(i+1, i*120000, model=1+i%2)
        best = self.clock.report()['longest']
        self.assertEqual((best['observedBoundaries'], best['fullPeriods']), (360, 359))
        self.observe(362, 43_319_999)
        report = self.clock.report()
        self.assertEqual(report['longest']['durationMs'], 43_200_000)
        self.assertEqual(report['longest']['fullPeriods'], 360)
        self.assertFalse(report['qualification'])

    def test_gaps_rollbacks_and_imports_do_not_accumulate(self):
        for tip, now in enumerate([0,120000,480000,600000,100,120100], 1):
            self.observe(tip, now)
        self.observe(7,240100,epoch=2)
        self.observe(8,360100,epoch=2)
        report = self.clock.report()
        self.assertEqual([report[k] for k in ('gaps','rollbacks','importChanges')], [1,1,1])
        self.assertEqual(report['longest']['fullPeriods'], 1)

    def test_foreign_model_inconsistent_tip_and_overflow(self):
        self.observe(10, 200)
        self.observe(10, 200, model=2)
        with self.assertRaises(ValueError):
            self.observe(10, 201, model=2)
        with self.assertRaises(ValueError):
            self.observe(11, 203, model=3)
        with self.assertRaises(ValueError):
            self.observe(12, 2**64, model=2)
