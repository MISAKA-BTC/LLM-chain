"""Search a bounded number of real nonces for the original private TFO3 heartbeat target."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import time

DOMAIN = b'kaspa-pq-l1-blake2b-sha3-v1'
FINAL = b'kaspa-pq-pow-v1'
NETWORK = b'\x0a\x00testnet-12'
# The native CPU searches [0, 2**25) for each template. Use the high half
# of the same unsigned 64-bit nonce space for the live Metal helper.
METAL_NONCE_START = 1 << 63
MAX_HASH_LIMIT = 1 << 62


def inputs(work):
    if (work['version'], work['network'], work['algo']) != (1, 'testnet-12', 8):
        raise ValueError('unexpected private heartbeat work')
    prehash = bytes.fromhex(work['prehash'])
    if len(prehash) != 64:
        raise ValueError('invalid header prehash')
    first = NETWORK + prehash
    final = NETWORK + b'\x08' + prehash + struct.pack('<QI', work['timestamp'], work['bits'])
    sha = DOMAIN + first + bytes(8) + b'\x06'
    sha = sha.ljust(143, b'\0') + b'\x80'
    raw = first.ljust(128, b'\0') + sha[:72].ljust(200, b'\0') + sha[72:] + (final + bytes(8) + b'\x80\x00').ljust(256, b'\0')
    return raw, first, final


def digest(first, final, nonce):
    n = struct.pack('<Q', nonce)
    halves = hashlib.blake2b(first + n, key=DOMAIN).digest() + hashlib.sha3_512(DOMAIN + first + n).digest()
    return hashlib.blake2b(final + n + b'\x80\x00' + halves, key=FINAL).digest()


def run(args):
    source = Path(__file__).resolve().parent
    with tempfile.TemporaryDirectory() as temp:
        binary = Path(temp) / 'search'
        subprocess.run(['clang', '-O2', '-fobjc-arc', '-framework', 'Foundation', '-framework', 'Metal',
                        str(source / 'search.m'), '-o', str(binary)], check=True)
        with subprocess.Popen([binary, source / 'heartbeat.metal'], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as gpu:
            try:
                return drive(gpu, args)
            finally:
                gpu.stdin.close()


def drive(gpu, args):
    # Devnet wrappers also call drive directly, outside the argument parser.
    if not 0 < args.hash_limit <= MAX_HASH_LIMIT:
        raise ValueError('invalid heartbeat hash limit')
    began = time.monotonic()
    job = None
    done = winners = 0
    solved = False
    first_winner = None
    while time.monotonic() - began < args.seconds and done < args.hash_limit:
        if args.dir:
            try:
                key = (args.dir / 'work.json').read_bytes()
            except FileNotFoundError:
                time.sleep(.01)
                continue
        else:
            key = b'{"version":1,"network":"testnet-12","algo":8,"prehash":"' + b'12'*64 + b'","timestamp":42,"bits":553648127}'
        if job != key:
            work = json.loads(key)
            work_log2 = work.get("workLog2", 24) if args.dir else args.work_log2
            if work_log2 not in (12, 24):
                raise ValueError("unsupported private heartbeat difficulty")
            batch = min(args.batch, 4 * (1 << work_log2)) if work_log2 == 12 else args.batch
            raw, first, final = inputs(work)
            job, solved, start = key, False, METAL_NONCE_START if args.dir else 0
        if args.dir and solved:
            time.sleep(.01)
            continue
        count = min(batch, args.hash_limit - done)
        gpu.stdin.write(struct.pack('<QII', start, count, work_log2) + raw)
        gpu.stdin.flush()
        response = gpu.stdout.read(68)
        if len(response) != 68 or digest(first, final, start) != response[4:]:
            raise ValueError('GPU first-nonce digest differs from the CPU reference')
        index = struct.unpack_from('<I', response)[0]
        if index != 0xffffffff:
            n = start + index
            if index >= count or int.from_bytes(digest(first, final, n), 'little') >> (512 - work_log2):
                raise ValueError(f'GPU nonce did not meet {work_log2}-bit heartbeat PoW')
            winners += 1
            if first_winner is None:
                first_winner = dict(work=work, nonce=n, digest=digest(first, final, n).hex())
            if args.dir and (args.dir / 'work.json').read_bytes() == job:
                with tempfile.NamedTemporaryFile(dir=args.dir, delete=False) as stream:
                    stream.write(struct.pack('<Q', n))
                os.replace(stream.name, args.dir / 'nonce.le64')
                solved = True
        done += count
        start += count
    elapsed = time.monotonic() - began
    return dict(hashes=done, seconds=elapsed, hashesPerSecond=done/elapsed, winningBatches=winners, firstWinner=first_winner)


if __name__ == '__main__':
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--dir', type=Path, help='owned private nonce directory, omit to benchmark')
    ap.add_argument('--work-log2', choices=(12, 24), type=int, default=24, help='offline benchmark difficulty')
    ap.add_argument('--seconds', type=int, default=10)
    ap.add_argument('--hash-limit', type=int, default=1 << 28)
    ap.add_argument('--batch', type=int, default=1 << 18)
    options = ap.parse_args()
    if (not 1 <= options.batch <= 1 << 22 or options.seconds <= 0 or not 0 < options.hash_limit <= MAX_HASH_LIMIT
            or (options.dir and (not options.dir.is_absolute() or not options.dir.is_dir()))):
        ap.error('use positive work limits and an existing absolute private directory')
    print(json.dumps(run(options)))
