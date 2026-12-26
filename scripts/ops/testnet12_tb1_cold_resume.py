"""Read-only check of a stopped first-Job IBD interruption and its isolated recovery.

The control, offline clones and fresh interruption must come from one genesis
and one signed session. Pin the candidate separately from the original receipt.
"""
import argparse
import hashlib
from pathlib import Path

import testnet12_tb1_post_final as post
from testnet12_mad2_payments import canonical
from testnet12_public_fence_preflight import require, uint
from testnet12_tb1_continuous_setup import read
from testnet12_tb1_final_compatibility import identity
from testnet12_tb1_trial_local import binaries


def inventory(root):
    files = {}
    for path in root.rglob('*'):
        require(not path.is_symlink() and (path.is_dir() or path.is_file()), 'indirect DB entry')
        if path.is_file():
            with path.open('rb') as stream:
                files[str(path.relative_to(root))] = hashlib.file_digest(stream, 'sha256').hexdigest()
    return files


def interruption(folder, genesis, point):
    def load(name):
        return post.load(folder/(name+'.json'))

    history, before, fault = load('history'), load('before'), load('interruption')
    healthy, restored = load('healthy'), load('restored')
    require(history[:4] == load('pids') and len(set(history)) == len(history) == 5
            and history[3] == fault['pid'] and fault['exit'] == -9, 'wrong interrupted process')
    require(len(before['ids']) == len(set(before['ids'])) == len(before['samples']) == 4
            and before['samples'][0][2] == point
            and all(s[2]['sink'] == genesis and s[2]['blue'] == 0 and s[1] is False for s in before['samples'][1:]),
            'expected one donor and three fresh receivers')
    require(before['ids'][3] == fault['peer'] == restored['prior'] and before['ids'][:3] == healthy['peers']
            and healthy['peers']+[restored['peer']] == load('roster') and len(set(load('roster'))) == 4
            and len(healthy['samples']) == 3 and all(s[1:] == [True, point, True] for s in healthy['samples']),
            'failure propagated beyond the interrupted receiver')
    first = read(folder/'logs/node-4-3.log', private=True)
    require(b'IBD started with peer' in first and b'completed successfully' not in first, 'wrong interruption phase')
    return fault['observed'][-1]


def check_recovery(control, repaired, offline, target):
    """A restarted receiver that catches up only after reconnection is a different test."""
    require(canonical(control) == canonical(repaired) and uint(control[0]) and 0 < control[0] < target['virtual']
            and control[1] != target['sink'], 'different or terminal interruption point')
    require(uint(offline[0]) and canonical(offline[1:]) == canonical([True, target, True]),
            'receiver did not recover the selected point offline')


def verify(session, checkpoint, digest, original_restart, original_sync, control, cold,
           repeated, build, source, node, cli):
    baseline = post.compare(session, checkpoint, digest, original_restart, original_sync)
    anchor, end, points, bodies, inputs = post.reference(session, checkpoint, digest)
    proof, point = anchor['accepted'], end['row']
    candidate = binaries(build)
    pin = identity(candidate, source, node, cli)
    previous = post.load(control/'run.json')
    original = post.load(original_sync/'run.json')
    require(previous['build']['commit'] != source and previous['mode'] == 'sync'
            and post.load(control/'original.json') == post.load(original_sync/'original.json'), 'wrong control')
    for folder in (control, cold, repeated):
        profile, stopped = (post.load(folder/name) for name in ('run.json', 'stopped.json'))
        require(all(canonical(profile[k]) == canonical(original[k])
                    for k in ('genesis', 'origin', 'profile', 'clock', 'signers', 'heartbeat'))
                and stopped['clockUnchanged'] is stopped['originalUnchanged'] is True
                and canonical(stopped['exits']) == canonical([0]*4) and stopped['issues'] == [],
                'changed profile, source or incomplete shutdown')
    cut = interruption(control, proof['genesis'], point)
    stalled = post.load(control/'restored.json')['sample'][2]
    require(cut == [stalled['virtual'], stalled['sink']], 'control recovered a different point')
    sightings = []
    for path in sorted(control.glob('live-3-*.json')):
        row = post.load(path)
        if row['blocks']['end'].get('transactions') != point['transactions']:
            continue
        require(row['dag']['sink'] == cut[1] and row['info']['isSynced'] is False and len(row['peers']) == 1
                and row['blocks']['end'] == dict(blue=point['blue'], chain=False, headerOnly=False,
                                               transactions=point['transactions']), 'control did not retain the body')
        sightings.append(int(path.stem.split('-')[-1]))
    require(len(sightings) >= 2 and sightings[-1] > sightings[0], 'missing live control observations')
    retry = interruption(repeated, proof['genesis'], point)
    check_recovery(cut, retry, post.load(repeated/'offline.json'), point)
    restart_log = read(repeated/'logs/node-4-4.log', private=True)
    wake = restart_log.find(b're-evaluating persisted body tips')
    require(0 <= wake < restart_log.find(b'P2P Connected') and b'IBD started' not in restart_log,
            'incomplete offline startup or second IBD')
    copies = post.load(cold/'original.json')
    require(len(copies) == 4 and post.load(repeated/'original.json') == post.load(control/'original.json'),
            'different source inventories')
    for i, expected in enumerate(copies, 1):
        db = control/f'node-{i}/db'
        require(db.resolve(strict=True) == db and expected and inventory(db) == expected,
                'cold receiver did not use the stopped DB')
    for folder in (cold, repeated):
        profile = post.load(folder/'run.json')
        mode = 'restart' if folder == cold else 'sync'
        require(profile['mode'] == mode and profile['build'] == candidate, 'unexpected recovery binary or mode')
        roster = post.load(folder/'before.json')['ids'] if folder == cold else post.load(folder/'roster.json')
        require(len(roster) == len(set(roster)) == 4, 'duplicate recovered observer')
        for i, peer in enumerate(roster, 1):
            if folder == cold:
                log = read(folder/f'logs/node-{i}.log', private=True)
                require(b'P2P Connected' not in log and b'IBD started' not in log, 'cold copy had a peer')
            data = post.load(folder/f'snapshot-{i}.json')
            require(data['peer'] == peer and data['mark'][1:] == [True, point, True], 'changed selected point')
            blocks = post.check_blocks(data['blocks'], proof, points, bodies)
            post.check_chain(data['chain'], points, blocks)
            state = post.financial_state(data['state'], end, proof['claim'], inputs)
            opening = post.load(folder/f'opening-{i}.json')
            require(post.sha(canonical(dict(blocks=blocks, state=state))) == baseline['snapshotSha256']
                    and post.committed(opening, proof, bodies, point) == baseline['final']
                    and post.sha(canonical(opening)) == baseline['openingSha256'], 'changed Final or accounting')
    return dict(candidate=pin, prior=previous['build']['commit'], interruptedBlue=stalled['blue'],
                interruptedVirtualDaa=cut[0], controlObservedNs=sightings[-1]-sightings[0],
                claim=proof['claim'], recovered=point, matchedPerTrial=4, offline=True,
                publicFinalVerified=False, signingAuthorized=False, resumeAuthorized=False)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('session', 'checkpoint', 'original_restart', 'original_sync', 'control', 'cold', 'repeated', 'build'):
        parser.add_argument(name, type=Path)
    for name in ('digest', 'source', 'node', 'cli'):
        parser.add_argument('--'+name, required=True)
    print(canonical(verify(**vars(parser.parse_args()))).decode())
