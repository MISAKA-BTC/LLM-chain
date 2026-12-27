from pathlib import Path
import tomllib
import unittest

from testnet12_tb1_profile_report import CORE, FEATURES, profile_report


class TestProfile(unittest.TestCase):
    def setUp(self):
        self.lib = dict(reason='compiler-artifact', target=dict(name=CORE, kind=['lib']), package_id='core',
                        features=FEATURES, profile=dict(opt_level='2', debuginfo=0, debug_assertions=True,
                                                        overflow_checks=True, test=False))
        self.done = dict(reason='build-finished', success=True)

    def test_settings(self):
        cfg = tomllib.loads(Path(__file__).with_name('tb1-paired-test.toml').read_text())
        self.assertEqual(cfg['profile']['test']['package']['kaspa-consensus-core'], {'opt-level': 2})
        self.assertTrue(profile_report([self.lib, self.done])['measuredSetting'])
        self.lib['profile']['opt_level'] = '0'
        self.assertFalse(profile_report([self.lib, self.done])['measuredSetting'])

    def test_incomplete_or_ambiguous(self):
        for rows in ([self.lib], [self.done], [self.lib, self.lib, self.done], [self.lib, self.done, self.done],
                     [self.lib, dict(self.done, success=False)], [dict(self.lib, features=FEATURES[1:]), self.done]):
            with self.assertRaises(ValueError):
                profile_report(rows)

    def test_checks(self):
        for k in ('debug_assertions', 'overflow_checks', 'test'):
            with self.assertRaises(ValueError):
                profile_report([dict(self.lib, profile=dict(self.lib['profile'], **{k: not self.lib['profile'][k]})), self.done])
