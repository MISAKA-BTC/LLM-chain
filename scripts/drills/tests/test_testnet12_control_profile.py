"""Control-only checks. No operator state or authority is needed."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
import testnet12_control_profile as profile


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


class ControlProfile(unittest.TestCase):
    def test_fixed_drills_include_review_and_reject_mixed_cache(self):
        files = {'scripts/drills/' + name: digest(ROOT / name) for name in profile.DRILLS}
        self.assertEqual(len(files),len(profile.DRILLS))
        self.assertIn('scripts/drills/testnet12_stopped_rewards.py', files)
        policy = SimpleNamespace(FIXED_DRILLS=ROOT, digest=digest, check_drills=lambda:dict(files=files))
        with patch.object(sys,'path',sys.path.copy()), patch.dict(sys.modules):
            profile.bind_review(policy,ROOT.parents[1])
            self.assertEqual(sys.path[0],str(ROOT))
            sys.modules['paid_model_settlement']=SimpleNamespace(__file__='/old/paid_model_settlement.py')
            with self.assertRaisesRegex(ValueError,'foreign cached'):
                profile.bind_review(policy,ROOT.parents[1])
            files['scripts/drills/paid_autonomous_four.py']='0'*64
            with self.assertRaisesRegex(ValueError,'changed review'):
                profile.bind_review(policy,ROOT.parents[1])

    def test_retired_preflight_requires_existing_ids_and_retains_path_exclusion(self):
        source = '''RETIRED = ("fresh-eight-old",)
def retired_values(field):
    return {read(V / old / "manifest-summary.json")[field] for old in RETIRED}
'''
        with tempfile.TemporaryDirectory() as d:
            base = Path(d).resolve()
            old = base / 'fresh-eight-old'
            old.mkdir()
            summary = old / 'manifest-summary.json'
            namespace = dict(V=base, VERIFICATION=base/'current')
            exec(profile.stage_control('prepare_unsigned.py', source), namespace)
            with self.assertRaises(FileNotFoundError):
                namespace['retired_values']('genesis')
            ids = dict(genesis='a'*128, premineTxid='b'*128, manifestSha256='c'*64)
            summary.write_text(json.dumps(ids))
            for field, value in ids.items():
                self.assertEqual(namespace['retired_values'](field), {value})
            summary.write_text(json.dumps(dict(ids, premineTxid='0'*128)))
            with self.assertRaises(ValueError):
                namespace['retired_values']('genesis')
            summary.unlink()
            summary.symlink_to(old/'other')
            (old/'other').write_text(json.dumps(ids))
            with self.assertRaises(ValueError):
                namespace['retired_values']('genesis')
            self.assertEqual(namespace['RETIRED'], (old.name,))

    def test_aborted_session_needs_pinned_failure_and_absent_ledger(self):
        with tempfile.TemporaryDirectory() as d:
            base = Path(d).resolve()
            root = base / profile.ABORTED_SESSION
            plan = base / 'plan31'
            (plan/'control').mkdir(parents=True)
            (root/'review').mkdir(parents=True)
            for i in range(1, 9):
                (root/f'node-{i}'/'keys').mkdir(parents=True)
            for name in ('functional-clock-settings.json', 'genesis-salt', 'prepare.py', 'private-entropy',
                         'role-schedule.borsh', 'role-terms.borsh', 'review/address-tools.json',
                         'review/bootstrap-clock-policy.json'):
                (root/name).touch()
            (root/'genesis-tool').mkdir()
            (plan/'execution.exit').write_text('1\n')
            for name in profile.ABORTED_RECEIPTS:
                (plan/name).write_text(name)
            def check():
                return profile.retired_identities(base, (root.name,))
            with self.assertRaisesRegex(ValueError, 'evidence'):
                check()
            pins = {name: digest(plan/name) for name in profile.ABORTED_RECEIPTS}
            with patch.object(profile, 'ABORTED_RECEIPTS', pins):
                self.assertEqual(check()['genesis'], set())
                for path in (root/'manifest-summary.json', root/'node-2/db', plan/'control/launch.json'):
                    path.touch()
                    with self.assertRaises(ValueError):
                        check()
                    path.unlink()
                (plan/'execution.exit').write_text('0\n')
                with self.assertRaises(ValueError):
                    check()

    def test_mac_stack_must_be_inherited_before_preparation(self):
        minimum = 65520 * 1024
        with patch('sys.platform', 'darwin'), patch('resource.getrlimit') as limit:
            limit.return_value = (minimum - 1, minimum)
            with self.assertRaisesRegex(ValueError, 'ulimit'):
                profile.require_mac_stack()
            limit.return_value = (minimum, minimum)
            profile.require_mac_stack()

    def test_openssl_hash_and_operation_are_required(self):
        with tempfile.TemporaryDirectory() as d:
            provider=Path(d).resolve()/'provider'
            provider.write_bytes(b'fixture')
            row=dict(executable=str(provider),sha256=digest(provider),operation='ML-DSA-87 seed-only DER public key')
            with patch('subprocess.check_output',return_value=json.dumps(row)) as call:
                self.assertEqual(profile.check_openssl(ROOT),str(provider))
                self.assertEqual(call.call_args.args[0][-1],'--check-openssl')
                provider.write_bytes(b'changed')
                with self.assertRaises(ValueError):
                    profile.check_openssl(ROOT)

    def test_control_anchors_are_single_use(self):
        anchor='sys.path.insert(0, str(WORKTREE / "scripts/drills"))\n'
        for name in ('observe_role.py','postrun_role.py'):
            template = anchor
            if name == "postrun_role.py":
                template += """def closure():
    launch = read(CONTROL / "launch.json")
    return available, missing
