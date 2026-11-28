import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_mature_checkpoint import RETAINED, open_checkpoint, retained_original, seal


class MatureCheckpointTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        root = Path(scratch.name).resolve()
        self.source = root / 'source'
        self.source.mkdir()
        config = self.source / 'config'
        config.mkdir()
        clock = self.source / 'clock'
        clock.mkdir()
        (clock / 'clock.json').write_text('{"genesis":"fixture","timestampMs":0}')
        (self.source / 'paid-bootstrap.json').write_text('{}')
        for index in range(3):
            custody = self.source / f'db-{index}/private/palw-panel'
            custody.mkdir(parents=True)
            (custody / 'journal').write_bytes(b'signed')
        self.cut = self.source / 'paid-final'
        self.cut.mkdir()
        for name in RETAINED:
            (self.cut / name).write_text('{}')
        self.artifact = root / 'model'
        self.artifact.write_bytes(b'model')
        job_path = root / 'job'
        job_path.write_text('{}')
        tokenizer = root / 'tokenizer'
        tokenizer.write_text('{}')
        terms = dict(decode_limit=1, max_leaves=1, deadline_exclusive=20, quote_deadline=10, limits={}, price_limits={},
                     fee_cap=100, job=str(job_path), tokenizer=str(tokenizer), artifact=str(self.artifact))
        payload = dict(bootstrap={}, matureState={'tip': 'terminal', 'genesis': 'fixture'}, nodeMeta={}, clockMs=0)
        seal(SimpleNamespace(work=self.source, data_root=self.source, job=terms), payload)
        self.resume = SimpleNamespace(work=root / 'new-report', job=terms)

    def test_initial_signed_original_survives_first_submission_and_reopens(self):
        trial = self.source.parent/'fresh'
        trial.mkdir()
        signed = trial/'original-signed.json'
        packet = dict(close='close', result=dict(won=True, transactions=[{'payload':i} for i in range(3)]))
        (trial/'original-request.json').write_text('{}')
        with self.assertRaisesRegex(ValueError, 'unknown signed Original'):
            retained_original(trial, 'close', initial=True)
        signed.write_text(json.dumps(packet))
        self.assertEqual(retained_original(trial, 'close', initial=True), str(signed))
        receipt = trial/'original-submitted.json'
        receipt.write_text(json.dumps(dict(packet=packet)))
        self.assertEqual(retained_original(trial, 'close', initial=True), str(signed))
        resumed = self.source.parent/'next'
        resumed.mkdir()
        self.assertEqual(retained_original(resumed, 'close', str(signed)), str(signed))
        receipt.write_text(json.dumps(dict(packet=dict(packet, attempt='different'))))
        with self.assertRaisesRegex(ValueError, 'submitted Original differs'):
            retained_original(trial, 'close', initial=True)
        (resumed/'replay-request.json').write_text('{}')
        with self.assertRaisesRegex(ValueError, 'advanced beyond Original'):
            retained_original(resumed, 'close', str(signed))

    def test_retry_remains_within_original_total_blue(self):
        from paid_qf1_bootstrap import PaidBootstrap
        paid = SimpleNamespace(checkpoint={'bootstrap': {'maxTotalBlue': 610000}}, max_total_blue=610000)
        PaidBootstrap.set_resume_budget(paid, 305)
        self.assertEqual(paid.max_total_blue, 610000)
        paid.max_total_blue = 10
        PaidBootstrap.set_resume_budget(paid, 305)
        self.assertEqual(paid.max_total_blue, 315)
        with self.assertRaisesRegex(ValueError, 'budget exhausted'):
            PaidBootstrap.set_resume_budget(paid, 610000)

    def test_mature_retry_uses_one_relative_budget_and_the_original_ceiling(self):
        from unittest.mock import patch
        from paid_qf1_bootstrap import PaidBootstrap
        schedule = dict(windows=[[65, 73, 200048], [240048, 300048, 600048]], pruningDepth=74920)
        paid = SimpleNamespace(job=dict(max_blocks=20), checkpoint=dict(
            state=dict(stage='replay', blueScore=314970),
            bootstrap=dict(schedule=schedule, maxTotalBlue=314980)))
        import json
        with patch('paid_qf1_bootstrap.subprocess.check_output', return_value=json.dumps(schedule)):
            PaidBootstrap.plan_run(paid, 'generator')
        self.assertEqual(paid.max_total_blue, 20)
        PaidBootstrap.set_resume_budget(paid, 314970)
        self.assertEqual(paid.max_total_blue, 314980)

    def test_reuses_the_same_artifact_and_custody(self):
        self.assertEqual(open_checkpoint(self.resume, self.source)['initialTip'], 'terminal')

    def test_seal_after_resume_keeps_original_custody_and_latest_clock(self):
        report = self.source.parent / 'resumed'
        report.mkdir()
        for name in ('paid-bootstrap.json', 'paid-final', 'clock'):
            (self.source / name).rename(report / name)
        payload = dict(bootstrap={}, matureState={'tip': 'terminal', 'genesis': 'fixture'}, nodeMeta={}, clockMs=0)
        seal(SimpleNamespace(work=report, data_root=self.source, job=self.resume.job), payload)
        self.assertEqual(open_checkpoint(self.resume, report)['dataRoot'], str(self.source))
        (self.source / 'db-2/private/palw-panel/journal').write_bytes(b'changed')
        with self.assertRaisesRegex(ValueError, 'signing journals'):
            open_checkpoint(self.resume, report)

    def test_sealed_freeprompt_original_must_keep_its_age(self):
        import os
        slot = self.source / 'paid-freeprompt' / 'earlier'
        slot.mkdir(parents=True)
        original = slot / 'fixture.material'
        original.write_bytes(b'FPC1 fixture')
        (self.source / 'paid-mature-checkpoint.json').unlink()
        payload = dict(bootstrap={}, matureState={'tip': 'terminal', 'genesis': 'fixture'}, nodeMeta={}, clockMs=0)
        seal(SimpleNamespace(work=self.source, data_root=self.source, job=self.resume.job), payload)
        open_checkpoint(self.resume, self.source)
        before = original.stat()
        os.utime(original, ns=(before.st_atime_ns, before.st_mtime_ns - 10**9))
        with self.assertRaisesRegex(ValueError, 'signing journals'):
            open_checkpoint(self.resume, self.source)

    def test_modified_artifact_at_the_same_path_is_rejected(self):
        self.artifact.write_bytes(b'other')
        with self.assertRaisesRegex(ValueError, 'job terms'):
            open_checkpoint(self.resume, self.source)

    def test_modified_published_original_is_rejected(self):
        (self.cut / 'original-block.json').write_text('{"different":true}')
        with self.assertRaisesRegex(ValueError, 'signing journals'):
            open_checkpoint(self.resume, self.source)
