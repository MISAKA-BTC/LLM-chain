from pathlib import Path
from tempfile import TemporaryDirectory
import json
import unittest
import unittest.mock

import testnet12_tb1_trial_pace as pace


class DrivePace(unittest.TestCase):
    def setUp(self):
        self.plan = dict(successors=6, proposal=dict(validFromDaa=141, serviceFromDaa=157,
            serviceUntilExclusive=457, rounds=dict(ROLE=dict(releaseFromDaa=425, deadlineExclusiveDaa=457))))
        self.rows = [(dict(blue=308+i, daa=153+(i+1)//2, virtual=154+i//2,
                           sink=f'{i+2:0128x}', parent=f'{i+1:0128x}'), (i+1)*10**9) for i in range(3)]
        last = self.rows[-1][0]
        self.current = dict(stage='AwaitingRoleFreeze', generation=1,
                            roleDeadlineExclusiveDaa=457, signingAuthorized=False)
        self.sample = dict(row=last, view=dict(network='devnet-1', timingInput='verified_plan',
            initialRecovery=dict(state='authorized'), selectedTip=last['sink'], selectedTipBlueScore=310,
            nowDaa=154, currentGeneration=self.current))

    def measure(self, seconds=3900):
        return pace.measure(self.plan, self.rows, self.sample, seconds)

    def test_window_is_distinct_from_service_and_never_a_pass(self):
        result = self.measure(3750)
        self.assertTrue(result['diagnosticOnly'])
        self.assertEqual(result['sixthRoleOpens']['daa'], 2005)
        self.assertEqual(result['seventhServiceFrom']['daa'], 2037)
        self.assertEqual(result['seventhServiceFrom']['estimatedSecondsFromSample'], 3766)
        self.assertFalse(result['sixthRoleOpens']['exceedsDriverBudgetAtObservedRate'])
        self.assertTrue(result['seventhServiceFrom']['exceedsDriverBudgetAtObservedRate'])

    def test_blue_gaps_count_real_edges_only(self):
        expected = self.measure()
        self.rows[1][0]['blue'] = 1000
        self.rows[2][0]['blue'] = self.sample['view']['selectedTipBlueScore'] = 2300
        self.assertEqual(self.measure(), dict(expected, blue=2300))
        self.rows[1][0]['virtual'] += 1
        with self.assertRaises(ValueError):
            self.measure()

    def test_repeated_block_with_increasing_blue(self):
        self.rows[0][0]['sink'] = self.rows[1][0]['parent'] = self.rows[2][0]['sink']
        with self.assertRaises(ValueError):
            self.measure()

    def test_wrong_network_or_clock(self):
        for key, value in [('network', 'testnet-12'), ('selectedTipBlueScore', 312), ('nowDaa', 155)]:
            with self.subTest(key=key), unittest.mock.patch.dict(self.sample['view'], {key: value}), self.assertRaises(ValueError):
                self.measure()

    def test_reorg_or_skipped_edge(self):
        for key, value in [('parent', 'a'*128), ('blue', 308), ('daa', 156)]:
            with self.subTest(key=key), unittest.mock.patch.dict(self.rows[1][0], {key: value}), self.assertRaises(ValueError):
                self.measure()

    def test_stalled_clock(self):
        self.rows[0][0]['daa'] = 154
        with self.assertRaisesRegex(ValueError, 'no DAA'):
            self.measure()

    def test_file_order(self):
        self.rows[1] = (self.rows[1][0], self.rows[0][1])
        with self.assertRaises(ValueError):
            self.measure()

    def test_unauthorized_extension(self):
        self.current['successor'] = dict(serviceFromDaa=457, serviceUntilExclusive=774)
        with self.assertRaisesRegex(ValueError, 'successor interval'):
            self.measure()

    def test_read_selected_prefix_without_next_request(self):
        import os
        with TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            drive = root / 'runtime' / 'drive'
            drive.mkdir(parents=True)
            (root / 'standby').mkdir()
            def put(path, row, stamp):
                path.write_text(json.dumps(row))
                path.chmod(0o600)
                os.utime(path, ns=(stamp, stamp))
            put(root / 'plan.json', self.plan, 1)
            put(root / 'standby' / 'accepted-7.json', dict(child=self.rows[0][0]), 1)
            for row, stamp in self.rows[:-1]:
                put(drive / f"request-{row['sink']}.json", dict(before=row), stamp)
            put(drive / 'view-310.json', self.sample, self.rows[-1][1])
            self.assertEqual(pace.inspect(root, 3900), self.measure())
