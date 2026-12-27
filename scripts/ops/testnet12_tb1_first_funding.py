"""Unsigned G1 split review. Never issue a payment, reservation, approval or launch."""
from hashlib import sha256

from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_worker import job_plan as jobs
from testnet12_tb1_edge_worker.paid_observer import same
from testnet12_tb1_edge_worker.scope import ONE, FIRST_MODE, layout
from testnet12_tb1_trial_progress import document, read
from testnet12_tb1_paired_readback import compare
from testnet12_tb1_edge_restart import inventory as split_inventory
import testnet12_tb1_paired_inputs as inputs
import testnet12_tb1_paired_inventory as inventory


def partition(plan, holders, wallets, models, workers, request):
    """The setup treasury has two payer sets. Only the G1 set is available to this Job."""
    require(layout(plan) == ONE and plan['observation'] == FIRST_MODE
            and same(plan['maximumRequestsTotal'], 3), 'not the single initial plan')
    jobs.provider.check_model_budget(plan)
    first, = plan['jobs']
    amounts = jobs.t.worker_amounts(jobs.OWNERS)
    expected_models, expected_workers = jobs.rows(plan, holders, wallets, request['payer'])
    require(same(models, expected_models) and same(workers, expected_workers), 'different setup purposes')
    chain = request['chain']
    rows = chain['requirements']
    setup = [dict(label='modelBinding', stage='modelBinding', address=holders[0]['ownerAddress'],
                  allocationTargetSompi=jobs.t.BINDING_FLOAT, feeCapSompi=jobs.t.BINDING_CAP)]
    fields = tuple(setup[0])
    setup.extend({k: row[k] for k in fields} for row in models + workers)
    require(same(rows, setup) and len(rows) == 49 and same(chain['purposes'], [r['label'] for r in rows])
            and chain['signingEnabled'] is False and chain['liveFundingConfirmed'] is False
            and same(chain['maximumSplitFeeSompi'], plan['money']['fundingSplitFeeUpperBound'])
            and same(chain['maximumAllocationSompi'], sum(r['allocationTargetSompi'] for r in rows)),
            'different unsigned treasury chain')
    labels = {label for _,_,_,label in jobs.w.labels([first])}
    active = jobs.w.worker_requirements(plan, [], wallets, {k: amounts[k] for k in labels}, holders=holders)
    require(same(active, [r for r in workers if r['owner'] == first['producer']]), 'different G1 payer set')
    close, = [m for m in models if m['stage'] == jobs.provider.CLOSE[0]]
    available = labels | {close['label']}
    held = {r['label'] for r in workers if r['owner'] != first['producer']}
    held.update(m['label'] for m in models if m['stage'] == jobs.provider.CLOSE[1])
    bootstrap = {'modelBinding'} | {m['label'] for m in models if m['stage'] not in jobs.provider.CLOSE}
    require(len(available) == len(held) == ONE.inputs and len(bootstrap) == 7
            and len(bootstrap | held | available) == 49
            and bootstrap | held | available == set(chain['purposes']), 'overlapping or absent split purposes')
    return dict(bootstrap=sorted(bootstrap), initial=sorted(available), protected=sorted(held))


def check_restart(before, report, peers, active):
    compare(before, report)
    require(same(report['peers'], peers) and same(active['peers'], peers)
            and active['verified'] == sha256(inputs.canonical(report)).hexdigest(), 'wrong restarted observers')


def check_coins(report, expected, request):
    split = report['splits']
    require(len(expected) == 175 and [r['outpoint'] for r in split] == list(expected),
            'different split outpoints')
    for row in split:
        require(row['present'] is True and row['isCoinbase'] is False
                and type(row['blockDaaScore']) is int and 0 < row['blockDaaScore'] <= report['row']['virtual']
                and type(row['scriptVersion']) is int and type(row['amount']) is int
                and expected[row['outpoint']] == (row['amount'], format(row['scriptVersion'], '04x') + row['scriptHex']),
                'different selected split coin')
    protected = {f'{tid}:{index}' for tid,index in request['protected']}
    require(len(protected) == 174 and protected < set(expected), 'different protected roots')
    point = request['root']['outpoint']
    matches = [c for c in report['coins'] if same(c['outpoint'], point)]
    require(str(point['transactionId']) + ':' + str(point['index']) not in expected
            and same(matches, [dict(request['root'], address=request['payer'])]),
            'recovery change missing, aliased or modified')


def review(root, native, wire, assets, records, approved, guard, *, funded_sha256, peers, payers):
    """Reconstruct the planned 49 outputs from the original recovery and checked public payers.

    The supervisor supplies the pinned peer order and payer addresses separately.
    No prior Job plan, successor input, or private key is read here.
    """
    source, plan = inputs.recheck_first(root, native, wire, assets, records, approved, guard)
    report = document(root/'runtime/observer-report.json')
    check_restart(document(root/'readers/observer-report.json'), report, peers, document(root/'runtime/active.json'))
    result = review_split(root, native, wire, source, guard, funded_sha256=funded_sha256, report=report, payers=payers)
    require(result['planSha256'] == jobs.funding.pin(plan), 'different first plan')
    return result


def review_split(root, native, wire, source, guard, *, funded_sha256, report, payers):
    """Check the public setup portion independently. It cannot authorize the worker."""
    guard()
    plan = inputs._derive(root,native,source,ONE)
    peers = report['peers']
    compare(document(root/'readers/observer-report.json'), report)
    cfg = document(root/'start.json')
    expected = ['devnet-1', str(root/'paid-genesis-v2.borsh'), native['manifestSha256'], str(root/'economics.json')]
    require(cfg['profile'] == expected and cfg['extra'] == ['--tb1-generation-rules', str(root/'generation.json'),
            native['tb1Generation']['inputSha256']] and cfg['build']['commit'] == jobs.provider.COMMIT
            and native['build']['sourceCommit'] == jobs.provider.COMMIT
            and same(document(root/'after.json'), native)
            and read(root/'paid-genesis-v2.borsh', private=True) == wire
            and report['initial']['genesis'] == native['genesis']
            and same(report['row'], document(root/'standby/accepted-7.json')['child']),
            'foreign isolated funding source or observers')
    holders, wallets, models, workers = inventory.rows(root, wire, native, plan, payers)
    guard()
    request = inventory.opening.review_paid(root, funded_sha256, peers, models, workers,
                                            list(jobs.OWNERS), cfg, wire, native)
    check_coins(report, split_inventory(root, funded_sha256), request)
    groups = partition(plan, holders, wallets, models, workers, request)
    guard()
    return dict(genesis=native['genesis'], sourceSha256=sha256(inputs.canonical(source)).hexdigest(), planSha256=jobs.funding.pin(plan),
                fundingSha256=jobs.funding.pin(request), purposes=groups,
                protectedRoots=len(request['protected']), signingAuthorized=False,
                launchAuthorized=False, qualification=False)
