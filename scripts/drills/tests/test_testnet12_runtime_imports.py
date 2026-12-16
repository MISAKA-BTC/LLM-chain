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

    def test_distinct_timing_profile_and_catalog(self):
        import hashlib
        import json
        from testnet12_runtime_imports import pin_timing_profile
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory).resolve()
            modules = ('paid_inference_timing', 'paid_autonomous_four', 'testnet12_lifecycle_preflight')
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
        save(dict(unassistedSuccessfulRuns=int(cadence),acceptancePassed=cadence))
        return dict(status="TWO_FRESH_CLAIM_UNATTENDED_FUNCTIONAL_RUN_PASSED" if cadence else "TWO_AWARDS_CADENCE_FAILED",
                    unassistedSuccessfulRuns=int(cadence),acceptancePassed=cadence)
"""
            def build():
                return pin_timing_profile(src, 'run_eight_release.py', path, ledger, digest, 'a'*40)
            result = build()
            self.assertIn(str(path/'paid_inference_timing.py'), result)
            self.assertIn('--check-observers', result)
            self.assertIn('b'*40, result)
            self.assertNotIn('cfg["workspace"]', result)
            self.assertIn('acceptancePassed=measured', result)
            self.assertNotIn('TWO_AWARDS_CADENCE_FAILED', result)
            self.assertIn('within600=timing["within600Seconds"]', result)
            (path/'paid_inference_timing.py').write_text('# other')
            with self.assertRaises(ValueError):
                build()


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
