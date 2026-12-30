"""Synthetic short supervisor through integrated shutdown and audit."""
from contextlib import redirect_stdout
from io import StringIO
import json
from pathlib import Path
import sys
from types import SimpleNamespace
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import devnet_suites
from devnet_short_observer import close_series
import tb1_session
from tb1_paid_watch import FirstFinal
import test_devnet_mining_evidence as fixture


class ShortObserver(unittest.TestCase):
    def setUp(self):
        f = self.f = fixture.MiningEvidence()
        f.setUp()
        self.addCleanup(f.doCleanups)
        ledger = tb1_session.create('trial', 'a'*40, 'b'*64)
        ledger.update(profile='trial ' + 'a'*40, launchSha256=f.data['launchSha256'])
        for row in ledger['cases'] + ledger['tb1']:
            row['plan'] = 'observer fixture'
        f.put('ledger.json', ledger)
        self.out = f.root/'closed.json'
        w = self.w = FirstFinal.__new__(FirstFinal)
        w.plan = json.loads((f.root/'launch.json').read_bytes())
        w.clock = SimpleNamespace(operation=dict(monotonicNs=1_000_000))
        w.ledger, w.live_peers = f.ledger, f.peers
        w.node_exits, w.worker_exits = [0]*8, [0, 0]
        w.child = SimpleNamespace(returncode=0)
        w.output = f.root/'first-paid-final'
        w.first_sha256 = w.pair_sha256 = None
        w.digest, w.baseline = ledger['launchSha256'], f.pair['workerStart']
        w.stopped_ns = 10_000_000
        f.pair['reports'] = [f.put(folder+'/report.json', doc) for folder, doc in f.reports.items()]
        self.marker = dict(launchSha256=w.digest, workerStart=w.baseline, reportSha256=f.pair['reports'][0],
                           claim=f.pair['claims'][0], finalBlock=f.reports['first-paid-final']['final']['finalBlock'],
                           qualification=False)

    def first(self):
        self.f.put('first-selected.json', self.marker)
        with redirect_stdout(StringIO()) as out:
            self.w.observe_first()
        self.assertEqual(json.loads(out.getvalue())['claim'], self.marker['claim'])
        self.assertIsNone(self.w.pair_sha256)

    def test_close_without_second_retains_first(self):
        self.first()
        self.assertFalse(close_series(self.w, False))
        report = devnet_suites.collect(self.w.ledger, self.out, interrupted=True)
        self.assertIn('A04', report['groups']['PARTIAL'])
        self.assertFalse(report['groups']['PASS'])
        self.assertEqual(len(report['suites']), 5)
        self.assertEqual(len(report['tb1']['NOT_RUN']), 6)

    def test_pair_after_first_is_bound_to_opening_and_raw_state(self):
        self.first()
        self.w.pair_sha256 = self.f.put('selected-pair.json', self.f.pair)
        self.assertTrue(close_series(self.w, True))
        report = devnet_suites.collect(self.w.ledger, self.out)
        self.assertEqual(report['groups']['PARTIAL'], ['A04', 'A05'])
        self.assertFalse(report['allReportedPass'])
        self.assertEqual(tb1_session.audit(self.out, close=True), report)
        self.f.put('second-paid-final/final-state.borsh', b'changed')
        with self.assertRaises(ValueError):
            tb1_session.audit(self.out, close=True)

    def test_after_reader_exit_change_is_not_accepted(self):
        self.first()
        self.w.pair_sha256 = '0'*64
        self.f.put('selected-pair.json', self.f.pair)
        self.assertFalse(close_series(self.w, True))
        self.assertEqual(devnet_suites.collect(self.w.ledger, self.out)['groups']['FAIL'], ['A05'])

    def test_observer_failure_preserves_all_other_rows(self):
        from unittest.mock import patch
        from paid_autonomous_four import close_integrated
        self.w.series = True
        self.w.shared_trace = None
        with patch('devnet_short_observer.close_series', side_effect=ValueError('pair unavailable')):
            with redirect_stdout(StringIO()) as out, self.assertRaisesRegex(ValueError, 'pair unavailable'):
                close_integrated(self.w, True, False)
        entry = json.loads(out.getvalue())
        report = tb1_session.audit(Path(entry['ledger']), close=True)
        self.assertEqual(len(report['suites']), 5)
        self.assertEqual(sum(map(len, report['groups'].values())), 46)
        self.assertEqual(sum(map(len, report['tb1'].values())), 6)
        self.assertFalse(entry['passed'] or report['groups']['PASS'])

    def test_other_opening(self):
        self.marker['workerStart'] = 'f'*128
        with self.assertRaises(ValueError):
            self.first()
