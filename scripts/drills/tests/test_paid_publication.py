import json
import os
from pathlib import Path
import stat
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_moe3_source import publish


class PaidPublicationTests(unittest.TestCase):
    def test_journal_is_complete_at_directory_sync_and_cannot_be_replaced(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / 'replay-publication.json'
            packet = {'transactions': ['signed']}
            real_sync = os.fsync
            observed = []

            def sync(fd):
                if stat.S_ISDIR(os.fstat(fd).st_mode):
                    self.assertEqual(json.loads(path.read_text()), packet)
                    self.assertEqual(list(path.parent.iterdir()), [path])
                    observed.append('directory')
                else:
                    self.assertFalse(path.exists())
                    observed.append('file')
                real_sync(fd)

            with patch('paid_moe3_source.os.fsync', side_effect=sync):
                publish(path, packet)
            self.assertEqual(observed, ['file', 'directory'])
            with self.assertRaises(FileExistsError):
                publish(path, {'transactions': ['different']})
            self.assertEqual(json.loads(path.read_text()), packet)
