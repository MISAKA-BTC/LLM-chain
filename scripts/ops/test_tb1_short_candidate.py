"""No actual programs, DB, clock or genesis."""
from pathlib import Path
from subprocess import CompletedProcess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import testnet12_tb1_short_candidate as short


class Reader(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.path = self.root/'inspect-paid-job'
        self.path.write_bytes(b'synthetic')
        self.path.chmod(0o700)
        self.stamp = short.inputs.stamp(self.path)
        self.version = f'inspect-paid-job native {short.Candidate.VERSION} {short.Candidate.COMMIT}'
        self.reply = CompletedProcess([], 0, (self.version+'\n').encode(), b'')
        self.run = self.enterContext(patch.object(short.subprocess, 'run', return_value=self.reply))

    def check(self):
        return short._reader(self.path, 'inspect-paid-job native', self.stamp)

    def test_exact_identity(self):
        self.assertEqual(self.check(), self.version)
        self.assertEqual(self.run.call_args.args[0], [self.path, '--version'])
        self.assertNotIn('MISAKA_PAID_DEVNET_CLOCK', self.run.call_args.kwargs['env'])

    def test_reject_paired_inspector(self):
        self.assertNotEqual(short.inputs.PINS['inspector'], short.Candidate.INSPECTOR)
        self.reply.stdout = self.reply.stdout.replace(short.Candidate.COMMIT.encode(),
                                                      short.build.paired_candidate.COMMIT.encode())
        with self.assertRaisesRegex(ValueError, 'revision'):
            self.check()

    def test_reject_changed_and_linked_readers_before_exec(self):
        self.path.write_bytes(b'replaced')
        with self.assertRaises(ValueError):
            self.check()
        (self.root/'second').hardlink_to(self.path)
        self.stamp = short.inputs.stamp(self.path)
        with self.assertRaises(ValueError):
            self.check()
        self.run.assert_not_called()

    def test_wrong_program_or_side_effect(self):
        with self.assertRaises(ValueError):
            short._reader(self.path, 'tb1-ready-fixture', self.stamp)
        def side_effect(*args, **kwargs):
            (kwargs['cwd']/'unexpected').touch()
            return self.reply
        self.run.side_effect = side_effect
        with self.assertRaises(ValueError):
            self.check()
