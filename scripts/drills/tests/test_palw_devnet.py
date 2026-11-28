import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from palw_devnet import peers, PROFILE, read
from palw_devnet_live import funding_candidates
from protected_private_registration_run import apply_fee_outpoints
from rfc12_acceptance_observe import sha256_file


class DevnetTests(unittest.TestCase):
    def test_bounded_settlement_requires_existing_award_and_space(self):
        from unittest.mock import patch
        from palw_devnet_run import serve, settlement_stop_reason
        with tempfile.TemporaryDirectory() as tmp, patch('palw_devnet_run.verify_inputs'), patch('palw_devnet_run.run') as runner:
            home = Path(tmp)
            with patch('palw_devnet_run.resume_options', return_value={'resume_claim': home}):
                with self.assertRaisesRegex(ValueError, 'award payout'):
                    serve(home, {'node': 'unused'}, settlement_budget=(30, 1))
            with patch('palw_devnet_run.resume_options', return_value={'resume_settlement': home}):
                with self.assertRaisesRegex(ValueError, 'bytes free'):
                    serve(home, {'node': 'unused'}, settlement_budget=(30, 2**62))
            runner.assert_not_called()
            self.assertIn('time budget', settlement_stop_reason(home, 0, 1))
            self.assertIn('cannot measure', settlement_stop_reason(home / 'missing', float('inf'), 1))

    def test_bounded_settlement_growth_reserves_room_and_stops_at_boundary(self):
        from types import SimpleNamespace
        from unittest.mock import patch
        from palw_devnet_run import serve, settlement_stop_reason
        with tempfile.TemporaryDirectory() as tmp, patch('palw_devnet_run.verify_inputs'), patch('palw_devnet_run.run') as runner:
            home = Path(tmp)
            with patch('palw_devnet_run.resume_options', return_value={'resume_settlement': home}), patch(
                    'palw_devnet_run.shutil.disk_usage', return_value=SimpleNamespace(free=99)):
                with self.assertRaisesRegex(ValueError, 'above reserve'):
                    serve(home, {'node': 'unused'}, settlement_budget=(30, 90), max_volume_growth=10)
                runner.assert_not_called()
                self.assertIsNone(settlement_stop_reason(home, float('inf'), 90, 98))
                self.assertIn('growth budget', settlement_stop_reason(home, float('inf'), 90, 99))

    def test_normal_s3_run_enforces_floor_and_growth_while_peers_are_active(self):
        import time
        from types import SimpleNamespace
        from unittest.mock import patch
        from palw_devnet_run import serve
        from palw_devnet_volume import S3_DEFAULT_RUN_GROWTH, S3_FREE_FLOOR

        cfg = {'node': 'unused', 'registration': {'salt': b'MISAKA/TFO3/S3/test'.hex()}}
        def pending(cfg, out, registered, **kwargs):
            out.mkdir()
            time.sleep(4)
            self.fail('volume watcher did not stop the run')

        with tempfile.TemporaryDirectory() as tmp, patch('palw_devnet_run.verify_inputs'), patch('palw_devnet_run.resume_options', return_value={}):
            home = Path(tmp)
            with patch('palw_devnet_run.shutil.disk_usage', return_value=SimpleNamespace(free=S3_FREE_FLOOR - 1)), patch('palw_devnet_run.run') as runner:
                with self.assertRaisesRegex(ValueError, str(S3_FREE_FLOOR)):
                    serve(home, cfg, minimum_free=1)
                runner.assert_not_called()
            samples = [SimpleNamespace(free=S3_FREE_FLOOR + delta) for delta in (S3_DEFAULT_RUN_GROWTH, S3_DEFAULT_RUN_GROWTH, 0)]
            with patch('palw_devnet_run.shutil.disk_usage', side_effect=samples), patch('palw_devnet_run.run', pending):
                self.assertEqual(serve(home, cfg), 130)
            outcome = json.loads(max(home.glob('run-*/exit.json')).read_text())
            self.assertIn('growth budget reached', outcome['reason'])
            self.assertEqual(outcome['volume']['peakObservedGrowthBytes'], outcome['volume']['growthBudgetBytes'])
            samples = [SimpleNamespace(free=S3_FREE_FLOOR + delta) for delta in (100, 100, 90)]
            with patch('palw_devnet_run.shutil.disk_usage', side_effect=samples), patch('palw_devnet_run.run', pending):
                self.assertEqual(serve(home, cfg, max_volume_growth=10), 130)
            outcome = json.loads(max(home.glob('run-*/exit.json')).read_text())
            self.assertIn('growth budget reached', outcome['reason'])
            self.assertEqual(outcome['volume']['peakObservedGrowthBytes'], outcome['volume']['growthBudgetBytes'])

    def test_settled_run_is_terminal_before_creating_a_successor(self):
        from unittest.mock import patch
        from palw_devnet_run import serve
        with tempfile.TemporaryDirectory() as tmp, patch('palw_devnet_run.verify_inputs'), patch('palw_devnet_run.run') as runner:
            home = Path(tmp)
            previous = home / 'run-1'
            previous.mkdir()
            (home / 'current').write_text(previous.name)
            (previous / 'exit.json').write_text(json.dumps(dict(status='receipt-settled', exitCode=0)))
            for budget in (None, (30, 1)):
                with self.assertRaisesRegex(ValueError, 'already settled'):
                    serve(home, {}, settlement_budget=budget)
            self.assertEqual(list(home.glob('run-*')), [previous])
            self.assertEqual((home / 'current').read_text(), previous.name)
            runner.assert_not_called()

    def test_bounded_settlement_stops_the_owned_run_and_records_the_reason(self):
        import time
        from unittest.mock import patch
        from palw_devnet_run import serve
        def pending(cfg, out, registered, **kwargs):
            out.mkdir()
            time.sleep(4)
            self.fail('settlement watcher did not interrupt the run')
        with tempfile.TemporaryDirectory() as tmp, patch('palw_devnet_run.verify_inputs'):
            home = Path(tmp)
            with patch('palw_devnet_run.resume_options', return_value={'resume_settlement': home}), patch('palw_devnet_run.run', pending):
                self.assertEqual(serve(home, {'node': 'unused'}, settlement_budget=(1, 1)), 130)
            result = json.loads(next(home.glob('run-*/exit.json')).read_text())
            self.assertEqual((result['status'], result['reason']), ('stopped', 'settlement time budget reached'))

    def test_genesis_executor_is_physically_separate_from_every_other_seat(self):
        topology = peers(54000, isolate_executor=True)
        self.assertEqual(topology[1]['seat'], 0)
        self.assertEqual(topology[1]['extraSeats'], [])
        self.assertEqual(sorted(seat for peer in topology for seat in [peer['seat'], *peer['extraSeats']]), list(range(8)))

    def test_fence_wait_requires_a_future_native_activation(self):
        from palw_devnet_live import FENCES, fence_readiness
        rows = [dict(name=name, activationDaa=200, scheduled=True, armed=False) for name in FENCES[:3]]
        rows[1]['armed'] = True
        rows[2]['scheduled'] = False
        schedule = dict(fences=rows, nowDaa=199)
        read = fence_readiness(schedule)
        self.assertEqual([row['status'] for row in read.values()],
                         ['waiting-for-activation', 'active', 'unscheduled', 'unavailable'])
        self.assertEqual(read[FENCES[0]]['activationDaa'], 200)
        schedule['nowDaa'] = 201
        self.assertEqual(fence_readiness(schedule)[FENCES[0]]['status'], 'scheduled-but-inactive')

    def test_absent_allocation_is_a_prerequisite_and_unavailable_rpc_is_an_error(self):
        from unittest.mock import Mock
        from palw_devnet_live import native_view
        rpc = Mock()
        rpc.call.return_value = dict(available=True, found=False, viewJson='')
        self.assertIsNone(native_view(rpc, 'model-allocation', 'model', optional=True))
        rpc.call.return_value['available'] = False
        with self.assertRaisesRegex(ValueError, 'view unavailable'):
            native_view(rpc, 'model-allocation', 'model', optional=True)

    def test_price_wait_is_limited_to_the_recorded_block_opportunity_refusal(self):
        from palw_devnet_quote import quote_status
        record = read(PROFILE.parents[3] / 'docs/evidence/palw/mas1-qf1-native-2026-11-21/p200-studio-mining-path.json')
        error = record['beforeAssignment']['queue']['error']
        quote = dict(available=True, priced=False, refusal=error)
        self.assertEqual(quote_status(quote), 'waiting-for-model-block-opportunity')
        for reason in ('MissingClass', 'BondBudgetExhausted { why: "the capital is exhausted" }'):
            self.assertEqual(quote_status(dict(quote, refusal=reason)), 'refused')
        self.assertEqual(quote_status(dict(quote, priced=True)), 'priced')
        self.assertEqual(quote_status(dict(quote, available=False)), 'unavailable')

    def test_genesis_priced_by_all_peers_needs_no_assignment(self):
        from unittest.mock import patch
        from palw_devnet_assignment import ensure_assignment
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            manifest, settings = out / 'manifest.json', out / 'settings.json'
            model, sink, domain = 'a' * 128, 'b' * 128, 'c' * 128
            manifest.write_text(json.dumps(dict(profile=dict(genesis='d'*128, consensusParamsId='e'*64),
                networkDomain=domain, seats=[dict(bond=dict(bondOutpoint='f'*128+':0'))])))
            settings.write_text(json.dumps(dict(node=dict(free_prompt=dict(tir_class_id=model)))))
            cfg = dict(registration=dict(bootstrap=str(manifest), genesisClassId=model),
                       studio=dict(settings=str(settings), producerPeer=0), peers=[dict(seat=0)])
            quote = dict(available=True, priced=True, chainPoint=sink, networkDomain=domain)
            with patch('palw_devnet_assignment.chain_identity', return_value=(dict(sink=sink), ())), \
                 patch('palw_devnet_assignment.price_probe', return_value=quote) as probe:
                ensure_assignment(cfg, out, [object() for _ in range(3)], self.fail)
            self.assertEqual(probe.call_count, 3)
            self.assertEqual(read(out / 'genesis-mining-quote.json')['peers'], [quote]*3)

    def test_first_assignment_uses_the_native_pending_and_effective_rows(self):
        from palw_devnet_assignment import assignment_phase
        view = dict(fence=dict(status='active'), assigned=False, sequence=None)
        self.assertEqual(assignment_phase(view, 'model'), 'unassigned')
        allocation = [dict(model='model', amountSompi=1)]
        pending = dict(view, assigned=True, sequence=1, pending=allocation)
        self.assertEqual(assignment_phase(pending, 'model'), 'pending')
        self.assertEqual(assignment_phase(dict(pending, pending=None, effective=allocation), 'model'), 'effective')
        with self.assertRaisesRegex(ValueError, 'existing allocation preserved'):
            assignment_phase(pending, 'other')
        with self.assertRaisesRegex(ValueError, 'fence is inactive'):
            assignment_phase(dict(view, fence=dict(status='dormant')), 'model')


    def test_profile_material_and_seat_ownership(self):
        for name, digest in read(PROFILE / 'model-sha256.json').items():
            if name not in ('model.palwtir', 'tokenizer.json'):
                self.assertEqual(sha256_file(PROFILE / name), digest)
        layout = peers(54000)
        seats = [seat for p in layout for seat in [p['seat'], *p['extraSeats']]]
        self.assertEqual(sorted(seats), list(range(8)))
        self.assertEqual(layout[1]['seat'], 0)
        self.assertEqual(len({p[k] for p in layout for k in ('p2p','grpc','borsh','json')}), 12)
        with self.assertRaises(ValueError):
            peers(65500)

    def test_fee_override_and_persisted_change_belong_to_the_right_seat(self):
        initial = '1' * 128
        change = '2' * 128 + ':0'
        boot = {'seats':[{'bond':{'feeFloatOutpoint':f'{initial}:{i}'}} for i in range(8)]}
        cfg = dict(peers=peers(54000), gateCFeeOutpoints={'3':change})
        apply_fee_outpoints(boot,cfg['gateCFeeOutpoints'])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            state = root / 'peer-0/misaka-testnet-12/palw-panel/drill-extra-seat-0'
            state.mkdir(parents=True)
            successor = '3' * 128 + ':1'
            (state / 'palw-fee-outpoint').write_text(successor+'\n')
            rows = funding_candidates(cfg,boot,root)
            self.assertEqual(rows[3][1],{change,successor})
            self.assertEqual(rows[2][1],{initial+':2'})
        with self.assertRaisesRegex(ValueError,'duplicate'):
            apply_fee_outpoints(boot,{'4':change})

    def test_registered_snapshot_requires_matching_completed_native_views(self):
        from unittest.mock import patch
        from palw_devnet_snapshot import registration_marker
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            run = home / 'run-1'
            run.mkdir()
            (home / 'current').write_text(run.name)
            (home / 'run.json').write_text(json.dumps(dict(peers=[{}, {}, {}])))
            chain = dict(genesisHash='1'*128, networkDomain='2'*128, consensusParamsId='3'*64)
            identity = dict(genesis=chain['genesisHash'], networkDomain=chain['networkDomain'],
                            consensusParamsId=chain['consensusParamsId'])
            row = dict(status='complete', registrationId='4'*128, terminal=dict(block='5'*128))
            view = dict(openId='6'*128, registration=row, acceptedParent=dict(block='7'*128),
                        acceptedParentRoot='8'*128)
            (run / 'registration-result.json').write_text(json.dumps(dict(
                nativeTokenizerRegistered=True, chain=chain, registration=view)))
            reads = run / 'tokenizer-registration-three-peer-readback.json'
            with patch('palw_devnet_snapshot.resume_options', return_value=dict(resume_studio=run)):
                reads.write_text(json.dumps([view]*3))
                self.assertEqual(registration_marker(home, identity)['terminalBlock'], row['terminal']['block'])
                reads.write_text(json.dumps([view, view, dict(view, acceptedParentRoot='9'*128)]))
                with self.assertRaisesRegex(ValueError, 'three-peer'):
                    registration_marker(home, identity)
            with patch('palw_devnet_snapshot.resume_options', return_value=dict(resume_claim=run)):
                with self.assertRaisesRegex(ValueError, 'before the first Studio'):
                    registration_marker(home, identity)

    def test_completed_ticket_loss_allows_cold_restore(self):
        from palw_devnet_snapshot import stopped
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            run = home / 'run-1'
            run.mkdir()
            (home / 'current').write_text(run.name)
            identity = dict(profile='tfo3', genesis='g', consensusParamsId='p', networkDomain='n')
            (home / 'environment.json').write_text(json.dumps(identity))
            manifest = home / 'manifest.json'
            manifest.write_text(json.dumps(dict(profile=identity, networkDomain=identity['networkDomain'])))
            (home / 'run.json').write_text(json.dumps(dict(registration=dict(bootstrap=str(manifest)))))
            (run / 'exit.json').write_text(json.dumps(dict(status='ticket-lost', exitCode=3)))
            self.assertEqual(stopped(home, verify=False), identity)
            (run / 'exit.json').write_text(json.dumps(dict(status='local-failure', exitCode=1)))
            with self.assertRaisesRegex(ValueError, 'clean stop'):
                stopped(home, verify=False)
            self.assertEqual(stopped(home, verify=False, replacing=True), identity)
            (run / 'exit.json').write_text(json.dumps(dict(status='running', exitCode=1)))
            with self.assertRaisesRegex(ValueError, 'clean stop'):
                stopped(home, verify=False, replacing=True)

    def test_vm_checkpoint_accounts_for_legacy_images_before_publication(self):
        from unittest.mock import patch
        from palw_devnet_vm_checkpoint import checkpoint
        with tempfile.TemporaryDirectory() as tmp, patch('palw_devnet_volume.Path.home', return_value=Path(tmp)):
            root = Path(tmp)
            store = root / 'generations'
            store.mkdir()
            (store / 'legacy.raw').write_bytes(b'old')
            source = root / 'stopped.raw'
            source.write_bytes(b'state')
            target = store / 'restore.raw'
            for count, total in ((1, 8), (2, 7)):
                with self.assertRaisesRegex(ValueError, 'budget'):
                    checkpoint(source, target, 'pending settlement', count, total, 0)
                self.assertFalse(target.exists())
            result = checkpoint(source, target, 'pending settlement', 2, 8, 0)
            self.assertEqual((result['generations'], result['retainedLogicalBytes']), (2, 8))
            self.assertEqual(target.read_bytes(), source.read_bytes())
            self.assertEqual(json.loads((store / 'restore.raw.json').read_text())['retentionReason'], 'pending settlement')
            with self.assertRaisesRegex(ValueError, 'already in use'):
                checkpoint(source, target, 'second', 3, 13, 0)

    def test_vm_checkpoint_reclaims_partial_copy_and_completes_linked_receipt(self):
        import os
        from unittest.mock import patch
        from palw_devnet_vm_checkpoint import checkpoint, recover_staging
        with tempfile.TemporaryDirectory() as tmp, patch('palw_devnet_volume.Path.home', return_value=Path(tmp)):
            store = Path(tmp) / 'generations'
            store.mkdir()
            source = Path(tmp) / 'disk'
            source.write_bytes(b'state')
            stage = store / '.misaka-vm-checkpoint-v1'
            completed = store / 'completed.raw'
            record = dict(image=completed.name, source=str(source), logicalBytes=5, retentionReason='rollback')
            stage.mkdir()
            (stage / 'receipt').write_text(json.dumps(record))
            (stage / 'copy').write_bytes(b'partial')
            with self.assertRaisesRegex(ValueError, 'insufficient volume reserve'):
                checkpoint(source, store / 'next.raw', 'next', 2, 100, 2**62)
            self.assertFalse(stage.exists())
            self.assertFalse(completed.exists())
            stage.mkdir()
            (stage / 'receipt').write_text(json.dumps(record))
            (stage / 'copy').write_bytes(b'state')
            os.link(stage / 'copy', completed)
            recover_staging(store)
            self.assertEqual(completed.read_bytes(), b'state')
            self.assertEqual(json.loads(completed.with_suffix('.raw.json').read_text()), record)
            self.assertFalse(stage.exists())

    def test_storage_diagnostic_counts_wal_material_and_cold_generations(self):
        import os
        from unittest.mock import patch
        from palw_devnet_storage import storage_report
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp) / 'home'
            db = home / 'peer-0/datadir/consensus/consensus-001'
            db.mkdir(parents=True)
            (db / '000001.log').write_bytes(b'wal')
            table = db / '000002.sst'
            table.write_bytes(b'table')
            os.link(table, db / '000003.sst')
            retained = home / 'peer-0/palw-retention'
            retained.mkdir()
            (retained / 'claim.material').write_bytes(b'material')
            (retained / 'alias').symlink_to(table)
            snapshot = Path(tmp) / '.home.snapshots/checkpoint'
            snapshot.mkdir(parents=True)
            (snapshot / 'manifest.json').write_bytes(b'image')
            with patch('palw_devnet_storage.private_extent_reader', return_value=lambda _: None):
                report = storage_report(home)
            self.assertEqual(report['current']['consensusSst']['logicalBytes'], 5)
            self.assertEqual(report['current']['wal']['logicalBytes'], 3)
            self.assertEqual(report['current']['retainedMaterial']['logicalBytes'], 8)
            self.assertEqual(report['snapshots']['checkpoint']['other']['logicalBytes'], 5)
            self.assertIsNone(report['current']['consensusSst']['filePrivateBytes'])

    def test_storage_counts_holder_disclosures_once_across_overlapping_scopes(self):
        import os
        from palw_devnet_storage import storage_report

        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp) / 'home'
            nested = home / 'holder'
            nested.mkdir(parents=True)
            external = home.parent / 'holder'
            external.mkdir()
            first = nested / ('a' * 128 + '.end')
            first.write_bytes(b'shared')
            os.link(first, external / first.name)
            (external / ('b' * 128 + '.end')).write_bytes(b'second')
            (external / ('c' * 128 + '.end')).symlink_to(first)
            (external / 'unrelated.end').write_bytes(b'ignore')
            report = storage_report(home, [external, nested, external])
            self.assertEqual(report['current']['qf1EndDisclosure']['logicalBytes'], 6)
            self.assertEqual(report['holderEndDisclosures'][str(external.resolve())]['logicalBytes'], 12)
            self.assertEqual(report['holderEndDisclosures'][str(nested.resolve())]['files'], 1)
            union = report['uniqueFiles']
            self.assertEqual((union['files'], union['logicalBytes'], union['externallyLinkedFiles']), (2, 12, 0))

    def test_storage_counts_links_across_generations_and_outside_the_report(self):
        import os
        from unittest.mock import patch
        from palw_devnet_storage import storage_report

        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp) / 'home'
            home.mkdir()
            generation = home.parent / '.home.snapshots/milestone'
            generation.mkdir(parents=True)
            shared = home / 'award'
            shared.write_bytes(b'award')
            os.link(shared, generation / 'award')
            os.link(shared, home / 'alias')
            outside = Path(tmp) / 'outside'
            outside.write_bytes(b'keep')
            os.link(outside, generation / 'retained')
            with patch('palw_devnet_storage.private_extent_reader', return_value=lambda p: p.stat().st_size):
                report = storage_report(home)
            for group in (report['current']['other'], report['snapshots']['milestone']['other']):
                self.assertEqual(group['scopePrivateBytes'], 0)
            self.assertEqual(report['current']['other']['externallyLinkedFiles'], 1)
            self.assertEqual(report['snapshots']['milestone']['other']['externallyLinkedFiles'], 2)
            unique = report['uniqueFiles']
            self.assertEqual((unique['files'], unique['logicalBytes'], unique['filePrivateBytes']), (2, 9, 9))
            self.assertEqual((unique['scopePrivateBytes'], unique['externallyLinkedFiles']), (5, 1))

    def test_rolling_snapshots_preserve_milestones_and_last_two_generations(self):
        from palw_devnet_snapshot import snapshot, restore
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as tmp, patch('palw_devnet_snapshot.stopped', return_value={'profile':'tfo3'}):
            home = Path(tmp) / 'home'
            home.mkdir()
            state = home / 'journal'
            state.write_bytes(b'award')
            milestone = snapshot(home)['snapshot']
            ids = []
            for index in range(3):
                state.write_bytes(bytes([index]))
                ids.append(snapshot(home, rolling=True)['snapshot'])
            store = home.parent / '.home.snapshots'
            self.assertEqual({p.name for p in store.iterdir()}, {milestone, *ids[1:]})
            restore(home, ids[1])
            self.assertEqual(state.read_bytes(), bytes([1]))
            restore(home, milestone)
            self.assertEqual(state.read_bytes(), b'award')

    def test_restore_rejects_older_signing_and_exposure_history(self):
        from palw_devnet_snapshot import snapshot, restore
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as tmp, patch('palw_devnet_snapshot.stopped', return_value={'profile': 'tfo3'}):
            home = Path(tmp) / 'home'
            home.mkdir()
            for name in ('validator-state.json', 'validator-state.precommits.json', 'palw-round-last-signed', 'slot.tb1-exposure'):
                with self.subTest(name=name):
                    journal = home / name
                    journal.write_bytes(b'original')
                    image = snapshot(home)['snapshot']
                    journal.write_bytes(b'signed')
                    with self.assertRaisesRegex(ValueError, 'local signing or exposure history'):
                        restore(home, image)
                    self.assertEqual(journal.read_bytes(), b'signed')

    def test_monitored_build_stops_only_its_group_at_growth_limit(self):
        import io
        import signal
        from contextlib import redirect_stderr
        from types import SimpleNamespace
        from unittest.mock import Mock, patch
        from palw_devnet_volume import monitored_command

        usage = [SimpleNamespace(free=n) for n in (100, 90, 89)]
        worker = Mock(pid=123, returncode=None)
        worker.wait.return_value = -signal.SIGKILL
        with tempfile.TemporaryDirectory() as tmp, tempfile.TemporaryFile() as lock, redirect_stderr(io.StringIO()) as output:
            with patch('palw_devnet_volume.shutil.disk_usage', side_effect=usage), patch(
                'palw_devnet_volume.subprocess.Popen', return_value=worker
            ) as spawn, patch('palw_devnet_volume.os.killpg') as stop:
                self.assertEqual(monitored_command(['cargo'], Path(tmp), 50, 10, lock), 1)
                spawn.assert_called_once_with(['cargo'], start_new_session=True, pass_fds=(lock.fileno(),))
                stop.assert_called_once_with(worker.pid, signal.SIGKILL)
                self.assertEqual(json.loads(output.getvalue())['peakObservedGrowthBytes'], 11)

    def test_monitored_build_rechecks_growth_after_successful_exit(self):
        import io
        from contextlib import redirect_stderr
        from types import SimpleNamespace
        from unittest.mock import Mock, patch
        from palw_devnet_volume import monitored_command

        for final_free, expected in ((91, 0), (90, 1), (89, 1)):
            usage = [SimpleNamespace(free=n) for n in (100, 96, final_free)]
            worker = Mock(returncode=0)
            worker.poll.return_value = worker.wait.return_value = 0
            with self.subTest(final_free=final_free), tempfile.TemporaryDirectory() as tmp, tempfile.TemporaryFile() as lock:
                with patch('palw_devnet_volume.shutil.disk_usage', side_effect=usage), patch(
                    'palw_devnet_volume.subprocess.Popen', return_value=worker
                ), redirect_stderr(io.StringIO()) as output:
                    self.assertEqual(monitored_command(['cargo'], Path(tmp), 50, 10, lock), expected)
                report = json.loads(output.getvalue())
                self.assertEqual(report['commandExitCode'], 0)
                self.assertEqual(report['budgetExceeded'], bool(expected))

    def test_volume_admission_serializes_homes_and_checks_planned_growth(self):
        from palw_devnet_volume import volume_writer
        from types import SimpleNamespace
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with patch('palw_devnet_volume.Path.home', return_value=root), patch(
                    'palw_devnet_volume.shutil.disk_usage', return_value=SimpleNamespace(free=100)):
                with volume_writer(root / 'node', 40, 60):
                    with self.assertRaisesRegex(ValueError, 'another managed devnet writer'):
                        with volume_writer(root / 'build', 40):
                            self.fail('second writer admitted')
                with self.assertRaisesRegex(ValueError, 'planned growth'):
                    with volume_writer(root / 'models', 40, 61):
                        self.fail('insufficient space admitted')
                with volume_writer(root / 'models', 40, 60):
                    pass

    def test_snapshot_caps_include_legacy_and_restore_backups(self):
        from palw_devnet_snapshot import snapshot, restore
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as tmp, patch('palw_devnet_snapshot.stopped', return_value={'profile': 'tfo3'}):
            home = Path(tmp) / 'home'
            home.mkdir()
            (home / 'journal').write_bytes(b'award')
            image = snapshot(home)['snapshot']
            store = home.parent / '.home.snapshots'
            (store / 'legacy').mkdir()
            (store / 'legacy' / 'vm.raw').write_bytes(bytes(2048))
            with patch('palw_devnet_snapshot.copy_stopped_tree') as copy:
                with self.assertRaisesRegex(ValueError, 'logical byte budget'):
                    snapshot(home, max_bytes=2048)
                with self.assertRaisesRegex(ValueError, 'generation budget'):
                    restore(home, image, max_generations=2)
                copy.assert_not_called()
            restore(home, image, max_generations=3)
            with self.assertRaisesRegex(ValueError, 'generation budget'):
                snapshot(home, rolling=True, max_generations=3)
            self.assertEqual(len(list(store.iterdir())), 3)
            self.assertEqual((home / 'journal').read_bytes(), b'award')

    def test_full_copy_reserve_preserves_live_home_and_saved_generations(self):
        import errno
        from types import SimpleNamespace
        from unittest.mock import patch
        from palw_devnet_snapshot import snapshot, restore
        with tempfile.TemporaryDirectory() as tmp, patch('palw_devnet_snapshot.stopped', return_value={'profile': 'tfo3'}):
            home = Path(tmp) / 'home'
            home.mkdir()
            state = home / 'journal'
            state.write_bytes(b'initial award')
            milestone = snapshot(home)['snapshot']
            ids = [snapshot(home, rolling=True)['snapshot'] for _ in range(2)]
            store = home.parent / '.home.snapshots'
            state.write_bytes(b'unsettled reward')
            with patch('palw_devnet_snapshot.clone_regular_file', side_effect=OSError(errno.ENOTSUP, 'clone unavailable')), \
                 patch('palw_devnet_snapshot.shutil.disk_usage', return_value=SimpleNamespace(free=103)):
                with self.assertRaisesRegex(ValueError, 'above reserve 100'):
                    snapshot(home, rolling=True, min_free_bytes=100)
                with self.assertRaisesRegex(ValueError, 'above reserve 100'):
                    restore(home, milestone, min_free_bytes=100)
            self.assertEqual(state.read_bytes(), b'unsettled reward')
            self.assertEqual({p.name for p in store.iterdir()}, {milestone, *ids})
            with patch('palw_devnet_snapshot.clone_regular_file', side_effect=OSError(errno.EXDEV, 'different device')):
                restore(home, milestone, min_free_bytes=100)
            self.assertEqual(state.read_bytes(), b'initial award')

    def test_rotation_waits_for_durable_snapshot_directory(self):
        from unittest.mock import patch
        from palw_devnet_snapshot import snapshot, sync_path
        with tempfile.TemporaryDirectory() as tmp, patch('palw_devnet_snapshot.stopped', return_value={'profile': 'tfo3'}):
            home = Path(tmp) / 'home'
            home.mkdir()
            (home / 'held-claim').write_bytes(b'pending court')
            old = [snapshot(home, rolling=True)['snapshot'] for _ in range(2)]
            store = home.parent / '.home.snapshots'

            def failed_publication(path):
                if path == store and len(list(store.glob('*/rolling.json'))) == 3:
                    raise OSError('simulated directory sync failure')
                sync_path(path)

            with patch('palw_devnet_snapshot.sync_path', side_effect=failed_publication):
                with self.assertRaisesRegex(OSError, 'directory sync failure'):
                    snapshot(home, rolling=True)
            for identifier in old:
                self.assertEqual((store / identifier / 'data/held-claim').read_bytes(), b'pending court')

    def test_snapshot_crash_reclaims_only_owned_data_and_finishes_rotation(self):
        import subprocess
        from unittest.mock import patch
        from palw_devnet_snapshot import lifecycle_lock, snapshot

        child = """
import os, sys
from pathlib import Path
from unittest.mock import patch
import palw_devnet_snapshot as snap
home, phase = Path(sys.argv[1]), sys.argv[2]
sync, rename, remove = snap.sync_path, Path.rename, snap.shutil.rmtree
def on_sync(path):
    sync(path)
    if phase == 'copy' and path.name == 'journal' and path.parent.name == 'data':
        os._exit(77)
def on_rename(path, dest):
    result = rename(path, dest)
    if phase == 'published' and path.name == 'image':
        os._exit(77)
    return result
def on_remove(path, *args, **kwargs):
    if phase == 'retiring' and path.name == 'retired':
        (path / 'data/journal').unlink()
        os._exit(77)
    return remove(path, *args, **kwargs)
with patch.object(snap, 'stopped', return_value={'profile':'tfo3'}), patch.object(snap, 'sync_path', on_sync), patch.object(Path, 'rename', on_rename), patch.object(snap.shutil, 'rmtree', on_remove):
    with snap.lifecycle_lock(home):
        snap.snapshot(home, rolling=True)
"""
        for phase in ('copy', 'published', 'retiring'):
            with self.subTest(phase=phase), tempfile.TemporaryDirectory() as tmp:
                home = Path(tmp) / 'home'
                home.mkdir()
                journal = home / 'journal'
                journal.write_bytes(b'protected award')
                with patch('palw_devnet_snapshot.stopped', return_value={'profile':'tfo3'}):
                    milestone = snapshot(home)['snapshot']
                    old = []
                    for content in (b'previous', b'required'):
                        journal.write_bytes(content)
                        old.append(snapshot(home, rolling=True)['snapshot'])
                store = home.parent / '.home.snapshots'
                unknown = store / 'tmp-unowned'
                unknown.mkdir()
                (unknown / 'evidence').write_bytes(b'keep')
                journal.write_bytes(b'unsettled' * 8192)
                status = subprocess.run([sys.executable, '-c', child, str(home), phase],
                                        cwd=Path(__file__).resolve().parents[1], timeout=15)
                self.assertEqual(status.returncode, 77)
                scratch = store / '.snapshot-work-v1'
                self.assertTrue(scratch.is_dir())
                if phase == 'copy':
                    self.assertGreater((scratch / 'image/data/journal').stat().st_blocks, 0)
                elif phase == 'published':
                    plan = scratch / 'rotate.json'
                    original = plan.read_bytes()
                    wrong = json.loads(original)
                    wrong['directory'][1] += 1
                    plan.write_text(json.dumps(wrong))
                    with self.assertRaisesRegex(ValueError, 'publication changed'), lifecycle_lock(home):
                        self.fail('unexpected admission while publication identity is uncertain')
                    for identifier in [*old, milestone, wrong['id']]:
                        self.assertTrue((store / identifier / 'data/journal').is_file())
                    plan.write_bytes(original)
                elif phase == 'retiring':
                    self.assertTrue((scratch / 'retired').is_dir())
                    self.assertFalse((store / old[0]).exists())
                for _ in range(2):
                    with lifecycle_lock(home):
                        self.assertFalse(scratch.exists())
                self.assertEqual(journal.read_bytes(), b'unsettled' * 8192)
                self.assertEqual((store / milestone / 'data/journal').read_bytes(), b'protected award')
                self.assertEqual((unknown / 'evidence').read_bytes(), b'keep')
                rolling = {p.parent.name for p in store.glob('*/rolling.json')}
                self.assertEqual(len(rolling), 2)
                self.assertIn(old[-1], rolling)
                self.assertEqual((store / old[-1] / 'data/journal').read_bytes(), b'required')
                if phase == 'copy':
                    self.assertEqual(rolling, set(old))
                else:
                    self.assertNotIn(old[0], rolling)
                    successor, = rolling - {old[-1]}
                    self.assertEqual((store / successor / 'data/journal').read_bytes(), journal.read_bytes())

    def test_killed_restore_recovers_at_next_lifecycle_lock(self):
        import subprocess
        from unittest.mock import patch
        from palw_devnet_snapshot import lifecycle_lock, restore_work, snapshot
        child = """
import os, sys
from pathlib import Path
from unittest.mock import patch
from palw_devnet_snapshot import lifecycle_lock, restore
home, image, phase = Path(sys.argv[1]), sys.argv[2], sys.argv[3]
rename, unlink = Path.rename, Path.unlink
def move(src, dst):
    result = rename(src, dst)
    if ((phase == 'backup' and src == home) or (phase == 'installed' and dst == home)
            or (phase == 'undo-install' and src == home and dst.name == 'candidate')
            or (phase == 'undo-backup' and src.name.startswith('before-restore-') and dst == home)):
        os._exit(79)
    return result
def remove(src, *args, **kwargs):
    result = unlink(src, *args, **kwargs)
    if phase == 'validated' and src.name == 'prepared.json':
        os._exit(79)
    return result
with patch('palw_devnet_snapshot.stopped', return_value={'profile': 'tfo3'}), patch.object(Path, 'rename', move), patch.object(Path, 'unlink', remove):
    with lifecycle_lock(home):
        if not phase.startswith('undo-'):
            restore(home, image)
"""
        for phase, existing in [('backup', True), ('installed', True), ('validated', True),
                                ('installed', False), ('validated', False)]:
            with self.subTest(phase=phase, existing=existing), tempfile.TemporaryDirectory() as tmp:
                home = Path(tmp) / 'home'
                home.mkdir()
                (home / 'ledger').write_bytes(b'checkpoint')
                with patch('palw_devnet_snapshot.stopped', return_value={'profile': 'tfo3'}):
                    image = snapshot(home)['snapshot']
                if existing:
                    (home / 'ledger').write_bytes(b'newer unpaid award')
                else:
                    (home / 'ledger').unlink()
                    home.rmdir()
                status = subprocess.run([sys.executable, '-c', child, str(home), image, phase],
                                        cwd=Path(__file__).resolve().parents[1], timeout=10)
                self.assertEqual(status.returncode, 79)
                self.assertTrue(restore_work(home).exists())
                if phase == 'installed' and existing:
                    for interrupt in ('undo-install', 'undo-backup'):
                        retry = subprocess.run([sys.executable, '-c', child, str(home), image, interrupt],
                                               cwd=Path(__file__).resolve().parents[1], timeout=10)
                        self.assertEqual(retry.returncode, 79)
                with lifecycle_lock(home):
                    self.assertFalse(restore_work(home).exists())
                    if phase == 'validated':
                        self.assertEqual((home / 'ledger').read_bytes(), b'checkpoint')
                    elif existing:
                        self.assertEqual((home / 'ledger').read_bytes(), b'newer unpaid award')
                    else:
                        self.assertFalse(home.exists())
                store = home.parent / '.home.snapshots'
                backups = list(store.glob('before-restore-*'))
                self.assertEqual(len(backups), int(existing and phase == 'validated'))
                if backups:
                    self.assertEqual((backups[0] / 'ledger').read_bytes(), b'newer unpaid award')
                self.assertEqual((store / image / 'data/ledger').read_bytes(), b'checkpoint')

    def test_clone_isolated_under_reserve_smaller_than_payload(self):
        from types import SimpleNamespace
        from unittest.mock import patch
        from palw_devnet_snapshot import copy_stopped_tree, clone_regular_file
        with tempfile.TemporaryDirectory() as tmp:
            source, target = Path(tmp) / 'source', Path(tmp) / 'target'
            source.mkdir()
            payload = source / 'ledger'
            payload.write_bytes(bytes(range(256)) * 4096)
            probe = Path(tmp) / 'probe'
            try:
                clone_regular_file(payload, probe)
            except OSError as exc:
                import errno
                if exc.errno in (errno.ENOTSUP, errno.EOPNOTSUPP, errno.ENOTTY, errno.ENOSYS, errno.EINVAL):
                    self.skipTest('test volume lacks native reflinks')
                raise
            with patch('palw_devnet_snapshot.shutil.disk_usage', return_value=SimpleNamespace(free=101)):
                copy_stopped_tree(source, target, min_free_bytes=100)
            self.assertEqual((target / 'ledger').read_bytes(), payload.read_bytes())
            (target / 'ledger').write_bytes(b'after restore')
            self.assertEqual(payload.stat().st_size, 1 << 20)

    def test_full_copy_shares_internal_hardlinks_only_within_each_generation(self):
        import errno
        import os
        from unittest.mock import patch
        from palw_devnet_snapshot import copy_stopped_tree
        from palw_devnet_storage import StorageScope, measure_tree

        with tempfile.TemporaryDirectory() as tmp, patch('palw_devnet_snapshot.clone_regular_file',
                side_effect=OSError(errno.ENOTSUP, 'reflinks unavailable')):
            source, image, restored = (Path(tmp) / name for name in ('source', 'image', 'restored'))
            (source / 'checkpoint').mkdir(parents=True)
            payload = b'court' * 200_000
            (source / 'data.sst').write_bytes(payload)
            os.link(source / 'data.sst', source / 'checkpoint/alias.sst')
            os.link(source / 'data.sst', Path(tmp) / 'external.sst')
            copy_stopped_tree(source, image)
            copy_stopped_tree(image, restored)
            self.assertFalse(os.path.samefile(source / 'data.sst', image / 'data.sst'))
            self.assertFalse(os.path.samefile(restored / 'data.sst', image / 'data.sst'))
            for tree in (image, restored):
                self.assertTrue(os.path.samefile(tree / 'data.sst', tree / 'checkpoint/alias.sst'))
                self.assertEqual((tree / 'data.sst').stat().st_nlink, 2)
                allocation = measure_tree(tree, lambda _: None, StorageScope())['other']
                self.assertEqual(allocation['allocatedBytes'], (tree / 'data.sst').stat().st_blocks * 512)
                self.assertEqual(allocation['logicalBytes'], len(payload))
            (restored / 'checkpoint/alias.sst').write_bytes(b'new work')
            self.assertEqual((restored / 'data.sst').read_bytes(), b'new work')
            self.assertEqual((image / 'data.sst').read_bytes(), payload)
            self.assertEqual((Path(tmp) / 'external.sst').read_bytes(), payload)

    def test_full_copy_keeps_sparse_ledger_holes_under_reserve(self):
        import errno
        from types import SimpleNamespace
        from unittest.mock import patch
        from palw_devnet_snapshot import copy_stopped_tree, data_extents
        with tempfile.TemporaryDirectory() as tmp:
            source, target = Path(tmp) / 'source', Path(tmp) / 'target'
            source.mkdir()
            ledger = source / 'ledger'
            with ledger.open('wb', buffering=0) as f:
                f.truncate(128 << 20)
                f.write(b'claim')
                f.seek(64 << 20)
                f.write(b'award')
            with ledger.open('rb') as f:
                data_bytes = sum(end - start for start, end in data_extents(f, ledger.stat().st_size))
            if data_bytes >= ledger.stat().st_size:
                self.skipTest('volume does not expose sparse extents')
            floor = 1000
            with patch('palw_devnet_snapshot.clone_regular_file', side_effect=OSError(errno.EXDEV, 'different volume')), \
                 patch('palw_devnet_snapshot.shutil.disk_usage', return_value=SimpleNamespace(free=floor + data_bytes)):
                copy_stopped_tree(source, target, min_free_bytes=floor)
            copied = target / 'ledger'
            self.assertEqual(sha256_file(ledger), sha256_file(copied))
            self.assertEqual(copied.stat().st_size, 128 << 20)
            self.assertLess(copied.stat().st_blocks * 512, 1 << 20)

    def test_copy_without_extent_support_still_enforces_reserve(self):
        import errno
        import os
        from types import SimpleNamespace
        from unittest.mock import patch
        from palw_devnet_snapshot import copy_file_data
        if not hasattr(os, 'SEEK_DATA') or not hasattr(os, 'SEEK_HOLE'):
            self.skipTest('platform has no extent operations')
        with tempfile.TemporaryDirectory() as tmp:
            src, target = Path(tmp) / 'source', Path(tmp) / 'copy'
            src.write_bytes(b'court evidence')
            for operation in (os.SEEK_DATA, os.SEEK_HOLE):
                def seek(fd, offset, op):
                    if op == operation:
                        raise OSError(errno.ENOTTY, 'unsupported extent lookup')
                    return offset
                with self.subTest(operation=operation), patch('palw_devnet_snapshot.os.lseek', side_effect=seek):
                    with patch('palw_devnet_snapshot.shutil.disk_usage', return_value=SimpleNamespace(free=100)):
                        with self.assertRaises(ValueError):
                            copy_file_data(src, target, 100)
                    self.assertFalse(target.exists())
                    copy_file_data(src, target, 100)
                    self.assertEqual(src.read_bytes(), target.read_bytes())
                    target.unlink()

    def test_snapshot_copy_preserves_links_and_isolates_later_file_writes(self):
        from palw_devnet_snapshot import copy_stopped_tree, inventory
        with tempfile.TemporaryDirectory() as tmp:
            image, restored = Path(tmp) / 'image', Path(tmp) / 'restored'
            image.mkdir()
            (image / 'table').write_bytes(b'checkpoint')
            (image / 'alias').symlink_to('table')
            copy_stopped_tree(image, restored)
            self.assertEqual(inventory(image, image), inventory(restored, restored))
            (restored / 'alias').write_bytes(b'reopened')
            self.assertEqual((image / 'table').read_bytes(), b'checkpoint')

    def test_snapshot_rejects_external_link_and_inventories_internal_target(self):
        from palw_devnet_snapshot import inventory
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / 'home'
            root.mkdir()
            (root / 'store').mkdir()
            (root / 'evidence').symlink_to(root / 'store')
            self.assertEqual(inventory(root, root)['evidence'], dict(link=str(root / 'store')))
            (root / 'outside').symlink_to('../other')
            with self.assertRaisesRegex(ValueError, 'external snapshot symlink'):
                inventory(root, root)

    def test_funding_resume_reuses_only_retained_wallet_transaction(self):
        from unittest.mock import Mock, patch
        import protected_private_registration_run as workflow

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            directory = root / 'fund-studio'
            directory.mkdir()
            txid = '1' * 128
            tx = dict(verboseData=dict(transactionId=txid))
            (directory / 'signed.json').write_text(json.dumps(tx))
            (directory / 'wallet.stdout').write_text(json.dumps(dict(ok=True, dryRun=False, to='seat', txid=txid)))
            miner, owner = Mock(), Mock()
            mined = False

            def step():
                nonlocal mined
                mined = miner.call.called

            def funds(*args, transaction=None, **kwargs):
                return {'outpoint':txid+':0'} if mined and transaction == txid else None

            miner.call.return_value = dict(transactionId=txid)
            with patch.object(workflow, 'independent_funding', side_effect=funds), patch.object(workflow, 'fund_private_carriers') as fresh:
                workflow.resume_pending_funding(root, root / 'next', {}, {}, {}, [], [miner, owner],
                                                [('studio', 1, dict(address='seat'), 0)], step)
            fresh.assert_not_called()
            miner.call.assert_called_once_with('submitTransaction', dict(transaction=tx, allowOrphan=False))

    def test_diagnose_reads_native_stages_and_retries_a_moving_parent(self):
        from unittest.mock import Mock
        from palw_devnet_live import claim_observation, ContextMoved
        claim, tip, root = ('1'*128, '2'*128, '3'*128)
        expected = dict(genesisHash='4'*128, consensusParamsId='5'*64)
        diagnostic = dict(schema_version=1, claim=claim, genesis=expected['genesisHash'],
                          config_id=expected['consensusParamsId'], selected_parent=tip,
                          stages=[dict(code='PALW.FINAL_PENDING')])
        client = Mock()
        missing = dict(available=True, found=False)
        client.call.side_effect = [missing, dict(diagnosticJson=json.dumps(diagnostic)),
                                   dict(available=True, native=dict(tipDaa=100), stateRoot=root)]
        detail, observed_root, observed = claim_observation(client, expected, tip, claim)
        self.assertIsNone(detail)
        self.assertEqual((observed_root, observed), (root, diagnostic))
        diagnostic['selected_parent'] = '6'*128
        client.call.side_effect = [missing, dict(diagnosticJson=json.dumps(diagnostic))]
        with self.assertRaises(ContextMoved):
            claim_observation(client, expected, tip, claim)

    def test_award_resume_selects_audited_receipt_before_original_claim(self):
        from unittest.mock import patch
        from palw_devnet_run import resume_options
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'studio').mkdir()
            (root / 'manifest').write_text('{}')
            cfg = dict(registration=dict(bootstrap=str(root / 'manifest')))
            with patch('palw_devnet_run.warmup_checkpoint') as check:
                (root / 'studio/original.json').write_text('{}')
                self.assertEqual(resume_options(root,cfg),dict(resume_claim=root))
                self.assertTrue(check.call_args.kwargs['admitted'])
                (root / 'studio/receipt-checkpoint.json').write_text(json.dumps(
                    dict(receiptAudit=dict(nativeReceiptEnvelopeValidated=True))))
                self.assertEqual(resume_options(root,cfg),dict(resume_settlement=root))
                self.assertTrue(check.call_args.kwargs['settlement'])

    def test_cold_start_after_registration_reuses_the_admitted_material_in_serve(self):
        from contextlib import ExitStack
        from unittest.mock import patch
        from palw_devnet_run import control, latest, serve
        with tempfile.TemporaryDirectory() as directory, ExitStack() as stack:
            home = Path(directory).resolve()
            source, interrupted = home / 'run-1', home / 'run-2'
            for run in (source, interrupted):
                (run / 'clock').mkdir(parents=True)
                (run / 'clock/clock.json').write_text(json.dumps(dict(timestampMs=55, genesis='g')))
            (source / 'studio').mkdir()
            (source / 'studio/original.json').write_text('{}')
            (interrupted / 'registration-result.json').write_text('{}')
            (interrupted / 'warmup-resume.json').write_text(json.dumps(dict(source=str(source), timestampMs=55)))
            (home / 'current').write_text(interrupted.name)
            (home / 'bootstrap').write_text('{}')
            cfg = dict(node='private-test-node', registration=dict(bootstrap=str(home / 'bootstrap')))
            stack.enter_context(patch('palw_devnet_run.verify_inputs'))
            stack.enter_context(patch('palw_devnet_run.warmup_checkpoint'))
            observed = stack.enter_context(patch('palw_devnet_run.resume_admitted_studio', return_value=dict(status='ticket-lost')))
            def run(config, out, registered, **kwargs):
                self.assertEqual(kwargs['resume_claim'], source)
                self.assertEqual(latest(home), interrupted)
                (interrupted / 'exit.json').write_text('{"status":"stopped","exitCode":130}')
                with self.assertRaisesRegex(ValueError, 'published run has finished'):
                    control(home, 'award', 'same claim')
                self.assertFalse((interrupted / 'award.request').exists())
                out.mkdir()
                kwargs['publish_run']()
                self.assertEqual(latest(home), out)
                return registered(dict(expected=dict(genesisHash='g')), [], None, None, None)
            stack.enter_context(patch('palw_devnet_run.run', side_effect=run))
            self.assertEqual(serve(home, cfg), 3)
            self.assertEqual(observed.call_args.args[2], source)

    def test_retain_one_committed_job_only_after_an_unambiguous_pre_sign_refusal(self):
        from palw_devnet_studio import QUOTE_MOVED, can_resume_committed
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'outbox').mkdir()
            job = 'ab' * 64
            stem = root / 'outbox' / ('fp-job-' + job[:16])
            (root / 'committed.json').write_text(json.dumps(dict(status='committed', fp_job_id=job)))
            stem.with_suffix('.commitment-unsigned.borsh').write_bytes(b'locally retained')
            log = root / 'rail.log'
            log.write_text('connection closed after submit')
            self.assertFalse(can_resume_committed(root))
            log.write_text('job: ' + QUOTE_MOVED)
            self.assertTrue(can_resume_committed(root))
            (root / 'rail-attempt-001.log').write_text(QUOTE_MOVED)
            (root / 'rail-attempt-002.log').write_text(QUOTE_MOVED)
            self.assertFalse(can_resume_committed(root))
