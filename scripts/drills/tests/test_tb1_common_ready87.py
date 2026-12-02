"""Offline ML-DSA-87 interoperability check for a common TB1 Ready packet."""

import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import unittest


class CommonReady87(unittest.TestCase):
    def test_ready_context_and_wire_size(self):
        openssl = os.environ.get('OPENSSL') or shutil.which('openssl')
        if not openssl:
            self.skipTest('OpenSSL with ML-DSA-87 is required')
        listing = subprocess.run([openssl, 'list', '-signature-algorithms'], capture_output=True)
        if listing.returncode or b'ML-DSA-87' not in listing.stdout:
            self.skipTest('OpenSSL with ML-DSA-87 is required')

        context = 'MISAKA/TB1/testnet12/common/Ready/v2'
        old_context = 'MISAKA/TB1/testnet12/Ready/v1'
        message = (b'TB1RDY03' + struct.pack('>I', 64) + bytes(range(64)) + struct.pack('>II', 2, 1)
                   + b'T' * 64 + b'A' * 64)
        self.assertEqual(len(message), 212)
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)

            def run(*args, check=True):
                return subprocess.run([openssl, *args], cwd=directory, capture_output=True, check=check)

            run('genpkey', '-algorithm', 'ML-DSA-87', '-out', 'ephemeral.pem')
            public = run('pkey', '-in', 'ephemeral.pem', '-pubout', '-outform', 'DER').stdout
            spki_prefix = bytes.fromhex('30820a32300b060960864801650304031303820a2100')
            self.assertEqual(public[:len(spki_prefix)], spki_prefix)
            self.assertEqual(len(public) - len(spki_prefix), 2592)
            (directory / 'public.der').write_bytes(public)
            (directory / 'ready').write_bytes(message)
            signature = run('pkeyutl', '-sign', '-rawin', '-inkey', 'ephemeral.pem', '-in', 'ready',
                            '-pkeyopt', 'context-string:' + context).stdout
            self.assertEqual(len(signature), 4627)
            self.assertEqual(len(message + signature), 4839)
            (directory / 'ready.sig').write_bytes(signature)

            def verify(domain):
                return run('pkeyutl', '-verify', '-rawin', '-pubin', '-keyform', 'DER', '-inkey', 'public.der',
                           '-sigfile', 'ready.sig', '-in', 'ready', '-pkeyopt', 'context-string:' + domain,
                           check=False).returncode

            self.assertEqual(verify(context), 0)
            self.assertEqual(verify(old_context), 1)
            (directory / 'ready').write_bytes(b'TB1RDY02' + message[8:])
            self.assertEqual(verify(context), 1)


if __name__ == '__main__':
    unittest.main()
