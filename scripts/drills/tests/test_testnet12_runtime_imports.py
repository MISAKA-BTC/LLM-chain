"""Regression for the initial RPC observation and the later lifecycle gate."""
from pathlib import Path
import sys
import tempfile
import types
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from testnet12_runtime_imports import pin_drill_imports


class RuntimeImports(unittest.TestCase):
    def test_early_sys_access_and_repeated_observation(self):
        source = """import sys
def observe():
    original = sys.path
    from testnet12_lifecycle_preflight import selected
    return selected, original
"""
        name = "testnet12_lifecycle_preflight"
        mock = types.ModuleType(name)
        mock.selected = object()
        with tempfile.TemporaryDirectory() as directory, patch.dict(sys.modules, {name: mock}), patch.object(sys, 'path', sys.path.copy()):
            path = Path(directory).resolve()
            namespace = {}
            exec(pin_drill_imports(source, path), namespace)
            for _ in range(3):
                value, paths = namespace["observe"]()
                self.assertIs(value, mock.selected)
                self.assertEqual(paths[0], str(path))
                self.assertEqual(paths.count(str(path)), 1)

    def test_cold_miner_import_uses_fixed_fleet_before_lifecycle(self):
        import subprocess
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            fixed = root / "fixed"
            fixed.mkdir()
            (root / "palw_fleet_pin.py").write_text("observe = 0")
            (fixed / "palw_fleet_pin.py").write_text("observe = 1\nclass SelectionLost(Exception): pass")
            (fixed / "testnet12_lifecycle_preflight.py").write_text("from palw_fleet_pin import SelectionLost")
            source = """from palw_fleet_pin import observe
from testnet12_lifecycle_preflight import SelectionLost
assert observe == 1
"""
            subprocess.run([sys.executable, "-B", "-S", "-c", pin_drill_imports(source, fixed)],
                           cwd=root, env={}, check=True, timeout=10)

    def test_distinct_timing_profile_and_catalog(self):
        import hashlib
        import json
        from testnet12_runtime_imports import REWARD_MODULES, pin_timing_profile
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory).resolve()
            modules = ('paid_inference_timing', 'paid_autonomous_four', 'testnet12_lifecycle_preflight', *REWARD_MODULES)
            files = {}
            for module in modules:
                file = path / (module + '.py')
                file.write_text('# fixed observer')
                files['scripts/drills/' + file.name] = hashlib.sha256(file.read_bytes()).hexdigest()
            ledger = path / 'profile.json'
            ledger.write_text(json.dumps(dict(nativeSource='a'*40, drillSource='b'*40, files=files)))
            digest = hashlib.sha256(ledger.read_bytes()).hexdigest()
            src = f"""def paired_launch(fleet,candidate,manifest,catalog):
    elapsed=timing["intervalNs"]
    require(timing["within600Seconds"] is read(workers/"cadence-verdict.json")["accepted"])
    return award,timing

def main():
    catalog=fixed_gate(cfg,candidate)
    inputs = [Path({str(path/'paid_autonomous_four.py')!r}),Path({str(path/'testnet12_lifecycle_preflight.py')!r}),
              Path(cfg["workspace"])/"scripts/drills/paid_inference_timing.py"]
    if ready:
        award,timing=paired_launch(fleet,candidate,manifest,catalog)
        cadence=timing["within600Seconds"]
        events(within600=cadence)
        save(dict(awardReport=dict(path=str(award),sha256=sha(award)),unassistedSuccessfulRuns=int(cadence),
                  inferenceTiming=timing,acceptancePassed=cadence,observedUnixNs=time.time_ns()))
        if point["checkpoint"]["daa"]>=2034:
            pass
        success=dict(status="TWO_FRESH_CLAIM_UNATTENDED_FUNCTIONAL_RUN_PASSED" if cadence else "TWO_AWARDS_CADENCE_FAILED",
                    unassistedSuccessfulRuns=int(cadence),acceptancePassed=cadence)
"""
            def build():
                return pin_timing_profile(src, 'run_eight_release.py', path, ledger, digest, 'a'*40)
            result = build()
            self.assertIn(str(path/'paid_inference_timing.py'), result)
            self.assertIn('--check-observers', result)
            self.assertIn('two-job-v1', result)
            for module in REWARD_MODULES:
                self.assertIn(str(path/(module+'.py')), result)
            self.assertIn(str(path/'palw_fleet_pin.py'), result)
            contents = ledger.read_bytes()
            old = json.loads(contents)
            del old['files']['scripts/drills/palw_fleet_pin.py']
            ledger.write_text(json.dumps(old))
            with self.assertRaisesRegex(ValueError, 'incomplete reward observer profile'):
                pin_timing_profile(src, 'run_eight_release.py', path, ledger,
                                   hashlib.sha256(ledger.read_bytes()).hexdigest(), 'a'*40)
            ledger.write_bytes(contents)
            self.assertIn('b'*40, result)
            self.assertNotIn('cfg["workspace"]', result)
            self.assertIn('acceptancePassed=measured', result)
            self.assertNotIn('TWO_AWARDS_CADENCE_FAILED', result)
            self.assertIn('within600=timing["within600Seconds"]', result)
            (path/'paid_inference_timing.py').write_text('# other')
            with self.assertRaises(ValueError):
                build()


    def test_reward_staging_is_complete_and_cannot_extend_holder_frontier(self):
        from testnet12_runtime_imports import _stage_reward_observation as stage
        miner = "save(P / 'miner-worker.json', dict(node=0, command='mine-paid-series', manifest=m))"
        name = 'miner-worker-preparation/prepare.py'
        ready = stage(miner, name)
        self.assertIn("modelIds=[MODEL['classId']] * 2", ready)
        with self.assertRaises(ValueError):
            stage(ready, name)
        controller = """def main():
    if active:
        save(dict(awardReport=dict(path=str(award),sha256=sha(award)),unassistedSuccessfulRuns=int(measured),
                  inferenceTiming=timing,acceptancePassed=measured,observedUnixNs=time.time_ns()))
        if point["checkpoint"]["daa"]>=2034:
            pass
        success=dict(status="TWO_FRESH_CLAIM_UNATTENDED_FUNCTIONAL_RUN_PASSED",
                     acceptancePassed=measured)
"""
        with self.assertRaisesRegex(ValueError, 'holder frontier'):
            stage(controller.replace('2034', '2035'), 'run_eight_release.py')
        result = stage(controller, 'run_eight_release.py')
        self.assertLess(result.index('bothSettled'), result.index('success=dict'))
        self.assertIn('unassistedSuccessfulRuns=0', result)
        self.assertIn('acceptancePassed=False,settlementCheckPending=True', result)
        self.assertLess(result.index('isChainBlock'), result.index('success=dict'))

    def test_worker_stage_keeps_guard_and_stop_path(self):
        from testnet12_runtime_imports import _stage_reward_observation as stage
        worker = """def terminal_receipts(workers, children, files):
    outcomes = []
    for i, worker in enumerate(workers[1:], 1):
        if children[i].poll() != 0:
            continue
        req = worker['request']
        row = files[i]
        if row.get('outcome') not in ('g14_approved', 'public_final', 'palw_awarded'):
            continue
        outcomes.append(row)
    return outcomes

def run():
    pin, nodes, _unused, argv, builders, review = prepare(manifest)
    handles = []
    try:
        while True:
            base = common_tip()
            if base and all((rpc(n, 'getServerInfo')['isSynced'] for n in nodes)) and (common_tip() == base):
                break
        need(all((p.poll() is None for p in children.values())), 'a follower ended before the Miner started')
        guard()
        launch(0)
        while time.monotonic() < deadline:
            guard(setup=False)
            if observed < 2 and time.monotonic() >= next_sample:
                sample()
            for i, proc in children.items():
                rc = proc.poll()
                if i in builders and rc == 0 and (i not in seen):
                    seen.add(i)
                    record = files[i]
                    if record['outcome'] == 'palw_awarded':
                        receipts.append(record)
            need(len(seen) < len(builders) or len({r['claim'] for r in receipts}) >= 2, 'builders ended without two natural awards')
            if pair:
                save('cadence-verdict.json', cadence_verdict(result['paidInferenceTiming']))
                while True:
                    stages = stage_evidence(e, terminal_receipts(workers, children, files))
                    if stages['verified'] or all((children[i].poll() is not None for i in range(1, len(argv)))):
                        break
                    if time.monotonic() >= deadline - 1:
                        break
                    guard(setup=False)
                    time.sleep(0.25)
                save('claim-stage-evidence.json', stages)
                need(stages['verified'], 'incomplete G14, public Final, award or reward lock evidence')
                return
    finally:
        sample()
        save('incomplete-observations.json', dict(accepted=False, outcomes=terminal_receipts(workers, children, files) if len(children) == len(workers) else []))
        cleanup()
"""
        result = stage(worker, 'worker-attach/attach.py')
        self.assertLess(result.index('reward_watch = attach_observer'), result.index('launch(0)'))
        self.assertIn('guard()\n        launch(0)', result)
        self.assertIn('guard(setup=False)\n            reward_watch.tick()', result)
        self.assertLess(result.index('reward_watch.close()'), result.index('cleanup()'))
        self.assertLess(result.index('reward_watch.supply_pair('), result.index('reward_watch.poll_pair('))
        self.assertLess(result.index('reward_watch.poll_pair('), result.index('stages = stage_evidence'))
        # Run the generated receipt loop in isolation. The last child exits
        # between two polls, so a fresh exit check after a stale read loses it.
        import ast
        from unittest.mock import Mock
        self.assertIn('outcomes=terminal_receipts(workers, children, files, include_releases=True)', result)
        self.check_incomplete_builder_receipts(result)
        for before, after in ((" < deadline:", " < deadline + 600:"), (" >= 2,", " >= 1,"),
                              (" == 'palw_awarded':", " != 'unawarded_reservation_released':")):
            with self.subTest(before=before), self.assertRaisesRegex(ValueError, 'bounded builder'):
                stage(worker.replace(before, after), 'worker-attach/attach.py')
        loop, = (n for n in ast.walk(ast.parse(result)) if isinstance(n, ast.While)
                 and 'reward_watch.poll_pair' in ast.unparse(n.body[0]))
        code = compile(ast.Module(body=[loop], type_ignores=[]), 'receipt-loop', 'exec')
        for exit_code, valid, expected in [(0, True, True), (1, True, False), (0, False, False)]:
            child = Mock()
            child.poll.side_effect = [None, exit_code, exit_code, exit_code]
            clock = Mock()
            clock.monotonic.return_value = 0
            env = dict(children={1: child}, argv=[0, 1], files={}, workers=[], e=None,
                       deadline=10, time=clock, guard=Mock(), reward_watch=Mock(), at_frontier=Mock(),
                       terminal_receipts=lambda w, c, f: c[1].poll() == 0,
                       stage_evidence=lambda e, received: dict(verified=received and valid))
            exec(code, env)
            self.assertIs(env['stages']['verified'], expected)
            if not expected:
                env['guard'].assert_called_once_with(setup=False)
                clock.sleep.assert_called_once_with(0.25)
        with self.assertRaises(ValueError):
            stage(worker.replace(' or all((children', ' or any((children'), 'worker-attach/attach.py')
        self.assertLess(result.index('seal_stage_packets(ROOT,'), result.index("save('claim-stage-evidence.json'"))
        self.assertIn('reward_watch.observe_pair(watch_guard, at_frontier)', result)
        self.assertIn('if reward_watch is not None:\n                    break', result)
        self.assertIn('for node in observer_nodes:', result)
        self.assertIn('watch_guard(setup=False)', result)
        with self.assertRaises(ValueError):
            stage(worker.replace('prepare(manifest)', 'pass'), 'worker-attach/attach.py')

    def check_incomplete_builder_receipts(self, result):
        import ast
        from unittest.mock import Mock
        env = dict(sha=lambda _: 'a'*64)
        exec(result, env)
        read = env['terminal_receipts']
        req = dict(operation=dict(stage='award'), slot=1)
        workers = [{}, dict(request=dict(req, slot=0)), dict(request=req)]
        children = {i: Mock() for i in range(3)}
        for child in children.values():
            child.poll.return_value = 0
        award = dict(outcome='palw_awarded', claim='a'*128)
        release = dict(outcome='unawarded_reservation_released', claim='b'*128, reservation='c'*128,
                       execClose='d'*128, slot=1, stateAt='e'*128, stateDaa=100, expiresAt=100,
                       released=0, stateRoot='f'*128, sink='1'*128)
        files = {1: award, 2: dict(release, extra='unrelated')}
        self.assertEqual(read(workers, children, files), [award])
        saved = read(workers, children, files, include_releases=True)
        self.assertEqual(saved, [award, dict(release, workerIndex=2, stage='award', stdoutSha256='a'*64,
                                              qualification=False)])
        for change in (dict(outcome='source_request_published'), dict(outcome='source_request_allowance_exhausted'),
                       dict(slot=0), dict(expiresAt=101), dict(claim='bad'), dict(released=True)):
            files[2] = dict(release, **change)
            self.assertEqual(read(workers, children, files, include_releases=True), [award])
        files[2] = release
        children[2].poll.return_value = None
        self.assertEqual(read(workers, children, files, include_releases=True), [award])
        # Exercise the staged builder gate independently of the award reviewer.
        loop, = (n for n in ast.walk(ast.parse(result)) if isinstance(n, ast.While)
                 and ast.unparse(n.test) == 'time.monotonic() < deadline')
        gate_body = [n for n in loop.body if isinstance(n, ast.For) or ast.unparse(n).startswith('need(len(seen)')]
        self.assertEqual(len(gate_body), 2)
        gate = compile(ast.Module(body=gate_body, type_ignores=[]), 'builder-gate', 'exec')
        def need(ok, message):
            if not ok:
                raise ValueError(message)
        env.update(children=children, builders={1, 2}, seen=set(), files=files, receipts=[], need=need)
        exec(gate, env)
        self.assertEqual(env['receipts'], [award])
        children[2].poll.return_value = 0
        with self.assertRaisesRegex(ValueError, 'without two natural awards'):
            exec(gate, env)
        self.assertEqual(env['receipts'], [award])

    def test_staged_worker_reports_a_slow_measurement_without_rejecting_it(self):
        from testnet12_runtime_imports import _stage_interval_measurement
        src = """def cadence_verdict(timing, begin, end, interval, clock, result):
    result['wallClockQualification'] = clock['mode'] == 'wall' and result['paidInferenceTiming']['within600Seconds']
    return dict(accepted=timing['within600Seconds'], intervalNs=interval)
"""
        name = 'worker-attach/attach.py'
        ns = {}
        exec(_stage_interval_measurement(src, name), ns)
        timing = dict(within600Seconds=False, wallClockQualification=False)
        out = dict(paidInferenceTiming=timing)
        delta = 600_000_000_001
        def measure(end):
            return ns['cadence_verdict'](timing, 1, end, delta, dict(mode='accelerated'), out)
        self.assertTrue(measure(delta + 1)['accepted'])
        self.assertFalse(out['wallClockQualification'])
        self.assertFalse(measure(delta)['accepted'])
        with self.assertRaises(ValueError):
            _stage_interval_measurement(src + src, name)


