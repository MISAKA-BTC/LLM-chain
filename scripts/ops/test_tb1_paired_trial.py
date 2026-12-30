"""Exercise the paid parent lifecycle with inert local children, no network or keys."""
from contextlib import contextmanager, suppress
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace as NS
import os
import time
import unittest
from unittest.mock import patch

from devnet_verification import create
import test_tb1_paired_parent as fx
import testnet12_tb1_paired_trial as trial
from testnet12_tb1_edge_worker import paired_parent as parent
from testnet12_tb1_edge_worker.paired_watch import Watch
from testnet12_tb1_trial_progress import issue_once, document, canonical
from testnet12_tb1_edge_worker import job_plan as jp
from testnet12_tb1_trial_local import ECONOMICS
from hashlib import sha256

def inputs(genesis, commit):
    rules = dict(genesis=genesis, activation_daa=141, receipt_calendar=True,
                 daa_after_start=[[156,162],[162,170],[284,316]], edge_commitments=['a','b','c'],follow_plan=True)
    native = dict(network='devnet-1',genesis=genesis,fullDaa=16,recoveryDaa=40,shortCourtProfile=False,
                  deferredAwardProfile=False,build=dict(privateIntegrationClock=True,privateIntegrationConfig=True,
                  sourceCommit=commit),tb1Generation=dict(rules=rules,firstExecV4Daa=142),manifestSha256='1'*64,
                  consensusParamsId='2'*128,consensusScheduleId='3'*128,premineTxid='4'*128)
    source = dict(genesis=genesis,candidate=commit,sha256=jp.ARTIFACT,jobs=[
        dict(sha256=sha256(text).hexdigest(),geometry=dict(genesis=genesis,jobTokenIds=[token],
             decodeLimit=2,workMaterialBytes=25482,winnerReservedBytes=20089560,courtPolicyFromDaa=40,allocationFromDaa=12,
             allocationEpochDaa=720,seasoningEpochs=1,**{'class':jp.SMOL}))
        for text,token in [(b'Blue',23390),(b'Green',15420)]])
    return native,source


