"""Reconcile the 21 original fee outpoints at a pinned MSKPDW09 (legacy MSKPDV09) first Final.

Historical, pre-award evidence only. Reads saved replies, never a live node.
"""
import argparse
import json
from pathlib import Path

import testnet12_tb1_job_funds as funds
import testnet12_tb1_post_final as post
from testnet12_public_fence_preflight import require, uint

same = funds.c.same


def allocations(session, checkpoint, digest):
    """Authenticate the original four views and the exact five accepted batches."""
    summary = funds.first_at_checkpoint(session, checkpoint, digest)
    anchor, end, points, _, spent = post.reference(session, checkpoint, digest)
    require(summary['slot'] == 0 and summary['selected'] == end['row']['sink'], 'not the first Final')
    def pinned(name):
        data = post.read(session/name, private=True)
        require(post.sha(data) == anchor['inputs'][name], 'changed original input')
        return post.decode(data)

    job, = pinned('runtime/approved-paid-plan.json')['jobs']
    plan = pinned('runtime/setup-wallet/plan.json')
    report = pinned('runtime/setup-wallet/confirmed.json')
    rows = funds.retained_inputs(job, plan, report, end['row']['daa'])
    funds.inspect(job, **rows)
    def key(outpoint):
        txid, index = funds.f.point(outpoint)
        return f'{txid}:{index}'

    expected = {key(o): o['label'] for o in rows['outputs']}
    original = {key(o['outpoint']): o['utxoEntry'] for o in rows['views'][0]}
    # Stage transaction order is not authoritative. Compare each entire input set.
    owner = f"owner{job['producer']}."
    groups = {
        'EXEC': {'registrationAndProgram', 'panelPayeeDirections'},
        'Original': {'original', 'supplierPublication'},
        'PANEL': {funds.c.provider.CLOSE[0]},
        'G14': {'selectedReplayAndResponsibility'},
        'Final': {'final'},
    }
    by_sink = {p['sink']: p['blue'] for p in points}
    for stage, purposes in groups.items():
        parent = anchor['accepted']['accepted'][stage]['parent']
        block = pinned(f"runtime/drive/body-{by_sink[parent]}.json")
        actual = [i for tx in block['details'] for i in tx['inputs']]
        wanted = {key(o) for o in rows['outputs'] if o['purpose'] in purposes}
        require(wanted and len(actual) == len(wanted) and set(actual) == wanted, 'wrong fee source at '+stage)
    unused = {owner+'award.'+str(i) for i in range(3)} | {owner+'supplierResponse.'+str(i) for i in range(2)}
    require(len(spent) == 16 and spent <= expected.keys()
            and {expected[k] for k in expected.keys()-spent} == unused, 'changed first-Job fee allocation')
    return anchor['accepted']['genesis'], end['row'], expected, original, spent


def compare(point, labels, original, spent, peers, samples):
    require(len(peers) == len(set(peers)) == len(samples) == 4 and all(type(p) is str and p for p in peers),
            'need four distinct observers')
    require(len(original) == 21 and original.keys() == labels.keys() and len(spent) == 16 and spent <= labels.keys(),
            'incomplete fee set')
    for peer, sample in zip(peers, samples, strict=True):
        epoch, synced, at, stable = sample['mark']
        require(sample['peer'] == peer and uint(epoch) and type(synced) is bool and stable is True and same(point, at),
                'different observer or unstable selection')
        reads = sample['reads']
        require(reads['available'] is True and reads['sink'] == point['sink'] and same(reads['virtualDaa'], point['virtual'])
                and reads['reserveBalances'] == [], 'unavailable or moved fee observation')
        rows = {r['outpoint']: r for r in reads['outpoints']}
        require(len(rows) == len(reads['outpoints']) and rows.keys() == original.keys(), 'missing, repeated or foreign outpoint')
        for k, coin in original.items():
            expected = dict(outpoint=k, present=False, amount=0, scriptHex='', scriptVersion=0, blockDaaScore=0, isCoinbase=False)
            if k not in spent:
                script = coin['scriptPublicKey']
                require(script.startswith('0000'), 'unexpected original script version')
                expected.update(present=True, amount=coin['amount'], blockDaaScore=coin['blockDaaScore'],
                                isCoinbase=coin['isCoinbase'], scriptHex=script[4:])
            require(same(rows[k], expected), 'changed first-Job input '+labels[k])
    unspent = {labels[k]: original[k]['amount'] for k in original.keys()-spent}
    return dict(selected=point['sink'], daa=point['daa'], blue=point['blue'], observers=4,
                spentInputCount=len(spent), unspent=unspent, unspentSompi=sum(unspent.values()),
                historicalOnly=True, signingAuthorized=False, publicFinalVerified=False, qualification=False)


def verify(session, checkpoint, digest, capture):
    genesis, point, labels, original, spent = allocations(session, checkpoint, digest)
    run = post.load(capture/'run.json')
    stopped = post.load(capture/'stopped.json')
    require(run['mode'] == 'restart' and run['genesis'] == genesis
            and same(run['signers'], 0) and run['heartbeat'] is False and len(run['ports']) == 4
            and stopped['originalUnchanged'] is True and stopped['clockUnchanged'] is True
            and same(stopped['exits'], [0]*4) and stopped['issues'] == [], 'unclosed or changed capture')
    before = post.load(capture/'before.json')
    samples = [post.load(capture/f'funding-{i}.json') for i in range(1, 5)]
    require(same(before['samples'], [s['mark'] for s in samples]), 'initial observation changed')
    return dict(compare(point, labels, original, spent, before['ids'], samples), genesis=genesis,
                checkpoint=digest, source=run['build']['commit'])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('session', 'checkpoint', 'capture'):
        parser.add_argument(name, type=Path)
    parser.add_argument('--sha256', required=True)
    args = parser.parse_args()
    print(json.dumps(verify(args.session, args.checkpoint, args.sha256, args.capture), sort_keys=True))
