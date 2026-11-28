from argparse import Namespace
from contextlib import nullcontext, redirect_stdout
from io import StringIO
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import verify_stopped_paid_launch as verify


class VerifyStoppedTrialTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.trial = self.root / 'work/paid-final'
        self.trial.mkdir(parents=True)
        self.archive = self.root / 'archive'
        self.archive.mkdir()
        self.config = self.root / 'config'
        self.config.mkdir()
        for name in ('relay', 'result', 'settlement'):
            (self.trial / (name + '.json')).write_text('{}')
        handoff = dict(archiveDb=str(self.archive), tb1Directory=str(self.config), tip='tip', awardBlock='award')
        (self.trial / 'stopped.json').write_text(json.dumps(dict(handoff=handoff)))
        receipt = self.trial.parent / 'result.json'
        receipt.write_text(json.dumps(dict(result={}, launch=dict(selectedTip='tip', awardBlock='award'))))
        binary = self.root / 'libtest'
        binary.write_text('fixture')
        materials = [self.root / (c * 128 + '.material') for c in ('a', 'b')]
        for material in materials:
            material.write_bytes(b'FPC1captured')
        self.args = Namespace(binary=binary, source=receipt, scratch=self.root, paid_materials=materials,
                              growth_bytes=1000, timeout_seconds=60, reuse_measurement=None)
        self.calls = []
        self.codes = {'measure': 0, 'collect': 0}
        def invoke(run, stage, script, *args):
            self.calls.append((stage, list(args)))
            if not self.codes[stage]:
                Path(args[-1]).write_text('{}')
            return self.codes[stage]
        self.invoker = patch.object(verify, 'invoke', side_effect=invoke)
        self.invoker.start()
        self.addCleanup(self.invoker.stop)
        self.lease = patch.object(verify, 'volume_writer', return_value=nullcontext())
        self.mock_lease = self.lease.start()
        self.addCleanup(self.lease.stop)

    def run_trial(self):
        with redirect_stdout(StringIO()):
            return verify.verify(self.args)

    def test_success_uses_strict_fixtures_and_trial_artifacts(self):
        run, code = self.run_trial()
        self.assertEqual(code, 0)
        ((stage, args), (collect, inputs)) = self.calls
        self.assertEqual((stage, collect), ('measure', 'collect'))
        self.assertEqual(args[2:8], ['--fixture', 'all', '--handoff', self.trial / 'stopped.json',
                                     '--require-all-assets', '--require-physical-reclaim'])
        self.assertEqual(args[8:11], ['--paid-materials', *self.args.paid_materials])
        self.assertEqual(inputs[:5], [self.trial, self.trial / 'relay.json', self.trial / 'settlement.json',
                                      self.trial / 'stopped.json', run / 'restore.json'])
        self.assertTrue((run / 'summary.json').is_file())

    def test_measurement_failure_stops_collection_and_leaves_exit(self):
        self.codes['measure'] = 13
        run, code = self.run_trial()
        self.assertEqual((code, [s for s, _ in self.calls]), (13, ['measure']))
        self.assertEqual(verify.read(run / 'result.json')['exitCode'], 13)
        self.assertFalse((run / 'measurement.json').exists())

    def test_retry_only_collection_in_fresh_directory_and_reject_changed_report(self):
        self.codes['collect'] = 7
        first, code = self.run_trial()
        self.assertEqual(code, 7)
        self.calls.clear()
        self.codes['collect'] = 0
        self.args.reuse_measurement = first
        second, code = self.run_trial()
        self.assertNotEqual(second, first)
        self.assertEqual((code, [s for s, _ in self.calls]), (0, ['collect']))
        self.assertEqual(verify.read(first / 'result.json')['exitCode'], 7)
        (first / 'restore.json').write_text('changed')
        _, code = self.run_trial()
        self.assertEqual(code, 1)
        self.assertEqual(len(self.calls), 1)

    def test_rejects_invalid_material_before_fixture_and_busy_parent_lease(self):
        self.args.paid_materials[1].write_bytes(b'unrelated')
        run, code = self.run_trial()
        self.assertEqual((code, self.calls), (1, []))
        self.assertIn('FPC1', verify.read(run / 'result.json')['error'])
        self.mock_lease.side_effect = ValueError('volume held')
        run, code = self.run_trial()
        self.assertIn('volume held', verify.read(run / 'result.json')['error'])
        self.assertEqual((code, self.calls), (1, []))

    def canonical(self):
        tip = 'c' * 128
        stopped = self.trial / 'stopped.json'
        record = verify.read(stopped)
        record.update(selectedTip=tip)
        record['handoff']['tip'] = tip
        stopped.write_text(json.dumps(record))
        self.args.source = self.trial
        (self.trial / 'settlement.json').write_text(json.dumps(dict(selectedTip=tip)))
        paths = []
        rows = []
        for role, original in zip(('held', 'earlier'), self.args.paid_materials):
            slot = self.config.parent / 'paid-freeprompt' / role
            slot.mkdir(parents=True)
            (slot / 'claim').write_text(original.stem)
            path = slot / original.name
            path.write_bytes(original.read_bytes())
            rows.append(dict(path=str(path), claim=original.stem, originalMtimeNs=path.stat().st_mtime_ns))
            paths.append(path)
        manifest = self.trial / 'freeprompt-originals.json'
        manifest.write_text(json.dumps(dict(tip=tip, materials=rows)))
        return paths, manifest

    def test_manifest_default_and_matching_explicit_pair(self):
        paths, manifest = self.canonical()
        for explicit in (None, paths):
            self.args.paid_materials = explicit
            run, code = self.run_trial()
            self.assertEqual(code, 0)
            self.assertEqual(self.calls[-2][1][9:11], paths)
            self.assertEqual(verify.read(run / 'inputs.json')['freePromptOriginalsSha256'], verify.sha256_file(manifest))

    def test_manifest_rejects_other_explicit_files_even_with_identical_bytes(self):
        self.canonical()
        run, code = self.run_trial()
        self.assertEqual((code, self.calls), (1, []))
        self.assertIn('differ from the trial manifest', verify.read(run / 'result.json')['error'])

    def test_wrong_manifest_tip_order_or_age_never_starts_fixture(self):
        _, manifest = self.canonical()
        self.args.paid_materials = None
        original = verify.read(manifest)
        for cut in (dict(original, tip='d' * 128), dict(original, materials=original['materials'][::-1]),
                    dict(original, materials=[dict(original['materials'][0], originalMtimeNs=0), original['materials'][1]])):
            manifest.write_text(json.dumps(cut))
            run, code = self.run_trial()
            self.assertEqual((code, self.calls), (1, []))
            self.assertEqual(verify.read(run / 'result.json')['stage'], 'inputs')

    def test_explicit_pair_cannot_bypass_missing_manifest_for_canonical_trial(self):
        paths, manifest = self.canonical()
        manifest.unlink()
        self.args.paid_materials = paths
        run, code = self.run_trial()
        self.assertEqual((code, self.calls), (1, []))
        self.assertIn('lacks its originals manifest', verify.read(run / 'result.json')['error'])

    def test_reopened_trial_protects_entire_original_data_root(self):
        data = self.root / 'original-work'
        archive = data / 'db-0/network/datadir/consensus'
        archive.mkdir(parents=True)
        captures = data / 'paid-freeprompt'
        captures.mkdir()
        stopped = self.trial / 'stopped.json'
        record = verify.read(stopped)
        record['handoff']['archiveDb'] = str(archive)
        stopped.write_text(json.dumps(record))
        self.args.scratch = captures
        with self.assertRaisesRegex(ValueError, 'outside'):
            self.run_trial()
        self.assertEqual(list(captures.iterdir()), [])

    def test_manifest_refuses_relocated_slot(self):
        paths, _ = self.canonical()
        self.args.paid_materials = None
        slot = paths[0].parent
        relocated = self.root / 'outside'
        slot.rename(relocated)
        slot.symlink_to(relocated, target_is_directory=True)
        run, code = self.run_trial()
        self.assertEqual((code, self.calls), (1, []))
        self.assertIn('stopped ledger slot', verify.read(run / 'result.json')['error'])

    def test_never_writes_inside_archive(self):
        self.args.scratch = self.archive
        with self.assertRaisesRegex(ValueError, 'outside'):
            self.run_trial()
        self.assertEqual(list(self.archive.iterdir()), [])