class Trial(unittest.TestCase):
    def setUp(self):
        self.enterContext(patch.dict(os.environ, RETRY_SCOPE=parent.PAIRED))
        self.enterContext(patch.object(parent.runtime, 'SETUP_SECONDS', 3000))
        self.home = home = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.plan = home/'plan.json'
        self.target = home/'verification.json'
        self.root = home/'db'
        self.build = home/'build'
        self.commit = jp.provider.COMMIT
        self.genesis = fx.key(98)
        self.native,self.source = inputs(self.genesis,self.commit)
        self.artifacts = dict(commit=self.commit,directory=str(self.build),outputs={})
        self.cfg = dict(build=self.artifacts)
        self.data = create('fixture')
        self.profile = dict(DB=str(self.root),native=self.commit,genesis=None,jobs=2,maxRequests=3,
                            limits=[3000,7200,45,5554025])
        self.data['profile'] = canonical(self.profile).decode()
        for row in self.data['cases']:
            row['plan'] = row['criterion']
        issue_once(self.plan,self.data)
        self.enterContext(patch.object(trial.local,'binaries',return_value=self.artifacts))
        self.enterContext(patch.object(trial.local,'free_ports'))
        self.enterContext(patch.object(trial.local,'prepare',self.prepare_genesis))
        self.enterContext(patch.object(trial.local,'load_session',return_value=(self.cfg,b'MSKPDV09',self.native)))
        self.enterContext(patch.object(trial,'observers',self.observers))
        self.enterContext(patch.object(trial.paired_resources,'Resources',return_value=object()))
        self.release = 'a'*64
        self.check = self.enterContext(patch.object(trial.paired_build,'check'))
        self.probe = self.enterContext(patch.object(trial.paired_build,'probe'))
        self.identify = self.enterContext(patch.object(trial.paired_build,'identify',return_value=self.release))
        self.tools = self.enterContext(patch.object(trial.paired_build,'verify_tools'))
        self.revisions = self.enterContext(patch.object(trial.paired_build,'verify_revisions'))
        self.enterContext(patch.object(trial.admission,'fund_connected',self.fund))
        self.project = self.enterContext(patch.object(trial.projection,'project',return_value='f'*64))
        self.enterContext(patch.object(trial.startup,'nodes',self.nodes))
        self.confirm = self.enterContext(patch.object(trial.startup,'confirm',side_effect=self.reserve))
        self.assets = object()
        self.inspect_check = self.enterContext(patch.object(trial.inputs,'verify_inspector'))
        self.assets_check = self.enterContext(patch.object(trial.inputs,'verify',return_value={}))
        self.prepared = self.enterContext(patch.object(trial.inputs,'prepare',return_value=canonical(self.source)))
        self.rechecked = self.enterContext(patch.object(trial.inputs,'recheck',
            return_value=(self.source,jp.derive(self.native,self.source,ECONOMICS.read_bytes())[0])))
        self.stage = self.enterContext(patch.object(trial.inventory,'stage',return_value=b'fixed'))
        self.enterContext(patch.object(trial.inventory,'prepare',self.prepare))
        self.events = []
        self.fault = ''
        self.authority = NS(started=time.monotonic(),approve_pair=unittest.mock.Mock(),check_setup=lambda:True,close=lambda:self.events.append('close'))
        self.worker = fx.Driver('test_real_shutdown_and_publish_once')
        self.addCleanup(self.worker.doCleanups)
        self.peers = [fx.key(i) for i in range(10,18)]

    def prepare_genesis(self,root,build,trial_file,activation,base,*,edge_spec,first_exec_v4):
        self.assertEqual((root,build,activation,first_exec_v4),(self.root,self.build,141,True))
        self.events.append('genesis')
        self.root.mkdir(mode=0o700)
        issue_once(self.root/'trial.json', trial.decode(trial_file.read_bytes()))
        issue_once(self.root/'edge-review.json',[trial.decode(edge_spec.read_bytes()),{}])
        if self.fault=='calendar':
            self.native['tb1Generation']['rules']['daa_after_start'][1][0]=163
        (self.root/'economics.json').write_bytes(ECONOMICS.read_bytes())
        (self.root/'economics.json').chmod(0o600)
        if self.fault=='plan':
            self.data['cases'][2]['plan']+=' changed'
            self.plan.write_bytes(canonical(self.data))

    @contextmanager
    def nodes(self,watch,cfg,native,guard):
        guard()
        self.events.append('four')
        yield
        self.events.append('four stopped')
        issue_once(self.root/'stopped.json',dict(connected=True,exits=[0]*4))
        if self.fault=='ledger':
            data=document(self.target)
            data['cases'][3]['plan']='changed after funding'
            self.target.write_bytes(canonical(data))

    @contextmanager
    def heartbeat(self,watch):
        yield self
        self.events.append('miner stopped')

    def reserve(self,*args,source_turns):
        self.assertIs(source_turns, True)
        issue_once(self.root/'reserved-inputs.json',{})
        return sha256(b'{}').hexdigest()

    def poll(self):
        return None if self.fault=='leaked' else 0

    def fund(self,watch,cfg,wire,native,*,reserved,release,projected,heartbeat,guard):
        guard()
        self.assertEqual((release,projected,heartbeat),(self.release,'f'*64,self.heartbeat))
        self.assertEqual(reserved,sha256(b'{}').hexdigest())
        self.confirm.assert_called_once_with(watch,cfg,wire,native,self.release,'f'*64,self,unittest.mock.ANY,source_turns=True)
        self.assertEqual(self.events[-1],'miner stopped')
        self.events.append('fund')
        hashes=[]
        for name in ('funded-plan','edge-duties'):
            path=self.root/(name+'.json')
            issue_once(path,dict(stage=name))
            hashes.append(sha256(path.read_bytes()).hexdigest())
        return hashes
    @contextmanager
    def observers(self,root,*,restart,watch,source_turns=False,verification=None,**kw):
        self.assertEqual(restart,source_turns)
        report = dict(row={'daa':150},coins=[],splits=[],peers=self.peers,view={},origin=1,initial={})
        logs=root/('runtime' if restart else 'readers')
        logs.mkdir(mode=0o700)
        if not restart:
            self.events.append('readers')
            if self.fault=='suppressed':
                with suppress(ValueError):
                    yield dict(report,peers=[])
                return
            yield report
            self.events.append('readers stopped')
            issue_once(logs/'stopped.json',dict(exits=[0]*4,issues=[]))
            return
        self.events.append('restarted')
        self.assertEqual(verification,self.target)
        if self.fault=='selection':
            report['row']['daa']+=1
        issue_once(logs/'observer-report.json',report)
        children=[self.worker.spawn() for _ in range(8)]
        binding=trial.verification_binding(verification,root,self.genesis,self.commit)
        active=dict(sourceTurns=True,end=watch.started+7200,verification=binding,peers=self.peers,
                    pids=[c.pid for c in children],verified=sha256(canonical(report)).hexdigest())
        issue_once(logs/'active.json',active)
        try:
            yield report
        finally:
            self.events.append('nodes stopped')
            for child in children:
                child.terminate()
                child.wait(timeout=5)
            issue_once(logs/'stopped.json',dict(exits=[0]*8,issues=['failed'] if self.fault=='shutdown' else []))
        if self.fault=='late':
            (logs/'paid-parent-result.json').write_bytes(b'{}')

    def prepare(self,watch,cfg,wire,native,funded,peers,*,source,staged):
        self.assertEqual(staged,b'fixed')
        self.assertIs(source,self.source)
        self.events.append('inventory')
        plan=jp.derive(native,self.source,ECONOMICS.read_bytes())[0]
        if self.fault=='one':
            plan['jobs'].pop()
        if self.fault=='input':
            source['jobs'].reverse()
        return NS(plan=plan,source=self.source)

    def drive(self,watch,res,**kw):
        self.events.append('drive')
        d=self.worker
        d.root=self.root
        logs=self.root/'runtime'
        d.hb=d.spawn()
        d.point=dict(sink=fx.key(70),daa=2050,blue=4100)
        d.view=dict(currentGeneration=dict(generation=7),selectedTip=d.point['sink'],nowDaa=2050,
                    selectedTipBlueScore=4100)
        d.genesis,d.commit,d.start=self.genesis,self.commit,watch.started
        d.active=document(logs/'active.json')
        path=logs/'drive'
        path.mkdir(mode=0o700)
        fleet=NS(ids=self.peers,epochs=[0]*8,source_turns=True,fleet=lambda synced:d.point,after=self.native)
        rounds=NS(fleet=fleet,point=d.point,committee=d.view,generation=d.view['currentGeneration'])
        d.drive=NS(root=self.root,path=path,permit=self.root/'run/heartbeat-permit.json',
                   rounds=rounds,fleet=fleet,finished=True,failed=False)
        reg=dict(started=d.start,driveDeadline=d.start+7155,stopDeadline=d.start+7200,driver='a'*64,
                 pid=os.getpid(),heartbeat=d.hb.pid,source=d.commit,genesis=d.genesis,initial=d.point,peers=self.peers,
                 active=sha256(canonical(d.active)).hexdigest(),verified=d.active['verified'])
        issue_once(path/'paid-drive-start.json',reg)
        d.controller=parent.Parent(d.drive,d.hb,watch,d.start+7155,lambda:True,d.active)
        d.jobs()
        result=d.run_session()
        d.controller.publish(result)
        data=document(self.target)
        data['cases'][0].update(status='BLOCKED',result='fixture',next='real run')
        self.target.write_bytes(canonical(data))
        return result

    def invoke(self):
        return trial.run(self.plan,self.root,self.build,release=self.release,assets=self.assets,new_authority=lambda:self.authority,base=43100,
                         heartbeat=self.heartbeat,
                         runner=NS(run=self.drive),extra_base=43200)

    def test_two_tasks_all_contexts_and_terminal_receipts(self):
        result=self.invoke()
        self.assertEqual(result,document(self.home/'paired-closed.json'))
        self.assertEqual(result['pairedResultSha256'],sha256((self.root/'runtime/paid-parent-result.json').read_bytes()).hexdigest())
        self.assertEqual(self.events,['genesis','four','miner stopped','fund','readers','readers stopped','four stopped','restarted',
                                      'inventory','drive','close','nodes stopped'])
        self.assertEqual(document(self.target)['cases'][0]['status'],'BLOCKED')
        with self.assertRaises(ValueError):
            self.invoke()

    def reject(self,fault):
        self.fault=fault
        with self.assertRaises(ValueError):
            self.invoke()
        self.assertFalse((self.home/'paired-closed.json').exists())

    def test_unsigned_geometry_never_rebinds_candidate(self):
        raw=ECONOMICS.read_bytes()
        native,source=inputs(self.genesis,'b'*40)
        preview=jp.paired_preview(native,source,raw)
        self.assertFalse(any(preview[k] for k in ('sameBuild','launchAuthorized','signingAuthorized','qualification')))
        self.assertNotIn('jobs',preview)
        self.assertEqual([v['window']['panelReleaseDaa'] for v in preview['projections']],[1567,1883])
        with self.assertRaises(ValueError):
            jp.derive(native,source,raw)
        source['candidate']=self.commit
        with self.assertRaises(ValueError):
            jp.paired_preview(native,source,raw)

    def test_wrong_inspector_before_genesis(self):
        self.inspect_check.side_effect = ValueError("wrong inspector")
        with self.assertRaisesRegex(ValueError, "wrong inspector"):
            self.invoke()
        self.assertFalse(self.root.exists())
        self.assertFalse(self.events)

    def test_missing_provider_before_genesis(self):
        del self.authority.approve_pair
        with self.assertRaisesRegex(ValueError,'approval provider'):
            self.invoke()
        self.assertFalse(self.root.exists())
        self.assertEqual(self.events,['close'])

    def test_wrong_build_before_new_db(self):
        self.artifacts['commit']='1'*40
        self.reject('')
        self.assertFalse(self.events)
        self.assertFalse(self.root.exists())

    def test_cross_session_credit_and_inexact_limits(self):
        for change in [dict(jobs=2.0),dict(maxRequests=3.0),dict(limits=[3000.0,7200,45,5554025]),
                       dict(genesis=self.genesis),dict(DB='/other')]:
            self.data['profile']=canonical(dict(self.profile,**change)).decode()
            self.plan.write_bytes(canonical(self.data))
            self.reject('')
        self.data['profile']=canonical(self.profile).decode()
        self.data['cases'][0].update(status='BLOCKED',result='other run',next='new run')
        self.plan.write_bytes(canonical(self.data))
        self.reject('')
        self.assertFalse(self.events)

    def test_unreviewed_build_cannot_open_authority(self):
        self.check.side_effect = ValueError('release')
        self.reject('')
        self.check.assert_called_once_with(self.build,self.artifacts,self.release)
        self.assertFalse(self.events)
        self.assertFalse(self.root.exists())

    def test_missing_bundle_before_authority(self):
        self.tools.side_effect = ValueError('helper')
        self.reject('')
        self.assertFalse(self.events)

    def test_helper_revision_before_authority(self):
        self.revisions.side_effect=ValueError('mixed build')
        self.reject('')
        self.revisions.assert_called_once_with(self.build,self.artifacts,self.release)
        self.assertFalse(self.events)
        self.assertFalse((self.home/'paired-start.json').exists())

    def test_failed_projection_before_launch(self):
        self.project.side_effect = ValueError('bad keys')
        self.reject('')
        self.assertEqual(self.events,['genesis','close'])

    def test_leaked_miner_before_funding(self):
        self.reject('leaked')
        self.assertNotIn('fund',self.events)

    def test_changed_reservations_before_funding(self):
        self.confirm.side_effect = lambda *args, **kwargs: self.reserve(*args, **kwargs).upper()
        self.reject('')
        self.assertIn('four',self.events)
        self.assertNotIn('fund',self.events)

    def test_moving_opening_before_funding(self):
        self.confirm.side_effect = ValueError('different UTXOs')
        self.reject('')
        self.assertIn('four',self.events)
        self.assertNotIn('fund',self.events)

    def test_wrong_parser_before_funding(self):
        self.probe.side_effect = ValueError('unknown argument')
        self.reject('')
        self.probe.assert_called_once_with(self.root,self.cfg,self.native)
        self.assertEqual(self.events,['genesis','close'])
        self.assertTrue(self.target.exists())

    def test_changed_pair_before_funding(self):
        self.identify.return_value = 'b'*64
        self.reject('')
        self.assertEqual(self.events,['genesis','close'])

    def test_asset_missing_before_authority(self):
        self.assets_check.side_effect = ValueError('missing asset')
        self.reject('')
        self.assertFalse(self.events)
        self.assertFalse(self.root.exists())

    def test_failed_second_input_before_funding(self):
        self.prepared.side_effect = ValueError('second decode')
        self.reject('')
        self.assertEqual(self.events,['genesis','close'])

    def test_wrong_payer_before_funding(self):
        self.stage.side_effect = ValueError('different bond')
        self.reject('')
        self.assertEqual(self.events,['genesis','close'])

    def test_replaced_after_funding(self):
        self.rechecked.side_effect = ValueError('changed input')
        self.reject('')
        self.assertIn('restarted',self.events)
        self.assertNotIn('inventory',self.events)

    def test_inventory_reorders_jobs(self):
        self.reject('input')
        self.assertNotIn('drive',self.events)

    def test_wrong_successor_after_preparation(self):
        self.reject('calendar')
        self.assertNotIn('four',self.events)

    def test_wrong_successor_before_preparation(self):
        spec,edge,_=trial.calendar()
        config=trial.decode(spec.read_bytes())
        for start in (163,162.0):
            config['successor_windows'][1][0]=start
            with self.assertRaises(ValueError):
                trial._calendar(config,trial.decode(edge.read_bytes()))

    def test_changed_before_opening(self):
        self.reject('plan')
        self.assertNotIn('four',self.events)

    def test_suppressed_reader_error(self):
        self.reject('suppressed')
        self.assertNotIn('restarted',self.events)

    def test_changed_before_restart(self):
        self.reject('ledger')
        self.assertNotIn('restarted',self.events)

    def test_new_selection(self):
        self.reject('selection')
        self.assertNotIn('inventory',self.events)

    def test_first_job_only(self):
        self.reject('one')
        self.assertNotIn('drive',self.events)

    def test_premature_authority_is_sealed(self):
        self.authority.started-=3001
        self.reject('')
        self.assertEqual(self.events,['close'])

    def test_node_shutdown_failed_after_observation(self):
        self.reject('shutdown')
        self.assertIn('drive',self.events)

    def test_late_receipt_change(self):
        self.reject('late')
        self.assertIn('drive',self.events)


