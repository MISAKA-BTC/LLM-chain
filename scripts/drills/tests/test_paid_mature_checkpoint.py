import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_mature_checkpoint import RETAINED, open_checkpoint, retained_original, retained_publications, seal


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

    def test_optional_duties_cannot_be_added_to_a_stopped_job(self):
        job = self.resume.job
        manifest = self.source / 'paid-mature-checkpoint.json'
        job['legacy_retirement'] = {'model': 'different'}
        with self.assertRaisesRegex(ValueError, 'sealed job'):
            open_checkpoint(self.resume, self.source)
        old = json.loads(manifest.read_bytes())
        del old['launch']
        manifest.write_text(json.dumps(old))
        with self.assertRaisesRegex(ValueError, 'no binding'):
            open_checkpoint(self.resume, self.source)
        del job['legacy_retirement']
        self.assertEqual(open_checkpoint(self.resume, self.source)['initialTip'], 'terminal')

    def test_legacy_generation_is_rejected_even_with_award_enabled(self):
        from paid_qf1_bootstrap import PaidBootstrap
        path = self.source / 'controller-job.json'
        for setting in [dict(legacy_market_seed_cap_sompi=10), dict(legacy_duties=[{}])]:
            with self.subTest(setting=setting):
                path.write_text(json.dumps(dict(self.resume.job, launch_award=True, **setting)))
                with self.assertRaisesRegex(ValueError, 'closed to paid launch jobs'):
                    PaidBootstrap(path, self.resume.work)
                self.assertFalse(self.resume.work.exists())

    def test_new_paid_job_uses_fast_windows_and_existing_profile_is_checked(self):
        from paid_profiles import PAID_FAST, PAID_V9
        from paid_qf1_bootstrap import PaidBootstrap
        path = self.source / 'controller-job.json'
        job = dict(self.resume.job, timeout=10, max_blocks=20, node_cap_bytes=128,
                   min_free_bytes=1, max_growth_bytes=1)
        path.write_text(json.dumps(job))
        self.assertEqual(PaidBootstrap(path, self.resume.work).job['profile'], PAID_FAST)
        self.assertEqual(PaidBootstrap(path, self.resume.work, profile=PAID_V9).job['profile'], PAID_V9)
        path.write_text(json.dumps(dict(job, profile=PAID_FAST)))
        with self.assertRaisesRegex(ValueError, 'profile must agree'):
            PaidBootstrap(path, self.resume.work, profile=PAID_V9)

    def test_retirement_requires_the_award_route_before_startup(self):
        from paid_qf1_bootstrap import PaidBootstrap
        path = self.source / 'controller-job.json'
        path.write_text(json.dumps(dict(self.resume.job, legacy_retirement={})))
        with self.assertRaisesRegex(ValueError, 'requires the paid award'):
            PaidBootstrap(path, self.resume.work)

    def test_fast_profile_binds_job_terms_and_rejects_legacy_seed_and_gate(self):
        from paid_mature_checkpoint import job_terms
        from paid_profiles import PAID_FAST, PAID_V9, paid_profile
        old = self.resume.job
        fast = dict(old, profile=PAID_FAST)
        self.assertEqual(paid_profile(old), PAID_V9)
        self.assertEqual(job_terms(dict(old, profile=PAID_V9)), job_terms(old))
        self.assertEqual(job_terms(fast), dict(job_terms(old), profile=PAID_FAST))
        for changes in [dict(legacy_market_seed_cap_sompi=1), dict(legacy_duties=[{'name': 'gate'}])]:
            with self.subTest(changes=changes), self.assertRaisesRegex(ValueError, 'native G14 and MOE3'):
                paid_profile(dict(fast, **changes))
        self.resume.job = fast
        with self.assertRaisesRegex(ValueError, 'signed paid job terms'):
            open_checkpoint(self.resume, self.source)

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

    def test_publication_journals_survive_a_second_interrupted_resume(self):
        earlier = self.source.parent/'earlier'
        current = self.source.parent/'current'
        earlier.mkdir()
        current.mkdir()
        original = dict(attempt='attempt', result=dict(claim='claim'))
        def record(stage):
            return dict(stage=stage, genesis='genesis', close='close', tip='tip',
                        packet=dict(close='close', attempt='attempt',
                                    result=dict(claim='claim', transactions=[stage])))
        replay = earlier/'replay-publication.json'
        replay.write_text(json.dumps(record('replay')))
        final = current/'final-publication.json'
        final.write_text(json.dumps(record('final')))
        previous = retained_publications(earlier, 'genesis', 'close', original)
        self.assertEqual(retained_publications(current, 'genesis', 'close', original, previous),
                         dict(replay=str(replay), final=str(final)))
        other = record('replay')
        other['packet']['result']['transactions'] = ['changed']
        (current/'replay-publication.json').write_text(json.dumps(other))
        with self.assertRaisesRegex(ValueError, 'changed between runs'):
            retained_publications(current, 'genesis', 'close', original, previous)

    def test_legacy_ambiguous_publication_and_missing_prior_stage_stay_held(self):
        trial = self.source.parent/'stages'
        trial.mkdir()
        (trial/'replay-request.json').write_text('{}')
        with self.assertRaisesRegex(ValueError, 'unknown paid publication'):
            retained_publications(trial, 'genesis', 'close', None)
        (trial/'publication-version.json').write_text(json.dumps(dict(version=1, genesis='genesis', close='close')))
        self.assertEqual(retained_publications(trial, 'genesis', 'close', None), {})
        (trial/'replay-submitted.json').write_text('{}')
        with self.assertRaisesRegex(ValueError, 'unknown paid publication'):
            retained_publications(trial, 'genesis', 'close', None)
        (trial/'replay-submitted.json').unlink()
        (trial/'final-publication.json').write_text('{}')
        with self.assertRaisesRegex(ValueError, 'missing earlier signed stage'):
            retained_publications(trial, 'genesis', 'close', dict(attempt='a'))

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
