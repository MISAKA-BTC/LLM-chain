import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import t13_recovery_latency as timing


class RecoveryLatency(unittest.TestCase):
    def test_elapsed_bounds_include_poll_uncertainty(self):
        self.assertEqual(timing.interval([1, 2_000_000], [3_000_000, 4_000_002]),
                         dict(lowerMs=1, upperMs=5))
        self.assertEqual(timing.interval([1, 5], [1, 8]), dict(lowerMs=0, upperMs=1))
        for end in ([1, 3], [7, 6], [True, 6], [-1, 9]):
            with self.assertRaises(ValueError):
                timing.interval([1, 5], end)

    def test_existing_drive_cannot_be_backdated(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            with self.assertRaises(ValueError):
                timing.observe(root, root/'ended', self.fail)

    def test_incomplete_write_is_not_a_new_start_or_a_final(self):
        with tempfile.TemporaryDirectory() as directory:
            parent = Path(directory).resolve()
            root, ended = parent/'drive', parent/'exit'
            receipt = root/timing.FILES['Recovery']
            def advance(_):
                if not root.exists():
                    receipt.parent.mkdir(parents=True)
                    receipt.touch(mode=0o600)
                else:
                    receipt.write_text('{}')
                    ended.touch()
            with patch.object(timing, 'accepted_transaction'):
                rows = timing.observe(root, ended, lambda _: None, now=iter(range(32)).__next__, pause=advance)
            self.assertEqual(list(rows), ['Recovery'])
            self.assertEqual(rows['Recovery']['boundsNs'][0], 1)
            receipt.write_text('{"changed":1}')
            with self.assertRaisesRegex(ValueError, 'changed'):
                timing.report(root, None, rows, None)

    def test_no_observation_does_not_assign_zero_latency(self):
        self.assertEqual(timing.report(None, None, {}, None)['elapsed'], {})
        with self.assertRaises(ValueError):
            timing.report(None, None, {'Final': {}}, None)