class Monitor(unittest.TestCase):
    def setUp(self):
        self.enterContext(patch.dict(os.environ, RETRY_SCOPE=parent.PAIRED))
        self.enterContext(patch.object(parent.runtime, 'SETUP_SECONDS', 3000))
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()/'run'
        self.root.mkdir(mode=0o700)
        self.path = self.root/'paid-worker-runtime/started.json'
        self.path.parent.mkdir(mode=0o700,parents=True)
        self.start = 1000
        self.now = 1001
        self.enterContext(patch('time.monotonic',side_effect=lambda:self.now))
        self.enterContext(patch('time.monotonic_ns',side_effect=lambda:self.now*10**9))
        self.enterContext(patch('testnet12_tb1_edge_worker.paired_watch.space'))
        self.auth=NS(started=self.start)
        self.record=dict(pids=list(range(110,122)),monotonicNs=self.now*10**9,qualification=False)

    def watch(self):
        return Watch(self.root,self.auth,())

    def store(self,**changes):
        self.path.write_bytes(parent.encode(dict(self.record,**changes)))
        self.path.chmod(0o600)

    def test_original_start_separate_ready_and_stop_deadlines(self):
        w=self.watch()
        self.assertTrue(w.guard())
        self.store()
        self.assertTrue(w.guard())
        self.now=self.start+7154
        self.assertTrue(w.guard())
        self.now+=1
        with self.assertRaises(ValueError):
            w.guard()
        self.assertTrue(w.stopping.is_set())

    def test_missing_ready_at_deadline_is_terminal(self):
        w=self.watch()
        self.path.touch(mode=0o600)
        self.assertTrue(w.guard())
        self.now=self.start+3000
        with self.assertRaises(ValueError):
            w.guard()
        self.store()
        with self.assertRaises(ValueError):
            w.guard()

    def test_reject_partial_worker_sets_duplicate_and_reset(self):
        for changes in [dict(pids=list(range(5,12))),dict(pids=[12]*12),dict(qualification=True),
                        dict(monotonicNs=999*10**9),dict(monotonicNs=1002*10**9)]:
            with self.subTest(change=changes):
                self.store(**changes)
                with self.assertRaises(ValueError):
                    self.watch().guard()
        self.store()
        w=self.watch()
        self.assertTrue(w.guard())
        self.auth.started+=1
        with self.assertRaises(ValueError):
            w.guard()

    def test_same_bytes_replacement_and_stop(self):
        self.store()
        w=self.watch()
        self.assertTrue(w.guard())
        self.path.rename(self.path.with_suffix('.old'))
        self.store()
        with self.assertRaises(ValueError):
            w.guard()
        w=self.watch()
        (self.root/'STOP').touch()
        with self.assertRaises(ValueError):
            w.guard()

    def test_boundary_at_setup_and_shutdown(self):
        w=self.watch()
        self.now=self.start+3000
        self.store(monotonicNs=self.now*10**9)
        with self.assertRaises(ValueError):
            w.guard()
        self.now=self.start+1
        w=self.watch()
        w.shutdown=True
        w.closing.set()
        w.done.set()
        self.now=self.start+7199
        w.check_closed()
        self.now+=1
        with self.assertRaises(ValueError):
            w.check_closed()

    def test_stop_preserves_first_space_sample_across_polls(self):
        from testnet12_tb1_trial_local import space
        watch = self.watch()
        with patch('testnet12_tb1_edge_worker.paired_watch.space', space), \
                patch('shutil.disk_usage', return_value=NS(free=(12 << 30)-1)):
            with self.assertRaisesRegex(ValueError, 'below 12 GiB'):
                watch.guard()
        with self.assertRaisesRegex(ValueError, 'stop flag'):
            watch.guard()
        with patch.object(watch.done, 'wait', return_value=False):
            watch._monitor()
        for directory in (self.root.parent, self.root):
            self.assertEqual((directory/'STOP').read_bytes(), b'paired parent stopped')
        path = self.root/'watch-failure.json'
        record = document(path)
        self.assertEqual(record['reason'], 'below 12 GiB stop threshold')
        self.assertEqual(record['freeAtCheck'], (12 << 30)-1)
        self.assertFalse(record['qualification'])
        watch._save_failure()
        self.assertEqual(document(path), record)

    def test_signal_and_external_marker_do_not_grant_resume(self):
        watch = self.watch()
        watch._on_signal(15, None)
        watch._on_signal(2, None)
        with self.assertRaisesRegex(ValueError, 'stop flag'):
            watch.guard()
        self.assertEqual(watch.first_failure['signal'], 15)
        other = self.watch()
        (self.root/'STOP').write_bytes(b'operator')
        with patch.object(other.done, 'wait', return_value=False):
            other._monitor()
        self.assertEqual((self.root/'STOP').read_bytes(), b'operator')
        self.assertEqual(document(self.root/'watch-failure.json')['reason'], 'stop marker')
        self.assertTrue(other.stopping.is_set())

    def test_diagnostic_failure_never_reopens_or_leaks_input(self):
        watch = self.watch()
        with patch('testnet12_tb1_edge_worker.paired_watch.space', side_effect=OSError('opaque-input')):
            with self.assertRaises(OSError):
                watch.guard()
        self.assertNotIn('opaque-input', str(watch.first_failure))
        with patch.object(parent.runtime, 'exclusive', side_effect=OSError('no space')):
            watch._save_failure()
        self.assertTrue(watch.stopping.is_set())
