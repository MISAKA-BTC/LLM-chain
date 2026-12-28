"""The split and recovery subprocesses must not load the paid supervisor to stop a helper."""
import os
from pathlib import Path
import subprocess
import sys
import time
from unittest import TestCase
from unittest.mock import patch

import testnet12_tb1_trial_exit as shutdown


class ExitTests(TestCase):
    def test_cleanup_is_independent_of_driver_and_calendar(self):
        for child in ('split02v2.py', 'recover02.py'):
            with self.subTest(child=child):
                subprocess.run([sys.executable, '-IB', '-c', '''
import sys
sys.argv[0] = sys.argv[1]
sys.path.insert(0, sys.argv[2])
from testnet12_tb1_trial_exit import stop
assert not (set(sys.modules) & {"runner", "paid_parent", "guarded_setup", "testnet12_tb1_trial_limits"})
''', child, str(Path(__file__).resolve().parent)], timeout=8, check=True)

    def test_helper_ends(self):
        with subprocess.Popen([sys.executable, '-IB', '-c', 'import time;time.sleep(15)'],
                              start_new_session=True) as child:
            state = shutdown.stop(child)
            self.assertTrue(state['runningBeforeStop'])
            self.assertEqual(state['exitCode'], -shutdown.signal.SIGTERM)
            self.assertFalse(shutdown.stop(child)['runningBeforeStop'])

    def test_cannot_stop_own_group(self):
        with self.assertRaises(ValueError):
            shutdown.stop(type('Own', (), {'pid': os.getpgrp()})())

    def test_permission_denied_not_proof_of_exit(self):
        with patch.object(os, 'killpg', side_effect=PermissionError):
            self.assertFalse(shutdown.group_gone(1234, time.monotonic()))
