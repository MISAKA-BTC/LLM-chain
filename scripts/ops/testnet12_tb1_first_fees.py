"""Offline accounting for a single initial paid Job through the selected Final.

Receipts and four historical UTXO observations bind the original allocations.
The result is not a current UTXO set or a count of source requests.
"""
import argparse
from collections import Counter
import json
from pathlib import Path

from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_edge_worker.paid_observer import GROUPS, fee_check, same
from testnet12_tb1_edge_worker.paid_supervisor import budget
from testnet12_tb1_first_checkpoint import progress, sha
from testnet12_tb1_first_receipt import ORDER
from testnet12_tb1_job_funds import f, inspect, retained_inputs
from testnet12_tb1_post_final import final_clocks, reference


# Key is (stage, wire tag). MOE2REF1 has a different payer at G14 and Final.
LABELS = {
    'EXEC': ['registrationAndProgram.0', 'registrationAndProgram.1',
             'panelPayeeDirections.0', 'panelPayeeDirections.1', 'panelPayeeDirections.2'],
    'Original': ['original.0', 'original.1', 'original.2', 'supplierPublication.0'],
    'PANEL': ['model.providerCloseBlue'],
    'G14': ['selectedReplayAndResponsibility.0', 'selectedReplayAndResponsibility.1',
            'selectedReplayAndResponsibility.2'],
    'Final': ['final.0', 'final.1', 'final.2'],
}


def calculate(groups, grants, limits):
    """Input membership and paid wire groups must already be pinned to one selected path."""
    require(set(groups) == set(ORDER) and len(grants) == 21, 'incomplete fee inventory')
    worker = limits['job36NonResponseCarrierFeePerInput']
    provider = limits['maxProviderCloseFeeEach']
    require(uint(worker) and uint(provider) and worker > 0 and provider > 0, 'invalid fee limits')
    consumed, txids, totals, by_stage = set(), set(), dict(worker=0, provider=0), {}
    for stage in ORDER:
        group = 'provider' if stage == 'PANEL' else 'worker'
        labels = {label if group == 'provider' else 'owner6.'+label: tag
                  for label, tag in zip(LABELS[stage], GROUPS[stage], strict=True)}
        require(len(groups[stage]) == len(labels), 'missing or extra fee input')
        by_stage[stage] = 0
        for tx in groups[stage]:
            tid = tx['verboseData']['transactionId']
            require(digest64(tid) and tid not in txids, 'repeated or invalid fee transaction')
            txids.add(tid)
            item, = tx['inputs']
            key = f.point(item['previousOutpoint'])
            require(key not in consumed and key in grants, 'unknown or reused outpoint')
            consumed.add(key)
            grant = grants[key]
            label = grant['label']
            require(label in labels and bytes.fromhex(tx['payload']).startswith(labels.pop(label).encode()),
                    'wrong fee stage or wire tag')
            fee_check(tx, grant)
            change, = tx['outputs']
            amount = grant['output']['value'] - change['value']
            require(amount <= (provider if group == 'provider' else worker), 'carrier exceeds payer limit')
            by_stage[stage] += amount
            totals[group] += amount
        require(not labels, 'unspent mandatory allocation')
    unused = Counter(g['purpose'] for k, g in grants.items() if k not in consumed)
    require(unused == {'award': 3, 'supplierResponse': 2} and len(consumed) == 16,
            'unexpected remaining allocation')
    # The two dedicated genesis-input fees belong to setup only. The ordinary
    # worker and provider envelopes are separate (paid_supervisor.Supervisor).
    require(0 < totals['worker'] <= 18*worker and 0 < totals['provider'] <= provider,
            'paid fee budget exceeded')
    return dict(stageSompi=by_stage, feeSompi=totals, totalSompi=sum(totals.values()),
                inputsUsed=len(consumed), outsidePaidGroups=unused)


def reconcile(record, summary):
    """Cross-check an independently supplied supervisor record, without inferring requests."""
    observed = summary['observation']
    require(summary['genesis'] == record['genesis'] and summary['firstObservationComplete'] is True
            and observed['selected'] == record['selected'] and observed['firstReceipt']['claim'] == record['claim']
            and same(observed['fees'], record['feeSompi']) and uint(observed['requests'])
            and observed['requests'] <= 3, 'different supervisor record or budget')
    return dict(record, requests=observed['requests'], supervisorMatched=True)


def allocation(root, anchor):
    proof = anchor['accepted']

    def read(name):
        key = 'runtime/'+name
        file = root/key
        require(file.resolve(strict=True) == file, 'indirect accounting input')
        raw = progress.read(file, private=True)
        require(sha(raw) == anchor['inputs'][key], 'changed fee input')
        return progress.decode(raw)

    paid = read('approved-paid-plan.json')
    budget(paid)
    job, = paid['jobs']
    plan = read('setup-wallet/plan.json')
    report = read('setup-wallet/confirmed.json')
    require(same(job['slot'], 0) and plan['identity']['sourceCommit'] == anchor['source']
            and report['status'] == 'CONFIRMED' and all(report[k] is False for k in f.SAFE)
            and report['confirmed']['genesis'] == proof['genesis'] == paid['genesis']
            and report['confirmed']['block'] == report['block'] and digest64(report['block']),
            'foreign or unconfirmed original allocation')
    inputs = retained_inputs(job, plan, report, proof['accepted']['JointReady']['acceptingDaa'])
    inputs['protected'].update(f.point(x['outpoint']) for x in (plan['root'], report['remaining']))
    funding = inspect(job, **inputs)
    terms = {x['label']: x for x in inputs['terms']}
    entries = {f.point(r['outpoint']): r['utxoEntry'] for r in inputs['views'][0]}
    grants = {}
    for row in inputs['outputs']:
        k = f.point(row)
        term, utxo = terms[row['label']], entries[k]
        grants[k] = dict(point=dict(transactionId=k[0], index=k[1]), label=row['label'],
                         output=dict(value=utxo['amount'], scriptPublicKey=utxo['scriptPublicKey']),
                         purpose=row['purpose'], fee_cap=term['feeCapSompi'])
    return paid, funding, grants, entries


def audit(root, checkpoint, digest):
    anchor, _, _, bodies, _ = reference(root, checkpoint, digest)
    proof = anchor['accepted']
    paid, funding, grants, _ = allocation(root, anchor)
    groups = {}
    for stage in ORDER:
        body = bodies[proof['accepted'][stage]['parent']]
        tags = tuple(t.encode() for t in GROUPS[stage])
        groups[stage] = [tx for tx in body['transactions'][1:] if bytes.fromhex(tx['payload']).startswith(tags)]
    result = calculate(groups, grants, paid['feeLimits'])
    return dict(result, **final_clocks(proof, bodies), checkpoint=digest, genesis=proof['genesis'],
                claim=proof['claim'], selected=anchor['selected'], funding=funding, historicalOnly=True,
                settlementVerified=False, signingAuthorized=False, requests=None)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('session', type=Path)
    parser.add_argument('checkpoint', type=Path)
    parser.add_argument('--sha256', required=True)
    parser.add_argument('--match-supervisor', action='store_true')
    args = parser.parse_args()
    record = audit(args.session, args.checkpoint, args.sha256)
    if args.match_supervisor:
        result = args.session/'runtime/paid-parent-result.json'
        require(result.resolve(strict=True) == result, 'indirect supervisor record')
        record = reconcile(record, progress.decode(progress.read(result, private=True)))
    print(json.dumps(record, indent=2))
