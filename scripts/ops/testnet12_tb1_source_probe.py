"""Inspect a non-deferred first Job's source template, without issuing a producer request.

The restore harness supplies a pinned native CLI, a stopped single-Job reference
and a loopback reader. The two templates are deliberately never submitted.
"""
from hashlib import sha256, sha3_512
from pathlib import Path
import subprocess
import time

from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_edge_model_gate import same
from testnet12_tb1_post_final import load, reference
from testnet12_tb1_trial_paid import initial_job_reference
from testnet12_tb1_trial_progress import sample
import testnet12_tb1_trial_local as local


def job_reference(proof, bodies):
    """Bind the full reference, including the attempt, to all three accepted stages."""
    stages = proof['accepted']
    refs = []
    for name in ('Original', 'G14', 'Final'):
        body = bodies[stages[name]['parent']]
        require(body['header']['hash'] == stages[name]['parent'], 'foreign stage body')
        items = [bytes.fromhex(tx['payload']) for tx in body['transactions'][1:]]
        carriers = [p for p in items if p[:8] in (b'MOE2REF1', b'MOE2REF2')]
        require(len(carriers) == 1, 'ambiguous award reference')
        p = carriers[0]
        require((p[:8] == b'MOE2REF2' and len(p) > 240) if name == 'Original'
                else (p[:8] == b'MOE2REF1' and len(p) == 240), 'different carrier contract')
        refs.append(b'MOE2REF1' + initial_job_reference(p, proof['claim'], stages['EXEC']['parent']))
    ref = refs[0]
    require(refs[1:] == [ref, ref] and ref[176:].hex() == proof['reservation'], 'different job, slot, attempt or reservation')
    return ref


def inspect_template(reply, proof, point, ref):
    """This check is specific to the original MOE3SRC1 profile."""
    genesis = proof['genesis']
    require(digest64(genesis) and len(ref) == 240 and ref.startswith(b'MOE2REF1')
            and reply['claim'] == proof['claim'] == ref[8:72].hex()
            and reply['originalBlock'] == proof['accepted']['Original']['parent']
            and reply['sink'] == proof['acceptingBlock'] == point['sink']
            and proof['accepted']['Final']['parent'] == point['parent'], 'different Final reference')
    wire = bytes.fromhex(genesis) + ref
    require(same(reply['producerRequest'], dict(parent=point['sink'], extraData='MOE3SRC1'+wire.hex())),
            'different parent or source contract')
    template = reply['template']
    block = template['block']
    h = block['header']
    require(template['isSynced'] is True and h['parentsByLevel'][0] == [point['sink']]
            and uint(h['daaScore']) and h['daaScore'] == point['virtual']
            and uint(h['blueScore']) and h['blueScore'] == point['blue']+1, 'different template point')
    txs = block['transactions']
    require(len(txs) == 1 and txs[0]['subnetworkId'] == '01'+'00'*19 and txs[0]['inputs'] == [],
            'expected only the source coinbase')
    data = bytes.fromhex(txs[0]['payload'])
    expected = b'\x76\xc4\x40' + sha3_512(b'MISAKA/private/MOE3/PQ-source/v1'+wire).digest() + b'\x88\xa6'
    amount = int.from_bytes(data[8:16], 'little')
    require(len(data) >= 19+len(expected) and data[16:19] == b'\x00\x00\x45'
            and data[19:19+len(expected)] == expected and amount > 0
            and int.from_bytes(data[:8], 'little') == h['blueScore'], 'missing or incorrect subsidy')
    return dict(genesis=genesis, claim=proof['claim'], selected=point['sink'], original=reply['originalBlock'],
                daa=h['daaScore'], blue=h['blueScore'], subsidySompi=amount, contract='MOE3SRC1',
                jobSha256=sha256(ref).hexdigest(), scriptHex=expected.hex(), templateOnly=True,
                requestPublished=False, awardVerified=False, settlementVerified=False)


def capture(root, cfg, anchor, peer, peers, index, tip, store):
    """Use the ordinary CLI template check, with no output-request or wallet arguments."""
    expected = anchor['accepted']['accepted']['Original']['parent']
    before = sample(peer, load(Path(cfg['profile'][1]).parent/'after.json'), peers, index)
    require(same(before, [0, True, tip, True]) and digest64(expected), 'unstable source observer')
    port = cfg['ports'][index][1]
    home = root/'template-cli'
    home.mkdir(mode=0o700)
    build = Path(cfg['build']['directory'])
    require(local.binaries(build) == cfg['build'] and local.HOST == '127.0.0.1'
            and cfg['profile'][0] == 'devnet-1' and cfg['extra'][0] == '--tb1-generation-rules',
            'unverified isolated CLI')
    argv = [str(build/'bin/misaka'), '--network', 'devnet-1', '--rpc', f'127.0.0.1:{port}',
            '--paid-devnet-profile', *cfg['profile'][1:], *cfg['extra'], 'mining', 'moe3-source-template',
            '--original-block', expected]
    started = time.monotonic_ns()
    with (home/'response.json').open('xb') as out, (home/'stderr.log').open('xb') as err:
        proc = subprocess.run(argv, cwd=home, env=local.environment(home), stdin=subprocess.DEVNULL,
                              stdout=out, stderr=err, timeout=40)
    elapsed = time.monotonic_ns()-started
    after = sample(peer, load(Path(cfg['profile'][1]).parent/'after.json'), peers, index)
    store(home/'result.json', dict(before=before, after=after, peer=peers[index], port=port, exit=proc.returncode,
          elapsedNs=elapsed, original=expected, cli=anchor['binaries']['misaka'], published=False))
    require(same(before, after), 'tip moved during source inspection')
    print(root.name, 'native source template exit', proc.returncode, flush=True)


def compare_templates(session, checkpoint, pin, output):
    anchor, end, _, bodies, _ = reference(session, checkpoint, pin)
    proof = anchor['accepted']
    ref = job_reference(proof, bodies)
    outputs, ids = [], []
    for mode, i in [('restart', 0), ('sync', 1)]:
        root = output/mode
        home = root/'template-cli'
        record = load(home/'result.json')
        initial = load(root/'before.json')
        require(record['peer'] == initial['ids'][i] and record['port'] == load(root/'run.json')['ports'][i][1]
                and record['cli'] == anchor['binaries']['misaka'] and record['published'] is False
                and record['original'] == proof['accepted']['Original']['parent']
                and same(record['before'], [0, True, end['row'], True]) and same(record['before'], record['after'])
                and uint(record['elapsedNs']) and record['elapsedNs'] > 0 and same(record['exit'], 0),
                'CLI rejected source or observation changed')
        ids.append(record['peer'])
        outputs.append(inspect_template(load(home/'response.json'), proof, end['row'], ref))
    require(len(set(ids)) == 2 and same(*outputs), 'different subsidy or duplicate observer')
    return dict(outputs[0], peers=ids)
