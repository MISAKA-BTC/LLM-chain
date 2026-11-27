import hashlib
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from compact_devnet_raw import compact


@unittest.skipUnless(sys.platform == 'darwin', 'macOS hole punching')
class RawCompactionTest(unittest.TestCase):
    def test_mixed_data_sparse_tail_and_second_pass(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / 'sealed.raw'
            with p.open('wb') as image:
                image.write(b'A' + bytes(8 << 20) + b'B')
                image.seek(24 << 20)
                image.write(b'C')
            digest = hashlib.sha256(p.read_bytes()).digest()
            before = compact(p)
            self.assertEqual(before['allocatedBefore'], before['allocatedAfter'])
            actual = compact(p, True)
            self.assertGreater(actual['allocatedBefore'], actual['allocatedAfter'])
            self.assertEqual(actual['verifiedZeroBytes'], before['verifiedZeroBytes'])
            self.assertEqual(digest, hashlib.sha256(p.read_bytes()).digest())
            self.assertEqual(compact(p, True)['verifiedZeroBytes'], 0)
            with p.open('rb'), self.assertRaisesRegex(ValueError, 'unused'):
                compact(p, True)
