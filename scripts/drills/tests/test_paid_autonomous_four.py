"""Offline launch wiring for the normal producer and the two independently authorized jobs."""
import asyncio
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import MagicMock, Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_autonomous_four as launch


class PaidFourFixture(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.source = self.root / 'source'
        self.source.mkdir()
        self.build = dict(sourceCommit='a' * 40, privateIntegrationConfig=True, privateIntegrationClock=False)
        node = self.file('binary', 'node')
        cli = self.file('cli', 'worker')
        wire = self.file('genesis', 'wire')
        economics = self.file('economics', {})
        self.pin = dict(network='devnet-1', genesis='1' * 128, manifestSha256=wire['sha256'],
                        consensusParamsId='2' * 64, consensusScheduleId='3' * 64, build=self.build)
        profile = ['devnet-1', wire['path'], wire['sha256'], economics['path']]
        nodes = []
        for seat in range(4):
            args = ['--paid-devnet-node', *profile, '--devnet', f'--appdir={self.root / str(seat)}']
            ports = {}
            for offset, (flag, key) in enumerate([('listen', 'p2p'), ('rpclisten', 'grpc'), ('rpclisten-json', 'json'),
                                                  ('rpclisten-borsh', 'borsh'), ('evm-rpc-listen', 'evm')]):
                ports[key] = 38000 + seat * 10 + offset
                args.append(f'--{flag}=127.0.0.1:{ports[key]}')
            if seat == 2:
                args.append('--palw-produce')
            nodes.append(dict(ports=ports, argv=args))
        topology = self.file('nodes', dict(profile=profile, node=nodes))
        self.file('mine', dict(slot=0, operation={'stage': 'mine'}))
        jobs = [dict(assignment=selector, mine_request='mine') for selector in ('4' * 128, {'successor_of': '5' * 128})]
        workers = [dict(command='mine-paid-series', node=0, manifest=self.file('series', dict(genesis=self.pin['genesis'], assignments=jobs)),
                        outbox=str(self.root))]
        for assignment in ('4' * 128, 'successor-of:' + '5' * 128):
            for stage in ('award', 'final', 'replay'):
                name = str(len(workers))
                op = dict(stage=stage)
                if stage == 'award':
                    op['source_authority'] = dict(directory=str(self.source), max_requests=3)
                workers.append(dict(command='follow-paid-claim', node=1, assignment=assignment,
                                    request=self.file(name + '.json', dict(slot=0, operation=op)),
                                    watchUntilDaa=55, outputPacket=str(self.root / ('packet' + name))))
        self.manifest = dict(self.pin, nodeBinary=node, workerBinary=cli, topology=topology, clock={'mode': 'wall'},
                             sourceDirectory=str(self.source), sourceProducer=2, sourceCommit=self.build['sourceCommit'],
                             releaseProfileSha256=economics['sha256'], workers=workers)

    def file(self, name, value):
        path = self.root / name
        path.write_text(json.dumps(value))
        return dict(path=str(path), sha256=launch.sha256_file(path))

    def prepare(self, *, inspect_jobs=None, inspect_relative=None, **options):
        opening = dict(tokenRoot="a"*128, source="b"*128, tokenizer="c"*128)
        def output(cmd, **_):
            if '--print-paid-devnet-genesis' in cmd:
                if 'directService' in self.manifest:
                    self.assertEqual(cmd[6:], launch.read(self.manifest['topology']['path'])['node'][0]['argv'][5:17])
                if 'paidFalcon' in self.manifest:
                    f = self.manifest['paidFalcon']
                    self.assertEqual(cmd[6:9], [launch.FALCON_FLAG, f['path'], f['sha256']])
                if 'roleReleaseV2' in self.manifest:
                    role = self.manifest['roleReleaseV2']
                    pos = cmd.index(launch.ROLE_RELEASE_FLAG)
                    self.assertEqual(cmd[pos:pos+3], [launch.ROLE_RELEASE_FLAG, role['path'], role['sha256']])
                if 'tb1Generation' in self.manifest:
                    gen = self.manifest['tb1Generation']
                    self.assertEqual(cmd[-3:], [launch.GENERATION_FLAG, gen['path'], gen['sha256']])
                return json.dumps(self.pin)
            if '--version' in cmd:
                if Path(cmd[0]).name == 'reader':
                    return 'tb1-ready-fixture v1 ' + 'a' * 40
                return 'misaka v1 ' + 'a' * 40
            if '--help' in cmd:
                return ('--paid-devnet-profile --paid-falcon --common-role-release-v2 --tb1-generation-rules '
                        '--gc2-isolated-profile --minimal-gc2-activation')
            self.assertEqual(cmd[-1], '--inspect-authority')
            if 'mine-paid-series' in cmd:
                jobs = launch.read(cmd[cmd.index('--manifest') + 1])['assignments']
                if inspect_jobs:
                    inspect_jobs(jobs)
                return json.dumps(dict(genesis=self.pin['genesis'], jobs=[
                    dict(assignment=j['assignment'], slot=0, jobOpening=opening, eligibleReplayActors=([c*128 for c in 'cde'] if '--after-selected-final' in cmd else ['c'*128]),
                         producerActor='1'*128, executorActor='2'*128, fundingInputs=[dict(transactionId='a'*128, index=i)])
                    for i, j in enumerate(jobs)]))
            request = cmd[cmd.index('--request') + 1]
            auth = launch.read(request)
            assignment = cmd[cmd.index('--assignment') + 1]
            report = dict(assignment=assignment)
            if '--series-sha256' in cmd:
                if assignment.startswith('eligible-after:'):
                    parent, accepted, hops = launch.eligible_after(assignment)
                    scoped = dict(eligible_after=parent, accepted=accepted, max_hops=hops)
                else:
                    scoped = {'successor_of_job': int(assignment.split(':')[1])}
                report.update(assignment=scoped,
                              seriesManifestSha256=cmd[cmd.index('--series-sha256') + 1])
                if inspect_relative:
                    inspect_relative(report)
            return json.dumps(dict(report, slot=auth['slot'],
                                   stage=auth['operation']['stage'], jobOpening=auth.get('fixtureOpening', opening), actor=auth.get('fixtureActor', 'c'*128), fundingInputs=[dict(transactionId='b'*128, index=int(request.stem))]))
        with patch.object(launch.subprocess, 'check_output', side_effect=output):
            return launch.prepare(self.manifest, **options)

    def test_eligible_followers_share_the_ordered_miner_series(self):
        from t12_paid_replay import CANDIDATE, CANDIDATE_SHA
        from tb1_selected_series import targets, target_digest
        from t12_paid_profiles import pinned_json
        workers = self.manifest['workers']
        miner = workers[0]
        miner['modelIds'] = [pinned_json(dict(path=CANDIDATE, sha256=CANDIDATE_SHA))['classId']] * 2
        series = launch.read(miner['manifest']['path'])
        second = dict(eligible_after='5'*128, accepted='6'*128, max_hops=6)
        series['assignments'][1]['assignment'] = second
        for i, job in enumerate(series['assignments']):
            (self.root / f'miner{i}').mkdir()
            job.update(request=f'miner{i}/register', mine_request=f'miner{i}/mine')
            self.file(job['request'], dict(accepted=second['accepted']))
            self.file(job['mine_request'], dict(slot=0, operation=dict(stage='mine')))
            start = 1 + 3*i
            for actor in 'de':
                worker = workers[start+2].copy()
                name = str(len(workers))
                worker.update(outputPacket=str(self.root / ('packet'+name)),
                              request=self.file(name+'.json', dict(slot=0, fixtureActor=actor*128, operation=dict(stage='replay'))))
                workers.append(worker)
            if i:
                for worker in workers[start:start+3] + workers[-2:]:
                    worker['assignment'] = launch.job_selector(second)
        miner['manifest'] = self.file('series', series)
        self.manifest['firstPaidFinal'] = dict(selectedSeries=True, reader=self.file('reader','reader'),
            preparationSeconds=3000, sessionSeconds=7200, dedicatedEstimateSompi=5554025)
        self.manifest['selectedInputsSha256'] = target_digest(targets(self.manifest, fresh=True, planning=True))
        commands = self.prepare()[3]
        self.assertIn('--after-selected-final', commands[0])
        scoped = [cmd for cmd in commands if '--series-sha256' in cmd]
        self.assertEqual(len(scoped), 5)
        for cmd in scoped:
            self.assertEqual(cmd[cmd.index('--assignment')+1], launch.job_selector(second))
            self.assertEqual(cmd[cmd.index('--series-sha256')+1], miner['manifest']['sha256'])
            self.assertEqual(cmd[cmd.index('--series-manifest')+1], self.root / 'series')
            self.assertEqual(cmd[cmd.index('--series-outbox')+1], self.root)
        with self.assertRaisesRegex(ValueError, 'relative follower scope differs'):
            self.prepare(inspect_relative=lambda row: row.update(seriesManifestSha256='a'*64))
        workers[4]['seriesManifestSha256'] = 'b'*64
        with self.assertRaisesRegex(ValueError, 'one matching miner series'):
            self.prepare()

    def test_pinned_builder_must_use_producer_rpc(self):
        for i in (1, 4):
            worker = self.manifest['workers'][i]
            name = str(i) + '.json'
            request = json.loads((self.root / name).read_text())
            request['operation']['source_authority']['expected_producer_peer'] = 'producer-2'
            worker['request'] = self.file(name, request)
            with self.assertRaisesRegex(ValueError, 'source producer RPC'):
                self.prepare()
            worker['node'] = self.manifest['sourceProducer']
        commands = self.prepare()[3]
        for i in (1, 4):
            self.assertEqual(commands[i][commands[i].index('--rpc')+1], '127.0.0.1:38023')

    def test_award_followers_share_a_pinned_session_and_live_producer(self):
        def bind(index, **changes):
            worker = self.manifest['workers'][index]
            worker['node'] = self.manifest['sourceProducer']
            request = launch.read(worker['request']['path'])
            request['operation']['source_authority'] = dict(
                dict(directory=str(self.source), max_requests=3, session_max_requests=3,
                     expected_producer_peer='current'), **changes)
            worker['request'] = self.file(f'{index}.json', request)

        bind(1)
        with self.assertRaisesRegex(ValueError, 'award followers disagree'):
            self.prepare()
        for changes in (dict(expected_producer_peer='stale'), dict(session_max_requests=6),
                        dict(session_max_requests=3.0), dict(max_requests=True)):
            bind(4, **changes)
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                self.prepare()
        bind(4)
        args = self.prepare()
        self.assertEqual(args[0]['awardSource'], dict(node=2, peer='current', maxRequests=[3, 3], sessionMaxRequests=3))

        def rpc(node, method):
            if method == 'getPalwNodeStatus':
                return dict(self.pin, genesisHash=self.pin['genesis'])
            self.assertEqual(method, 'getInfo')
            return dict(p2pId=str(node['ports']['json']))

        with (patch.object(launch.signal, 'signal'), patch.object(launch, 'rpc', side_effect=rpc),
              patch.object(launch.shutil, 'disk_usage', return_value=Mock(free=20 << 30)),
              patch.object(launch.subprocess, 'Popen') as spawn):
            spawn.return_value.poll.return_value = None
            with self.assertRaisesRegex(ValueError, 'running source producer'):
                launch.supervise(*args, report=None)
            self.assertEqual(spawn.call_count, 4)

    def relative_series(self, selectors=None):
        selectors = selectors or ['4' * 128, {'successor_of_job': 0}]
        genesis = self.pin['genesis']
        self.file('registration', dict(accepted='9' * 128))
        def role(i):
            return dict(owner_grant=f'owner-{i}', panel_specs=[f'panel-{i}'], plan_draft=f'draft-{i}',
                        policy='policy', service_funding=[f'service-{i}'], plan_funding=f'plan-fee-{i}',
                        deal_funding=f'deal-fee-{i}', plan_packet=f'plan-packet-{i}', deal_packet=f'deal-packet-{i}',
                        ordinary_c1_funding=f'c1-{i}', dealer_bonds=[
                            dict(transactionId='a' * 128, index=i * 4 + k) for k in range(4)])
        entries = [dict(assignment=s, request='registration', mine_request='mine', role_inputs=role(i))
                   for i, s in enumerate(selectors)]
        doc = dict(genesis=genesis, follow_on=dict(claim='8' * 128, original='original', until_daa=500),
                   assignments=entries)
        manifest = self.file('series', doc)
        self.manifest['workers'][0].update(manifest=manifest, modelIds=['f' * 128] * len(entries))
        for follower in self.manifest['workers'][-3:]:
            follower['assignment'] = 'successor-of-job:0'
        target = dict(genesis=genesis, claim='8' * 128, untilDaa=500, requireExecCredit=False,
                      originalSha256=self.file('original', dict(genesis=genesis))['sha256'])
        self.file('.follow-on-series.json', dict(genesis=genesis, manifestSha256=manifest['sha256'],
                                                 target=target, workingDirectory=str(Path.cwd())))

        def digest(name):
            payload = ('[' + ','.join(map(str, (self.root / name).read_bytes())) + ']').encode()
            return hashlib.blake2b(b'MISAKA/local-signing-journal/v1' + len(payload).to_bytes(8, 'big') + payload).hexdigest()

        jobs = [dict(assignment=s, registration=digest('registration'), miner=digest('mine')) for s in selectors]
        self.file('miner-series-authority.json', dict(version=1, genesis=genesis, manifest=digest('series'),
                                                      cwd=str(Path.cwd()), jobs=jobs))
        directory = self.root / ('4' * 128)
        directory.mkdir(exist_ok=True)
        self.file(directory / '.follow-on-assignment.json', dict(genesis=genesis, assignment='4' * 128, authority='5' * 128))
        return doc

    def test_relative_job_keeps_native_selector_and_binds_followers_to_recorded_authority(self):
        self.relative_series()
        reports = []
        _, _, _, workers, _, _ = self.prepare(authority_inspections=reports)
        self.assertEqual(reports[0]['jobs'][1]['assignment'], {'successor_of_job': 0})
        for cmd in workers[-3:]:
            self.assertEqual(cmd[cmd.index('--assignment') + 1], 'successor-of-job:0')
            self.assertEqual(cmd[cmd.index('--series-manifest') + 1], self.root / 'series')
            self.assertEqual(cmd[cmd.index('--series-outbox') + 1], self.root)
            self.assertEqual(cmd[cmd.index('--series-sha256') + 1], launch.sha256_file(self.root / 'series'))
        with self.assertRaisesRegex(ValueError, 'inspected miner series'):
            self.prepare(inspect_jobs=lambda jobs: jobs.reverse())
        with self.assertRaisesRegex(ValueError, 'inspected miner series'):
            self.prepare(inspect_jobs=lambda jobs: jobs[1].update(assignment=dict(successor_of_job=False)))

    def test_empty_outbox_and_unresolved_assignment_defer_to_native_follower(self):
        doc = self.relative_series()
        empty = self.root / 'empty'
        empty.mkdir()
        miner = self.manifest['workers'].pop(0)
        miner['outbox'] = str(empty)
        self.manifest['workers'].append(miner)
        pin, _, _, workers, _, _ = self.prepare()
        self.assertEqual(pin['awardJobs']['3'], dict(slot=0, model='f' * 128))
        self.assertEqual(list(empty.iterdir()), [])
        for cmd in workers[3:6]:
            self.assertEqual(cmd[cmd.index('--series-outbox') + 1], empty)
        for cmd in workers[:3]:
            self.assertNotIn('--series-manifest', cmd)
        for wrong in [dict(assignment=dict(successor_of_job=False)), dict(seriesManifestSha256='1' * 64)]:
            with self.assertRaises(ValueError):
                self.prepare(inspect_relative=lambda row: row.update(wrong))
        self.manifest['workers'][3]['seriesManifestSha256'] = '1' * 64
        with self.assertRaisesRegex(ValueError, 'matching miner series'):
            self.prepare()
        del doc['assignments'][0]['role_inputs']
        with self.assertRaisesRegex(ValueError, 'role inputs'):
            launch.series_selectors(self.root / 'series', doc, empty)

    def test_model_scope_excludes_base_and_rejects_reused_decision(self):
        from paid_model_admission_fleet import BASE
        self.relative_series()
        miner = self.manifest['workers'][0]
        miner['modelIds'] = [BASE, BASE]
        with self.assertRaisesRegex(ValueError, 'BASE'):
            self.prepare()
        miner['modelIds'] = ['a' * 128, 'b' * 128]
        with self.assertRaisesRegex(ValueError, 'accepted decision'):
            self.prepare()

    def test_no_partial_fleet_or_duplicate_builder_grant_to_finish_early(self):
        from paid_model_admission_fleet import BASE
        self.relative_series()
        pin, *_ = self.prepare()
        self.assertEqual(launch.required_pairs(pin), {'f' * 128})
        pin['modelJobCounts']['f' * 128] = 1
        with self.assertRaisesRegex(ValueError, 'two distinct'):
            launch.required_pairs(pin)
        models = [f'{i:0128x}' for i in range(1, 7)]
        rows = [dict(classId=m, artifactRoot='9' * 128) for m in models + [BASE]]
        self.manifest['fleetRegistry'] = self.file('registry', dict(classes=rows))
        with self.assertRaisesRegex(ValueError, 'exactly the six'):
            self.prepare()
        receipts = [dict(expectedModel=m) for m in models for _ in range(2)]
        for i in range(7):
            self.assertEqual(launch.pending_receipts(receipts, set(models[:i])), receipts[2*i:])

    def test_relative_requires_model_scope(self):
        self.relative_series()
        miner = self.manifest['workers'][0]
        del miner['modelIds']
        with self.assertRaisesRegex(ValueError, 'modelIds'):
            self.prepare()
        for bad in [[], ['a' * 128], ['a' * 128, False], ['1' * 128, '0' * 128]]:
            miner['modelIds'] = bad
            with self.assertRaises(ValueError):
                self.prepare()

    def test_relative_job_rejects_cycles_types_duplicates_and_ordinary_series(self):
        relative = dict(successor_of_job=0)
        invalid = [[relative, '4' * 128], [dict(successor_of_job=1), relative],
                   ['4' * 128, relative, relative], ['4' * 128, dict(relative, successor_of='5' * 128)]]
        invalid.extend(['4' * 128, dict(successor_of_job=i)] for i in (1, 2, -1, False, 0.0, '0', None))
        for selectors in invalid:
            with self.subTest(selectors=selectors), self.assertRaises(ValueError):
                self.relative_series(selectors)
                self.prepare()
        doc = self.relative_series()
        del doc['follow_on']
        with self.assertRaisesRegex(ValueError, 'follow-on goal'):
            launch.series_selectors(self.root / 'series', doc, self.root)
        self.relative_series(['4' * 128, relative, dict(successor_of='5' * 128)])
        with self.assertRaisesRegex(ValueError, 'duplicate resolved'):
            self.prepare()

    def test_relative_job_cannot_borrow_another_series_or_infer_missing_authority(self):
        self.relative_series()
        path = self.root / ('4' * 128) / '.follow-on-assignment.json'
        original = launch.read(path)
        path.unlink()
        self.prepare()  # authority is retained, selection still pending
        for changed in [dict(genesis='2' * 128), dict(assignment='6' * 128), dict(authority='0' * 128)]:
            self.file(path, dict(original, **changed))
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                self.prepare()
        self.relative_series()
        self.file('registration', dict(accepted='8' * 128))
        with self.assertRaisesRegex(ValueError, 'job inputs differ'):
            self.prepare()
        self.relative_series()
        self.file('original', dict(genesis='7' * 128))
        with self.assertRaisesRegex(ValueError, 'target or working directory'):
            self.prepare()
        self.relative_series()
        self.file('.follow-on-series.json', dict(genesis=self.pin['genesis'], manifestSha256='1' * 64))
        with self.assertRaisesRegex(ValueError, 'another series'):
            self.prepare()

    def test_pipeline_requires_explicit_job_limits_and_known_version(self):
        doc = self.relative_series(['4'*128, dict(successor_of_job=0)])
        goal = doc['follow_on']
        series = self.root / 'series'
        goal['pipeline_version'] = 1
        with self.assertRaises(ValueError):
            launch.series_selectors(series, doc, self.root)
        goal['funding_limits_sompi'] = [100, 200]
        self.assertEqual(len(launch.series_selectors(series, doc, self.root)), 2)
        for invalid in (0, True, 2, '1'):
            goal['pipeline_version'] = invalid
            with self.assertRaises(ValueError):
                launch.series_selectors(series, doc, self.root)

    def test_owner_limits_follow_original_manifest_slots(self):
        doc = self.relative_series(['4' * 128, dict(successor_of_job=0)])
        doc['follow_on']['funding_limits_sompi'] = [100, 200]
        series = self.root / 'series'
        self.assertEqual(len(launch.series_selectors(series, doc, self.root)), 2)
        for limits in ([100], [0, 1], [1, 2**64-1], [1, True], [10, -1]):
            doc['follow_on']['funding_limits_sompi'] = limits
            with self.assertRaises(ValueError):
                launch.series_selectors(series, doc, self.root)

    def test_chained_successor_requires_native_registration_binding(self):
        doc = self.relative_series(['4' * 128, dict(successor_of_job=0), dict(successor_of_job=1)])
        directory = self.root / 'successor-of-job-0'
        directory.mkdir()
        pin = dict(genesis=self.pin['genesis'], assignment='6' * 128, authority='7' * 128)
        self.file(directory / '.follow-on-assignment.json', pin)
        path = directory / ('.palw-successor-' + hashlib.blake2b(b'registration.json').hexdigest() + '.json')
        self.file(path, dict(pin, predecessor='5' * 128))
        self.assertEqual(launch.series_selectors(self.root / 'series', doc, self.root)[2], 'successor-of-job:1')
        self.file(path, dict(pin, predecessor='8' * 128))
        with self.assertRaisesRegex(ValueError, 'selected successor'):
            launch.series_selectors(self.root / 'series', doc, self.root)

    def falcon_fixture(self):
        descriptor = dict(version=1, genesis=self.pin['genesis'], prior_params_id='4'*64,
                          prior_schedule_id='5'*64, activation_daa=41, register_from=42, spend_from=48,
                          generation=4, suite=42, slh_verify_gas=500000, recovery_generation=1,
                          recovery_roster=[str(i)*128 for i in range(1,5)])
        pin = self.file('falcon.json', descriptor)
        flags = [launch.FALCON_FLAG, pin['path'], pin['sha256']]
        self.manifest['paidFalcon'] = pin
        topology = launch.read(self.manifest['topology']['path'])
        topology['paidFalcon'] = pin
        for node in topology['node']:
            node['argv'][5:5] = flags
        self.manifest['topology'] = self.file('nodes', topology)
        self.pin['falconTrial'] = dict(genesis=self.pin['genesis'], inputSha256=pin['sha256'], priorParamsId='4'*64,
                                       priorScheduleId='5'*64, activationDaa=41, registerFrom=42, spendFrom=48, generation=4,
                                       suite=42, slhVerifyGas=500000, recoveryGeneration=1, recoverySeats=4, publicDeployment=False)
        return flags, topology

    def test_falcon_precedes_role_and_generation_for_all_participants(self):
        role, _ = self.role_release_fixture()
        gen, _ = self.generation_fixture()
        flags, _ = self.falcon_fixture()
        _, _, specs, workers, _, review = self.prepare()
        for argv in [*(spec[0] for spec in specs), *workers, review]:
            self.assertEqual(argv.count(flags[0]), 1)
            offset = argv.index(flags[0])
            self.assertEqual(argv[offset:offset+3], flags)
            self.assertLess(offset, min(argv.index(role[0]), argv.index(gen[0])))

    def test_falcon_refuses_unpinned_or_inconsistent_worker_profile(self):
        flags, topology = self.falcon_fixture()
        argv = topology['node'][-1]['argv']
        for replacement in ([], flags*2, [flags[0]+'='+flags[1], flags[2]], flags[:2]+['1'*64]):
            topology['node'][-1]['argv'] = argv[:5] + replacement + argv[8:]
            self.manifest['topology'] = self.file('nodes', topology)
            with self.assertRaisesRegex(ValueError, 'Falcon profile'):
                self.prepare()
        topology['node'][-1]['argv'] = argv
        self.manifest['topology'] = self.file('nodes', topology)
        self.pin['falconTrial']['spendFrom'] += 1
        with self.assertRaisesRegex(ValueError, 'native Falcon metadata'):
            self.prepare()
        self.file('falcon.json', {})
        with self.assertRaisesRegex(ValueError, 'Falcon descriptor digest'):
            self.prepare()
        self.manifest.pop('paidFalcon')
        with self.assertRaisesRegex(ValueError, 'Falcon pins'):
            self.prepare()
        topology.pop('paidFalcon')
        self.manifest['topology'] = self.file('nodes', topology)
        with self.assertRaisesRegex(ValueError, 'Falcon profile'):
            self.prepare()

    def generation_fixture(self, **extra):
        rules = dict(genesis=self.pin['genesis'], prior_params='4'*64, prior_schedule='5'*64,
                     activation_daa=141, max_shift=15,
                     blue_after_result=[[321,385,409,433,457,474], [161,225,249,273,297,491],
                                        [573,637,661,685,709,740]],
                     daa_after_start=[[180,187],[188,196],[312,344]])
        rules.update(extra)
        pin = self.file('generation.json', rules)
        flags, metadata = launch.generation_pin(pin, self.pin['genesis'])
        self.pin['tb1Generation'] = metadata
        self.manifest['tb1Generation'] = pin
        topology = launch.read(self.manifest['topology']['path'])
        topology['tb1Generation'] = pin
        for node in topology['node']:
            node['argv'].extend(flags)
        self.manifest['topology'] = self.file('nodes', topology)
        return flags, topology

    def test_spawn_preserves_arguments_and_isolates_shell_environment(self):
        argv = [self.root / 'private node', '--appdir=one two']
        env = dict(BASH_ENV='unexpected', ENV='unexpected', MISAKA_PAID_DEVNET_CLOCK='pin')
        with patch.object(launch, 'node_stack_prefix', side_effect=[['mac-launcher'], []]), \
                patch.object(launch.subprocess, 'Popen') as popen:
            launch.spawn_node(argv, env)
            popen.assert_called_once_with(['mac-launcher', *argv], env=dict(MISAKA_PAID_DEVNET_CLOCK='pin'))
            launch.spawn_node(argv, env)
            popen.assert_called_with(argv, env=env)
        self.assertIn('BASH_ENV', env)

    def test_succession_requires_earlier_role_release_and_unchanged_native_pin(self):
        from tb1_common_recovery_request import generation_rule_id
        schedule = dict(calendars=['11'*64,'22'*64], open=[[1,3,2],[4,6,5]], close=[[17,19,18],[12,14,13]],
                        service=[[17,31,33],[19,30,39],[12,25,25]], exposure_sompi=123456, max_candidates=4,
                        max_edges=18, resources=[1,2,3,4,5,6], opportunities=[7,8,9])
        self.generation_fixture(succession=schedule, receipt_calendar=True,
                                restart=dict(normal_until_offset=4,from_offset=8,until_offset=10),
                                candidate_intent=True, bounded_role_controls=True)
        with self.assertRaisesRegex(ValueError, 'ROLE release V2'):
            self.prepare()
        self.role_release_fixture()
        pin, *_ = self.prepare()
        metadata = pin['tb1Generation']
        self.assertEqual(metadata['id'],generation_rule_id(metadata['rules']))
        for value in (141,142):
            role = dict(descriptor=dict(genesis=pin['genesis'],activation_daa=value))
            with self.assertRaisesRegex(ValueError, 'follow ROLE release'):
                launch.check_generation_metadata(dict(pin,commonRoleReleaseV2=role),metadata)
        wrong = dict(metadata['rules'],succession=dict(schedule,max_edges=17))
        with self.assertRaisesRegex(ValueError, 'succession intake'):
            launch.generation_pin(self.file('invalid',wrong))
        path = self.root / 'duplicate'
        raw = json.dumps(metadata['rules']).replace('"max_edges": 18','"max_edges": 17,"max_edges": 18')
        path.write_text(raw)
        with self.assertRaisesRegex(ValueError, 'duplicate JSON'):
            launch.generation_pin(dict(path=str(path),sha256=launch.sha256_file(path)))

    def test_generation_pins_every_node_worker_review_and_inspection(self):
        role, _ = self.role_release_fixture()
        flags, _ = self.generation_fixture()
        _, _, specs, workers, _, review = self.prepare()
        for argv in [*(spec[0] for spec in specs), *workers, review]:
            for expected in [flags, role]:
                self.assertEqual(argv.count(expected[0]), 1)
                offset = argv.index(expected[0])
                self.assertEqual(argv[offset:offset+3], expected)

    def direct_fixture(self):
        from paid_direct_genesis import MANIFEST
        # This synthetic topology only exercises CLI/native profile bindings.
        # Holder custody and the original grant are tested with real files separately.
        ops = str(Path(__file__).resolve().parents[2] / 'ops')
        if ops not in sys.path:
            sys.path.insert(0, ops)
        check_holder = patch('testnet12_tb1_edge_worker.direct_holder.validate')
        check_holder.start()
        self.addCleanup(check_holder.stop)
        self.extend_to_eight_nodes()
        flags, topology = self.generation_fixture(
            receipt_calendar=True, restart=dict(normal_until_offset=4, from_offset=8, until_offset=10),
            edge_commitments=[c*128 for c in 'abc'], candidate_intent=True, bounded_role_controls=True,
            protected_key_intake=True, shared_job_capacity=True)
        economics = self.file('economics.json', {})
        override = patch('mac_paid_devnet_genesis.RELEASE_PROFILE_SHA256', economics['sha256'])
        override.start()
        self.addCleanup(override.stop)
        wire = self.root / MANIFEST
        data = bytearray(102246)
        data[:8] = b'MSKPDW10'
        data[28:60] = bytes.fromhex(economics['sha256'])
        wire.write_bytes(data)
        self.pin['manifestSha256'] = self.manifest['manifestSha256'] = digest = launch.sha256_file(wire)
        profile = topology['profile'] = ['devnet-1', str(wire), digest, economics['path']]
        p2 = self.root / 'profile'
        p2.write_bytes(b'MSKGC203fixture')
        minimal = dict(genesis=self.pin['genesis'], base_profile_id='f'*128, activation_daa=140)
        policy = self.file('policy', dict(release=dict(minimal=minimal, tx={'fixture': True}), market={'fixture': True}))
        sources = self.file('sources', dict(version=1, sources=list(range(4)),
                                            journalBaseline=str(self.root / 'baseline'), journalBaselineSha256='c'*64))
        node, client = [], []
        for name, option, pin in [
            ('gc2IsolatedProfile', '--gc2-isolated-profile', dict(path=str(p2), sha256=launch.sha256_file(p2))),
            ('gc2BootstrapSources', '--gc2-bootstrap-sources', sources),
            ('minimalGc2Activation', '--minimal-gc2-activation', policy),
        ]:
            topology[name] = self.manifest[name] = pin
            node.extend([option, pin['path'], pin['sha256']])
            if name != 'gc2BootstrapSources':
                client.extend(node[-3:])
        for i, peer in enumerate(topology['node']):
            store = self.root / f'node-{i+1}' / 'p2-db'
            store.mkdir(parents=True)
            peer['argv'][1:] = [*profile, *node, *flags, '--archival', '--utxoindex', '--devnet',
                                f'--appdir={store}', *peer['argv'][7:-3]]
        self.manifest['topology'] = self.file('nodes', topology)
        service = self.file('direct-service-plan.json', dict(kind='tb1-direct-preflight-v1', launch=self.manifest,
                            sourceCommit=self.manifest['sourceCommit'], genesis=self.pin['genesis'], candidates=[{}],
                            activationDaa=141, configuration='d'*128, rulesId='e'*128))
        resident = self.file('direct-resident-plan.json', dict(kind='tb1-direct-resident-v1', candidateIndex=0,
                                                              servicePlanSha256=service['sha256']))
        self.manifest['directService'] = dict(candidateIndex=0, serviceSha256=service['sha256'], residentSha256=resident['sha256'])
        self.pin.update(tb1DirectService=dict(configuration='d'*128, rulesId='e'*128, assignment='a'*128,
                                              rolePolicy='b'*128, generationDescriptor='c'*128),
                        fourDbBootstrapInventory=[{}]*4,
                        isolatedGc2=dict(profileId='f'*128, execAnnex=dict(activationDaa=140)),
                        minimalGc2Activation=dict(inputPath=policy['path'], inputSha256=policy['sha256'], publicDeployment=False,
                                                  marketTrial=dict(paramsId='4'*64, scheduleId='5'*64),
                                                  genesis=self.pin['genesis'], baseProfileId='f'*128, activationDaa=140))
        return topology, client+flags

    def test_standalone_supervisor_can_load_resident_workers_without_pythonpath(self):
        import subprocess
        code = ('import sys; sys.path.insert(0,sys.argv[1]); import paid_autonomous_four as launch; '
                'launch._resident_imports(); launch._resident_imports(); '
                'from testnet12_tb1_edge_worker import direct_holder, direct_operators, direct_resident, direct_fleet')
        subprocess.run([sys.executable, '-I', '-B', '-c', code, str(Path(launch.__file__).parent)],
                       cwd=self.root, check=True, timeout=20)

    def test_reserved_resident_startup_cannot_require_an_already_selected_job(self):
        from unittest.mock import patch
        launch._resident_imports()
        from testnet12_tb1_edge_worker import direct_resident
        manifest = dict(directService=dict(residentSha256='f'*64))
        for pin,preparing in [({},False),(dict(tb1CarriageVersion=5),False),
                              (dict(tb1CarriageVersion=6),True),(dict(tb1CarriageVersion=6,splitGenesis=True),True)]:
            with patch.object(direct_resident,'verify_inputs') as verify:
                launch._resident_startup(self.root,manifest,pin)
                verify.assert_called_once_with(self.root,'f'*64,preparing=preparing)

    def test_combine_resident_once_under_shared_award_limit(self):
        launch._resident_imports()
        from testnet12_tb1_edge_worker.job_plan import SMOL
        from copy import deepcopy
        source = dict(node=0,peer='producer',sessionMaxRequests=13,maxRequests=[1]*10)
        decisions = {str(i)*128:str(i+1)*128 for i in range(5)}
        pin = dict(modelDecisions=decisions,modelJobCounts=dict.fromkeys(decisions,2),awardSource=source)
        decision,authority = '7'*128,'6'*128
        expected = dict(modelDecisions={**decisions, SMOL:decision},modelJobCounts={**pin['modelJobCounts'], SMOL:3},
                        awardSource=dict(source,maxRequests=[1]*13))
        service = dict(pin=expected,firstModel=SMOL,models={SMOL:dict(decision=decision,authority=authority)})
        award = dict(max_requests=1,session_max_requests=13)
        plan = dict(model=SMOL,decision=decision,fundingAuthority=authority,continuationSha256='a'*64,
                    job=dict(original_fee_inputs=[1]*3,review_fee_inputs=[1]*3),
                    publication=dict(publisher=dict(purposes=[dict(award=award)])))
        combined = deepcopy(pin)
        launch._combine_resident(combined,service,plan)
        self.assertEqual(combined,expected)
        with self.assertRaises(ValueError):
            launch._combine_resident(combined,service,plan)
        source['peer'] = 'other'
        with self.assertRaises(ValueError):
            launch._combine_resident(pin,service,plan)
        source['peer'] = 'producer'
        award['max_requests'] += 1
        with self.assertRaises(ValueError):
            launch._combine_resident(pin,service,plan)

    def test_resident_pair_refuses_duplicate_external_workers_or_extra_authority(self):
        launch._resident_imports()
        from testnet12_tb1_edge_worker.job_plan import SMOL
        decision = '5'*128
        manifest = dict(workers=[], clock=dict(mode='wall'), sourceProducer=0, firstPaidFinal=dict(selectedSeries=True))
        source = dict(node=0,peer=None,sessionMaxRequests=3,maxRequests=[2,1])
        service = dict(firstModel=SMOL, models={SMOL:dict(decision=decision)},
                       pin=dict(awardSource=source, modelJobCounts={SMOL:2}, modelDecisions={SMOL:decision}))
        grant = dict(max_requests=1,session_max_requests=3)
        purposes = ['exec','original','supply','final',dict(award=grant)]
        plan = dict(model=SMOL,decision=decision,publication=dict(publisher=dict(purposes=purposes)))
        check = launch.resident_pair_inventory
        self.assertEqual(check(manifest,service,plan),service['pin'])
        for change in (dict(workers=[dict(command='mine-paid-series')]),dict(longRunLimits={}),
                       dict(sourceProducer=1),dict(clock=dict(mode='accelerated'))):
            with self.assertRaises(ValueError):
                check(dict(manifest,**change),service,plan)
        for change in (dict(continuationSha256='a'*64),dict(decision='6'*128)):
            with self.assertRaises(ValueError):
                check(manifest,service,dict(plan,**change))
        grant['max_requests'] = 2
        with self.assertRaises(ValueError):
            check(manifest,service,plan)
        purposes.pop()
        with self.assertRaises(ValueError):
            check(manifest,service,plan)

    def test_direct_pins_all_nodes_workers_and_read_only_final(self):
        from t12_paid_final import ordinary_profile
        topology, flags = self.direct_fixture()
        _, _, specs, workers, _, review = self.prepare()
        self.assertEqual([argv[1:] for argv, _, _ in specs], [row['argv'] for row in topology['node']])
        prefix = launch.direct_cli_args(self.manifest)
        self.assertEqual(prefix, ['--paid-devnet-profile', *topology['profile'][1:], *flags])
        for argv in [*workers, review]:
            self.assertEqual(argv[argv.index(prefix[0]):argv.index('mining')], prefix)
            self.assertNotIn('--gc2-bootstrap-sources', argv)
        plan = self.file('launch', self.manifest)
        reader, ports = ordinary_profile(Path(plan['path']))
        self.assertEqual(ports, [38002, 38012, 38022, 38032])
        self.assertEqual(reader['args'], [*topology['profile'][1:], '--ordinary-paid-final', *flags])

    def test_direct_rejects_missing_duplicate_or_conflicting_pins(self):
        from paid_direct_profile import direct_profile
        topology, flags = self.direct_fixture()
        direct = direct_profile(self.manifest, topology)
        args = topology['node'][-1]['argv']
        for changed in [args[:8]+args[11:], args[:9]+['different']+args[10:], args+args[8:11],
                        args + ['--gc2-isolated-profile=foreign'], args + ['--gc2-capacity'],
                        args[:5]+args[8:11]+args[5:8]+args[11:], args[:14]+args[17:]+args[14:17]]:
            with self.assertRaises(ValueError):
                launch.check_generation_argv(changed, flags[-3:], direct=direct)
        with self.assertRaisesRegex(ValueError, 'additional profile selector'):
            launch.check_generation_argv(args, flags[-3:])
        with self.assertRaises(ValueError):
            launch.direct_cli_args(dict(self.manifest, directService=None))
        with self.assertRaises(ValueError):
            launch.direct_cli_args(dict(self.manifest, clock=dict(mode='accelerated')))
        with self.assertRaises(ValueError):
            launch.direct_cli_args(dict(self.manifest, sourceProducer=0))
        self.pin['fourDbBootstrapInventory'].pop()
        with self.assertRaisesRegex(ValueError, 'native W10'):
            self.prepare()
        (self.root / 'direct-resident-plan.json').write_text('{}')
        with self.assertRaisesRegex(ValueError, 'changed W10 input'):
            launch.direct_cli_args(self.manifest)

    def test_direct_rejects_predecessor_db_as_paid_store(self):
        topology, _ = self.direct_fixture()
        args = topology['node'][-1]['argv']
        args[args.index(f"--appdir={self.root / 'node-8/p2-db'}")] = f"--appdir={self.root / 'node-8/db'}"
        self.manifest['topology'] = self.file('nodes', topology)
        with self.assertRaisesRegex(ValueError, 'archival P2 prefix'):
            self.prepare()

    def test_direct_rejects_side_effects_during_db_audit(self):
        topology, _ = self.direct_fixture()
        sources = launch.read(self.manifest['gc2BootstrapSources']['path'])
        sources.update(inventoryReport=str(self.root / 'report'))
        self.manifest['gc2BootstrapSources'] = topology['gc2BootstrapSources'] = self.file('sources', sources)
        self.manifest['topology'] = self.file('nodes', topology)
        with self.assertRaisesRegex(ValueError, 'four bootstrap sources'):
            self.prepare()

    def test_direct_descriptors_excluded_from_legacy_genesis(self):
        self.manifest['directService'] = {}
        with self.assertRaisesRegex(ValueError, 'require W10 Genesis'):
            self.prepare()

    def test_generation_argv_rejects_missing_extra_or_mixed_profiles(self):
        flags, topology = self.generation_fixture()
        argv = topology['node'][-1]['argv']
        base = argv[:-3]
        for extra in ([], flags*2, [flags[0]+'='+flags[1], flags[2]], flags+['--gc2-isolated-profile=x']):
            argv[:] = base + extra
            self.manifest['topology'] = self.file('nodes', topology)
            with self.assertRaises(ValueError):
                self.prepare()
        argv[:] = base + flags
        self.manifest['topology'] = self.file('nodes', topology)
        self.manifest.pop('tb1Generation')
        with self.assertRaisesRegex(ValueError, 'generation pins differ'):
            self.prepare()
        topology.pop('tb1Generation')
        self.manifest['topology'] = self.file('nodes', topology)
        with self.assertRaisesRegex(ValueError, 'node argv'):
            self.prepare()

    def test_generation_rejects_mismatched_native_rule_and_modified_file(self):
        flags, _ = self.generation_fixture()
        self.pin['tb1Generation']['id'] = '0'*128
        with self.assertRaisesRegex(ValueError, 'generation metadata'):
            self.prepare()
        Path(flags[1]).write_text('{}')
        with self.assertRaisesRegex(ValueError, 'digest differs'):
            self.prepare()

    def test_generation_rejects_cross_network_and_excess_shift(self):
        self.generation_fixture()
        with self.assertRaisesRegex(ValueError, 'genesis'):
            launch.generation_pin(self.manifest['tb1Generation'], '9'*128)
        rules = self.pin['tb1Generation']['rules']
        with self.assertRaisesRegex(ValueError, 'generation envelope'):
            launch.generation_pin(self.file('invalid', dict(rules, max_shift=16)))

    def role_release_fixture(self):
        descriptor = dict(genesis=self.pin['genesis'], prior_params_id='4'*64,
                          prior_schedule_id='5'*64, activation_daa=41)
        pin = self.file('role-v2.json', descriptor)
        flags = [launch.ROLE_RELEASE_FLAG, pin['path'], pin['sha256']]
        self.manifest['roleReleaseV2'] = pin
        topology = launch.read(self.manifest['topology']['path'])
        topology['roleReleaseV2'] = pin
        for node in topology['node']:
            node['argv'][5:5] = flags
        self.manifest['topology'] = self.file('nodes', topology)
        self.pin['commonRoleReleaseV2'] = dict(descriptor=descriptor, inputSha256=pin['sha256'])
        return flags, topology

    def test_role_release_pins_every_normal_node_worker_and_award_review(self):
        flags, _ = self.role_release_fixture()
        _, _, specs, workers, _, review = self.prepare()
        for argv in [*(spec[0] for spec in specs), *workers, review]:
            offset = argv.index(launch.ROLE_RELEASE_FLAG)
            self.assertEqual(argv[offset:offset + 3], flags)

    def test_role_release_refuses_missing_wrong_or_duplicate_node_pin(self):
        for replacement in ([], ['--common-role-release-v2', '/wrong', '0'*64]):
            with self.subTest(replacement=replacement):
                flags, topology = self.role_release_fixture()
                topology['node'][-1]['argv'][5:8] = replacement
                self.manifest['topology'] = self.file('nodes', topology)
                with self.assertRaisesRegex(ValueError, 'node argv omits or changes'):
                    self.prepare()
        flags, topology = self.role_release_fixture()
        topology['node'][0]['argv'] += flags
        self.manifest['topology'] = self.file('nodes', topology)
        with self.assertRaisesRegex(ValueError, 'node argv omits or changes'):
            self.prepare()

    def test_role_release_refuses_changed_descriptor_or_native_metadata(self):
        self.role_release_fixture()
        self.pin['commonRoleReleaseV2']['inputSha256'] = '1'*64
        with self.assertRaisesRegex(ValueError, 'native metadata differs'):
            self.prepare()
        self.role_release_fixture()
        self.file('role-v2.json', {'modified': True})
        with self.assertRaisesRegex(ValueError, 'descriptor digest differs'):
            self.prepare()

    def test_inspection_results_are_output_only_and_not_published_on_failure(self):
        reports = []
        prepared = self.prepare(authority_inspections=reports)
        self.assertEqual(len(prepared), 6)
        self.assertEqual(len(reports), len(self.manifest['workers']))
        self.assertEqual(reports[0]['genesis'], self.pin['genesis'])
        self.assertEqual([r['stage'] for r in reports[1:]],
                         ['award', 'final', 'replay', 'award', 'final', 'replay'])
        with self.assertRaisesRegex(ValueError, 'empty list'):
            self.prepare(authority_inspections=reports)
        worker = self.manifest['workers'][-1]
        path = Path(worker['request']['path'])
        changed = dict(launch.read(path), fixtureOpening=dict(
            tokenRoot='d'*128, source='b'*128, tokenizer='c'*128))
        worker['request'] = self.file(path.name, changed)
        failed = []
        with self.assertRaisesRegex(ValueError, 'job opening'):
            self.prepare(authority_inspections=failed)
        self.assertEqual(failed, [])

    def test_report_collection_preserves_binary_digest_refusal(self):
        self.manifest['workerBinary']['sha256'] = '0'*64
        reports = []
        with self.assertRaisesRegex(ValueError, 'digest'):
            self.prepare(authority_inspections=reports)
        self.assertEqual(reports, [])

    def test_two_awards_require_independent_spends_but_allow_alternate_role_authority(self):
        grants = {j: {stage: [{(j, stage)}] for stage in ('mine', 'replay', 'final', 'award')} for j in (1, 2)}
        grants[1]['replay'] = {'first-seat': grants[1]['replay']}
        grants[2]['replay'] = {'second-seat': grants[2]['replay'], 'alternate-seat': grants[1]['final'].copy()}
        self.assertFalse(launch.independent_worker_funding(grants, set()))
        grants[2]['replay']['alternate-seat'].append({(2, 'other')})
        self.assertFalse(launch.independent_worker_funding(grants, set()))
        grants[2]['replay']['alternate-seat'] = [{(2, 'other')}, {(2, 'replay')}]
        self.assertTrue(launch.independent_worker_funding(grants, set()))
        self.assertFalse(launch.independent_worker_funding(grants, {(2, 'other')}))

    def test_third_miner_cannot_spend_first_award_fee_even_if_two_jobs_are_disjoint(self):
        grants = {j: {stage: [{(j, stage)}] for stage in ('mine', 'final', 'award')} for j in range(3)}
        for j, roles in grants.items():
            roles['replay'] = {'eligible': [{(j, 'replay')}]}
        self.assertTrue(launch.independent_worker_funding(grants, set()))
        grants[2]['mine'] = grants[0]['award']
        self.assertFalse(launch.independent_worker_funding(grants, set()))

    def test_directory_reaches_only_source_node_and_all_roles_start_independently(self):
        with patch.dict(os.environ, {'MISAKA_MOE3_SOURCE_REQUEST': 'old.json', 'KASPA_TEST_CLOCK_ISOLATED': '1'}):
            _, _, nodes, roles, award_workers, review = self.prepare()
        self.assertEqual([env.get('MISAKA_MOE3_SOURCE_REQUEST') for _, env, _ in nodes],
                         [None, None, str(self.source.resolve()), None])
        self.assertTrue(all('KASPA_TEST_CLOCK_ISOLATED' not in env for _, env, _ in nodes))
        self.assertEqual(award_workers, {1, 4})
        self.assertEqual(review[-3:], [f"127.0.0.1:{38003+n*10}" for n in (1, 2, 3)])
        self.assertEqual(len(roles), 7)
        self.assertTrue(all('127.0.0.1:38013' in cmd for cmd in roles[1:]))

    def extend_to_eight_nodes(self):
        topology = launch.read(self.manifest['topology']['path'])
        for seat in range(4, 8):
            original = topology['node'][0]
            node = json.loads(json.dumps(original))
            node['ports'] = {key: port + seat * 10 for key, port in original['ports'].items()}
            node['argv'] = [arg.replace(str(self.root / '0'), str(self.root / str(seat)))
                            if arg.startswith('--appdir=') else arg for arg in node['argv']]
            for key, old_port in original['ports'].items():
                node['argv'] = [arg.replace('127.0.0.1:' + str(old_port),
                                            '127.0.0.1:' + str(node['ports'][key])) for arg in node['argv']]
            topology['node'].append(node)
        self.manifest['topology'] = self.file('nodes', topology)
        return topology

    def test_eight_nodes_start_with_four_default_award_observers(self):
        self.extend_to_eight_nodes()
        self.manifest['workers'][0]['node'] = 7
        pin, nodes, specs, workers, _, review = self.prepare()
        self.assertEqual((len(nodes), len(specs)), (8, 8))
        self.assertEqual(pin['observationNodes'], [0, 1, 2, 3])
        self.assertIn('127.0.0.1:38073', workers[0])
        self.assertEqual(review[review.index('--rpc') + 1], '127.0.0.1:38003')
        self.assertEqual(review[review.index('--peers') + 1:],
                         ['127.0.0.1:38013', '127.0.0.1:38023', '127.0.0.1:38033'])

    def test_eight_node_observation_selection_reaches_native_review_in_order(self):
        self.extend_to_eight_nodes()
        self.manifest['observation_nodes'] = [7, 1, 5, 3]
        pin, _, _, _, _, review = self.prepare()
        self.assertEqual(pin['observationNodes'], [7, 1, 5, 3])
        self.assertEqual(review[review.index('--rpc') + 1], '127.0.0.1:38073')
        self.assertEqual(review[review.index('--peers') + 1:],
                         ['127.0.0.1:38013', '127.0.0.1:38053', '127.0.0.1:38033'])

    def test_invalid_observers_fail_before_any_node_start(self):
        self.extend_to_eight_nodes()
        for indices in ([0, 1, 2], [0, 1, 2, 2], [0, 1, 2, 8],
                        [0, 1, 2, -1], [False, 1, 2, 3], [0, 1, 2, '3'], None):
            with self.subTest(indices=indices):
                self.manifest['observation_nodes'] = indices
                with self.assertRaisesRegex(ValueError, 'four distinct observation'):
                    self.prepare()
        with self.assertRaisesRegex(ValueError, 'four or eight'):
            launch.observation_indices({}, 5)

    def test_eighth_node_store_is_checked_even_when_not_an_observer(self):
        topology = self.extend_to_eight_nodes()
        topology['node'][7]['argv'] = [arg.replace(str(self.root / '7'), str(self.root / '0'))
                                       if arg.startswith('--appdir=') else arg
                                       for arg in topology['node'][7]['argv']]
        self.manifest['topology'] = self.file('nodes', topology)
        with self.assertRaisesRegex(ValueError, 'share one store'):
            self.prepare()

    def test_source_producer_starts_with_only_the_selected_fee_input(self):
        tip = '8' * 128
        point = dict(transactionId='a' * 128, index=4)
        entry = dict(address='producer', outpoint=point, utxoEntry=dict(amount=500))
        topology = dict(producerPinnedTip=tip, producerFeeCandidates=[entry])
        argv = ['--palw-producer-pay-address=producer']
        self.assertEqual(launch.source_fee_pin(topology, argv), (tip, entry))
        self.assertEqual(argv[-1], '--palw-fee-outpoint=' + point['transactionId'] + ':4')
        with self.assertRaisesRegex(ValueError, 'another fee'):
            launch.source_fee_pin(topology, argv + ['--palw-fee-outpoint=other'])
        observers = [0, 1, 2]
        def lookup(node, method, args=None):
            if method == 'getBlockDagInfo':
                return dict(sink=tip)
            self.assertEqual(args, dict(addresses=['producer']))
            return dict(entries=[entry])
        with patch.object(launch, 'rpc', side_effect=lookup) as call:
            launch.verify_source_fee(observers, tip, entry)
            self.assertEqual(call.call_count, 9)
        with patch.object(launch, 'rpc', side_effect=[dict(sink=tip), dict(entries=[])]):
            with self.assertRaisesRegex(ValueError, 'missing or changed'):
                launch.verify_source_fee(observers, tip, entry)
        with patch.object(launch, 'rpc', side_effect=[dict(sink=tip), dict(entries=[entry])] * 3 + [dict(sink='b' * 128)]):
            with self.assertRaisesRegex(ValueError, 'changed during inspection'):
                launch.verify_source_fee(observers, tip, entry)

    def test_g14_grant_for_another_actor_cannot_cover_a_selected_seat(self):
        worker = next(w for w in self.manifest['workers'] if 'request' in w
                      and launch.read(w['request']['path'])['operation']['stage'] == 'replay')
        request = Path(worker['request']['path'])
        worker['request'] = self.file(request.name, dict(launch.read(request), fixtureActor='d'*128))
        with self.assertRaisesRegex(ValueError, 'eligible G14 actor'):
            self.prepare()

    def test_final_can_open_job_tokens_but_cannot_follow_another_job(self):
        worker = next(w for w in self.manifest['workers'] if 'request' in w
                      and launch.read(w['request']['path'])['operation']['stage'] == 'final')
        path = Path(worker['request']['path'])
        for root in ('a', 'd'):
            proof = dict(tokenRoot=root*128, source=None, tokenizer=None)
            worker['request'] = self.file(path.name, dict(launch.read(path), fixtureOpening=proof))
            if root == 'a':
                self.prepare()
            else:
                with self.assertRaisesRegex(ValueError, 'job opening'):
                    self.prepare()

    def test_missing_final_grant_fails_before_nodes_start(self):
        self.manifest['workers'].pop(2)
        with self.assertRaisesRegex(ValueError, 'Final'):
            self.prepare()

    def test_accelerated_start_prepares_private_nonce_directory_before_node(self):
        self.build['privateIntegrationClock'] = True
        clock = self.file('clock', {'genesis': self.pin['genesis']})
        nonce = self.root / 'nonce'
        self.manifest['clock'] = dict(mode='accelerated', command=clock['path'], originMs=1,
                                      heartbeatPermit=str(self.root / 'permit'), heartbeatNonceDirectory=str(nonce))
        args = self.prepare()
        self.assertFalse(nonce.exists())

        def inspect_start(argv, env):
            self.assertEqual(Path(env['MISAKA_PRIVATE_HEARTBEAT_NONCE_DIR']), nonce)
            self.assertTrue(nonce.is_dir())
            self.assertEqual(nonce.stat().st_mode & 0o077, 0)
            raise InterruptedError('checked startup')

        with patch.object(launch.signal, 'signal'), patch.object(launch.subprocess, 'Popen', side_effect=inspect_start):
            with self.assertRaisesRegex(InterruptedError, 'checked startup'):
                launch.supervise(*args, report=None)

    def test_clock_and_digest_mismatch_fail_before_nodes_start(self):
        self.manifest['clock'] = {'mode': 'accelerated'}
        with self.assertRaisesRegex(ValueError, 'clock feature'):
            self.prepare()
        self.manifest['nodeBinary']['sha256'] = '0' * 64
        with self.assertRaisesRegex(ValueError, 'digest'):
            self.prepare()

    def test_review_selects_an_ordered_overlapping_pair_with_the_restarted_miner(self):
        heights = {}
        def receipt(index, close, original, award, until):
            def block(height):
                key = f'{height:0128x}'
                heights[key] = height
                return key
            return dict(claim=f'{index:0128x}', execClose=block(close), originalBlock=block(original),
                        awardBlock=block(award), slot=index, liabilityUntil=until, sourceBlock=block(award-1),
                        work=f'{index+100:0128x}', reservation=f'{index+200:0128x}', finalMarker=f'{index+300:0128x}')
        a = receipt(1, 10, 12, 20, 50)
        b = receipt(2, 13, 15, 23, 30)
        c = receipt(3, 24, 25, 34, 40)
        def lookup(node, method, params):
            key = params['hash']
            return dict(block=dict(header=dict(hash=key, blueScore=str(heights[key]), daaScore=heights[key]),
                                   verboseData=dict(hash=key, isChainBlock=heights[key] != 99)))
        with patch.object(launch, 'rpc', side_effect=lookup):
            def claims(rows, binding=None):
                pair = launch.award_pair({}, rows, binding)
                return tuple(x.claim for x in pair) if pair else None
            rows = [b, c, a, b]
            first, _ = launch.award_pair({}, rows)
            proof = dict(claim=a['claim'], award=a['awardBlock'], original=a['originalBlock'], execClose=a['execClose'],
                         slot=1, awardBlue=20, awardDaa=20, registrationBlue=10, liabilityUntil=50, source=a['sourceBlock'],
                         work=a['work'], reservation=a['reservation'], finalMarker=a['finalMarker'])
            self.assertTrue(first.matches(proof))
            for key in ('award', 'original', 'execClose', 'source', 'work', 'reservation', 'finalMarker'):
                self.assertFalse(first.matches(dict(proof, **{key: 'e' * 128})))
            self.assertEqual(claims(rows), (a['claim'], b['claim']))
            scoped = [dict(a, expectedModel='d' * 128), dict(b, expectedModel='e' * 128)]
            self.assertIsNone(launch.award_pair({}, scoped))
            scoped.append(dict(c, expectedModel='d' * 128))
            scoped_first, scoped_second = launch.award_pair({}, scoped)
            self.assertEqual(scoped_second.claim, c['claim'])
            self.assertFalse(scoped_first.matches(proof))
            self.assertFalse(scoped_first.matches(dict(proof, model='e' * 128)))
            self.assertTrue(scoped_first.matches(dict(proof, model='d' * 128)))
            rejected = launch.award_pair({}, rows)
            other = dict(claim=b['claim'], award=b['awardBlock'], original=b['originalBlock'], execClose=b['execClose'],
                         slot=2, awardBlue=23, awardDaa=23, registrationBlue=13, liabilityUntil=30, source=b['sourceBlock'],
                         work=b['work'], reservation=b['reservation'], finalMarker=b['finalMarker'], model='e' * 128)
            review = dict(first=dict(proof, model='d' * 128), second=other)
            self.assertFalse(launch.same_reviewed_model(rejected, review))
            other['model'] = 'd' * 128
            self.assertTrue(launch.same_reviewed_model(rejected, review))
            self.assertEqual(launch.award_pair({}, rows, excluded={rejected})[1].claim, c['claim'])
            fresh_rows = [a, dict(b, liabilityUntil=40), c]
            fresh = launch.award_pair({}, fresh_rows, baseline=a['execClose'])
            self.assertEqual((fresh[0].claim, fresh[1].claim), (b['claim'], c['claim']))
            self.assertIsNone(launch.award_pair({}, fresh_rows, baseline=b['execClose']))
            baseline = f'{9:0128x}'
            heights[baseline] = 9
            after = launch.award_pair({}, rows, baseline=baseline)
            self.assertEqual((after[0].claim, after[1].claim), (a['claim'], b['claim']))
            binding = dict(close=c['execClose'], slot=c['slot'])
            self.assertEqual(claims(rows, binding), (a['claim'], c['claim']))
            self.assertIsNone(claims([a, b], binding))
            self.assertIsNone(claims([dict(a, liabilityUntil=33), c]))
            self.assertEqual(claims([dict(a, liabilityUntil=34), c]), (a['claim'], c['claim']))
            orphan = receipt(1, 10, 12, 99, 50)
            self.assertEqual(claims([orphan, a, b]), (a['claim'], b['claim']))
            with self.assertRaisesRegex(ValueError, 'different awards'):
                claims([a, dict(a, awardBlock=b['awardBlock'])])

    def test_reorg_requires_removal_between_awards_and_four_matching_roots(self):
        h = lambda n: f'{n:0128x}'
        fork, old, replacement, tip = (h(i) for i in (10, 11, 12, 20))
        observer = launch.BranchChanges(0, list(range(4)))
        sinks = iter([fork, old, tip])
        mismatch = False
        def lookup(node, method, args=None):
            if method == 'getBlockDagInfo':
                return dict(sink=next(sinks))
            if method == 'getInfo':
                return dict(p2pId=str(node))
            if method == 'getVirtualChainFromBlock':
                if args['startHash'] == fork:
                    return dict(removedChainBlockHashes=[], addedChainBlockHashes=[old])
                return dict(removedChainBlockHashes=[old], addedChainBlockHashes=[replacement, tip])
            block = args['hash']
            parent_root = h(123) if mismatch and node == 3 and block == replacement else h(99)
            return dict(block=dict(header=dict(hash=block, blueScore=int(block, 16), palwStateRoot=parent_root),
                                   verboseData=dict(hash=block, isChainBlock=block != old, selectedParentHash=fork)))
        with patch.object(launch, 'rpc', side_effect=lookup):
            pair = (Mock(award_blue=10), Mock(award_blue=12))
            observer.sample()
            observer.sample()
            self.assertIsNone(observer.between(*pair))
            observer.sample()
            self.assertEqual(observer.between(*pair)['oldSink'], old)
            self.assertIsNone(observer.between(Mock(award_blue=11), pair[1]))
            review = dict(peers=[dict(node=str(n)) for n in range(4)], evidence=dict(tip=tip, tipRoot=h(99)))
            self.assertEqual(observer.verify(list(range(4)), pair, review)['replacement'], replacement)
            chosen = [7, 1, 5, 3]
            selected_review = dict(review, peers=[dict(node=str(n)) for n in chosen])
            self.assertEqual(observer.verify(chosen, pair, selected_review)['peerIds'], ['7', '1', '5', '3'])
            with self.assertRaisesRegex(ValueError, 'differs from the award reviewer'):
                observer.verify(chosen, pair, review)
            mismatch = True
            with self.assertRaisesRegex(ValueError, 'four nodes'):
                observer.verify(list(range(4)), pair, review)
            with self.assertRaisesRegex(ValueError, 'four nodes'):
                observer.verify(chosen, pair, selected_review)

    def test_delay_preserves_frame_bytes_and_records_only_a_post_packet_binary_frame(self):
        packet = self.root / 'builder-packet.json'
        cmd = ['--rpc', '127.0.0.1:10001', 'follow-paid-claim', '--output-packet', packet]
        delay = launch.BuilderRpcDelay(0, 1, [cmd])
        handshake = b'HTTP/1.1 101 Switching Protocols\r\n\r\n'
        ping = bytes([137, 1, 42])
        binary = bytes([130, 126, 0, 130]) + bytes(range(130))
        async def receive():
            reader = asyncio.StreamReader()
            sent = bytearray()
            got_ping = asyncio.Event()
            class Writer:
                def write(self, data):
                    sent.extend(data)
                async def drain(self):
                    if sent == handshake + ping:
                        got_ping.set()
            reader.feed_data(handshake + ping)
            relay = asyncio.create_task(delay._download(reader, Writer()))
            await asyncio.wait_for(got_ping.wait(), 1)
            self.assertFalse(delay.delivery.done())
            packet.write_text('signed group fixture')
            reader.feed_data(binary + binary)
            reader.feed_eof()
            with self.assertRaises(asyncio.IncompleteReadError):
                await relay
            self.assertEqual(sent, handshake + ping + binary + binary)
        asyncio.run(receive())
        self.assertEqual(delay.delivery.result()['frameBytes'], 130)
        self.assertEqual(delay.delivery.result()['packetSha256'], launch.sha256_file(packet))
        self.assertGreaterEqual(delay.delivery.result()['heldNs'], 1000000)

    def test_review_file_cannot_replace_previous_evidence(self):
        path = self.root / 'evidence.json'
        launch.publish_review(path, {'run': 1})
        with self.assertRaises(FileExistsError):
            launch.publish_review(path, {'run': 2})
        self.assertEqual(launch.read(path), {'run': 1})

    def test_scoped_exit_is_recorded_once_without_stopping_other_actors(self):
        models = [f'{i:0128x}' for i in range(1, 7)]
        pin = dict(fleetRoots={}, minerIndices=list(range(6)), modelDecisions={m: m for m in models}, workerModels=[[m] for m in models])
        code = -launch.signal.SIGTERM
        roles = [Mock(pid=i) for i in range(6)]
        for i, role in enumerate(roles):
            role.poll.return_value = code if i == 3 else None
        failures = {}
        with patch('builtins.print') as output:
            launch.observe_worker_exits(pin, roles, failures)
            launch.observe_worker_exits(pin, roles, failures)
            output.assert_called_once()
        self.assertEqual(failures[3]['model'], models[3])
        self.assertEqual(failures[3]['exitCode'], code)
        for role in roles:
            role.terminate.assert_not_called()
            role.kill.assert_not_called()

    def test_stop_records_survive_a_fatal_exit_in_the_same_poll(self):
        models = ['a'*128, 'b'*128, 'c'*128]
        pin = dict(fleetRoots={}, minerIndices=[0, 1, 2], modelDecisions=dict.fromkeys(models),
                   workerModels=[[m] for m in models])
        report = self.root / 'fleet.json'
        roles = [Mock(pid=10+i) for i in range(3)]
        for worker, status in zip(roles, (38, -launch.signal.SIGTERM, 1)):
            worker.poll.return_value = status
        failures = {}
        with patch('builtins.print'), self.assertRaisesRegex(ValueError, 'exited with 38'):
            launch.observe_worker_exits(pin, roles, failures, report)
        self.assertFalse(report.exists())
        for i, model in enumerate(models):
            event = launch.read(launch.failure_path(report, i))
            self.assertEqual(event['model'], model)
            self.assertEqual(event['exitCode'], roles[i].poll.return_value)
            self.assertEqual(event['reason'], 'stopped' if i == 1 else 'fatal_exit')
            self.assertFalse(event['qualification'])
            self.assertEqual(event['observedMonotonicNs'], failures[i]['observedMonotonicNs'])

    def test_only_short_observer_exits_on_pair_even_when_all_external_workers_finished(self):
        pin = dict(self.pin, modelDecisions={'a'*128: 'b'*128})
        nodes = [dict(ports=dict(json=i, p2p=i)) for i in range(8)]
        specs = [([], {}, self.root) for _ in nodes]

        def rpc(node, method, *args):
            return {'getPalwNodeStatus':dict(pin,genesisHash=pin['genesis']),
                    'getInfo':dict(p2pId=str(node['ports']['json'])), 'addPeer':{},
                    'getServerInfo':dict(isSynced=True), 'getBlockDagInfo':dict(sink='c'*128)}[method]

        for long_run in (False, True):
            for nworker in (0, 5):
                observer = Mock(series={'lease':'d'*128}, checked=True)
                observer.clock.long = long_run
                observer.clock.until = 43200
                observer.clock.sample.side_effect = [False, False, True]
                observer.start.return_value.poll.return_value = 0
                children = [Mock() for _ in nodes]
                workers = [Mock(returncode=0) for _ in range(nworker)]
                for child in children:
                    child.poll.return_value = None
                for worker in workers:
                    worker.poll.return_value = 0
                with (self.subTest(long_run=long_run, nworker=nworker),
                      patch.object(launch.signal,'signal'), patch.object(launch,'rpc',side_effect=rpc),
                      patch.object(launch,'WsRpc'), patch.object(launch,'spawn_node',side_effect=children),
                      patch.object(launch.subprocess,'Popen',side_effect=workers),
                      patch.object(launch,'confirm_decisions',return_value={'point':{'block':'c'*128}}),
                      patch.object(launch.shutil,'disk_usage',return_value=Mock(free=40<<30,total=460<<30)),
                      patch.object(launch.time,'sleep') as sleep, patch('devnet_shared_trace.Trace') as trace):
                    launch.supervise(pin,nodes,specs,[[] for _ in workers],set(),[],None,first_final=observer)
                    self.assertEqual(observer.clock.sample.call_count,3 if long_run else 0)
                    self.assertEqual(sleep.call_count,2 if long_run else 0)
                    self.assertEqual(trace.return_value.tick.call_count,3 if long_run else 1)
                    trace.return_value.close.assert_called_once()
                    for child in children:
                        child.terminate.assert_called_once()
                        child.wait.assert_called_once()
                    for worker in workers:
                        worker.terminate.assert_not_called()

    def test_admission_retries_only_moved_selection_within_original_deadline(self):
        from paid_model_admission_fleet import TipMoved
        pin = dict(self.pin, modelDecisions={'a'*128: 'b'*128})
        nodes = [dict(ports=dict(json=i, p2p=i)) for i in range(4)]
        specs = [([], {}, self.root) for _ in nodes]
        for failure, moved, expected, count in [(ValueError('denied'), True, 'denied', 1),
                                                (TipMoved('cut'), False, 'cut', 1),
                                                (TipMoved('cut'), True, 'rechecked', 2),
                                                (None, True, 'no common worker-start checkpoint', 1)]:
            clock = [0]
            tip = ['b'*128]

            def check(*args):
                if tip[0] != 'b'*128:
                    raise ValueError('rechecked')
                if moved:
                    tip[0] = 'c'*128
                if failure is None:
                    clock[0] = 300
                    return {}
                raise failure

            def rpc(node, method, *args):
                return {'getPalwNodeStatus': dict(pin, genesisHash=pin['genesis']),
                        'getInfo': dict(p2pId=str(node['ports']['json'])), 'addPeer': {},
                        'getServerInfo': dict(isSynced=True), 'getBlockDagInfo': dict(sink=tip[0])}[method]

            with (self.subTest(expected=expected), patch.object(launch.signal, 'signal'),
                  patch.object(launch, 'rpc', side_effect=rpc), patch.object(launch, 'WsRpc'),
                  patch.object(launch, 'confirm_decisions', side_effect=check) as confirm,
                  patch.object(launch.time, 'monotonic', side_effect=lambda: clock[0]),
                  patch.object(launch.shutil, 'disk_usage', return_value=Mock(free=20 << 30)),
                  patch.object(launch.subprocess, 'Popen') as popen):
                popen.return_value.poll.return_value = None
                popen.side_effect = [popen.return_value]*4 + [AssertionError('worker started')]
                with self.assertRaisesRegex(ValueError, expected):
                    launch.supervise(pin, nodes, specs, [[]], set(), [], None)
                self.assertEqual(confirm.call_count, count)
                self.assertEqual(popen.call_count, 4)

    def test_released_builder_finishes_independently_and_cannot_supply_a_missing_pair(self):
        # A delayed worker can finish without ever submitting a packet.
        # In fleet mode, two different models can each have one award.
        for delayed in (True, False):
            models = [None]*2 if delayed else ['a'*128]*2 + ['b'*128]*2
            report = self.root / ('delayed.json' if delayed else 'mixed.json')
            pin = dict(self.pin, awardJobs={str(i): dict(slot=0, model=m) for i, m in enumerate(models)})
            if not delayed:
                pin.update(modelDecisions=dict.fromkeys(models), modelJobCounts=dict.fromkeys(models, 2))
            nodes = [dict(ports=dict(json=i, p2p=i)) for i in range(4)]
            delay = MagicMock(index=0, endpoint='loopback') if delayed else None
            commands = [['worker', '--rpc', 'peer'] for _ in models]
            children = []
            slept = []

            def rpc(node, method, *args):
                return {'getPalwNodeStatus': dict(pin, genesisHash=pin['genesis']),
                        'getInfo': dict(p2pId=str(node['ports']['json'])), 'addPeer': {},
                        'getServerInfo': dict(isSynced=True), 'getBlockDagInfo': dict(sink='b'*128)}[method]

            def spawn(command, stdout):
                i = len(children)
                self.assertLess(i, len(models), 'unexpected award review')
                result = dict(claim=f'{i+1:0128x}', slot=0, reservation=f'{i+100:0128x}')
                if i % 2:
                    result.update(outcome='palw_awarded')
                else:
                    result.update(outcome='unawarded_reservation_released', expiresAt=88, stateDaa=88, released=0)
                stdout.write(json.dumps(result).encode()+b'\n')
                proc = Mock()
                proc.poll.side_effect = lambda: None if delayed and i == 1 and not slept else 0
                children.append(proc)
                return proc

            def sleep(seconds):
                self.assertTrue(delayed and not slept, 'waited for an impossible pair')
                slept.append(seconds)

            node = Mock()
            node.poll.return_value = None
            with (self.subTest(delayed=delayed), patch.object(launch.signal, 'signal'),
                  patch.object(launch, 'rpc', side_effect=rpc), patch.object(launch, 'WsRpc'),
                  patch.object(launch, 'confirm_decisions'), patch.object(launch, 'spawn_node', return_value=node),
                  patch.object(launch.shutil, 'disk_usage', return_value=Mock(free=20 << 30)),
                  patch.object(launch.subprocess, 'Popen', side_effect=spawn),
                  patch.object(launch.time, 'sleep', side_effect=sleep), patch('builtins.print')):
                with self.assertRaisesRegex(ValueError, 'delayed builder ended' if delayed else 'remaining model'):
                    launch.supervise(pin, nodes, [([], {}, self.root)]*4, commands, set(range(len(models))),
                                     [], report, delay=delay)
            self.assertEqual(len(slept), int(delayed))
            for child in children:
                child.terminate.assert_not_called()
            if delayed:
                self.assertFalse(report.exists())
            else:
                result = launch.read(report)
                self.assertFalse(result['qualification'])
                self.assertEqual(result['missingModels'], sorted(set(models)))

    def test_fatal_exit_during_startup_saves_missing_models_without_counting_cleanup(self):
        models = [f'{i:0128x}' for i in range(1, 7)]
        pin = dict(self.pin, fleetRoots={}, minerIndices=list(range(6)), modelDecisions=dict.fromkeys(models),
                   modelJobCounts=dict.fromkeys(models, 2), workerModels=[[m] for m in models])
        nodes = [dict(ports=dict(json=i, p2p=i)) for i in range(4)]
        specs = [([], {}, self.root) for _ in nodes]
        report = self.root / 'fleet.json'
        processes = [Mock(pid=10+i) for i in range(7)]
        for proc in processes:
            proc.poll.return_value = None
        processes[5].poll.return_value = -launch.signal.SIGTERM
        processes[6].poll.return_value = 38

        def rpc(node, method, *args):
            return {'getPalwNodeStatus': dict(pin, genesisHash=pin['genesis']),
                    'getInfo': dict(p2pId=str(node['ports']['json'])), 'addPeer': {},
                    'getServerInfo': dict(isSynced=True), 'getBlockDagInfo': dict(sink='b'*128)}[method]

        with patch.object(launch.signal, 'signal'), patch.object(launch, 'rpc', side_effect=rpc), \
                patch.object(launch, 'WsRpc'), patch.object(launch, 'confirm_decisions'), \
                patch.object(launch.shutil, 'disk_usage', return_value=Mock(free=20 << 30)), \
                patch.object(launch.subprocess, 'Popen', side_effect=processes) as popen, patch('builtins.print'):
            with self.assertRaisesRegex(ValueError, 'exited with 38'):
                launch.supervise(pin, nodes, specs, [[] for _ in models], set(), [], report)
            self.assertEqual(popen.call_count, 7)
        result = launch.read(report)
        self.assertFalse(result['qualification'])
        self.assertEqual(result['missingModels'], models)
        self.assertEqual(result['startedWorkers'], 3)
        self.assertEqual([r['exitCode'] for r in result['workerFailures']], [-launch.signal.SIGTERM, 38])
        self.assertFalse(launch.failure_path(report, 0).exists())
        processes[4].terminate.assert_called_once()
        self.assertEqual(launch.read(launch.failure_path(report, 1))['reason'], 'stopped')

    def test_unclassified_shared_or_single_mode_failure_stays_fatal(self):
        model = 'a'*128
        pin = dict(fleetRoots={}, minerIndices=[0], modelDecisions={model: 'b'*128}, workerModels=[[model]])
        role = Mock(pid=77)
        for code in (1, 7, 33, 34, 35, 38, 39, -launch.signal.SIGKILL):
            role.poll.return_value = code
            with self.assertRaises(ValueError):
                launch.observe_worker_exits(pin, [role], {})
        role.poll.return_value = -launch.signal.SIGTERM
        for invalid in ({}, dict(pin, minerIndices=[]), dict(pin, workerModels=[[model, 'b'*128]])):
            with self.assertRaises(ValueError):
                launch.observe_worker_exits(invalid, [role], {})

    def test_no_awards_preserves_model_failure_in_incomplete_record(self):
        path = self.root / 'partial.json'
        failure = dict(pid=7, model='a'*128, exitCode=-launch.signal.SIGTERM)
        launch.incomplete_pairs(path, {'a'*128, 'b'*128}, {}, {3: failure})
        result = launch.read(path)
        self.assertFalse(result['qualification'])
        self.assertEqual(result['missingModels'], ['a'*128, 'b'*128])
        self.assertEqual(result['workerFailures'], [failure])

    def test_single_model_full_run_keeps_timing_without_early_award_exit(self):
        self.relative_series()
        pin, _, _, workers, _, _ = self.prepare()
        root = self.root / 'capture'
        root.mkdir()
        timing = launch.start_timing(root / 'timing', self.manifest, pin, workers, None)
        self.assertEqual(set(timing.configs), {0})
        self.assertNotIn('fleetRoots', pin)
        self.assertTrue(pin['requireSelectedEconomics'])
        self.assertTrue((root / 'manifest.json').is_file())
        self.assertNotIn('outbox', (root / 'manifest.json').read_text())
        self.assertFalse((root / 'award-report.json').exists())

    def watch_args(self):
        self.relative_series()
        pin, nodes, _, commands, _, review = self.prepare()
        start = dict(models=pin['modelDecisions'], point=dict(block='e'*128),
                     nodes=[dict(peer=str(i), importEpoch=1) for i in range(4)])
        return self.root, self.manifest, pin, nodes, commands, review, start

    def test_reward_watch_requires_peer_pinning_before_worker_start(self):
        from paid_session_rewards import RewardWatch
        args = self.watch_args()
        with patch.object(launch.subprocess, 'check_output', return_value='--inspect-rewards --checkpoint'):
            with self.assertRaisesRegex(ValueError, 'peer-pinned'):
                RewardWatch(*args)
        self.assertFalse((self.root / 'reward-observations').exists())

    def start_watch(self):
        from paid_session_rewards import RewardWatch
        args = self.watch_args()
        with patch.object(launch.subprocess, 'check_output',
                          return_value='--expected-reward-peer --inspect-rewards --checkpoint'):
            watch = RewardWatch(*args)
        self.addCleanup(watch.close)
        self.assertNotIn('outbox', (watch.base / 'start.json').read_text())
        return watch, args[-1]

    def test_reward_watch_rejects_new_import_and_earlier_registration(self):
        watch, start = self.start_watch()
        with patch('paid_session_rewards.selected', return_value=dict(blue=45)):
            watch.check_start(range(4), start, None)
            review = dict(evidence=dict(first=dict(registrationBlue=45), second=dict(registrationBlue=46)))
            with self.assertRaisesRegex(ValueError, 'predates'):
                watch.check_start(range(4), start, review)
            start['nodes'][2]['importEpoch'] += 1
            with self.assertRaisesRegex(ValueError, 'generation'):
                watch.check_start(range(4), start, None)

    def test_reward_watch_limits_storage_and_rechecks_after_awards(self):
        watch, _ = self.start_watch()
        jobs = [dict(status='awarded', claim=c*128) for c in 'ab']
        review = dict(evidence=dict(first=jobs[0], second=jobs[1]))
        def snapshot(*args, **kwargs):
            return dict(scope='diagnostic' if args[1] is None else 'pair', qualification=False,
                        nativeReadings=[dict(series=watch.series_digest, quote=dict(claims=[], seriesJobs=jobs))])
        with (patch('paid_session_rewards.rpc', return_value=dict(sink='a'*128)),
              patch('paid_session_rewards.inspect_prepared', side_effect=snapshot) as inspect,
              patch.object(watch, 'read_only', return_value=json.dumps(review)) as native):
            journal = watch.outbox / 'miner-series-authority.json'
            saved = journal.with_suffix('.fixture')
            journal.rename(saved)
            watch.tick()
            self.assertIsNone(watch.pending)
            saved.rename(journal)
            for _ in range(3):
                watch.next_read = 0
                watch.tick()
                watch.pending.result(timeout=3)
            watch.close()
            watch.tick()
            self.assertEqual(inspect.call_count, 3)
            self.assertEqual(inspect.call_args.args[1], review)
            self.assertIs(inspect.call_args.kwargs['session'], watch)
            self.assertEqual(native.call_count, 1)
            self.assertEqual(watch.count, 2)
            self.assertFalse(launch.read(watch.base / '001.json')['qualification'])

    def test_attached_watch_records_one_award_and_one_release_without_a_pair_review(self):
        watch, start = self.start_watch()
        watch.external_review = True
        cp = dict(genesis=watch.profile['genesis'], block='2'*128, daa=211, parentDaa=210, parent='3'*128,
                  palwCommitment='4'*128, parentStateRoot='5'*128)
        released = 'unawardedReservationReleased'
        jobs = [dict(index=0, slot=0, claim='6'*128, reservation='8'*128, status='awarded'),
                dict(index=1, slot=1, claim='7'*128, reservation='9'*128, status=released)]
        claims = [dict(claim='7'*128, originalBlock='b'*128, reservation='9'*128, status=released,
                       expiresAt='210', releasedSompi='0'),
                  dict(claim='6'*128, originalBlock='a'*128, status='awarded', awardBlock='c'*128,
                       awardSompi='99', gc2Reward=dict(status='marketFilled'))]
        quote = dict(genesis=cp['genesis'], sink=cp['block'], stateParent=cp['parent'], stateParentDaa='210',
                     stateRoot=cp['palwCommitment'], innerStateRoot=cp['parentStateRoot'], profileChecked=True,
                     seriesAuthorityPresent=True, seriesManifest=watch.series_digest, seriesJobs=jobs, claims=claims)
        with (patch('paid_session_rewards.rpc', return_value=dict(sink=cp['block'])),
              patch('paid_session_rewards.selected', return_value=dict(blue=45)),
              patch('paid_model_settlement.PaidPeerRpc'),
              patch('paid_model_settlement.pin', return_value=dict(checkpoint=cp, nodes=start['nodes'])),
              patch.object(watch, 'read_only', return_value=json.dumps(quote)) as native):
            watch.tick()
            watch.pending.result(timeout=3)
            watch._collect()
            self.assertEqual(native.call_count, 4)
            self.assertTrue(all('--inspect-rewards' in c.args[0] for c in native.call_args_list))
            watch.window = dict(deadlineNs=1)
            watch.next_read = 0
            watch.tick()
            self.assertIsNone(watch.pending)
        row = launch.read(watch.base/'000.json')
        self.assertEqual([j['status'] for j in row['jobOutcomes']], ['awarded', released])
        self.assertEqual(row['jobOutcomes'][0]['awardBlock'], 'c'*128)
        self.assertEqual(row['jobOutcomes'][1]['releasedSompi'], '0')
        self.assertEqual((row['jobStatusCounts']['awarded'], row['jobStatusCounts'][released]), (1, 1))
        self.assertEqual(row['settlement'], 'NOT_CHECKED')
        self.assertFalse(row['qualification'] or watch.settled)
        self.assertNotIn('settledClaims', row)

    def test_external_reward_window_pins_native_boot_blue_and_controller_deadline(self):
        import time
        from paid_session_rewards import RewardWatch
        args = self.watch_args()
        args[-1]['point']['blue'] = 45
        deadline = time.monotonic() + 120
        watch = RewardWatch(*args, external_review=True, deadline=deadline)
        self.addCleanup(watch.close)
        window = launch.read(watch.base / 'start.json')['workerWindow']
        self.assertEqual(window['deadlineNs'], int(deadline * 10**9))
        self.assertEqual(window['blue'], 45)
        self.assertLessEqual(window['nativeStartNs'], time.clock_gettime_ns(time.CLOCK_MONOTONIC))
        self.assertLessEqual(window['controllerStartNs'], time.monotonic_ns())
        with patch('paid_session_rewards.selected', return_value=dict(blue=44)):
            with self.assertRaisesRegex(ValueError, 'Blue'):
                watch.check_start(range(4), args[-1], None)
        timing = dict(bootId='another-boot', clock='CLOCK_MONOTONIC')
        report = dict(workerStartBlock=watch.start, outcome='four_node_award_overlap',
                      evidence={}, peers=[], paidInferenceTiming=timing)
        with self.assertRaisesRegex(ValueError, 'clock'):
            watch.supply_pair(report, deadline)
        timing['bootId'] = window['bootId']
        with self.assertRaisesRegex(ValueError, 'deadline'):
            watch.supply_pair(report, deadline+10)
        watch.supply_pair(report, deadline)
        self.assertEqual(watch.deadline_ns, window['deadlineNs'])

    def test_external_observer_stops_at_original_frontier_without_another_review(self):
        watch, _ = self.start_watch()
        watch.external_review = True
        report = dict(workerStartBlock=watch.start, outcome='four_node_award_overlap',
                      evidence={}, peers=[], private='unrelated')
        guard = Mock()
        with patch.object(watch, 'tick') as tick:
            watch.supply_pair(report, 10**10)
            self.assertFalse(watch.observe_pair(guard, lambda: True))
            tick.assert_not_called()
        guard.assert_called_once_with(setup=False)
        self.assertNotIn('private', watch.supplied)
        with self.assertRaisesRegex(ValueError, 'duplicate'):
            watch.supply_pair(report, 0)

    def test_frontier_does_not_wait_for_prior_diagnostic_or_poll_timer(self):
        from concurrent.futures import Future
        watch, _ = self.start_watch()
        watch.external_review = True
        watch.pending = Future()
        report = dict(workerStartBlock=watch.start, outcome='four_node_award_overlap', evidence={}, peers=[])
        watch.supply_pair(report, 10**10)
        with patch.object(watch, 'tick') as tick:
            self.assertFalse(watch.poll_pair(lambda: True))
            watch.pending = None
            watch.next_read = 10**10
            self.assertFalse(watch.poll_pair(lambda: False))
            tick.assert_not_called()

    def test_reviewed_tip_move_retries_once_without_shifting_regular_reads(self):
        from paid_session_rewards import TipMoved
        from paid_model_settlement import NativeReadFailed, RewardTipMoved
        watch, _ = self.start_watch()
        watch.external_review = True
        report = dict(workerStartBlock=watch.start, outcome='four_node_award_overlap', evidence={}, peers=[])
        with (patch('paid_session_rewards.time.monotonic', return_value=100) as now,
              patch('paid_session_rewards.rpc', return_value=dict(sink='b'*128)),
              patch('paid_session_rewards.inspect_prepared',
                    side_effect=[TipMoved(), RewardTipMoved(), TipMoved(), NativeReadFailed(), TipMoved()]) as inspect):
            watch.tick()
            watch.pending.result(timeout=3)
            now.return_value = 101
            watch.tick()
            now.return_value = 102
            watch.tick()
            self.assertIsNone(watch.pending, 'diagnostics must keep the normal interval')
            watch.supply_pair(report, 10**10)

            def poll(at, launches):
                now.return_value = at
                self.assertTrue(watch.poll_pair(lambda: False))
                if watch.pending is not None:
                    watch.pending.result(timeout=3)
                self.assertEqual(inspect.call_count, launches)

            poll(102, 2)
            poll(102, 2)  # collect the failure before starting the short wait
            poll(102.49, 2)
            poll(102.5, 3)
            poll(103, 3)
            poll(116.99, 3)
            poll(117, 4)
            poll(117, 4)
            poll(118, 4)  # an ordinary native failure gets no quick retry
            poll(132, 5)
            poll(132, 5)
            now.return_value = 133
            self.assertFalse(watch.poll_pair(lambda: True))
            self.assertFalse(watch.poll_pair(lambda: False))
            self.assertEqual(inspect.call_count, 5)
            self.assertFalse(watch.settled)

    def test_reviewed_retry_never_extends_deadline_or_carries_over_diagnostic(self):
        from paid_session_rewards import TipMoved
        from paid_model_settlement import NativeReadFailed
        watch, _ = self.start_watch()
        watch.external_review = True
        with (patch('paid_session_rewards.time.monotonic', return_value=100) as now,
              patch('paid_session_rewards.rpc', return_value=dict(sink='b'*128)),
              patch('paid_session_rewards.inspect_prepared', side_effect=[TipMoved(), NativeReadFailed(), TipMoved()]) as inspect):
            watch.tick()
            watch.pending.result(timeout=3)
            watch.supply_pair(dict(workerStartBlock=watch.start, outcome='four_node_award_overlap',
                                   evidence={}, peers=[]), 10**10)
            watch.poll_pair(lambda: False)
            watch.pending.result(timeout=3)
            watch.poll_pair(lambda: False)
            now.return_value = 101
            watch.poll_pair(lambda: False)
            self.assertIsNone(watch.pending)
            self.assertEqual(inspect.call_count, 2)
            now.return_value = 115
            watch.poll_pair(lambda: False)
            watch.pending.result(timeout=3)
            watch.poll_pair(lambda: False)
            now.return_value = 116
            with patch('paid_session_rewards.time.monotonic_ns', return_value=watch.deadline_ns):
                self.assertFalse(watch.poll_pair(lambda: False))
            self.assertIsNone(watch.pending)
            self.assertEqual(inspect.call_count, 3)

    def test_observer_waits_for_pending_review_and_rejects_late_result(self):
        from concurrent.futures import Future
        watch, _ = self.start_watch()
        watch.external_review = True
        report = dict(workerStartBlock=watch.start, outcome='four_node_award_overlap', evidence={}, peers=[])
        watch.supply_pair(report, 10**10)
        watch.pending = Future()
        frontier = Mock(return_value=True)
        self.assertTrue(watch.poll_pair(frontier))
        frontier.assert_not_called()
        snapshot = dict(scope='pair', checkpoint=dict(daa=2034), settledClaims=2, additionalClaims=[],
                        models={watch.model: [dict(status='marketFilled', settled=True) for _ in range(2)]},
                        nativeReadings=[dict(series=watch.series_digest, quote=dict(seriesJobs=[], claims=[]))])
        with (patch('paid_session_rewards.rpc', return_value=dict(sink='b'*128)),
              patch('paid_session_rewards.inspect_prepared', return_value=snapshot)):
            watch.deadline_ns = 1
            watch._sample(watch.pending, watch.supplied)
            self.assertFalse(watch.poll_pair(frontier))
            self.assertFalse(watch.settled)
            self.assertEqual(watch.last, 'ValueError')
            watch.deadline_ns = 10**19
            watch.pending = Future()
            snapshot['checkpoint']['daa'] = 2035
            watch._sample(watch.pending, watch.supplied)
            self.assertFalse(watch.poll_pair(frontier))
            self.assertFalse(watch.settled)
            watch.pending = Future()
            snapshot['checkpoint']['daa'] = 2034
            watch._sample(watch.pending, watch.supplied)
            self.assertFalse(watch.poll_pair(frontier))
            self.assertTrue(watch.settled)

    def test_released_reservation_ends_only_its_own_settlement_wait(self):
        watch, _ = self.start_watch()
        watch.external_review = True
        watch.supply_pair(dict(workerStartBlock=watch.start, outcome='four_node_award_overlap',
                               evidence={}, peers=[]), 10**10)
        released = 'unawardedReservationReleased'

        def record(other, settled, count, review):
            pair = [dict(claim='a'*128, status=released, settled=False),
                    dict(claim='b'*128, status=other, settled=settled)]
            quote = dict(seriesJobs=[dict(claim=c['claim'], status=c['status']) for c in pair], claims=pair)
            watch._record(dict(scope='pair', qualification=False, awardReview=review, settledClaims=count,
                               models={watch.model: pair}, additionalClaims=[], nativeReadings=[dict(quote=quote)]))

        with patch.object(watch, 'tick') as tick:
            record(released, False, 0, 'NOT_CHECKED')
            self.assertTrue(watch.poll_pair(lambda: False))
            record('pending', False, 0, watch.supplied)
            self.assertTrue(watch.poll_pair(lambda: False))
            self.assertEqual(tick.call_count, 2)
        # A contradictory aggregate cannot convert the release into a settlement.
        record('marketFilled', True, 2, watch.supplied)
        self.assertFalse(watch.poll_pair(lambda: False))
        self.assertFalse(watch.settled)
        self.assertFalse(watch.observe_pair(Mock(), lambda: False))
        watch.tick()
        self.assertIsNone(watch.pending)
        record(released, False, 0, watch.supplied)
        self.assertFalse(watch.poll_pair(lambda: False))
        self.assertFalse(watch.settled)

    def test_terminal_custody_failure_ends_wait_only_after_other_job_finishes(self):
        watch, _ = self.start_watch()
        watch.external_review = True
        watch.supply_pair(dict(workerStartBlock=watch.start, outcome='four_node_award_overlap',
                               evidence={}, peers=[]), 10**10)
        for first in ('workerForfeited', 'marketExpired', 'marketRetained'):
            for second in ('courtRefuted', 'matured', 'marketFilled'):
                pair = [dict(status=first, settled=False), dict(status=second, settled=second == 'marketFilled')]
                quote = dict(seriesJobs=[], claims=pair)
                watch._record(dict(scope='pair', qualification=False, awardReview=watch.supplied, settledClaims=1,
                                   models={watch.model: pair}, additionalClaims=[], nativeReadings=[dict(quote=quote)]))
                with self.subTest(first=first, second=second), patch.object(watch, 'tick'):
                    self.assertEqual(watch.poll_pair(lambda: False), second != 'marketFilled')
                    self.assertFalse(watch.settled)

    def test_attach_retries_only_a_changed_common_cut_before_start(self):
        from paid_session_rewards import attach_observer, TipMoved
        root, manifest, profile, nodes, commands, review, start = self.watch_args()
        facts = [dict(peerId=n['peer']) for n in start['nodes']]
        block = start['point']['block']
        args = (root, manifest, profile, nodes, commands, review, block, facts)
        with (patch('paid_session_rewards.WsRpc') as rpc,
              patch('paid_session_rewards.confirm_decisions', side_effect=TipMoved('moved')) as check):
            valid = dict(networkId='devnet-1', isSynced=True, hasUtxoIndex=True)
            for fields in (dict(isSynced=False), dict(hasUtxoIndex=1), dict(networkId='testnet-12')):
                rpc.return_value.call.side_effect = [valid, valid, valid, dict(valid, **fields)]
                with self.assertRaisesRegex(ValueError, 'UTXO index'):
                    attach_observer(*args, common_tip=lambda: block)
            check.assert_not_called()
            rpc.return_value.call.side_effect = None
            rpc.return_value.call.return_value = valid
            self.assertIsNone(attach_observer(*args, common_tip=lambda: 'a'*128))
            with self.assertRaises(TipMoved):
                attach_observer(*args, common_tip=lambda: block)
            check.side_effect = ValueError('authorization mismatch')
            with self.assertRaisesRegex(ValueError, 'authorization mismatch'):
                attach_observer(*args, common_tip=lambda: 'a'*128)
            check.side_effect = None
            check.return_value = start
            self.assertIsNone(attach_observer(*args, common_tip=lambda: None))
            self.assertFalse((root / 'reward-observations').exists())
            watch = attach_observer(*args, common_tip=lambda: block)
            self.addCleanup(watch.close)
            self.assertEqual(watch.start, block)

    def test_attached_observer_rejects_replaced_node_before_any_worker(self):
        from paid_session_rewards import attach_observer
        root, manifest, profile, nodes, commands, review, start = self.watch_args()
        with (patch('paid_session_rewards.WsRpc') as rpc,
              patch('paid_session_rewards.confirm_decisions', return_value=start)):
            rpc.return_value.call.return_value = dict(networkId='devnet-1', isSynced=True, hasUtxoIndex=True)
            facts = [dict(peerId=n['peer']) for n in start['nodes']]
            facts[1]['peerId'] = 'different'
            with self.assertRaisesRegex(ValueError, 'different live peers'):
                attach_observer(root, manifest, profile, nodes, commands, review, start['point']['block'], facts)
            self.assertTrue(profile['requireSelectedEconomics'])
            self.assertFalse((root / 'reward-observations').exists())

    def test_reward_watch_quota_stops_only_observation(self):
        watch, _ = self.start_watch()
        watch.total = 16 << 20
        watch._record(dict(error='timeout', qualification=False))
        watch.tick()
        self.assertIsNone(watch.pending)
        self.assertFalse(launch.read(watch.base / 'truncated.json')['qualification'])

    def test_reward_watch_preserves_reading_on_stop_during_review(self):
        from threading import Event
        watch, _ = self.start_watch()
        jobs = [dict(status='awarded', claim=c*128) for c in 'ab']
        row = dict(scope='diagnostic', qualification=False,
                   nativeReadings=[dict(series=watch.series_digest, quote=dict(claims=[], seriesJobs=jobs))])
        entered, finish = Event(), Event()
        def pause(argv):
            entered.set()
            finish.wait(3)
            raise ValueError('interrupted')
        with (patch('paid_session_rewards.rpc', return_value=dict(sink='a'*128)),
              patch('paid_session_rewards.inspect_prepared', return_value=row),
              patch.object(watch, 'read_only', side_effect=pause)):
            watch.tick()
            try:
                self.assertTrue(entered.wait(3))
                watch.close()
                self.assertEqual(launch.read(watch.base / '000.json'), row)
            finally:
                finish.set()
            watch.pending.result(timeout=3)

    def test_reward_watch_distinguishes_tip_binary_and_child_failure(self):
        from concurrent.futures import Future
        from paid_model_settlement import NativeReadFailed
        watch, _ = self.start_watch()
        def sample():
            watch.pending = Future()
            watch._sample(watch.pending, None)
            watch._collect()
        with patch('paid_session_rewards.rpc', side_effect=[dict(sink=c*128) for c in 'aaab']):
            sample()
        with patch('paid_session_rewards.rpc', return_value=dict(sink='b'*128)):
            with patch('paid_session_rewards.checked_file', side_effect=ValueError('private-input')):
                sample()
            with patch('paid_session_rewards.inspect_prepared', side_effect=NativeReadFailed('private-input')):
                sample()
        rows = [launch.read(watch.base / f'{i:03}.json') for i in range(3)]
        self.assertEqual(rows, [dict(error=k, qualification=False) for k in
                                ('TipMoved', 'WorkerBinaryChanged', 'NativeReadFailed')])

    def test_reward_watch_records_failure_without_argv_and_never_invokes_miner(self):
        watch, _ = self.start_watch()
        with self.assertRaisesRegex(ValueError, 'unexpected observation'):
            watch.read_only(watch.command)
        (watch.outbox / 'miner-series-authority.json').touch()
        with patch('paid_session_rewards.rpc', side_effect=RuntimeError('private-input')):
            watch.tick()
            watch.pending.result(timeout=3)
            watch.close()
            self.assertEqual(launch.read(watch.base / '000.json'), dict(error='RuntimeError', qualification=False))

    def test_single_model_capture_rejects_changed_job_scope_before_writing(self):
        from paid_model_admission_fleet import BASE
        self.relative_series()
        pin, _, _, workers, _, _ = self.prepare()
        miner = self.manifest['workers'][0]
        model = miner['modelIds'][0]
        for ids in ([model], [model] * 3, [model, 'a' * 128], [BASE] * 2):
            miner['modelIds'] = ids
            with self.subTest(ids=ids), self.assertRaisesRegex(ValueError, 'exactly two jobs'):
                launch.start_timing(self.root / 'timing', self.manifest, pin, workers, None)
        miner['modelIds'] = [model, model]
        self.manifest['workers'].append(dict(miner))
        with self.assertRaisesRegex(ValueError, 'one miner series'):
            launch.start_timing(self.root / 'timing', self.manifest, pin, workers, None)
        self.assertFalse((self.root / 'timing').exists())
        self.assertFalse((self.root / 'manifest.json').exists())
        self.assertNotIn('requireSelectedEconomics', pin)

    def test_full_run_requires_named_single_model_or_complete_fleet(self):
        pin, _, _, workers, _, _ = self.prepare()
        for models in ([], ['1'*128, '2'*128]):
            pin.update(modelDecisions=dict.fromkeys(models, '3'*128), modelJobCounts=dict.fromkeys(models, 2))
            with self.assertRaisesRegex(ValueError, 'exactly one named'):
                launch.start_timing(self.root / 'timing', self.manifest, pin, workers, None)
        pin.update(modelDecisions={'1'*128: '3'*128}, modelJobCounts={'1'*128: 3})
        with self.assertRaisesRegex(ValueError, 'exactly two jobs'):
            launch.start_timing(self.root / 'timing', self.manifest, pin, workers, None)
        self.assertFalse((self.root / 'timing').exists())
        self.assertFalse((self.root / 'manifest.json').exists())

    def test_restart_requires_existing_binding_and_an_award_for_the_same_signed_close(self):
        _, _, _, commands, _, _ = self.prepare()
        drill = launch.MinerRestart(0, commands, self.pin['genesis'])
        old = Mock(pid=10)
        old.poll.return_value = None
        old.wait.return_value = -launch.signal.SIGKILL
        new = Mock(pid=11)
        roles = [old]
        binding = dict(genesis=self.pin['genesis'], registration_tx='1' * 128, close='2' * 128,
                       certificate='3' * 128, slot=0)
        drill.directory.mkdir()
        drill.registration.write_text(json.dumps({'genesis': binding['genesis']}))
        key = '8' * 128
        slot_id = hashlib.blake2b(b'MISAKA/miner/certified-registration-key/v1' + bytes.fromhex(key)).hexdigest()
        slot_binding = dict(binding, registration_tx=slot_id)
        path = drill.directory / launch.attempt_name(drill.genesis, binding['registration_tx'], 0)
        guard = drill.directory / launch.attempt_name(drill.genesis, slot_id, 0)
        with patch.object(launch.subprocess, 'Popen', return_value=new) as start:
            drill.inject_if_ready(commands, roles)
            guard.write_text(json.dumps(slot_binding))
            drill.inject_if_ready(commands, roles)
            old.kill.assert_not_called()
            path.write_text(json.dumps(binding))
            for change in (dict(close='9' * 128), dict(certificate='9' * 128), dict(genesis='9' * 128),
                           dict(slot=False), dict(slot=1), dict(registration_tx=binding['registration_tx'])):
                guard.write_text(json.dumps(dict(slot_binding, **change)))
                with self.subTest(change=change), self.assertRaises(ValueError):
                    drill.inject_if_ready(commands, roles)
            guard.write_text(json.dumps(slot_binding))
            extra = drill.directory / '.palw-attempt-unrelated.json'
            extra.write_text(json.dumps(slot_binding))
            with self.assertRaisesRegex(ValueError, 'ambiguous'):
                drill.inject_if_ready(commands, roles)
            extra.unlink()
            old.kill.assert_not_called()
            drill.inject_if_ready(commands, roles)
            drill.inject_if_ready(commands, roles)
            old.kill.assert_called_once()
            start.assert_called_once_with(commands[0])
        self.assertIs(roles[0], new)
        drill.original.write_text('{}')
        job = dict(claim='4' * 128, execClose=binding['close'], execCertificate=binding['certificate'],
                   slot=0, registrationTx=binding['registration_tx'], registrationKey=key,
                   recoveredOriginalSha256=launch.sha256_file(drill.original))
        other = dict(job, claim='5' * 128, execClose='6' * 128)
        evidence = dict(genesis=drill.genesis, first=job, second=other)
        result = drill.verify(evidence)
        self.assertEqual(result['claim'], job['claim'])
        self.assertEqual(result['binding'], binding)
        self.assertEqual(result['slotBinding'], slot_binding)
        self.assertEqual(result['attemptFile'], path.name)
        self.assertEqual(result['attemptSha256'], launch.sha256_file(path))
        self.assertEqual(result['slotAttemptFile'], guard.name)
        self.assertEqual(result['slotAttemptSha256'], launch.sha256_file(guard))
        self.assertEqual(drill.verify(dict(evidence, first=other, second=job)), result)
        for change in (dict(registrationTx='7' * 128), dict(registrationTx=slot_id),
                       dict(registrationKey='7' * 128), dict(registrationKey=None),
                       dict(execCertificate='7' * 128), dict(slot=False)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                drill.verify(dict(evidence, first=dict(job, **change)))
        with self.assertRaisesRegex(ValueError, 'interrupted miner attempt'):
            drill.verify(dict(evidence, second=dict(other, execClose=binding['close'])))
        with self.assertRaisesRegex(ValueError, 'authenticate the recovered Original'):
            drill.verify(dict(evidence, first=dict(job, recoveredOriginalSha256='0' * 64)))
        for file in (guard, path, drill.registration):
            saved = file.read_bytes()
            file.write_bytes(saved + b' ')
            with self.subTest(file=file), self.assertRaisesRegex(ValueError, 'changed across restart'):
                drill.verify(evidence)
            file.write_bytes(saved)

    def test_certified_attempt_name_binds_the_full_big_endian_slot(self):
        genesis, identity = '1' * 128, '2' * 128
        raw = bytes.fromhex(genesis + identity + '0102030405060708')
        digest = hashlib.blake2b(b'MISAKA/miner/certified-attempt/v1' + raw).hexdigest()
        self.assertEqual(launch.attempt_name(genesis, identity, 0x0102030405060708),
                         f'.palw-attempt-{digest}.json')
