"""Control-only checks. No operator state or authority is needed."""
import hashlib
import json
from pathlib import Path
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
            output=profile.stage_control(name,anchor)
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
        for call in ('check_openssl(WORKTREE)', 'two_job_budget(read(PREVIOUS / PLAN)) == EXPOSURE',
                     'testnet12_session_capacity.py', 'check=True'):
            self.assertLess(staged.index(call),staged.index('create_genesis('))
        for name in profile.GENERATORS:
            self.assertIn('record(CONTROL / "' + name + '.py")',staged)
