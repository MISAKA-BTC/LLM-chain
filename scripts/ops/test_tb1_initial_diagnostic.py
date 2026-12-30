"""Unsigned plan regression. No native execution or network."""
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import testnet12_tb1_initial_diagnostic as diag


class InitialDiagnostic(unittest.TestCase):
    def setUp(self):
        self.path = Path(self.enterContext(TemporaryDirectory())).resolve()/'plan.json'
        build = dict(outputs={diag.local.NODE: dict(sha256='1'*64)})
        files = diag.inventory()
        self.assertIn(str(diag.DRIVER), files)
        self.data = diag.ledger('fresh-g1', self.path.parent/'network', build, files, '2'*40)

    def test_plan(self):
        diag.issue_once(self.path, self.data)
        result = diag.tb1_session.audit(self.path, ready=True)
        self.assertEqual((len(result['groups']['NOT_RUN']), len(result['tb1']['NOT_RUN'])), (46,6))
        self.assertFalse(result['allReportedPass'])
        profile = diag.inputs.local.decode(self.data['profile'])
        self.assertEqual(profile['native'], diag.pin.COMMIT)
        self.assertTrue(profile['accelerated'])
        self.assertFalse(profile['qualification'])
        self.assertEqual(profile['limits'], [3000,7200,45,5554025])
        self.assertEqual((profile['jobs'],profile['maxRequests'],profile['nodes']), (1,3,8))
        self.assertEqual(diag.calendar()[2], diag.CALENDAR)
        with self.assertRaises(FileExistsError):
            diag.issue_once(self.path, self.data)

    def test_no_missing_group(self):
        self.data['tb1'].pop()
        diag.issue_once(self.path, self.data)
        with self.assertRaisesRegex(ValueError, 'missing TB1 groups'):
            diag.tb1_session.audit(self.path, ready=True)