class MinerStopInventory(unittest.TestCase):
    def setUp(self):
        import json
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.run_dir = Path(tmp.name).resolve() / 'runtime-eight-123'
        self.directory = self.run_dir / 'ordinary-workers'
        self.directory.mkdir(parents=True)
        self.cfg = dict(genesis='1' * 128, sourceCommit='2' * 40)
        binary = dict(path='/example/miner', sha256='3' * 64)
        (self.directory / 'manifest.json').write_text(json.dumps(dict(
            self.cfg, workerBinary=binary, workers=[dict(command='panel'), dict(command='mine-paid-series')])))
        (self.directory / 'worker-1-started.json').write_text(json.dumps(dict(
            sourceCommit=self.cfg['sourceCommit'], index=1, executable=binary['path'], binarySha256=binary['sha256'])))
        self.output = self.directory / 'worker-1.stdout'
        self.row = dict(outcome='original_included', slot=0, deadline=123, claim='4'*128, originalBlock='5'*128,
                        execClose='6'*128, sink='7'*128, selectedParent='8'*128, certificate='9'*128, stateRoot='a'*128)
        (self.directory / 'worker-0.stdout').write_text(json.dumps(dict(self.row, claim='b'*128)) + '\n')

    def test_bounded_public_receipts_only(self):
        import json
        import hashlib
        from testnet12_runtime_imports import miner_original_candidates
        data = b'{"transactionIds":[]}\n' + b''.join(json.dumps(row).encode() + b'\n' for row in (
            dict(self.row, outcome='archive_delivered', claim='c'*128), dict(self.row, claim='d'*128, slot=True),
            dict(self.row, claim='e'*128, certificate=''), self.row, self.row, dict(self.row, claim='f'*128)))
        self.output.write_bytes(data + json.dumps(dict(self.row, claim='a'*128)).encode())
        source, = miner_original_candidates(self.run_dir, self.cfg)
        self.assertEqual(source['claimIds'], ['4'*128, 'f'*128])
        self.assertEqual(source['prefixSha256'], hashlib.sha256(data).hexdigest())
        self.assertEqual(source['prefixBytes'], len(data))
        self.assertNotIn('certificate', json.dumps(source))

    def test_unrelated_or_indirect_output_is_rejected(self):
        from testnet12_runtime_imports import miner_original_candidates
        self.output.write_text('{}\n')
        for override in [dict(genesis='f'*128), dict(sourceCommit='a'*40)]:
            with self.assertRaises(ValueError):
                miner_original_candidates(self.run_dir, dict(self.cfg, **override))
        with self.output.open('wb') as out:
            out.truncate((4 << 20) + 1)
        with self.assertRaises(ValueError):
            miner_original_candidates(self.run_dir, self.cfg)
        self.output.unlink()
        self.output.symlink_to(self.directory/'worker-0.stdout')
        with self.assertRaises(ValueError):
            miner_original_candidates(self.run_dir, self.cfg)


