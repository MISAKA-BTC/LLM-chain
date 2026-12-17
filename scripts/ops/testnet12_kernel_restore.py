"""Recheck T12-IBD-001 kernel-1649 with a locally built testnet12_kernel_restore.rs.

Run against the original audit directory, a new output directory, and a trusted
driver with its SHA256 and node commit. Reads no keys and opens no database.
The three observations below were taken at different times.
"""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re
import subprocess

PINS = {
    'kernel-1649/input.dat': '6de1ac98fffa564b6960b537a64445d48cbda0522707725ee2b834fb4e6980ca',
    'kernel-1649/input.json': 'a7dd4f159da94ddb0efffab036fa35e13249f35c723b4bf0d8ca6ecf90d21a5f',
    'kernel-1649/result.json': '580897d5bff4ef88501f4848e8292b0ec943edad00287c108b955580c5ecb989',
    'reviewed/kernel-1646.json': 'f4196205724ec370bfc576aae1c76aed198f42c8684f50ca351962dce9ef6213',
    'reviewed/kernel-child-1647.json': 'f93f02318ed8288f77ffe43e3e728222d1d19ea0cb5a6e8a2deed868e3747193',
    'reviewed/kernel-snapshot-1651.dat': '82409d93aac02badc978fc53b4fe590bab7b02ba6d0d5664b729d12b8c690e46',
}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def read_source(root):
    raw = {}
    for name, expected in PINS.items():
        path = root / name
        require(path.is_file() and path.resolve(strict=True) == path and path.stat().st_size <= 256 << 10, name)
        raw[name] = path.read_bytes()
        require(sha(raw[name]) == expected, 'changed input ' + name)
    return raw


def observations(raw):
    captures = json.loads(raw['reviewed/kernel-1646.json'])
    children = json.loads(raw['reviewed/kernel-child-1647.json'])
    require(set(captures) == set(children) == set('abcd'), 'expected four observers')
    for k, point in captures.items():
        cut = children[k]
        parent, child = cut['rows']
        require(point['kernel'] == captures['a']['kernel'] and point['vest'] == captures['a']['vest']
                and point['vest'] == point['lastVest'] and cut['rows'] == children['a']['rows'],
                'different kernel, reward or selected headers')
        require(point['head'] == [parent['child'], 30492, 124911, parent['raw'], True]
                and point['last'] == parent['child'] == child['parent']
                and (parent['daa'], parent['blue']) == (30492, 124911)
                and (child['daa'], child['blue']) == (30493, 124913)
                and cut['first'] == cut['last'] == child['child'], 'wrong selected parent or child')
        for row in (parent, child):
            actual = hashlib.blake2b(bytes.fromhex(row['pre']), key=b'misaka-palw/state-v2/state-root/v1').hexdigest()
            require(actual == row['raw'], 'header commitment mismatch')
        require(point['vest'][:2] == [child['raw'], parent['daa']] and child['raw'] != parent['raw'],
                'reward state must match the immediate child header')
    kernel = point['kernel']
    meta = kernel['meta']
    require(meta['available'] is True and meta['tipDaa'] == 30493 and meta['totalRows'] == 125, 'kernel unavailable')
    info = json.loads(raw['kernel-1649/input.json'])
    expected = json.loads(raw['kernel-1649/result.json'])
    data = raw['kernel-1649/input.dat']
    require(info['first'] == info['last'] and info['sha'] == expected['input'] == sha(data)
            and info['rows'] == 125 and info['bytes'] == len(data), 'capture changed')
    for name in ('ledger', 'aux'):
        require(meta[name + 'Root'] == info[name] == expected[name], 'different ' + name)
    require(sha(raw['reviewed/kernel-snapshot-1651.dat']) == expected['snapshot']
            and expected['bytes'] == 63446 and expected['pages'] == [14, 2, 1], 'unexpected snapshot')
    # Every row in this specific fixture is auxiliary. Its native snapshot is
    # reconstructed by the driver, including a separate check of the ledger.
    at = 0

    def take(n):
        nonlocal at
        require(at + n <= len(data), 'truncated input')
        at += n
        return data[at-n:at]

    def size():
        return int.from_bytes(take(4), 'little')

    require(take(size()).hex() == meta['header'] and size() == 125, 'different header or count')
    rows = [[take(1)[0], take(size()).hex(), take(size()).hex()] for _ in range(125)]
    require(take(64).hex() == info['ledger'] and take(64).hex() == info['aux'] and at == len(data), 'different roots')
    require(Counter(str(t) for t, _, _ in rows) == kernel['tables'] == expected['tables']
            and sha(json.dumps(rows, separators=(',', ':')).encode()) == kernel['digest'] == expected['rpcDigest'],
            'RPC row or table mismatch')
    opening = bytes.fromhex(parent['raw'] + child['raw'] + child['pre'])
    return opening, dict(observers=sorted(captures), parent=parent['child'], parentDaa=parent['daa'],
                         parentBlue=parent['blue'], child=child['child'], childDaa=child['daa'], childBlue=child['blue'],
                         rewardStateRoot=child['raw'], kernelTipDaa=meta['tipDaa'], inputCaptureSink=info['first'],
                         ledger=info['ledger'], aux=info['aux'], tables=kernel['tables'], rpcDigest=kernel['digest'])


def replay(root, out, driver, driver_sha, commit):
    require(re.fullmatch('[0-9a-f]{40}', commit), 'expected full commit')
    raw = read_source(root)
    opening, result = observations(raw)
    out.mkdir(mode=0o700)
    (out / 'input.dat').write_bytes(raw['kernel-1649/input.dat'])
    (out / 'child.dat').write_bytes(opening)
    logs = []
    for mode in ('save', 'resume'):
        require(driver.is_file() and driver.resolve(strict=True) == driver and sha(driver.read_bytes()) == driver_sha,
                'driver changed')
        run = subprocess.run([driver, mode, commit], cwd=out, timeout=60, check=True, stdin=subprocess.DEVNULL,
                             stdout=subprocess.PIPE, text=True)
        require(run.stdout == f'{mode} {commit} rows=125 pages=14,2,1 rejected=duplicate,missing,changed,wrong-header\n',
                'incomplete native run')
        require((out / 'snapshot.dat').read_bytes() == raw['reviewed/kernel-snapshot-1651.dat'], 'different saved bytes')
        logs.append(dict(mode=mode, exit=run.returncode, output=run.stdout.strip()))
    return dict(scope='T12-IBD-001 kernel-1649 only', nodeCommit=commit, driverSha256=driver_sha, sources=PINS,
                observations=result, snapshotSha256=sha((out / 'snapshot.dat').read_bytes()), runs=logs,
                ibdVerified=False, nodeRestartVerified=False, publicQualification=False)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('audit', 'output', 'driver'):
        parser.add_argument(name, type=Path)
    parser.add_argument('driver_sha256')
    parser.add_argument('node_commit')
    args = parser.parse_args()
    print(json.dumps(replay(args.audit, args.output, args.driver, args.driver_sha256, args.node_commit), indent=2))
