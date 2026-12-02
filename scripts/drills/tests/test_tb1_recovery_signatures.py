import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from tb1_recovery_request import DOMAIN, HOLDER_CONTEXT, verify_detached


class RecoverySignaturesTest(unittest.TestCase):
    def test_detached_seat_signatures_bind_raw_message_and_context(self):
        openssl = os.environ.get('OPENSSL', 'openssl')
        algorithms = subprocess.run([openssl, 'list', '-signature-algorithms'], capture_output=True)
        if b'ML-DSA-87' not in algorithms.stdout:
            self.skipTest('requires an ML-DSA-capable OpenSSL')
        with tempfile.TemporaryDirectory() as name:
            tmp = Path(name)

            def run(*args):
                return subprocess.check_output([openssl, *args], cwd=tmp, stderr=subprocess.PIPE)

            # Deliberately outside any valid recovery statement encoding.
            message = b'isolated detached signature interoperability test'
            (tmp / 'message').write_bytes(message)
            for algorithm, size, context in [('ML-DSA-65', 1952, HOLDER_CONTEXT), ('ML-DSA-87', 2592, DOMAIN)]:
                with self.subTest(algorithm=algorithm):
                    run('genpkey', '-algorithm', algorithm, '-out', 'test.pem')
                    key = run('pkey', '-in', 'test.pem', '-pubout', '-outform', 'DER')[-size:]
                    args = ['pkeyutl', '-sign', '-rawin', '-inkey', 'test.pem', '-in', 'message', '-pkeyopt']
                    signature = run(*args, 'context-string:' + context)
                    verify_detached(openssl, key, signature, message, context)
                    with self.assertRaises(ValueError):
                        verify_detached(openssl, key, signature, message + b'x', context)
                    with self.assertRaises(ValueError):
                        verify_detached(openssl, key, run(*args, 'context-string:other-test'), message, context)
