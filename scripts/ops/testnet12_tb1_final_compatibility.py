"""Verify an isolated candidate against a separately pinned pre-upgrade Final.

Read only. Never reassign the original receipt to the candidate. This drill
checks recovery of existing obligations, not admission under a new lease.
"""
import argparse
from pathlib import Path
import re

import testnet12_tb1_post_final as post
from testnet12_mad2_payments import canonical
from testnet12_public_fence_preflight import require
from testnet12_tb1_continuous_setup import read
from testnet12_tb1_first_checkpoint import sha
from testnet12_tb1_trial_local import binaries, NODE


def identity(build, source, node, cli):
    require(re.fullmatch('[0-9a-f]{40}', source) and build['commit'] == source
            and all(re.fullmatch('[0-9a-f]{64}', pin) for pin in (node, cli))
            and set(build['outputs']) == {NODE, 'misaka'}, 'wrong candidate source or outputs')
    for name, pin in ((NODE, node), ('misaka', cli)):
        artifact = build['outputs'][name]
        require(artifact['embedded'] is True and artifact['sha256'] == pin, 'unverified candidate artifact')
    return dict(source=source, binaries={NODE: node, 'misaka': cli})


def same_session(origin, observed, original_build, candidate_build):
    require(canonical(origin['build']) == canonical(original_build)
            and canonical(observed['build']) == canonical(candidate_build)
            and all(canonical(origin[k]) == canonical(observed[k]) for k in
                    ('clock', 'genesis', 'origin', 'profile', 'heartbeat', 'signers', 'mode')),
            'changed original or candidate build, profile or clock')


def verify(session, checkpoint, digest, original_restart, original_sync,
           restart, sync, build, source, node, cli):
    baseline = post.compare(session, checkpoint, digest, original_restart, original_sync)
    anchor, end, points, bodies, inputs = post.reference(session, checkpoint, digest)
    proof = anchor['accepted']
    candidate = binaries(build)
    pin = identity(candidate, source, node, cli)
    require(source != anchor['source'] and node != anchor['binaries'][NODE], 'expected a different candidate')
    observer = dict(pin, accepted=proof, originMs=anchor['originMs'], manifest=anchor['manifest'], inputs=anchor['inputs'])
    count = 0
    for mode, folder, original in (('restart', restart, original_restart), ('sync', sync, original_sync)):
        same_session(post.load(original/'run.json'), post.load(folder/'run.json'),
                     post.load(folder/'original-build.json'), candidate)
        require(read(original/'original.json', private=True) == read(folder/'original.json', private=True),
                'different source DB inventory')
        for i, data in post.observations(folder, mode, observer, end):
            blocks = post.check_blocks(data['blocks'], proof, points, bodies)
            post.check_chain(data['chain'], points, blocks)
            state = post.financial_state(data['state'], end, proof['claim'], inputs)
            require(sha(canonical(dict(blocks=blocks, state=state))) == baseline['snapshotSha256'],
                    'changed blocks, obligations or balances')
            opening = post.load(folder/f'opening-{i}.json')
            receipt = post.committed(opening, proof, bodies, end['row'])
            require(receipt == baseline['final'] and sha(canonical(opening)) == baseline['openingSha256'],
                    'different Final, work or vesting clock')
            count += 1
    return dict(scope='isolated legacy Final recovery only', checkpointSha256=digest,
                originalSource=anchor['source'], candidate=pin, observations=count, baseline=baseline,
                newLeaseAdmissionVerified=False, publicFinalVerified=False,
                signingAuthorized=False, resumeAuthorized=False, resubmitAuthorized=False)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('session', 'checkpoint', 'original_restart', 'original_sync', 'restart', 'sync', 'build'):
        parser.add_argument(name, type=Path)
    for name in ('digest', 'source', 'node', 'cli'):
        parser.add_argument('--'+name, required=True)
    print(canonical(verify(**vars(parser.parse_args()))).decode())