class InitialRecoveryFence(unittest.TestCase):
    """The TB1 window opens one DAA before ROLE reconnects all eight peers."""

    TEMPLATE = """class Setup:
    def cut(self, deadline=732, minimum=0):
        if (minimum, deadline) == (40, 103):
            snap = runtime.snapshot(timeout=120, deadline=deadline)
            if stopped():
                raise RuntimeError('stop')
        else:
            snap = runtime.snapshot(timeout=20)
        h = snap['checkpoint']
        require(h['daa'] < deadline, 'original deadline reached')
        if h['daa'] < minimum:
            return None
        return snap

    def wait_daa(self, minimum, deadline):
        until = time.monotonic() + 3600
        while time.monotonic() < until:
            s = self.cut(deadline, minimum)
            if s:
                return s
            time.sleep(0.3)
        raise TimeoutError()
"""

    def setUp(self):
        from contextlib import closing, ExitStack
        from unittest.mock import Mock
        from testnet12_supplier_authority import stage_authority

        def require(condition, message):
            if not condition:
                raise ValueError(message)

        self.mesh = dict(fullMesh=True, candidates=8, nodes=[
            dict(peer=str(i), importEpoch=0, genesis='g', schedule='s', params='p') for i in range(8)])
        self.connections = Mock(return_value=self.mesh)
        self.snapshot = Mock()
        self.stop = Mock(return_value=False)
        lifecycle = types.SimpleNamespace(candidate_connections=self.connections)
        modules = patch.dict(sys.modules, testnet12_lifecycle_preflight=lifecycle)
        modules.start()
        self.addCleanup(modules.stop)
        runtime = types.SimpleNamespace(snapshot=self.snapshot, imports=lambda: (Mock, None, LookupError),
                                        nodes=lambda: [dict(ports=dict(json=100+i)) for i in range(8)])
        ns = dict(runtime=runtime, read=lambda _: dict(eightCandidateObservation=dict(mesh=self.mesh)),
                  closing=closing, ExitStack=ExitStack, require=require, stopped=self.stop,
                  time=types.SimpleNamespace(monotonic=lambda: 1, sleep=lambda _: None))
        self.stage = lambda src: stage_authority(src, 'initial-setup/setup_common.py')
        exec(self.stage(self.TEMPLATE), ns)
        self.ctx = ns['Setup']()
        self.ctx.cfg = {}
        self.ctx.gate = 'gate'
        self.ctx.g = 'g'
        self.ctx.same_observers = Mock()
        self.ctx.manifest = dict(commonRoleReleaseV2=dict(descriptor=dict(genesis='g', activation_daa=41)))

    def snap(self, daa, parent=None):
        return dict(checkpoint=dict(daa=daa, parentDaa=daa-1 if parent is None else parent))

    def test_wait_on_reads_across_40_41_and_partial_mesh_then_resample(self):
        self.snapshot.side_effect = [self.snap(40), self.snap(41), self.snap(43, 40), self.snap(43), self.snap(44), self.snap(45)]
        self.connections.side_effect = [ValueError('eight-candidate full mesh is incomplete'), self.mesh]
        self.assertEqual(self.ctx.wait_daa(40, 103), self.snap(45))
        self.assertEqual(self.ctx.same_observers.call_count, 6)
        self.assertEqual(self.connections.call_count, 2)
        for call in self.connections.call_args_list:
            self.assertEqual((len(call.args[0]), call.args[2]), (8, 103))
        self.assertEqual([c.kwargs for c in self.snapshot.call_args_list],
                         [dict(timeout=120, deadline=103)]*6)

    def test_original_deadline_or_backward_reorg_during_handoff(self):
        for last in [self.snap(103), self.snap(41), ValueError('original EXEC window elapsed')]:
            self.snapshot.side_effect = [self.snap(42), last]
            with self.subTest(last=last), self.assertRaises(ValueError):
                self.ctx.wait_daa(40, 103)

    def test_import_change_missing_peer_wrong_network_or_stopped(self):
        from copy import deepcopy
        changed = deepcopy(self.mesh)
        changed['nodes'][7]['importEpoch'] += 1
        self.snapshot.return_value = self.snap(42)
        self.connections.side_effect = [changed, ValueError('candidate connects outside the isolated fleet'),
                                        ValueError('candidate fleet profile mismatch')]
        for reason in ('identities changed', 'outside', 'profile mismatch'):
            with self.assertRaisesRegex(ValueError, reason):
                self.ctx.wait_daa(40, 103)
        self.stop.return_value = True
        with self.assertRaisesRegex(RuntimeError, 'stop'):
            self.ctx.cut(103)

    def test_wrong_activation_and_changed_template_refused(self):
        self.ctx.manifest['commonRoleReleaseV2']['descriptor']['activation_daa'] = 42
        self.snapshot.return_value = self.snap(44)
        with self.assertRaisesRegex(ValueError, 'boundary'):
            self.ctx.wait_daa(40, 103)
        with self.assertRaises(ValueError):
            self.stage(self.TEMPLATE.replace('timeout=120', 'timeout=20'))
        with self.assertRaises(ValueError):
            self.stage(self.stage(self.TEMPLATE))

    def test_retry_only_known_transport_closures(self):
        self.snapshot.return_value = self.snap(43)
        self.connections.side_effect = [RuntimeError('the server closed during the handshake'),
                                        RuntimeError('the server closed the connection'),
                                        RuntimeError('the server sent a close frame'), self.mesh,
                                        RuntimeError('getConnectedPeerInfo: rejected')]
        self.assertEqual(self.ctx.wait_daa(40, 103), self.snap(43))
        self.assertEqual(self.connections.call_count, 4)
        with self.assertRaisesRegex(RuntimeError, 'rejected'):
            self.ctx.wait_daa(40, 103)

    def test_later_funding_read_unchanged(self):
        self.snapshot.return_value = self.snap(200)
        self.assertEqual(self.ctx.cut(), self.snap(200))
        self.snapshot.assert_called_once_with(timeout=20)
        self.connections.assert_not_called()


