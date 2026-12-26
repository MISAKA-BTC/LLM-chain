"""Synthetic private receipts and first-Job launch metadata, no live authority."""
from unittest import TestCase
from unittest.mock import patch

import testnet12_tb1_first_checkpoint as ck
import test_testnet12_tb1_first_receipt as history
from test_testnet12_tb1_edge_worker import fixture
from testnet12_mad2_payments import canonical


class Checkpoint(TestCase):
    def setUp(self):
        retained = history.FirstReceipt()
        self.addCleanup(retained.doCleanups)
        retained.setUp()
        self.root = retained.session
        args = fixture(self.root, b'MSKPDV09')
        n = args['static']['native']
        # No live funds, model, keys, or second Job are created.
        rows = retained.rows
        old = rows[self.root/'after.json']
        genesis = old['genesis']
        gen = n['tb1Generation']
        gen['rules']['genesis'] = genesis
        gen['id'] = ck.isolated_id(gen['rules'])
        gen['inputSha256'] = ck.sha(ck.generation_bytes(gen))
        n['genesis'] = genesis
        rows[self.root/'after.json'] = n
        profile = args['static']['candidate']['profile']
        run = self.root/'runtime'
        peers = rows[run/'active.json']['peers']
        commit = n['build']['sourceCommit']
        wallet = dict(identity=n,manifestSha256=n['manifestSha256'])
        rows.update({
            self.root/'start.json':dict(build=dict(commit=commit,outputs={'node':dict(sha256='3'*64)}),profile=profile),
            self.root/'plan.json':dict(role='test'),
            self.root/'trial.json':dict(version=1),
            self.root/'connected.json':dict(genesis=genesis,originMs=11),
            run/'paid-parent-start.json':dict(source=commit,genesis=genesis),
            run/'paid-topology.json':dict(node=[{}]*8,profile=profile,tb1Generation=dict(sha256=gen['inputSha256'])),
            run/'observer-report.json':dict(peers=peers,epochs=[0]*8,initial=dict(genesis=genesis),origin=11),
            run/'setup-wallet/plan.json':wallet,
            run/'setup-wallet/confirmed.json':dict(planSha256=ck.sha(canonical(wallet))),
            run/'approved-paid-plan.json':dict(genesis=genesis,manifestSha256=n['manifestSha256'],
                consensusParams=n['consensusParamsId'],consensusSchedule=n['consensusScheduleId'],
                model=dict(classId='b'*128),jobs=[dict(slot=0,selectedPanelSeats=1)]),
        })
        (run/'setup-wallet').mkdir()
        for name,raw in [('generation.json',ck.generation_bytes(gen)),('paid-genesis-v2.borsh',args['manifest'])]:
            p=self.root/name
            p.write_bytes(raw)
            p.chmod(0o600)
        retained.replay(joint_only=True)
        self.child={s:int(k,16)+1 for s,k in retained.stages.items()}

    def test_restart_each_stage_without_signing(self):
        for stage in ck.STAGES:
            record=ck.snapshot(self.root,stage,self.child.get(stage))
            raw=canonical(record)+b'\n'
            self.assertEqual(ck.recheck(self.root,raw,ck.sha(raw)),record)
            self.assertEqual(record['jobCount'],1)
            self.assertFalse(record['signingAuthorized'] or record['qualification'] or record['resumeAuthorized']
                             or record['resubmitAuthorized'] or record['accepted']['replayVerified'])

    def test_panel_worker_matches_only_the_pinned_prefix(self):
        from testnet12_tb1_edge_worker.scope import SINGLE
        run = self.root/'runtime'
        drive = run/'drive'
        plan = run/'approved-paid-plan.json'
        plan.write_bytes(canonical(dict(ck.progress.document(plan),observation=SINGLE)))
        # No Final or G14 input is needed, even to reconcile the worker's receipt list.
        (drive/'first-final-receipt.json').unlink()
        (drive/f"receipts-{self.child['G14']-1}.json").unlink()
        snap = ck.snapshot(self.root,'PANEL',self.child['PANEL'])
        raw = canonical(snap)+b'\n'
        evidence = snap['accepted']
        steps = []
        for name in ('EXEC','Original','PANEL'):
            blue = self.child[name]-1
            path = drive/f'receipts-{blue}.json'
            batch = ck.progress.document(path)
            accepted = evidence['accepted'][name]
            steps.append(dict(stage=name, included=accepted['parent'], child=accepted['acceptingBlock'],
                              blue=blue, daa=accepted['acceptingDaa'], receiptSha256=ck.sha(path.read_bytes()),
                              members={t['transactionId']:t['signedHash'] for t in batch['transactions']}))
        worker = dict(version=SINGLE, genesis=evidence['genesis'], planSha256=ck.sha(plan.read_bytes()),
                      assignment=evidence['assignment'], claim=evidence['claim'], steps=steps)
        path = drive/'first-job-PANEL.json'
        path.write_bytes(canonical(worker))
        path.chmod(0o600)
        def check():
            return ck.recheck(self.root,raw,ck.sha(raw),check_worker=True)
        self.assertEqual(check(),snap)
        from tempfile import TemporaryDirectory
        import pathlib
        with TemporaryDirectory() as folder:
            target = pathlib.Path(folder).resolve() / 'saved.json'
            result = ck.save_stage(self.root, 'PANEL', self.child['PANEL'], target)
            pinned = target.read_bytes()
            self.assertEqual(ck.replay_stage(self.root, pinned, result['sha256'], 'PANEL'), snap)
            with self.assertRaisesRegex(ValueError, 'different stage'):
                ck.replay_stage(self.root, pinned, result['sha256'], 'G14')
            with self.assertRaisesRegex(ValueError, 'independent digest'):
                ck.replay_stage(self.root, pinned, '0'*64, 'PANEL')
            with self.assertRaisesRegex(ValueError, 'outside'):
                ck.save_stage(self.root, 'PANEL', self.child['PANEL'], drive/'bad.json')
            path.write_bytes(canonical(dict(worker, note='changed after capture')))
            with self.assertRaisesRegex(ValueError, 'changed worker'):
                ck.replay_stage(self.root, pinned, result['sha256'], 'PANEL')
            path.write_bytes(canonical(worker))
        for change in (dict(assignment='af'*64),dict(claim='aa'*64),dict(steps=steps[:-1]),
                       dict(planSha256='ab'*32),dict(steps=[dict(steps[0],child='ab'*64),*steps[1:]])):
            path.write_bytes(canonical(dict(worker,**change)))
            with self.assertRaises(ValueError):
                check()
        steps[0]['members'].popitem()
        path.write_bytes(canonical(worker))
        with self.assertRaisesRegex(ValueError,'incomplete'):
            check()

    def test_reject_replaced_digest_before_access(self):
        with patch.object(ck,'snapshot',side_effect=AssertionError('untrusted read')):
            with self.assertRaisesRegex(ValueError,'independent digest'):
                ck.recheck(self.root,b'{}','0'*64)

    def test_different_clock_or_input_is_not_compatible(self):
        raw=canonical(ck.snapshot(self.root,'JointReady'))+b'\n'
        (self.root/'trial.json').write_bytes(canonical(dict(version=2)))
        with self.assertRaisesRegex(ValueError,'changed source'):
            ck.recheck(self.root,raw,ck.sha(raw))

    def test_missing_or_orphaned_history_does_not_restore_job(self):
        blue=self.child['PANEL']
        raw=canonical(ck.snapshot(self.root,'PANEL',blue))+b'\n'
        p=self.root/f'runtime/drive/view-{blue}.json'
        row=ck.progress.document(p)
        row['row']['sink']='9'*128
        p.write_bytes(canonical(row))
        with self.assertRaises(ValueError):
            ck.recheck(self.root,raw,ck.sha(raw))
        p.unlink()
        with self.assertRaises(OSError):
            ck.recheck(self.root,raw,ck.sha(raw))


class IsolatedFunding(TestCase):
    def test_first_job_never_borrows_legacy_pair_authority(self):
        from paid_autonomous_four import _disjoint_funding, independent_worker_funding
        grants = {0: dict(mine=[{1}],replay={'a':[{2}],'b':[{2}],'c':[{2}]},final=[{3}],award=[{4}])}
        self.assertTrue(_disjoint_funding(grants,{5}))
        self.assertFalse(independent_worker_funding(grants,{5}))
        self.assertFalse(_disjoint_funding(grants,{3}))
        grants[0]['final']=[{2}]
        self.assertFalse(_disjoint_funding(grants,{5}))

    def test_single_inspection_refuses_unbounded_and_fleet_inputs(self):
        from paid_autonomous_four import inspect_first_job
        with self.assertRaises(ValueError):
            inspect_first_job(dict(clock=dict(mode='accelerated')),preparation_deadline=None)
        with self.assertRaises(ValueError):
            inspect_first_job(dict(clock=dict(mode='accelerated'),fleetRegistry={}),preparation_deadline=1)
