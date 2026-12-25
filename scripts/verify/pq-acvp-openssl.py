#!/usr/bin/env python3
"""Cross-check public ACVP vectors against an independent OpenSSL provider."""
import json
import sys
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def tlv(tag, value):
    n = len(value)
    length = bytes([n]) if n < 128 else b'\x82' + n.to_bytes(2, 'big')
    return bytes([tag]) + length + value


def algorithm(category, number):
    oid = bytes.fromhex('60864801650304') + bytes([category, number])
    return tlv(48, tlv(6, oid))


def check_signature(number, pk, context, message, signature, expected):
    # SubjectPublicKeyInfo with the NIST signature OID.
    key = tlv(48, algorithm(3, number) + tlv(3, b'\0' + pk))
    with tempfile.TemporaryDirectory() as tmp:
        Path(tmp, 'public.der').write_bytes(key)
        Path(tmp, 'sig').write_bytes(signature)
        Path(tmp, 'message').write_bytes(message)
        args = ['openssl', 'pkeyutl', '-verify', '-pubin', '-inkey', 'public.der',
                '-keyform', 'DER', '-rawin', '-in', 'message', '-sigfile', 'sig']
        if context:
            args += ['-pkeyopt', 'hexcontext-string:' + context.hex()]
        p = subprocess.run(args, cwd=tmp, capture_output=True)
        if expected:
            matched = p.returncode == 0 and b'Verified Successfully' in p.stdout
        else:
            matched = p.returncode == 1 and b'Verification Failure' in p.stdout
        if not matched:
            raise ValueError(f'unexpected signature verification result {p.stdout!r} {p.stderr!r}')


def check_kem():
    data = (ROOT / 'misaka/palw/tb1-channel/tests/acvp/encap.bin').read_bytes()
    sk = data[1184:3584]
    # PKCS#8 with the expanded ML-KEM-768 test key, never a live key.
    key = tlv(48, b'\x02\x01\x00' + algorithm(4, 2) + tlv(4, tlv(4, sk)))
    with tempfile.TemporaryDirectory() as tmp:
        Path(tmp, 'fixture.der').write_bytes(key)
        p = subprocess.run(['openssl', 'pkeyutl', '-decap', '-keyform', 'DER',
                            '-inkey', 'fixture.der'], cwd=tmp, input=data[3616:4704],
                           stdout=subprocess.PIPE, check=True)
        if p.stdout != data[4704:]:
            raise ValueError('unexpected decapsulation result')
        print('ML-KEM-768 shared secret matches')


def main():
    subprocess.run(['openssl', 'version'], check=True)
    subprocess.run([sys.executable, '-B', str(Path(__file__).with_name('pq-acvp-fixtures.py'))], check=True)
    check_kem()
    data = (ROOT / 'crypto/pq-auth/tests/acvp/sigver.bin').read_bytes()
    check_signature(30, data[:64], data[64:247], data[247:4246], data[4246:], True)
    check_signature(30, data[:64], data[65:247], data[247:4246], data[4246:], False)
    print('SLH-DSA-SHAKE-256s verified, changed context rejected')
    cases = json.loads((ROOT / 'crypto/txscript/src/mldsa87_acvp_vectors.json').read_text())['sigVer']
    if len(cases) != 4 or sum(c['testPassed'] for c in cases) != 2:
        raise ValueError('unexpected ML-DSA-87 vector selection')
    for case in cases:
        check_signature(19, *(bytes.fromhex(case[k]) for k in ('pk', 'context', 'message', 'signature')), case['testPassed'])
    print('ML-DSA-87 verified 2, rejected 2')


if __name__ == '__main__':
    main()
