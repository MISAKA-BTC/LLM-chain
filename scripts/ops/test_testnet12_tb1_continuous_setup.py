"""Public data only. Simulate native CLI reports without invoking a signer."""
import copy
from hashlib import blake2b
from pathlib import Path
import struct
import tempfile
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_tb1_isolated_holders as fixtures
import testnet12_tb1_continuous_setup as setup
from smol_admission_carriers import point

h = setup.holders


def identity(kind, terms):
    if kind != 'common-fees':
        return blake2b(setup.canonical(terms)).hexdigest()
    entry, = terms['entries']
    payload = bytes.fromhex(terms['genesis']) + struct.pack('<QI', terms['maximum_fee_sompi'], 1)
    payload += bytes.fromhex(entry['assignment'])
    for name in ('packet', 'outpoint'):
        raw = entry[name].encode()
        payload += struct.pack('<I', len(raw)) + raw
    return blake2b(b'MISAKA/autonomous-fee-plan/v1' + payload).hexdigest()


def split_plan(fixture, bond):
    offset = h.BOND_START + bond * 2 * h.KEY_WIDTH
    owner = fixture.wire[offset:offset+h.KEY_WIDTH]
    script = '000076c440' + blake2b(owner, key=b'kaspa-pq-v2/address/mldsa87').hexdigest() + '88a6'
    source = dict(outpoint=dict(transactionId=fixture.after['premineTxid'], index=41+bond),
                  utxoEntry=dict(amount=10**10, blockDaaScore=0, isCoinbase=False, scriptPublicKey=script))
    txid = f'{bond+101:02x}' * 64
    tx = dict(verboseData=dict(transactionId=txid), subnetworkId='00'*20, payload='',
              inputs=[dict(previousOutpoint=source['outpoint'])],
              outputs=[dict(value=3333000000, scriptPublicKey=script) for _ in range(3)])
    coins = [dict(outpoint=point(source['outpoint']), present=False)]
    coins.extend(dict(outpoint=txid+':'+str(i), present=True, isCoinbase=False, amount=o['value'],
                      blockDaaScore=10, scriptVersion=0, scriptHex=script[4:]) for i, o in enumerate(tx['outputs']))
    read = dict(available=True, sink='83'*64, virtualDaa=11, outpoints=coins)
    return source, dict(selected=read['sink'], virtualDaa=11, transaction=tx,
                        reads=[copy.deepcopy(read) for _ in range(4)])


