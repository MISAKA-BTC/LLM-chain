"""Exercise the same replay-directory contract as paid_hex64 before launch."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from testnet12_tb1_edge_worker import paid_runtime as rt


class ReplayAreas(unittest.TestCase):
    def setUp(self):
        self.panel=Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.files={}
        self.seats=['%02x'%i*64 for i in (1,2,3)]
        self.jobs=[]
        self.add_job()

    def add_job(self):
        slot=len(self.jobs)
        self.jobs.append(self.seats.copy())
        job=self.panel/f'job-{slot}'
        job.mkdir(mode=0o700)
        for actor in self.seats:
            path=job/('replay-'+actor)
            op=dict(stage='replay',replay_directory=str(path),history_filing_directory=str(path/'court'))
            self.files[job/(path.name+'-request.json')]=json.dumps(dict(slot=slot,operation=op)).encode()

    def prepare(self):
        return rt.prepare_replay_areas(self.panel,self.jobs,self.files)

    def test_make_all_seats_before_draw(self):
        path=self.panel/'job-0'/('replay-'+self.seats[0])
        with self.assertRaises(FileNotFoundError):
            tempfile.NamedTemporaryFile(dir=path)
        pins=self.prepare()
        self.assertEqual(len(pins),6)
        for directory in pins:
            self.assertEqual(list(directory.iterdir()),[] if directory.name=='court' else [directory/'court'])
            with tempfile.NamedTemporaryFile(dir=directory):
                rt.verify_replay_areas(pins)
        self.assertFalse((self.panel/'job-1').exists())
        with self.assertRaisesRegex(ValueError,'occupied'):
            self.prepare()

    def test_two_jobs_keep_separate_evidence(self):
        self.add_job()
        pins=self.prepare()
        self.assertEqual(len(set(pins.values())),12)
        rt.verify_replay_areas(pins)

    def test_redirected_last_filing_path_rejected_before_creation(self):
        key=next(reversed(self.files))
        req=json.loads(self.files[key])
        req['operation']['history_filing_directory']=str(self.panel)
        self.files[key]=json.dumps(req).encode()
        with self.assertRaisesRegex(ValueError,'changed'):
            self.prepare()
        self.assertFalse(list((self.panel/'job-0').iterdir()))

    def test_refuse_link_or_retained_files(self):
        directory=self.panel/'job-0'/('replay-'+self.seats[2])
        directory.symlink_to(self.panel)
        with self.assertRaisesRegex(ValueError,'occupied'):
            self.prepare()
        self.assertTrue(directory.is_symlink())

    def test_no_retry_of_partial_preparation(self):
        with patch.object(rt.os,'fsync',side_effect=OSError('no space')):
            with self.assertRaises(OSError):
                self.prepare()
        with self.assertRaisesRegex(ValueError,'occupied'):
            self.prepare()

    def test_substituted_or_nonprivate_directory(self):
        pins=self.prepare()
        directory=next(iter(pins))/'court'
        directory.chmod(0o755)
        with self.assertRaises(ValueError):
            rt.verify_replay_areas(pins)
        directory.rename(directory.with_name('retained'))
        directory.mkdir(mode=0o700)
        with self.assertRaisesRegex(ValueError,'replaced'):
            rt.verify_replay_areas(pins)
