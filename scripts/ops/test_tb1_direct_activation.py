"""W13 offline binding. Neither the synthetic proposal nor the descriptor is a launch approval."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from testnet12_tb1_edge_worker import direct_activation as a
import test_tb1_direct_launch as fixture

h = fixture.h
put = fixture.put


def relative():
    return dict(activation_daa=18, max_shift=15, receipt_calendar=True,
                blue_after_result=[[12, 14, 16, 18, 20, 24], [12, 14, 16, 18, 20, 34], [13, 15, 17, 19, 21, 44]],
                daa_after_start=[[16, 20], [21, 25], [32, 40]],
                restart=dict(normal_until_offset=6, from_offset=8, until_offset=13),
                edge_commitments=[h(40), h(41), h(42)], **{k: True for k, _ in a.ISOLATED_CONTROLS})


def inputs():
    plan = fixture.plan()
    del plan['rounds']['ROLE']['freezePolicy']
    plan['carriage'] = dict(version=6, originMs=10000, intervalMs=1000, slotLimit=48000,
                            order=[2, 0, 1, 3], faults=1, quorum=3, skewMs=10,
                            signatureMs=35, propagationMs=50, verificationMs=20)
    return plan


class Descriptor(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.commit = 'b'*40
        self.pin = put(self.root/'reader', self.commit.encode())
        (self.root/'reader').chmod(0o700)
        self.reply = dict(sourceCommit=self.commit, activationApproved=False, generationDescriptor=h(12))

    def bind(self, plan, role):
        with patch.object(a, '_preflight_output', return_value=a.canonical(self.reply)) as read:
            result = a.bind_genesis(self.root, plan, role, node_binary=self.pin,
                                    source_commit=self.commit, deadline=100)
        argv = read.call_args.args[0]
        self.assertEqual(argv[1], '--print-direct-role-descriptor')
        descriptor = a.launch._json(self.root, dict(path=argv[2], sha256=argv[3]), 4096)
        self.assertEqual(descriptor, dict(role, genesis=h(0), prior_params='0'*64, prior_schedule='0'*64))
        return a.launch._json(self.root, result, 16384)

    def test_only_role_freeze_is_filled(self):
        plan = inputs()
        result = self.bind(plan, relative())
        self.assertEqual(result['rounds']['ROLE'].pop('freezePolicy'), h(12))
        self.assertEqual(result, plan)

    def test_w15_binding_preserves_catalog_and_checks_before_key_creation(self):
        plan = dict(inputs(), splitGenesis=True, fullDaa=9, openDaa=10, genesisModels=[])
        result = self.bind(plan, relative())
        self.assertEqual(result["genesisModels"], [])
        self.assertEqual(a.genesis.checked_plan(result)[-1][0], 1)
        for invalid in (None, [None], [None]*4):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                a.genesis.checked_plan(dict(result, genesisModels=invalid))
        with self.assertRaises(ValueError):
            a.genesis.checked_plan(dict(result, fullDaa=16, openDaa=17, splitGenesis=False))

    def test_no_foreign_approval_or_preset_identity(self):
        for patching in (dict(activationApproved=True), dict(sourceCommit='a'*40), dict(generationDescriptor=h(0))):
            with self.assertRaises(ValueError), patch.dict(self.reply, patching):
                self.bind(inputs(), relative())
        for patching in (dict(prior_schedule='4'*64), dict(shared_job_capacity=False), dict(activation_daa=21)):
            with self.assertRaises(ValueError):
                self.bind(inputs(), dict(relative(), **patching))

    def test_successor_relative_deadline_and_following_evidence_must_fit(self):
        for patching in (dict(successorUntilExclusive=97), dict(successorEvidenceUntilExclusive=(1<<64)-40)):
            with self.assertRaisesRegex(ValueError, 'successor duty'):
                self.bind(dict(inputs(), **patching), relative())
        self.assertFalse((self.root/'direct-role-descriptor.json').exists())

    def test_unsigned_ledger_covers_all_rows_with_no_pass(self):
        ledger = a._ledger('offline-session', self.commit, 'a'*64)
        self.assertEqual((len(ledger['cases']), len(ledger['tb1'])), (46, 6))
        for row in ledger['cases'] + ledger['tb1']:
            self.assertEqual(row['status'], 'NOT_RUN')
            self.assertFalse(row['evidence'])
            if row['id'] in ('B10', 'B11', 'B13', 'B14', 'D11'):
                self.assertIn('court-p2p', row['plan'])
        path = self.root/'verification.json'
        put(path, ledger)
        a.launch.audit(path, ready=True)
        a.launch.audit(path, close=True)

    def test_stop_expiry_and_reuse_prevent_provisioning(self):
        self.root = self.root/'empty'
        self.root.mkdir(mode=0o700)

        def attempt(start, guard):
            return a.fresh(self.root, session='offline-session', plan={}, funding={},
                           activation=dict(role={}, market={}, proposal={}), node_binary={}, cli_binary={},
                           source_commit=self.commit, port_base=32000, started=start, preparation_seconds=3000, guard=guard)

        with self.assertRaisesRegex(ValueError, 'expired'):
            attempt(a.time.monotonic()-3001, lambda: None)
        with self.assertRaisesRegex(ValueError, 'stopped'):
            attempt(a.time.monotonic(), lambda: (self.root/'STOP').touch())
        with self.assertRaisesRegex(ValueError, 'fresh'):
            attempt(a.time.monotonic(), lambda: None)
        self.assertEqual(list(self.root.iterdir()), [self.root/'STOP'])

    def test_expired_before_read(self):
        with self.assertRaises(TimeoutError):
            a.bind_genesis(self.root, inputs(), relative(), node_binary=self.pin, source_commit=self.commit, deadline=0)


class Activation(unittest.TestCase):
    def setUp(self):
        case = fixture.DirectLaunch()
        self.addCleanup(case.doCleanups)
        case.setUp()
        self.root = case.root
        self.cfg, self.prefix, _, parents = case.minimal_fixture()
        self.prefix['parents'] = parents
        self.clock = SimpleNamespace(until=1000, prep=dict(preparationSeconds=3000), lock=Mock(), check_allocation=Mock())
        self.native = self.prefix['native']
        self.native['isolatedGc2']['execAnnex'].update(txProfileId=h(51), scheduleId=h(52))
        self.point = dict(block=h(20), daa=5, blue=7, params='1'*64, schedule='2'*64, genesis=h(2))
        self.proposal = dict(version=2, header_version=3, activation_daa=6, confirmation_work_le=[1]+[0]*63,
                history=dict(max_accepted_transactions=20, max_merge_groups=4, max_parent_reads=4, max_parent_edges=8),
                dealer=dict(enroll_until_daa=40, from_daa=6, max_active_slots=4, max_trials=8, capacity_policy=h(53)),
                certification=dict(faults=1, max_positions=4, max_population=8, max_reservations_per_panel=1,
                     minimum_liability_per_position=100, max_replay_window_daa=10, max_certificate_bytes=10000,
                     max_certificates_per_block=2, max_observed_certificates=4),
                confirmation_depth=1, exec_annex=dict(version=1, activation_daa=10, tx_profile=h(51), schedule_id=h(52)),
                maturity=dict(from_daa=7, max_original_depth=1, max_progress_bytes=366, max_custody_bytes=5921))
        self.policy = dict(version=8, market=dict(activation_daa=10),
                release=dict(tx=dict(provisional=True, activation_daa=10, t13_market_1=h(44)),
                    minimal=dict(version=8, activation_daa=10,
                        profile=dict(network=a.network_domain('devnet-1', h(2)).hex(), activation_daa=10, carrier_policy=h(52)),
                        schedule=dict(activation_daa=10, purpose_domain=h(51)))))
        self.change = lambda row: None
        self.seen = []

    def native_read(self, argv, seconds, deadline, **options):
        self.assertEqual((seconds, deadline), (3000, 1000))
        self.assertEqual(argv[1], '--print-paid-devnet-genesis')
        self.assertNotIn('--paid-devnet-node', argv)
        self.seen.append(argv)
        i = argv.index('--minimal-gc2-activation')
        view = dict(inputPath=argv[i+1], inputSha256=argv[i+2], genesis=h(2), publicDeployment=False,
                    adoptionAnchor=self.prefix['parents'][0]['anchor'], baseProfileId=h(27), activationDaa=10,
                    priorParamsId='1'*64, priorScheduleId='2'*64, priorIdentityId='3'*64,
                    marketTrial=dict(paramsId='4'*64, scheduleId='5'*64))
        result = dict(self.native, consensusParamsId='4'*64, consensusScheduleId='5'*64, minimalGc2Activation=view)
        del result['initialP2Candidate']
        if '--tb1-generation-rules' in argv:
            rules = json.loads(Path(argv[-2]).read_bytes())
            result.update(consensusParamsId='6'*64, consensusScheduleId='7'*64,
                          tb1Generation=dict(rules=rules, id=a.isolated_generation_rule_id(rules), inputSha256=argv[-1]),
                          tb1DirectService=dict(result['tb1DirectService'], assignment=h(44), rolePolicy=h(45),
                                                generationDescriptor='12'*64))
            self.change(result)
        return a.canonical(result)

    def inspect(self):
        with patch.object(a, '_preflight_output', self.native_read):
            return a.inspect_paid(self.root, self.clock, self.cfg, self.prefix, policy=self.policy,
                                  role=relative(), guard=lambda: None)

    def test_anchors_and_rules_are_filled_in_order(self):
        result = self.inspect()
        self.assertEqual(len(self.seen), 2)
        self.assertEqual(self.seen[0], self.seen[1][:-3])
        rules = result['installed']['tb1Generation']['rules']
        self.assertEqual(rules, dict(relative(), genesis=h(2), prior_params='4'*64, prior_schedule='5'*64))
        trial = a.launch._json(self.root, result['policy'], 65536)
        self.assertEqual(trial['release']['minimal']['adoption_anchor'], self.prefix['parents'][0]['anchor'])

    def market_read(self, change):
        profile = dict(origin_ms=123, activation_daa=10, review=dict(response_timeout_ms=4000))
        market = dict(contract='W13-MARKET-1-wallet-v8', market=self.policy['market'], schedule=dict(activation_daa=10), profile=profile)

        def execute(argv, *args, **options):
            self.assertEqual(argv[1], '--print-paid-devnet-genesis')
            self.assertEqual(argv[-3], '--derive-w13-market')
            policy = json.loads(a.canonical(self.policy))
            policy['release']['version'] = 2
            minimal = policy['release']['minimal']
            minimal['profile'].update(origin_ms=123, job_class=h(81), review=dict(clock_policy=h(52), response_timeout_ms=4000),
                                      retarget=dict(clock_policy=h(52)))
            result = dict(inputSha256=argv[-1], activationAuthorized=False, genesis=h(2), genesisTimestampMs=123,
                          sourceCommit=self.cfg['sourceCommit'], manifestSha256=self.cfg['manifestSha256'],
                          policy=policy, execAnnex=self.proposal['exec_annex'], listingLanes=1)
            change(result)
            return a.canonical(result)

        with patch.object(a, '_preflight_output', execute):
            return a.bind_market(self.root, self.cfg, market, 12345)

    def test_market_before_funding(self):
        policy, annex = self.market_read(lambda _: None)
        self.assertEqual(policy['release']['minimal']['profile']['job_class'], h(81))
        self.assertEqual(annex, self.proposal['exec_annex'])

    def test_derivation_cannot_change_limits_or_grant_activation(self):
        for change in (lambda r: r.update(activationAuthorized=True), lambda r: r.update(genesis=h(8)),
                       lambda r: r.update(genesisTimestampMs=122), lambda r:r.update(listingLanes=0),
                       lambda r: r['policy']['release']['minimal']['profile']['review'].update(response_timeout_ms=9999)):
            with self.assertRaises(ValueError):
                self.market_read(change)

    def test_generation_cannot_rewrite_market(self):
        self.change = lambda r: r['minimalGc2Activation'].update(extra=1)
        with self.assertRaisesRegex(ValueError, 'changed Minimal'):
            self.inspect()

    def test_generation_id_checked_independently(self):
        self.change = lambda r: r['tb1Generation'].update(id=h(50))
        with self.assertRaisesRegex(ValueError, 'generation ID'):
            self.inspect()

    def test_late_or_unrelated_point_and_preset_anchor(self):
        for change in (dict(daa=6), dict(genesis=h(8)), dict(schedule='3'*64)):
            with self.assertRaises(ValueError):
                a._terms(self.cfg, self.proposal, dict(self.point, **change))
        self.policy['release']['minimal']['adoption_anchor'] = self.prefix['parents'][0]['anchor']
        with self.assertRaisesRegex(ValueError, 'pre-filled'):
            self.inspect()
        self.assertFalse(self.seen)

    def test_cut_and_clock_must_match_before_funding(self):
        fixed = dict(startUntilDaa=21, serviceUntilDaa=58, successorUntilDaa=98, successorEvidenceUntilDaa=135)
        a._check(self.cfg, fixed, self.proposal, self.policy, relative())
        for row, patching in ((self.proposal['exec_annex'], dict(activation_daa=11)),
                              (self.proposal['history'], dict(max_parent_reads=1)),
                              (self.proposal['dealer'], dict(enroll_until_daa=10)),
                              (self.proposal['certification'], dict(max_positions=3)),
                              (self.proposal['maturity'], dict(max_original_depth=0)),
                              (self.proposal['maturity'], dict(max_progress_bytes=365)),
                              (self.proposal['maturity'], dict(max_custody_bytes=5920)),
                              (self.proposal['maturity'], dict(max_original_depth=26, max_progress_bytes=5766)),
                              (self.proposal['maturity'], dict(max_custody_bytes=(1 << 64)-366)),
                              (self.proposal, dict(confirmation_work_le=[0]*64)),
                              (self.policy['release']['minimal']['profile'], dict(network=h(12))),
                              (self.proposal, dict(bootstrap={})), (self.proposal['maturity'], dict(from_daa=11))):
            with patch.dict(row, patching), self.assertRaises(ValueError):
                a._check(self.cfg, fixed, self.proposal, self.policy, relative())

    def run_owner(self, fail=False):
        proposal = dict(self.proposal)
        annex = proposal.pop('exec_annex')
        activation = put(self.root/'input.json', dict(role=relative(), market={}, proposal=proposal))
        self.enterContext(patch.object(a, 'bind_market', return_value=(self.policy, annex)))
        put(self.root/'direct-predecessor-launch.json', dict(launch=self.cfg))
        report = dict(checkpoint=self.point, preparationSha256=a.f.pin(self.clock.prep))
        put(self.root/'direct-predecessor-checkpoint.json', report)

        def prefix(root, clock, terms, guard):
            self.assertIs(clock, self.clock)
            spec = a.launch._json(root, terms, 32768)
            self.assertEqual(spec['bootstrap']['block'], self.point['block'])
            if fail:
                (root/'STOP').touch()
            guard()
            return self.prefix

        with patch.object(a, '_descriptor', return_value='12'*64), patch.object(a.launch, 'space'), \
                patch.object(a.direct_wallet, 'run_predecessor', return_value=(self.clock, report)), \
                patch.object(a.bootstrap, 'run_prefix', prefix), patch.object(a, '_preflight_output', self.native_read):
            return a.prepare_paid(self.root, dict(self.native, tb1CarriageVersion=6), activation=activation, started=0,
                                  first_paid_final=dict(preparationSeconds=2000, sessionSeconds=5000),
                                  approved_sha256='8'*64, guard=lambda: None)

    def test_preserve_clock_and_lock(self):
        clock, _ = self.run_owner()
        self.assertIs(clock, self.clock)
        clock.lock.close.assert_not_called()
        clock.check_allocation.assert_called()

    def test_stop_releases_lock_and_prevents_paid_inspection(self):
        with self.assertRaisesRegex(ValueError, 'stopped'):
            self.run_owner(fail=True)
        self.clock.lock.close.assert_called_once()
        self.assertFalse(self.seen)