class ContinuousSetupTest(TestCase):
    def setUp(self):
        fixture = fixtures.HolderTest()
        fixture.setUp()
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        work = Path(tmp.name).resolve()
        self.manifest = fixture.wire
        rows = []
        for i in range(8):
            root = work / str(i)
            root.mkdir(mode=0o700)
            for name in ('archive', 'backup'):
                (root / name).mkdir(mode=0o700)
            source, split = split_plan(fixture, i)
            rows.append(dict(bond=i, root=str(root), material=fixtures.material(i), port=9000+i,
                             source=source, split=split))
        self.plan = dict(manifest=str(work/'manifest'), economics=str(work/'economics'), before=fixture.before,
                         installed=fixture.after, predecessor=fixture.previous, proposal=fixture.proposal,
                         roleTermsHex=fixture.role.hex(), candidates=rows, virtualDaa=20,
                         archive=dict(total=64, live=8, payload=1048576),
                         payer=dict(fee_cap=10**6, actions=535, bytes_per_action=2**20),
                         limits=dict(pending_actions=3, pending_input=10**10, protected_input=3333000000,
                                     fleet_actions=24, fleet_input=8*10**10))
        self.authority = setup.Authority('misaka', self.plan, work)
        self.calls = []
        self.alter = lambda result: None
        mock = patch.object(setup.subprocess, 'check_output', side_effect=self.native)
        mock.start()
        self.addCleanup(mock.stop)

    def native(self, cmd, **kwargs):
        def option(name):
            return cmd[cmd.index(name)+1]
        self.assertEqual(option('--network'), 'devnet-1')
        self.assertEqual(option('--rpc'), '127.0.0.1:37970')
        self.assertEqual(cmd[cmd.index('--paid-devnet-profile')+2], self.plan['installed']['manifestSha256'])
        self.assertEqual(setup.decode(option('--tb1-generation-rules').read_bytes()),
                         self.plan['installed']['tb1Generation']['rules'])
        self.assertNotIn('--key-file', cmd)
        action, kind = cmd[cmd.index('resident-authority')+1], option('--kind')
        self.assertIn(action, ('prepare', 'inspect'))
        self.calls.append((action, kind))
        signed = action == 'inspect' and kind in (setup.DUTY, setup.POLICY, setup.CONTINUE)
        src = option('--input' if action == 'inspect' else '--terms')
        data = setup.decode(src.read_bytes())
        terms = data['terms'] if signed else data
        key = identity(kind, terms)
        if action == 'prepare':
            src = option('--out')
            setup.retained(src, setup.canonical(dict(kind=kind, version=1, terms=terms, authority_id=key,
                                                     source_offer_hex=None, canonical_body_hex='01')))
        result = dict(version=1, kind=kind, terms=terms, authorityId=key, signaturesVerified=signed,
                      nativeAdmissionConfirmed=False, runtimeConfigurationInstalled=False, path=str(src))
        self.alter(result)
        return setup.canonical(result)

    def review(self, phase='verify'):
        return setup.review(phase, self.plan, self.manifest, self.authority)

    def stage(self, count=3):
        for phase in setup.PHASES[:count]:
            outputs, status = self.review(phase)
            self.assertFalse(status['allSignaturesVerified'])
            for i, documents in outputs.items():
                root = Path(self.plan['candidates'][i]['root'])
                for name, data in documents.items():
                    if name.endswith('.prepared.json'):
                        doc = setup.decode(data)
                        name = setup.FILES[doc['kind']]
                        # Stub the public envelope. Only the native tool checks signatures.
                        offset = h.BOND_START + i * 2 * h.KEY_WIDTH
                        owner = self.manifest[offset:offset+h.KEY_WIDTH].hex()
                        public = dict(verification_key_hex=owner)
                        if doc['kind'] == setup.DUTY:
                            public = dict(owner_key_hex=owner, worker_key_hex=fixtures.material(i)['signingKeyHex'])
                        data = setup.canonical(dict(terms=doc['terms'], **public))
                    setup.retained(root/name, data)

    def test_duty_preparation_pins_the_same_archive_and_duty_ids_as_verification(self):
        projection, before = self.review('prepare-duty')
        self.assertFalse(before['allSignaturesVerified'])
        self.assertEqual(set(before['authorities']), set(range(8)))
        for i, ids in before['authorities'].items():
            self.assertEqual(set(ids), {setup.DUTY, 'managed-archives'})
            archive = setup.decode(projection[i][setup.FILES['managed-archives']])
            self.assertEqual(ids['managed-archives'], identity('managed-archives', archive))
            request = setup.decode(projection[i][setup.DUTY + '.prepared.json'])
            self.assertEqual(ids[setup.DUTY], request['authority_id'])
        self.stage(1)
        _, after = self.review(setup.VERIFY_DUTY)
        self.assertEqual(setup.canonical(before['authorities']), setup.canonical(after['authorities']))
        self.assertFalse(after['allSignaturesVerified'] or after['nativeAdmissionConfirmed'])

    def test_duty_only_preview_uses_planned_horizon_before_change_exists(self):
        self.plan['successors'] = 7
        for row in self.plan['candidates']:
            del row['split'], row['source']
        self.stage(1)
        self.calls.clear()
        outputs, report = self.review(setup.VERIFY_DUTY)
        self.assertEqual(outputs, {i: {} for i in range(8)})
        self.assertEqual(self.calls.count(('inspect', setup.DUTY)), 8)
        self.assertFalse(report['allSignaturesVerified'] or report['nativeAdmissionConfirmed'])
        self.assertEqual(report['successors'], 7)
        with patch.object(h, 'review_initial') as preview:
            args = ([], self.plan, self.manifest, self.authority, ['address'], 'address')
            history = object()
            setup.review_initial(*args, split_history=history)
            self.assertEqual(preview.call_args.kwargs, dict(split_history=history, successors=7))
            initial = {row['index'] for row in self.plan['proposal']['seats']}
            self.assertEqual(set(preview.call_args.args[5]), initial)
            self.assertEqual(set(preview.call_args.args[8]), initial)
            standby = min(set(range(8)) - initial)
            with self.assertRaises(ValueError):
                setup.review_initial(*args, split_history=None)
            with patch.dict(self.plan, successors=6), self.assertRaises(ValueError):
                setup.review_initial(*args, split_history=history)
            def reject_standby(report):
                if report['kind'] == setup.DUTY and report['terms']['worker'] == blake2b(
                        bytes.fromhex(fixtures.material(standby)['signingKeyHex'])).hexdigest():
                    report['signaturesVerified'] = False
            self.alter = reject_standby
            with self.assertRaises(ValueError):
                setup.review_initial(*args, split_history=history)
            preview.assert_called_once()

    def test_prepare_and_verify_eight_independent_holders(self):
        self.stage()
        self.calls.clear()
        outputs, status = self.review()
        self.assertEqual(outputs, {i: {} for i in range(8)})
        self.assertTrue(status['allSignaturesVerified'])
        self.assertFalse(status['nativeAdmissionConfirmed'])
        self.assertEqual(status['successors'], 6)
        for kind in setup.FILES:
            self.assertEqual(self.calls.count(('inspect', kind)), 8)
        self.assertEqual(len(self.calls), 40)

    def test_bad_roster_alias_and_expired_clock_rejected(self):
        rows = self.plan['candidates']
        for change in (dict(root=rows[0]['root']), dict(port=rows[0]['port']),
                       dict(material=rows[0]['material']), dict(bond=0)):
            with patch.dict(rows[6], change), self.assertRaises(ValueError):
                self.review('prepare-duty')
        for change in (dict(successors=5), dict(virtualDaa=2**63)):
            with patch.dict(self.plan, change), self.assertRaises(ValueError):
                self.review('prepare-duty')

    def test_reject_changed_native_claims_and_split(self):
        self.stage()
        for field, value in (('signaturesVerified', False), ('nativeAdmissionConfirmed', True),
                             ('runtimeConfigurationInstalled', True), ('kind', setup.POLICY)):
            def alter(result):
                if result['kind'] == setup.CONTINUE:
                    result[field] = value
            self.alter = alter
            with self.assertRaises(ValueError):
                self.review()
        self.alter = lambda result: None
        rows = self.plan['candidates']
        with patch.dict(rows[2], split=rows[4]['split']), self.assertRaises(ValueError):
            self.review()

    def test_no_changed_authority_scope_or_settings(self):
        self.stage()
        root = Path(self.plan['candidates'][3]['root'])
        for name, delta in ((setup.FILES[setup.CONTINUE], dict(protected_input_sompi=1)),
                            (setup.FILES[setup.CONTINUE], dict(expires_daa=999999)),
                            (setup.FILES[setup.POLICY], dict(maximum_actions=536)),
                            (setup.FILES[setup.DUTY], dict(maximum_bindings=3)),
                            (setup.ROUTES, dict(endpoints={})),
                            (setup.FILES['managed-archives'], dict(maximum_live_claims=1))):
            path = root/name
            original = path.read_bytes()
            data = setup.decode(original)
            data.get('terms', data).update(delta)
            path.write_bytes(setup.canonical(data))
            with self.assertRaises(ValueError):
                self.review()
            path.write_bytes(original)
        (root/setup.ROLE).write_bytes(bytes(164))
        with self.assertRaises(ValueError):
            self.review()

    def test_reject_aliased_documents_and_duplicate_fields(self):
        self.stage()
        root = Path(self.plan['candidates'][0]['root'])
        path = root/setup.FILES[setup.CONTINUE]
        path.rename(root/'saved')
        path.symlink_to(root/'saved')
        with self.assertRaises(ValueError):
            self.review()
        with self.assertRaises(ValueError):
            setup.decode(b'{"terms":1,"terms":2}')

    def test_revocation_pin_and_existing_reservation(self):
        self.stage()
        root = Path(self.plan['candidates'][0]['root'])
        grant = (root/setup.FILES[setup.CONTINUE]).read_bytes()
        parent = setup.decode(grant)['terms']['operation_policy']
        setup.retained(root/f'autonomous-reservation-{parent}-0', b'existing')
        with self.assertRaises(ValueError):
            self.review()
        setup.retained(root/setup.PIN, grant)
        self.review()
        for name in setup.STOPS:
            setup.retained(root/name, b'stop')
            with self.assertRaises(ValueError):
                self.review()
            (root/name).unlink()
        (root/setup.PIN).write_bytes(grant+b' ')
        with self.assertRaises(ValueError):
            self.review()

    def prepare_316(self):
        import testnet12_tb1_common_search as search
        trial = search.search(setup.decode((h.isolated.gen.preview.E/'tb1-calendar-1220.json').read_bytes()),
                              (316,))['candidate']
        plan = self.plan
        rules = h.isolated.descriptor(plan['before'], plan['before']['manifestSha256'], trial, 141)
        generation = dict(rules=rules, id=h.tb.generation_rule_id(rules),
                          inputSha256=setup.sha256(setup.canonical(rules)).hexdigest())
        plan['installed']['tb1Generation'] = generation
        proposal, role, requests = h.unsigned_horizon(
            self.manifest, plan['before'], plan['installed'], plan['predecessor'],
            {i: fixtures.material(i) for i in range(8)}, plan['proposal'], trial, blue=120,
            successors=plan.get('successors', 6))
        plan.update(proposal=proposal, roleTermsHex=role.hex())
        (Path(plan['manifest']).parent / 'trial').mkdir(mode=0o700)
        self.authority = setup.Authority('misaka', plan, Path(plan['manifest']).parent / 'trial')
        return requests

    def test_316_eight_candidates_keep_the_explicit_horizon_through_verification(self):
        from types import SimpleNamespace
        import testnet12_tb1_continuous_audit as audit
        plan = self.plan
        plan['successors'] = 7
        requests = self.prepare_316()
        origin = plan['proposal']['validFromDaa']
        with patch.object(setup.os, 'statvfs', return_value=SimpleNamespace(f_bavail=12, f_frsize=1 << 30)):
            plan['payer']['actions'] = 545
            with self.assertRaisesRegex(ValueError, 'full-load'):
                self.review('prepare-duty')
            self.assertFalse(self.calls)
            plan['payer']['actions'] = 546
            self.stage()
            _, report = self.review()
            self.assertEqual(report['successors'], 7)
            capacity = report['isolated316']
            self.assertEqual(capacity['fullLoadActionsPerHolder'], dict(seat=504, shared=28, successor=14))
            self.assertEqual(capacity['fullLoadFeesAtCapSompi'], 546*10**6)
            for row in plan['candidates']:
                root = Path(row['root'])
                def terms(kind):
                    return setup.decode((root/setup.FILES[kind]).read_bytes())['terms']
                duty, parent, child = map(terms, (setup.DUTY, setup.POLICY, setup.CONTINUE))
                self.assertEqual(duty, requests[row['bond']])
                for document in (duty, parent, child):
                    self.assertEqual(document['expires_daa'], origin+8*316)
                self.assertEqual(duty['drain_until_daa'], origin+8*316+144)
                audit.check_trial_316(report, plan['proposal'], duty, parent)
                with patch.dict(duty, maximum_bindings=6), self.assertRaisesRegex(ValueError, 'authority horizon'):
                    audit.check_trial_316(report, plan['proposal'], duty, parent)
                with patch.dict(parent, maximum_actions=545), self.assertRaisesRegex(ValueError, 'action or fee'):
                    audit.check_trial_316(report, plan['proposal'], duty, parent)
            with patch.dict(capacity, fullLoadFeesAtCapSompi=468*10**6), self.assertRaisesRegex(ValueError, 'action or fee'):
                audit.check_trial_316(report, plan['proposal'], duty, parent)
            # A different plan cannot shorten or renew the original signed mandate.
            for successors in (6, 8):
                with patch.dict(plan, successors=successors), patch.dict(plan['payer'], actions=624):
                    with self.assertRaisesRegex(ValueError, 'installed duty-keys differs from plan'):
                        self.review()

    def test_unsigned_316_all_candidates_capacity_and_legacy_opening(self):
        from types import SimpleNamespace
        self.prepare_316()
        plan = self.plan
        fs = SimpleNamespace(f_bavail=12, f_frsize=1 << 30)
        with patch.object(setup.os, 'statvfs', return_value=fs):
            self.stage()
            _, report = self.review()
            capacity = report['isolated316']
            self.assertEqual(capacity['rolesIndexedFreeBytes'], 6084)
            self.assertEqual(capacity['fullLoadFeesAtCapSompi'], 468*10**6)
            self.assertEqual(len(capacity['volumes']), 1)
            self.assertLess(capacity['volumes'][0]['projectedAboveFloorBytes'], 0)
            self.assertFalse(capacity['liveQuoteConfirmed'] or capacity['signingAuthorized'])
            for key, value in [('actions', 467), ('bytes_per_action', 41475)]:
                with patch.dict(plan['payer'], {key: value}), self.assertRaisesRegex(ValueError, 'full-load'):
                    self.review()
            with patch.dict(plan['limits'], protected_input=1), self.assertRaisesRegex(ValueError, 'protected'):
                self.review()
            # A large root beyond the ordinary ceiling may hide a smaller
            # eligible one. Only the latter contributes to fee capacity.
            tx = plan['candidates'][0]['split']['transaction']
            outputs = [dict(value=value) for value in (7_000_000_000, 2_000_000, 200_000_000, 200_000_000)]
            with patch.dict(tx, outputs=outputs), self.assertRaisesRegex(ValueError, 'insufficient seat fee float'):
                self.review()
            fs.f_bavail = 11
            with self.assertRaisesRegex(ValueError, '12 GiB'):
                self.review()
            fs.f_bavail = 13
            (Path(plan['candidates'][7]['root'])/'initial-successor-schedule.borsh').write_bytes(bytes(400))
            with self.assertRaisesRegex(ValueError, 'fixed predecessor'):
                self.review()


