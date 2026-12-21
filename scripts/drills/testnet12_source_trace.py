"""Trace MOE3 subsidy requests in a stopped isolated eight-node runtime.

python3 scripts/drills/testnet12_source_trace.py /path/to/runtime-eight-...
Read only the launch manifest, award follower stdout, installed requests
and source producer log. Never run a node or change a verdict.
"""
import argparse
import hashlib
import io
import json
from pathlib import Path
import re

from paid_session_rewards import trace_source_requests
from testnet12_dag_parallel import digest, distinct, number, require, rows


def installed_request(parent, packet, genesis):
    """Decode source_request_bytes and Moe2AwardReference::encode as written by the CLI."""
    require(set(packet) == {'parent', 'extraData'} and packet['parent'] == parent,
            'wrong installed source parent')
    data = packet['extraData']
    require(isinstance(data, str) and re.fullmatch(r'MOE3SRC[123][0-9a-f]{608}', data),
            'wrong source request encoding')
    wire = bytes.fromhex(data[8:])
    require(wire[:64].hex() == genesis and wire[64:72] == b'MOE2REF1', 'wrong source genesis or job reference')
    return parent, wire[72:136].hex(), wire[-64:].hex(), {'1': 'Legacy', '2': 'Expiry', '3': 'Deferred'}[data[7]]


def report(runtime):
    session = runtime.parent
    workers = runtime / 'ordinary-workers'
    require(runtime.is_absolute() and runtime.resolve(strict=True) == runtime, 'indirect runtime')
    inputs, missing = {}, []
    remaining = 192 << 20

    def read(path, limit, *, optional=False):
        nonlocal remaining
        name = str(path.relative_to(session))
        if optional and not path.exists() and not path.is_symlink():
            missing.append(name)
            return b''
        require(path.is_file() and path.resolve(strict=True) == path, 'missing or indirect trace input')
        with path.open('rb') as file:
            raw = file.read(min(limit, remaining)+1)
        require(len(raw) <= min(limit, remaining), 'oversized source trace input')
        remaining -= len(raw)
        inputs[name] = hashlib.sha256(raw).hexdigest()
        return raw

    def load(path, limit):
        return json.loads(read(path, limit), object_pairs_hook=distinct)

    launch = load(workers/'manifest.json', 4 << 20)
    genesis, commit = digest(launch['genesis']), digest(launch['sourceCommit'], 40)
    producer = number(launch['sourceProducer'])
    require(producer < 8, 'unexpected source producer')
    # The producer is a zero-based topology index. The on-disk node names
    # are assigned by the launcher and ordinarily start at node-1.
    ref = launch['topology']
    topo_path = Path(ref['path'])
    require(topo_path.is_relative_to(runtime), 'topology outside this runtime')
    topology = load(topo_path, 4 << 20)
    require(inputs[str(topo_path.relative_to(session))] == digest(ref['sha256'], 64),
            'changed worker topology')
    nodes = rows(topology['node'], 8)
    require(len(nodes) == 8 and load(runtime/'active-topology.json', 4 << 20) == topology,
            'active topology differs from worker topology')
    stores = []
    for index, node in enumerate(nodes):
        argv = rows(node['argv'], 1024)
        apps = [Path(arg.split('=', 1)[1]) for arg in argv if arg.startswith('--appdir=')]
        require(len(apps) == 1 and apps[0].parent.parent == session and apps[0].name == 'db'
                and re.fullmatch(r'node-[0-9]+', apps[0].parent.name) and apps[0] not in stores,
                'ambiguous or foreign node directory')
        if index == producer:
            require('--palw-produce' in argv, 'pinned source producer not enabled')
        stores.append(apps[0])
    directory = Path(launch['sourceDirectory'])
    require(directory.is_relative_to(session) and directory.resolve() == directory,
            'source directory outside this session')
    # Hidden allowance journals are written before installation. They are not
    # evidence that a producer request was published.
    installed = []
    if not directory.exists():
        missing.append(str(directory.relative_to(session)))
    for index, path in enumerate(directory.iterdir() if directory.exists() else ()):
        require(index < 1024, 'too many source directory entries')
        if re.fullmatch(r'[0-9a-f]{128}\.json', path.name):
            installed.append(installed_request(path.stem, load(path, 4096), genesis))

    exhausted = {}

    def publications():
        for i, worker in enumerate(rows(launch['workers'], 256)):
            if worker['command'] != 'follow-paid-claim' or Path(worker['outputPacket']).name != 'award-paid.json':
                continue
            raw = read(workers/f'worker-{i}.stdout', 16 << 20, optional=True)
            if not raw:
                continue
            start = load(workers/f'worker-{i}-started.json', 64 << 10)
            binary = launch['workerBinary']
            require(number(start['index']) == i and start['sourceCommit'] == commit
                    and start['executable'] == binary['path'] and start['binarySha256'] == digest(binary['sha256'], 64),
                    'source follower differs from launch')
            for line_number, line in enumerate(io.BytesIO(raw), 1):
                if b'source_request_' not in line or not line.lstrip().startswith(b'{'):
                    continue
                require(len(line) <= 16 << 10, 'oversized publication')
                event = json.loads(line, object_pairs_hook=distinct)
                if event.get('outcome') == 'source_request_published':
                    yield i, line_number, event
                elif event.get('outcome') == 'source_request_allowance_exhausted':
                    key = (digest(event['claim']), digest(event['reservation']))
                    daa = number(event['headerDaa'])
                    row = exhausted.setdefault(key, dict(claim=key[0], reservation=key[1],
                                                        firstObservedDaa=daa, logRows=0))
                    require(len(exhausted) <= 256, 'too many exhausted reservations')
                    row['logRows'] += 1

    log = read(stores[producer].parent/'node.log', 128 << 20, optional=True)
    lines = (line.decode('utf-8', errors='replace') for line in io.BytesIO(log))
    result = trace_source_requests(publications(), lines, sorted(installed))
    return dict(result, genesis=genesis, sourceCommit=commit, sourceProducer=producer,
                inputs=inputs, missingInputs=missing, allowanceExhaustion=list(exhausted.values()))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('runtime', type=Path)
    args = parser.parse_args()
    print(json.dumps(report(args.runtime.absolute()), sort_keys=True))