class AwardProducerBinding(unittest.TestCase):
    def test_attach_checks_both_fresh_approvals_against_live_peer(self):
        from testnet12_supplier_authority import stage_authority
        source = """def check(workers, facts, producers, read, need, save):
    save('node-processes.json', facts)
"""
        filename = 'worker-attach/attach.py'
        scope = {}
        exec(stage_authority(source, filename), scope)

        def require(ok, message):
            if not ok:
                raise ValueError(message)

        def check(peer='current', seat=0, count=2, cap=3, total=3):
            def read(name):
                return {'operation': dict(stage=name, source_authority=dict(expected_producer_peer=peer, max_requests=cap, session_max_requests=total))}
            workers = [{}, dict(request=dict(path='replay'), node=3)]
            workers.extend(dict(request=dict(path='award'), node=seat) for _ in range(count))
            scope['check'](workers, [dict(peerId='current')], [0], read, require, lambda *_: None)
        check()
        for changes in [dict(peer='old'), dict(seat=2), dict(count=1), dict(cap=4), dict(total=6)]:
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                check(**changes)
        with self.assertRaises(ValueError):
            stage_authority(source.replace('save(', 'log('), filename)

    def test_award_peer_is_bound_after_the_producer_restart(self):
        from testnet12_supplier_authority import stage_authority
        filename = 'panel-worker-preparation/seal_from_miner.py'
        source = """def seal(root, read, require):
    out = dict(sourceDirectory='owned')
    cfg = dict(genesis='g')
    maximum = 3
    for initial,entry,record in zip([0],[1],[2]):
        for stage,node in [('final',1),('award',2)]:
            if stage=='award':
                return node,dict(directory=out['sourceDirectory'],max_requests=maximum)
"""
        scope = dict(Path=Path)
        exec(stage_authority(source, filename), scope)
        root = Path('/test/panel')
        runtime = types.SimpleNamespace(__file__='/test/runtime_common.py',
                                        rpc=lambda i,m: dict(p2pId=f'{i}-{m}', isSynced=True))
        with patch.dict(sys.modules, {'runtime_common': runtime}):
            def seal(node):
                return scope['seal'](root, lambda _:dict(genesis='g',node=node), self.assertTrue)
            self.assertEqual(seal(0), (0, dict(directory='owned', max_requests=3, session_max_requests=3, expected_producer_peer='0-getInfo')))
            with self.assertRaises(AssertionError):
                seal(2)
            runtime.rpc = lambda *_: dict(p2pId='offline', isSynced=False)
            with self.assertRaises(AssertionError):
                seal(0)
        with self.assertRaises(ValueError):
            stage_authority(source.replace("('award',2)", "('award',3)"), filename)