"""
            output=profile.stage_control(name,template)
            if name == "postrun_role.py":
                self.assertIn('launch.get("settlementPolicy") == REQUIRED_SETTLEMENT_POLICY', output)
                self.assertIn('verify_role_history(available, SESSION, read, profile)', output)
            self.assertIn('bind_review(_profile, WORKTREE)',output)
            for invalid in (anchor*2,output):
                with self.assertRaises(ValueError):
                    profile.stage_control(name,invalid)
        with self.assertRaises(ValueError):
            profile.stage_control('unknown.py',anchor)

    def test_source_pair_rejects_native_changes_or_missing_review_drills(self):
        first,second='1'*40,'2'*40
        for diff,reason in [(b'kaspad/src/lib.rs\x00','outside'),(b'docs/new.md\x00','incomplete')]:
            with patch('subprocess.check_output',side_effect=[b'commit',b'commit',diff]):
                with self.assertRaisesRegex(ValueError,reason):
                    profile.check_source_pair(ROOT,first,second,{})

    def test_preparation_checks_run_before_any_reservation(self):
        source='''def main():
    approval, packet, tree = prerequisites(args.packet, args.sha256)
    records = [record(CONTROL / "prepare_run.py"), record(CONTROL / "connect_role.py"),]
    address = create_genesis(packet, tree)
'''
        staged=profile.stage_control('bootstrap.py',source)
        for call in ('retired_identities(BASE,', 'check_openssl(WORKTREE)', 'two_job_budget(read(PREVIOUS / PLAN)) == EXPOSURE',
                     'testnet12_session_capacity.py', 'check=True'):
            self.assertLess(staged.index(call),staged.index('create_genesis('))
        for name in profile.GENERATORS:
            self.assertIn('record(CONTROL / "' + name + '.py")',staged)

    def test_both_capacity_phases_remeasure_and_keep_original_gate(self):
        source = '''def check_candidate():
    for rel, sha in ledger["files"].items():
        policy.need(policy.digest(WORKTREE / rel) == sha, "candidate drill differs: " + rel)
    for name in ("testnet12_supplier_authority.py", "testnet12_session_verdict.py"):
        policy.digest(WORKTREE / "scripts/drills" / name)
    testnet12_role_observer.stage_observer(original.read_text())

def capacity_report(bounds, phase, profile=None):
    result = capacity_check.report(bounds)
    policy.need(result["status"] == "PASS", "original gate failed")
    return result
'''
        staged = profile.stage_control('collect_evidence.py', source, repository=ROOT)
        def need(ok, reason):
            if not ok:
                raise ValueError(reason)
        policy = SimpleNamespace(COMMIT='c'*40, FIXED_DRILLS=ROOT, BASE=ROOT.parent,
                                 VERIFICATION=ROOT/'verification', check_drills=lambda: None, need=need)
        namespace = dict(policy=policy, json=json, subprocess=subprocess, sys=sys,
                         capacity_check=SimpleNamespace(report=lambda status: dict(status=status)))
        exec(staged, namespace)
        check = namespace['capacity_report']
        row = dict(candidate=policy.COMMIT, bounds=dict(belowMinimum=False))
        with patch('subprocess.run') as run:
            run.return_value.stdout = json.dumps(row).encode()
            for phase in ('pre-genesis', 'post-genesis'):
                self.assertEqual(check('PASS', phase)['historicalCapacity'], row)
            self.assertEqual(run.call_count, 2)
            self.assertEqual(run.call_args.args[0], [sys.executable, '-B', ROOT/'testnet12_session_capacity.py',
                                                      policy.BASE, policy.VERIFICATION/'smol-capacity-01.log'])
            self.assertTrue(run.call_args.kwargs['check'])
            with self.assertRaisesRegex(ValueError, 'original gate'):
                check('BLOCKED', 'post-genesis')
            for invalid in (dict(row, candidate='d'*40), dict(row, bounds=dict(belowMinimum=True))):
                run.return_value.stdout = json.dumps(invalid).encode()
                with self.assertRaisesRegex(ValueError, 'additional session'):
                    check('PASS', 'post-genesis')
            run.side_effect = subprocess.CalledProcessError(2, 'capacity')
            with self.assertRaises(subprocess.CalledProcessError):
                check('PASS', 'pre-genesis')

    def test_recheck_after_dry_run_precedes_one_shot_output(self):
        source = '''def main():
    with lock:
        pins = ("testnet12_session_verdict.py", "postrun_role.py", "observe_role.py", "prepare_run.py")
        execute("complete_capacity_bounds.py")
        execute("launch_check.py", launch, seal)
        dry_run()
        output = SESSION / "review" / "one-shot-output.log"
        with output.open("xb") as stream:
            save(roleObserverSha256=observer_sha, reviewPins=review_pins)
            if successful:
                import testnet12_session_verdict
'''
        staged = profile.stage_control('execute_approved.py', source)
        launch_check = 'execute("launch_check.py", launch, seal)'
        self.assertLess(staged.index('require_mac_stack()'), staged.index('execute("complete_capacity_bounds.py")'))
        self.assertEqual(staged.count(launch_check), 2)
        self.assertLess(staged.index('dry_run()'), staged.rindex(launch_check))
        self.assertLess(staged.rindex(launch_check), staged.index('output = SESSION'))
        with self.assertRaises(ValueError):
            profile.stage_control('execute_approved.py', source.replace('one-shot-output', 'other'))
