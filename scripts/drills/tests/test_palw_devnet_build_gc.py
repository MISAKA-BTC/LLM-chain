import fcntl
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import palw_devnet_build_gc as gc


class BuildGcTests(unittest.TestCase):
    def test_space_age_type_and_build_lock(self):
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp).resolve() / 'target'
            deps = target / 'debug' / 'deps'
            deps.mkdir(parents=True)
            (target / 'CACHEDIR.TAG').write_bytes(gc.CACHE_TAG)
            eligible = deps / 'expired.rcgu.o'
            protected = [deps / 'current.rcgu.o', deps / 'journal', deps / 'tool']
            for path in [eligible, *protected]:
                path.write_bytes(b'keep')
            os.utime(eligible, (0, 0))
            link = deps / 'redirect.rcgu.o'
            link.symlink_to(protected[1])
            with (deps.parent / '.cargo-lock').open('w+') as lock:
                with patch.object(gc, 'FREE_TARGET', 0):
                    self.assertEqual(gc.prune(target)['status'], 'sufficient-space')
                with patch.object(gc, 'FREE_TARGET', 1 << 62):
                    fcntl.flock(lock, fcntl.LOCK_EX)
                    self.assertEqual(gc.prune(target)['status'], 'build-active')
                    fcntl.flock(lock, fcntl.LOCK_UN)
                    self.assertEqual(gc.prune(target)['removed'], 1)
                    self.assertEqual(gc.prune(target)['removed'], 0)
            self.assertFalse(eligible.exists())
            self.assertTrue(link.is_symlink())
            self.assertTrue(all(p.read_bytes() == b'keep' for p in protected))
