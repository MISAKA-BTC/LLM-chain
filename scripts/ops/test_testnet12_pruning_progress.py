from unittest import TestCase
from testnet12_pruning_progress import progress


class Progress(TestCase):
    receipt = dict(generation='f'*32, started=True, pid=43, unit='node.service')
    props = dict(InvocationID='f'*32, MainPID='43', Id='node.service', ActiveState='active',
                 SubState='running', NRestarts='0')
    point = 'a'*128
    start = f'[INFO ] PALW: pruning snapshot capture {point} started (detached reader)\n'
    step = f'PALW: pruning snapshot {point} replay 10/100 deltas, elapsed 4 s\n'
    done = f'PALW: captured and verified the V2 state at pruning point {point} in 55555 ms\n'

    def read(self, lines):
        return progress(self.receipt, self.props, lines, self.props)

    def test_eta_excludes_publication(self):
        lines = self.start + self.step + self.step.replace('10/', '20/').replace('4 s', '9 s')
        self.assertEqual(self.read(lines)['estimatedReplaySecondsLeft'], 40)
        lines += self.step.replace('10/', '100/').replace('4 s', '50 s')
        self.assertFalse(self.read(lines)['published'])
        self.assertTrue(self.read(lines+self.done)['published'])
        self.assertNotIn('estimatedReplaySecondsLeft', self.read(lines))

    def test_new_capture_resets_sample(self):
        row = self.read(self.start+self.step+self.start)
        self.assertEqual(row, dict(point=self.point, published=False, samples=0))

    scan = 'Starting Header and Block pruning...\nHeader and Block pruning: traversed: 1000, pruned 1...\n'
    end = 'Header and Block pruning completed: traversed: 1000, pruned 2\n'

    def test_scan_independent_of_capture_and_sync(self):
        rows = self.start+self.done+self.scan
        row = self.read(rows)
        self.assertEqual(row['headerAndBlockPruning'], dict(status='running', traversed=1000, pruned=1))
        self.assertEqual(self.read(rows+self.end)['headerAndBlockPruning'],
                         dict(status='completed', traversed=1000, pruned=2))
        stopped = rows+'Header and Block pruning interrupted: Process is exiting\n'
        self.assertEqual(self.read(stopped)['headerAndBlockPruning']['status'], 'interrupted')
        self.assertNotIn('headerAndBlockPruning', self.read(rows+self.end+self.start))

    def test_reject_ambiguous_or_decreasing_scans(self):
        rows = self.start+self.done
        for suffix in (self.end, self.scan*2, self.scan+self.end*2, self.scan+self.end.replace('1000', '999'),
                       self.scan+self.end.replace('pruned 2', 'pruned 0'),
                       self.scan+self.end.replace('pruned 2', 'pruned 1001')):
            self.assertRaises(ValueError, self.read, rows+suffix)

    def test_changed_service(self):
        for field in self.props:
            self.assertRaises(ValueError, progress, self.receipt, self.props, self.start,
                              dict(self.props, **{field: 'changed'}))

    def test_mixed_points_or_counter_reset(self):
        for lines in [self.step, self.start+self.step*2, self.start+self.step.replace(self.point, 'e'*128),
                      self.start+self.done+self.step, self.start+self.step.replace('10/', '101/')]:
            self.assertRaises(ValueError, self.read, lines)

    def test_relay_bound_to_start_receipt(self):
        from unittest.mock import patch
        from testnet12_pruning_progress import relay_progress
        unit = 'kaspad-t12.service'
        props = ''.join(f'{k}={v}\n' for k, v in dict(self.props, Id=unit).items())
        raw = '=====\n'.join([props, self.start+self.step, props])
        receipt = dict(self.receipt, unit=unit)
        with patch('subprocess.check_output', return_value=raw) as run:
            self.assertRaises(ValueError, relay_progress, ['ssh'], dict(receipt, generation=';'))
            self.assertRaises(ValueError, relay_progress, ['ssh'], self.receipt)
            run.assert_not_called()
            self.assertEqual(relay_progress(['ssh'], receipt)['completed'], 10)
            self.assertIn('_SYSTEMD_INVOCATION_ID='+receipt['generation'], run.call_args.args[0][-1])
            run.return_value = raw + 'NRestarts=0\n'
            self.assertRaises(ValueError, relay_progress, ['ssh'], receipt)