class ReadChecks(TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.path = self.root/'ready.json'
        setup.retained(self.path,b'original')

    def test_aliases_and_parent_components_rejected_with_and_without_native_flag(self):
        alias = self.root/'alias'
        alias.symlink_to(self.root, target_is_directory=True)
        final = self.root/'linked'
        final.symlink_to(self.path)
        for flag in (getattr(setup.os,'O_NOFOLLOW_ANY',None),None):
            with patch.object(setup.os,'O_NOFOLLOW_ANY',flag,create=True):
                self.assertEqual(setup.read(self.path,private=True),b'original')
                for name in (alias/self.path.name,final,self.root/'..'/self.root.name/self.path.name):
                    with self.subTest(name=name,flag=flag), self.assertRaises(ValueError):
                        setup.read(name,private=True)

    def test_size_and_custody_remain_checked_per_call(self):
        self.assertEqual(setup.read(self.path,private=True),b'original')
        self.path.chmod(0o644)
        with self.assertRaisesRegex(ValueError,'custody'):
            setup.read(self.path,private=True)
        self.path.chmod(0o600)
        with self.path.open('wb') as stream:
            stream.truncate((16 << 20)+1)
        with self.assertRaisesRegex(ValueError,'oversize'):
            setup.read(self.path,private=True)
        self.path.write_bytes(b'')
        with self.assertRaisesRegex(ValueError,'empty'):
            setup.read(self.path,private=True)

    def test_replacement_even_with_identical_bytes_fails(self):
        new = self.root/'new'
        setup.retained(new,b'original')
        fstat = setup.os.fstat
        def swap(fd):
            old = fstat(fd)
            if new.exists():
                new.replace(self.path)
            return old
        with patch.object(setup.os,'fstat',swap), self.assertRaisesRegex(ValueError,'changed'):
            setup.read(self.path,private=True)


class IndependentChecks(TestCase):
    def test_independent_eight_with_a_four_process_ceiling(self):
        from threading import Barrier, Lock
        gate, lock = Barrier(4, timeout=5), Lock()
        active, peak, visits = set(), [], []

        def work(i):
            with lock:
                active.add(i)
                visits.append(i)
                peak.append(len(active))
            gate.wait()
            with lock:
                active.remove(i)

        with patch.object(setup.os, 'cpu_count', return_value=16):
            setup._review_seats(work)
        self.assertEqual(max(peak), 4)
        self.assertEqual(sorted(visits), list(range(8)))
        self.assertFalse(active)

    def test_failure_joins_pending_readers_and_refuses_a_partial_result(self):
        from threading import Event
        started, exited = Event(), Event()

        def work(i):
            if i == 0:
                self.assertTrue(started.wait(timeout=5))
                raise ValueError('changed duty')
            if i == 1:
                started.set()
                exited.set()

        with patch.object(setup.os, 'cpu_count', return_value=2), self.assertRaisesRegex(ValueError, 'changed duty'):
            setup._review_seats(work)
        self.assertTrue(exited.is_set())
