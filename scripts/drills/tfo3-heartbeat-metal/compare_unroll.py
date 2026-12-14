"""Offline Metal A/B on Apple silicon. No node, nonce directory or submission.

Run with --baseline pointing to the pre-change heartbeat.metal. Optional
--devnet-log takes the closed devnet-1 active-native-nonce.log and checks
its retained first winners. A matching --devnet-shader pins the old layout.
"""
import argparse
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import tempfile
import time

import worker

HERE = Path(__file__).resolve().parent
BATCH = 1 << 20
DIRECTIVE = b'    #pragma clang loop unroll(full)\n'


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def devnet(shader):
    # Mirror the original isolated runner's prefix adjustment.
    for old, new in ([(f'[{n}+i]', f'[{n-2}+i]') for n in (76, 31, 89, 99, 163)]
                     + [(f',{n},true)', f',{n-2},true)') for n in (212, 355)]):
        require(shader.count(old.encode()) == 1, 'unexpected prefix layout')
        shader = shader.replace(old.encode(), new.encode())
    return shader


def vectors(log):
    if log is None:
        for n in range(4):
            yield worker.inputs(dict(version=1, network='testnet-12', algo=8, timestamp=42+n,
                                     bits=553648127, prehash=f'{n+18:02x}'*64)), None
        return
    records = log.splitlines()
    require(1 <= len(records) <= 16, 'expected 1..16 closed intervals')
    prefix = b'\x08\0devnet-1'
    for line in records:
        result = json.loads(line)['firstWinner']
        req = result['work']
        require((req['version'], req['network'], req['algo'], req['workLog2']) == (1, 'devnet-1', 8, 24),
                'unexpected devnet-1 work')
        prehash = bytes.fromhex(req['prehash'])
        require(len(prehash) == 64, 'wrong prehash length')
        first = prefix + prehash
        final = prefix + b'\x08' + prehash + struct.pack('<QI', req['timestamp'], req['bits'])
        pad = (worker.DOMAIN+first+bytes(8)+b'\x06').ljust(143, b'\0')+b'\x80'
        raw = first.ljust(128, b'\0')+pad[:72].ljust(200, b'\0')+pad[72:]+(final+bytes(8)+b'\x80\x00').ljust(256, b'\0')
        nonce = result['nonce']
        require(worker.digest(first, final, nonce).hex() == result['digest'], 'retained nonce digest differs')
        yield (raw, first, final), nonce


def sample(proc, vector, start, count):
    raw, first, final = vector
    require(len(raw) == 656 and 0 <= start <= 2**64-count, 'invalid search request')
    packet = struct.pack('<QII', start, count, 24) + raw
    then = time.monotonic_ns()
    proc.stdin.write(packet)
    proc.stdin.flush()
    reply = proc.stdout.read(68)
    elapsed = time.monotonic_ns()-then
    require(len(reply) == 68 and reply[4:] == worker.digest(first, final, start), 'CPU sample mismatch')
    index = struct.unpack_from('<I', reply)[0]
    if index != 0xffffffff:
        require(index < count and int.from_bytes(worker.digest(first, final, start+index), 'little') >> 488 == 0,
                'invalid 24-bit answer')
    return index, elapsed


def measure(exe, directory, shaders, cases):
    times = [[], []]
    wins = 0
    with ExitStack() as stack:
        processes = []
        for i, shader in enumerate(shaders):
            path = directory/f'variant-{i}.metal'
            path.write_bytes(shader)
            proc = stack.enter_context(subprocess.Popen([exe, path], stdin=subprocess.PIPE, stdout=subprocess.PIPE))
            stack.callback(proc.stdin.close)
            processes.append(proc)
            for data, nonce in cases:
                if nonce is not None:
                    require(sample(proc, data, nonce-4096, 8192)[0] == 4096, 'retained first winner differs')
        for n in range(104):
            data, _ = cases[n % len(cases)]
            start = worker.METAL_NONCE_START + n*BATCH
            answers = set()
            for i in (n % 2, 1 - n % 2):
                index, elapsed = sample(processes[i], data, start, BATCH)
                answers.add(index)
                if n >= 4:
                    times[i].append(elapsed)
            require(len(answers) == 1, 'different winning offset on identical input')
            wins += int(n >= 4 and 0xffffffff not in answers)
    require(all(p.returncode == 0 for p in processes), 'Metal subprocess failed')
    def summary(src, ns):
        ordered = sorted(ns)
        return dict(shaderSha256=sha(src), mhPerSecond=BATCH*len(ns)*1000/sum(ns),
                    p50Ns=ordered[49], p95Ns=ordered[94], p99Ns=ordered[98], samplesNs=ns)
    return dict(winningBatches=wins, retainedWinners=sum(nonce is not None for _, nonce in cases),
                baseline=summary(shaders[0], times[0]), candidate=summary(shaders[1], times[1]))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--baseline', type=Path, required=True)
    parser.add_argument('--devnet-log', type=Path)
    parser.add_argument('--devnet-shader', type=Path)
    args = parser.parse_args()
    require(bool(args.devnet_log) == bool(args.devnet_shader), 'supply both devnet inputs')
    old, new = args.baseline.read_bytes(), (HERE/'heartbeat.metal').read_bytes()
    require(new.count(DIRECTIVE) == 1 and new.replace(DIRECTIVE, b'') == old, 'unexpected change to shader')
    report = dict(offline=True, qualification=False, batch=BATCH, workLog2=24,
                  hostSource=sha((HERE/'search.m').read_bytes()), workerSource=sha((HERE/'worker.py').read_bytes()))
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        binary = root/'search'
        subprocess.run(['clang', '-O2', '-fobjc-arc', '-framework', 'Foundation', '-framework', 'Metal',
                        HERE/'search.m', '-o', binary], check=True)
        report['testnet12Layout'] = measure(binary, root, [old, new], list(vectors(None)))
        if args.devnet_log:
            log = args.devnet_log.read_bytes()
            require(devnet(old) == args.devnet_shader.read_bytes(), 'different archived shader')
            report['closedInputSha256'] = sha(log)
            report['devnet1Layout'] = measure(binary, root, [devnet(old), devnet(new)], list(vectors(log)))
    print(json.dumps(report, indent=2))
