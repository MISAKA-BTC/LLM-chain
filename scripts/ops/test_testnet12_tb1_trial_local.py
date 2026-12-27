"""Mock public trial data only. No key generation, socket, database or native process."""
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_tb1_isolated_holders as fixtures
import testnet12_tb1_common_search as search
import testnet12_tb1_trial_local as local
import testnet12_tb1_edge_booking as booking


class TrialLocal(TestCase):
    @classmethod
    def setUpClass(cls):
        data = local.decode((local.isolated.gen.preview.E/'tb1-calendar-1220.json').read_bytes())
        cls.witness = search.search(data, (316,))

    def setUp(self):
        work = TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.work = Path(work.name).resolve()
        self.root, self.build = self.work/'session', self.work/'build'
        self.trial = self.work/'search.json'
        self.trial.write_bytes(local.canonical(self.witness))
        self.pin = 'ab'*20
        (self.build/'bin').mkdir(parents=True)
        outputs = {}
        for name in (local.NODE, 'misaka'):
            path = self.build/'bin'/name
            path.write_bytes(self.pin.encode())
            path.chmod(0o700)
            outputs[name] = dict(embedded=True, size=40, sha256=sha256(path.read_bytes()).hexdigest())
        (self.build/'build.exit').write_bytes(b'0')
        (self.build/'build.json').write_bytes(local.canonical(dict(pin=self.pin)))
        (self.build/'output.json').write_bytes(local.canonical(outputs))
        sample = fixtures.HolderTest()
        sample.setUp()
        h = local.holders
        self.wire = sample.wire[:h.BOND_START-h.KEY_WIDTH] + bytes([1])*h.KEY_WIDTH + sample.wire[h.BOND_START:]
        self.before = dict(sample.before, build=dict(sourceCommit=self.pin, privateIntegrationConfig=True),
                           deferredAwardProfile=False, manifestSha256=sha256(self.wire).hexdigest())
        self.native = self.enterContext(patch.object(local.subprocess, 'check_output', side_effect=self.inspect))
        self.fresh = self.enterContext(patch.object(local.genesis, 'prepare', side_effect=self.generate))
        self.enterContext(patch.object(local.secrets, 'token_hex', return_value='01'*64))
        self.enterContext(patch.object(local, 'free_ports'))
        self.enterContext(patch.object(local.shutil, 'disk_usage', return_value=SimpleNamespace(free=12 << 30)))

    def generate(self, root, smollm2, short_court, *, deferred_listing=False):
        if deferred_listing:
            from testnet12_tb1_edge_model_gate import SMOL, INVENTORY
            self.wire = b'MSKPDV09' + self.wire[8:]
            self.before.update(manifestSha256=sha256(self.wire).hexdigest(),
                               deferredListing=dict(model=SMOL,artifact=INVENTORY))
        self.assertTrue(smollm2 and not short_court)
        self.assertEqual(len(list(root.glob('node-*/keys'))), 4)
        local.retained(root/'paid-genesis-v2.borsh', self.wire)
        return self.before['manifestSha256']

    def inspect(self, cmd, **opts):
        self.assertNotIn('MISAKA_PAID_DEVNET_CLOCK', opts['env'])
        if cmd[1] == '--version':
            return 'misaka '+self.pin
        prefix = local.node_stack_prefix()
        self.assertEqual(cmd[:len(prefix)], prefix)
        cmd = cmd[len(prefix):]
        self.assertEqual(Path(cmd[0]), self.build/'bin'/local.NODE)
        self.assertEqual(cmd[1:3], ['--print-paid-devnet-genesis', 'devnet-1'])
        if len(cmd) == 6:
            return local.canonical(self.before)
        self.assertEqual(cmd[6], '--tb1-generation-rules')
        rules = local.decode(Path(cmd[7]).read_bytes())
        activation = {}
        if 'tb1' in rules:
            activation['firstExecV4Daa'] = rules['first_exec_v4_daa']
            rules = rules['tb1']
        self.assertEqual(rules['activation_daa'], 141)
        if len(cmd) > 9 and cmd[9] == '--tb1-first-listing':
            c = local.decode(cmd[10])
            self.assertEqual(c, local.first_candidate())
            opening = dict(generation=1, kernelContract='ca'*64, artifactRoot=c['inventoryRoot'],
                           descriptor=c['descriptor'], registrationRef=(
                               '53c24ec680fdab6511c729a93a8f8dccbf91ae066935f7e60bb1e6cfb7122b63'
                               '38ee9141ee11e7f3fc366f0799e668015bad6bc8a078c7549d88b5f76bf77a1d'))
            extra = dict(firstListing=opening)
        elif len(cmd) > 9:
            self.assertEqual(cmd[9], '--tb1-edge-preview')
            self.assertNotIn('edge_commitments', rules)
            services, plan = local.decode(cmd[10])
            demand = [[[int(i == 4), *([n+1]*8)] for i in range(5)] for n in range(3)]
            ids = [booking.service_commitment(i, lane, demand[i]) for i, lane in enumerate(services)]
            extra = dict(tb1EdgePreview=dict(demand=demand, edge_commitments=ids, follow_plan=plan))
        else:
            extra = {}
        binding = dict(rules=rules, inputSha256=cmd[8], id=local.isolated.isolated_id(rules), **activation)
        return local.canonical(dict(self.before, tb1Generation=binding, **extra,
                                    consensusParamsId='06'*32, consensusScheduleId='07'*32))

    def test_genesis_inspection_matches_child_stack_and_keeps_profile(self):
        import resource
        from testnet12_role_recovery import DARWIN_NODE_STACK_PREFIX
        self.root.mkdir()
        profile = ['devnet-1', 'manifest', 'pin', 'economics']
        node = self.build/'bin'/local.NODE
        for platform, prefix in [('darwin', list(DARWIN_NODE_STACK_PREFIX)), ('linux', [])]:
            with self.subTest(platform=platform), patch('sys.platform', platform), \
                 patch.object(resource, 'getrlimit', return_value=(8192*1024, 65520*1024)):
                self.assertEqual(local.inspect_genesis(self.root, node, profile), self.before)
                self.assertEqual(self.native.call_args.args[0], prefix+[node, '--print-paid-devnet-genesis', *profile])

    def edge_fixture(self):
        import struct
        from test_testnet12_tb1_edge_booking import fixture
        args = fixture()
        lane = args['role']
        services = [lane, dict(lane, first_freeze=48, max_edges=49), dict(lane, first_freeze=70, max_edges=71)]
        windows = [v for n in (40, 57, 61) for v in (n, n, 2, *([1]*9))]
        spec = dict(services=services, restart=dict(normal_until_offset=4, from_offset=8, until_offset=10),
                    follow_plan=struct.pack('<8s37Q', b'TB1FPL01', 7, *windows).hex())
        path = self.work/'edge.json'
        path.write_bytes(local.canonical(spec))
        return args, services, spec, path

    def paid_fixture(self):
        base = Path(local.__file__).parent / 'testnet12_tb1_edge_worker'
        self.trial.write_bytes((base/'trial.json').read_bytes())
        path = self.work/'edge.json'
        path.write_bytes((base/'trial-spec.json').read_bytes())
        return path

    def test_paid_overlap_refused_before_genesis(self):
        path = self.paid_fixture()
        spec = local.decode(path.read_bytes())
        spec['services'][1]['phase_edges'][-1] += 1
        path.write_bytes(local.canonical(spec))
        with self.assertRaisesRegex(ValueError, 'VSS overlap'):
            local.prepare(self.root, self.build, self.trial, 141, 35000, edge_spec=path, first_exec_v4=True)
        self.fresh.assert_not_called()
        self.assertFalse(self.root.exists())

    def test_unsafe_floor_refused_before_genesis(self):
        path = self.paid_fixture()
        trial = local.decode(self.trial.read_bytes())
        trial['successor'][2][-1] = 602
        self.trial.write_bytes(local.canonical(trial))
        with self.assertRaisesRegex(ValueError, 'ROLE Blue floor'):
            local.prepare(self.root, self.build, self.trial, 141, 35000, edge_spec=path, first_exec_v4=True)
        self.fresh.assert_not_called()
        self.assertFalse(self.root.exists())

    def test_first_exec_uses_distinct_genesis_before_market_open(self):
        path = self.paid_fixture()
        local.prepare(self.root, self.build, self.trial, 141, 35000, edge_spec=path, first_exec_v4=True)
        _, wire, installed = local.load_session(self.root)
        self.assertEqual(wire[:8], b'MSKPDV09')
        self.assertEqual(installed['tb1Generation']['firstExecV4Daa'], 142)
        self.assertIn('deferredListing', installed)

    def test_first_listing_at_job_rechecks_native_build_and_program(self):
        path = self.paid_fixture()
        local.prepare(self.root, self.build, self.trial, 141, 35000, edge_spec=path, first_exec_v4=True)
        jobs = self.root/'job-inputs'
        jobs.mkdir()
        src = local.first_candidate()
        del src['container']
        data = jobs/'smol-devnet-candidate.json'
        local.retained(data, local.canonical(src))
        self.assertEqual(local.job_listing(self.root, jobs)['kernelContract'], 'ca'*64)
        data.write_bytes(local.canonical(dict(src, programDisclosureHex='00')))
        with self.assertRaisesRegex(ValueError, 'different job candidate'):
            local.job_listing(self.root, jobs)
        (self.root/'first-listing.json').write_bytes(b'{}')
        with self.assertRaisesRegex(ValueError, 'first listing changed'):
            local.load_session(self.root, launch=True)
        local.load_session(self.root)  # historical non-launch observation remains available

    def test_first_listing_refuses_mixed_inspector_before_launch(self):
        path = self.paid_fixture()
        def legacy(cmd, **opts):
            if '--tb1-first-listing' in cmd:
                return self.inspect(cmd[:-2], **opts)
            return self.inspect(cmd, **opts)
        self.native.side_effect = legacy
        with self.assertRaisesRegex(ValueError, 'wrong first listing node'):
            local.prepare(self.root, self.build, self.trial, 141, 35000, edge_spec=path, first_exec_v4=True)
        self.assertFalse((self.root/'start.json').exists())

    def test_edge_preparation_reopens_the_same_holder_templates(self):
        import struct
        args, services, spec, path = self.edge_fixture()
        local.prepare(self.root, self.build, self.trial, 141, 35000, edge_spec=path)
        _, _, installed = local.load_session(self.root)
        self.assertEqual(self.native.call_count, 4)
        review = self.root/'edge-review.json'
        recorded = local.decode(review.read_bytes())
        self.assertEqual(recorded[0], spec)
        self.assertEqual(installed['tb1Generation']['rules']['edge_commitments'], recorded[1]['edge_commitments'])
        from hashlib import blake2b
        genesis = installed['genesis']
        network = blake2b(struct.pack('<Q', 8) + b'devnet-1' + bytes.fromhex(genesis),
                          key=b'misaka-palw/attempt-v2/network-domain/v1').hexdigest()
        args['policy'].update(genesis=genesis, network=network, consensus_params=installed['consensusParamsId'],
                              consensus_schedule=installed['consensusScheduleId'])
        args.update(installed=installed, role=services[2], paid=(*services[:2], args['paid'][2]))
        with self.assertRaises(ValueError):
            booking.draft(**args)
        files, fees, _ = booking.draft(**args, edge_review=recorded)
        descriptor = local.decode(next(iter(files.values())))
        self.assertEqual([*descriptor['paid'][:2], descriptor['role']], services)
        self.assertEqual(fees['genesis'], genesis)
        with self.assertRaises(ValueError):
            booking.draft(**dict(args, role=services[1]), edge_review=recorded)
        # Both the templates and the quote must survive re-read, not just
        # generation.json. Neither may change after installation.
        for part in ('template', 'load', 'plan', 'restart'):
            a, b = local.decode(local.canonical(recorded))
            if part == 'template':
                a['services'][0]['first_freeze'] += 1
            elif part == 'load':
                b['demand'][2][1][2] += 1
            elif part == 'plan':
                a['follow_plan'] = b['follow_plan'] = a['follow_plan'].replace('07000000', '06000000', 1)
            else:
                a['restart']['from_offset'] += 1
            review.write_bytes(local.canonical([a, b]))
            with self.assertRaises(ValueError, msg=part):
                local.load_session(self.root)
        review.write_bytes(local.canonical(recorded))
        self.assertEqual(local.load_session(self.root)[2], installed)

    def prepare(self):
        return local.prepare(self.root, self.build, self.trial, 141, 35000)

    def test_fresh_inspection_has_no_runtime_or_successor_signing(self):
        report = self.prepare()
        self.assertFalse(report['started'] or report['signingAuthorized'])
        cfg = local.decode((self.root/'start.json').read_bytes())
        self.assertEqual(len(cfg['candidates']), 8)
        self.assertEqual(len(set(cfg['addresses'])), 9)
        self.assertEqual(len(cfg['ports']), 4)
        self.assertEqual(self.native.call_count, 3)
        with self.assertRaisesRegex(ValueError, 'new absolute'):
            self.prepare()
        self.fresh.assert_called_once()

    def test_bad_build_and_port_range_stop_before_custody(self):
        with self.assertRaisesRegex(ValueError, 'port range'):
            local.prepare(self.root, self.build, self.trial, 141, 65500)
        (self.build/'bin/misaka').write_bytes(b'x'*40)
        with self.assertRaisesRegex(ValueError, 'digest mismatch'):
            self.prepare()
        self.fresh.assert_not_called()
        self.native.assert_not_called()

    def test_launch_rebuilds_local_arguments_and_rejects_changes(self):
        self.prepare()
        cfg, _, _ = local.load_session(self.root, launch=True)
        ports = set()
        for i in range(4):
            argv = local.command(self.root, cfg, i)
            self.assertEqual(argv[1:3], ['--paid-devnet-node', 'devnet-1'])
            self.assertIn('--devnet', argv)
            self.assertIn('--outpeers=0', argv)
            self.assertIn(f'--appdir={self.root}/node-{i+1}/db', argv)
            self.assertEqual('--unsaferpc' in argv, i != 0)
            self.assertFalse(any(arg.startswith(('--connect', '--addpeer', '--palw-', '--gc2-', '--minimal-'))
                                 for arg in argv))
            for name, port in zip(local.LISTENERS, cfg['ports'][i], strict=True):
                self.assertIn(f'--{name}=127.0.0.1:{port}', argv)
                ports.add(port)
        self.assertEqual(len(ports | {c['port'] for c in cfg['candidates']}), 28)
        cfg['extra'].append('--unsafe')
        (self.root/'start.json').write_bytes(local.canonical(cfg))
        with self.assertRaisesRegex(ValueError, 'session paths'):
            local.load_session(self.root, launch=True)

    def test_partial_start_stops_only_its_own_children_and_records_exit(self):
        from unittest.mock import Mock
        self.prepare()
        proc = Mock(pid=123)
        proc.poll.return_value = None
        proc.wait.return_value = 0
        with patch.object(local.subprocess, 'Popen', side_effect=[proc, OSError('fixture')]) as start:
            with self.assertRaisesRegex(OSError, 'fixture'):
                local.run(self.root, 60)
            self.assertEqual(start.call_count, 2)
            proc.send_signal.assert_called_once_with(local.signal.SIGINT)
            self.assertEqual(local.decode((self.root/'stopped.json').read_bytes()), dict(connected=False, exits=[0]))
            with self.assertRaises(FileExistsError):
                local.run(self.root, 60)
            self.assertEqual(start.call_count, 2)

    def test_addpeer_is_bound_to_the_four_verified_private_nodes(self):
        from unittest.mock import Mock
        self.prepare()
        cfg, _, after = local.load_session(self.root)
        status = dict(after, genesisHash=after['genesis'])
        ids = list('abcd')
        additions = []
        def call(i, method, params):
            if method == 'getInfo':
                return dict(isUtxoIndexed=True, p2pId=ids[i])
            if method == 'getPalwNodeStatus':
                return status
            if method == 'addPeer':
                self.assertEqual(params, dict(peerAddress=dict(ip='127.0.0.1', port=35000), isPermanent=True))
                additions.append(i)
                return {}
            self.assertEqual(method, 'getConnectedPeerInfo')
            links = ids[1:] if not i else ids[:1]
            return dict(peerInfo=[dict(id=h) for h in links] if len(additions) == 3 else [])
        def peer(_cfg, i):
            p = Mock()
            p.call.side_effect = lambda method, params: call(i, method, params)
            return p
        check = Mock(side_effect=[None, None, AssertionError('extra pass')])
        with patch.object(local, 'peer', side_effect=peer), patch.object(local.time, 'sleep'):
            self.assertEqual(local.connect(cfg, after, check), ids)
            self.assertEqual(additions, [1, 2, 3])
            additions.clear()
            status['genesisHash'] = '00'*64
            with self.assertRaisesRegex(ValueError, 'wrong private observer'):
                local.connect(cfg, after, lambda: None)
            self.assertFalse(additions)

    def test_unspent_requires_stable_selected_point_and_identical_four_balances(self):
        from unittest.mock import Mock
        peers = [Mock() for _ in range(4)]
        entries = [dict(outpoint=dict(index=i)) for i in range(17)]
        for p in peers:
            p.call.return_value = dict(entries=entries)
        cut = dict(allocation=dict(count=17), selected='ab'*64, preparation='absent', recovery='absent')
        def verify():
            return local.verify_funds(peers, dict(addresses=['misakadev:fixture']), self.wire, self.before)
        with patch.object(local.holders, 'observe_unspent', return_value=cut) as observe, \
             patch.object(local.holders, 'intact_premine', return_value=cut['allocation']), \
             patch.object(local.holders, 'check_fee_sources', return_value=9) as fees:
            self.assertEqual(verify()['rows'], entries)
            self.assertEqual(fees.call_count, 4)
            observe.side_effect = [cut, dict(cut, selected='cd'*64)]
            with self.assertRaisesRegex(ValueError, 'moving selected'):
                verify()
            observe.side_effect = None
            peers[-1].call.return_value = dict(entries=entries[:-1])
            with self.assertRaisesRegex(ValueError, 'different or moving'):
                verify()
            with patch.dict(cut, preparation='present'), self.assertRaisesRegex(ValueError, 'already present'):
                verify()

    def test_private_clock_is_mandatory_before_enabling_permit_mining(self):
        self.prepare()
        with patch.object(local.subprocess, 'Popen') as launch:
            with self.assertRaisesRegex(ValueError, 'private clock build'):
                local.run(self.root, 10, heartbeat=True)
            launch.assert_not_called()
        self.assertFalse((self.root/'run').exists())

    def test_permit_miner_only_on_hub_and_no_permit_created_by_launcher(self):
        from unittest.mock import Mock
        self.before['build']['privateIntegrationClock'] = True
        self.prepare()
        cfg, _, _ = local.load_session(self.root)
        processes = [Mock(pid=i+1) for i in range(4)]
        for proc in processes:
            proc.poll.return_value = None
            proc.wait.return_value = 0
        def stop(_):
            (self.root/'STOP').touch()
        with patch.object(local.subprocess, 'Popen', side_effect=processes) as launch, \
             patch.object(local, 'connect', return_value=list('abcd')), patch.object(local.time, 'sleep', side_effect=stop), \
             patch('builtins.print'):
            self.assertTrue(local.run(self.root, 60, heartbeat=True)['connected'])
        metadata = local.decode((self.root/'connected.json').read_bytes())
        self.assertEqual(metadata['heartbeatNode'], 0)
        directory = self.root/'run'
        self.assertFalse((directory/'heartbeat-permit.json').exists())
        self.assertTrue((directory/'nonce').is_dir())
        self.assertEqual(local.decode((directory/'clock').read_bytes()),
                         dict(version=1, genesis=self.before['genesis'], timestampMs=metadata['originMs']))
        self.assertEqual(launch.call_count, 4)
        for i, invocation in enumerate(launch.call_args_list):
            argv, env = invocation.args[0], invocation.kwargs['env']
            self.assertEqual(env['KASPA_TEST_CLOCK_ISOLATED'], '1')
            self.assertEqual(env['MISAKA_PAID_DEVNET_CLOCK'], str(directory/'clock'))
            self.assertEqual(env['MISAKA_PAID_DEVNET_CLOCK_FROM_MS'], str(metadata['originMs']))
            self.assertEqual('--palw-heartbeat-miner-address='+cfg['heartbeatAddress'] in argv, i == 0)
            self.assertEqual(env.get('MISAKA_PRIVATE_HEARTBEAT_PERMIT'), str(directory/'heartbeat-permit.json') if i == 0 else None)
            self.assertEqual(env.get('MISAKA_PRIVATE_HEARTBEAT_NONCE_DIR'), str(directory/'nonce') if i == 0 else None)
            plain, clean = local.launch_settings(self.root, cfg, i, None)
            self.assertFalse(any('heartbeat' in arg for arg in plain))
            self.assertFalse(any(key.startswith(('KASPA_', 'MISAKA_')) for key in clean))

    def test_darwin_exec_raises_only_the_child_stack_and_reports_early_abort(self):
        import resource
        from unittest.mock import Mock
        self.prepare()
        proc = Mock(pid=123)
        proc.poll.return_value = proc.wait.return_value = -local.signal.SIGABRT
        def abort(argv, **kwargs):
            kwargs['stdout'].write(b"thread 'main' has overflowed its stack\n")
            return proc
        with patch('sys.platform', 'darwin'), patch.object(resource, 'getrlimit', return_value=(8192*1024, 65520*1024)), \
             patch.object(resource, 'setrlimit') as alter, patch.object(local.subprocess, 'Popen', side_effect=abort) as launch:
            with self.assertRaisesRegex(RuntimeError, 'startup.*node-1.*SIGABRT.*stack overflow.*node-1.log'):
                local.run(self.root, 60)
            alter.assert_not_called()
        launch.assert_called_once()
        log = local.decode((self.root/'run/node-1.json').read_bytes())
        self.assertEqual(launch.call_args.args[0], log['stackPrefix'] + log['argv'])
        self.assertIn('ulimit -S -s 65520 && exec "$@"', log['stackPrefix'])
        self.assertEqual(log['argv'][0], str(self.build/'bin'/local.NODE))
        stopped = local.decode((self.root/'stopped.json').read_bytes())
        self.assertEqual(stopped['exits'], [-local.signal.SIGABRT])
        self.assertIn('stack overflow', stopped['diagnostics'][0])
        proc.send_signal.assert_not_called()

    def test_stack_check_does_not_lower_limits_or_open_a_failed_session(self):
        import resource
        self.prepare()
        ceiling = 65520*1024
        with patch('sys.platform', 'darwin'), patch.object(resource, 'getrlimit') as get, \
             patch.object(local.subprocess, 'Popen') as launch:
            get.side_effect = [(ceiling, ceiling), (resource.RLIM_INFINITY, resource.RLIM_INFINITY), (8192, 8192)]
            self.assertEqual(local.node_stack_prefix(), [])
            self.assertEqual(local.node_stack_prefix(), [])
            with self.assertRaisesRegex(RuntimeError, 'stack ceiling'):
                local.run(self.root, 60)
            launch.assert_not_called()
            self.assertFalse((self.root/'run').exists())
        with patch('sys.platform', 'linux'), patch.object(resource, 'getrlimit') as get:
            self.assertEqual(local.node_stack_prefix(), [])
            get.assert_not_called()

    def test_partial_start_does_not_replace_original_exception_on_unclean_shutdown(self):
        from unittest.mock import Mock
        self.prepare()
        proc = Mock(pid=123)
        proc.poll.return_value = None
        proc.wait.return_value = 1
        failure = OSError('could not execute')
        with patch.object(local.subprocess, 'Popen', side_effect=[proc, failure]):
            with self.assertRaisesRegex(OSError, 'could not execute') as caught:
                local.run(self.root, 60)
        self.assertIs(caught.exception, failure)
        self.assertIn('node-2 startup failed', failure.__notes__[0])
        self.assertIn('node-1 PID 123 exit 1', failure.__notes__[1])
        proc.send_signal.assert_called_once_with(local.signal.SIGINT)
