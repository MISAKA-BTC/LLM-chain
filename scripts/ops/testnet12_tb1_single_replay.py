"""Read-only first Job inspection from a stopped, pre-dispatch G1 snapshot.

Only call with trusted local snapshots and independently recorded digests.
No driver import, node startup, signing, submission or reusable authority export.
"""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import tempfile
import time

from testnet12_public_fence_preflight import require, digest64
from testnet12_tb1_trial_local import LISTENERS
from testnet12_tb1_edge_worker import first_window, job_plan, worker_connection as wc
from testnet12_tb1_edge_worker.paid_observer import parse, same
from testnet12_tb1_edge_worker.scope import ONE

w = wc.w


def read(path):
    return parse(path.read_bytes())


def spec(path):
    return dict(path=str(path), sha256=sha256(path.read_bytes()).hexdigest())


def inspect(root, tools, genesis, node_sha, cli_sha, report_pin):
    root = root.resolve(strict=True)
    tools = tools.resolve(strict=True)
    logs = root/'runtime'
    require(__debug__ and digest64(genesis)
            and read(logs/'stopped.json') == dict(exits=[0]*8, issues=[])
            and read(root/'paid-worker-runtime/stopped.json')['started'] == 0,
            'expected a stopped eight-peer snapshot before worker dispatch')
    native = read(root/'after.json')
    top = read(logs/'paid-topology.json')
    profile = top['profile']
    peers = read(logs/'active.json')['peers']
    origin = read(root/'connected.json')['originMs']
    observed = read(logs/'observer-report.json')
    require(native['genesis'] == genesis == observed['initial']['genesis']
            and observed['origin'] == origin and native['manifestSha256'] == profile[2]
            and profile[2] == spec(Path(profile[1]))['sha256']
            and len(set(peers)) == len(peers) == len(top['node']) == 8,
            'snapshot identity mismatch')
    joint = read(logs/'drive/generation-1-joint.json')
    point = joint['selected']
    view = read(logs/'drive'/f"view-{point['blue']}.json")
    proposal = read(root/'funded-plan.json')['proposal']
    require(same(view['row'], point) and joint['genesis'] == genesis and joint['peers'] == peers
            and first_window.initial(native, view['view'], proposal, point)
            == point['parent'] == joint['joint']['block'], 'wrong Joint Ready checkpoint')
    source = read(root/'job-inputs/two-fresh-job-inputs.json')
    source['jobs'] = source['jobs'][:1]
    plan, _, _ = job_plan.derive(native, source, Path(profile[3]).read_bytes(),
                                first_window=True, single_final=True)
    original = read(logs/'approved-paid-plan.json')
    require(first_window.enabled(original) and original['jobs'][:1] == plan['jobs']
            and original['roles']['originalWindowBounds']['generation0'] == plan['jobs'][0]['watchWindow']
            and all(same(original[k], v) for k,v in plan.items() if k not in ('observation','jobs','roles')),
            'first Job differs from the retained plan')
    treasury = read(logs/'setup-wallet/plan.json')
    report = read(logs/'setup-wallet/confirmed.json')
    wc._checkpoint(treasury, report, report_pin)
    require(treasury['identity']['genesis'] == genesis and treasury['peers'] == peers, 'foreign treasury')
    node = spec(tools/'misaka-rfc12-private-node')
    cli = spec(tools/'misaka')
    require(node['sha256'] == node_sha and cli['sha256'] == cli_sha, 'binary pin mismatch')
    for member in top['node']:
        argv = member['argv']
        ports = [int(next(a.rsplit(':',1)[1] for a in argv if a.startswith('--'+key+'=')))
                 for key in LISTENERS]
        member['ports'] = wc.worker_ports(argv, ports)
    with tempfile.TemporaryDirectory() as scratch:
        temp = Path(scratch).resolve()
        topology = temp/'topology.json'
        topology.write_bytes(w.encode(top))
        base = wc.launch_identity(dict(genesis=genesis, sourceCommit=native['build']['sourceCommit'],
            nodeBinary=node, workerBinary=cli, clock=dict(mode='accelerated', command=str(root/'run/clock')),
            topology=spec(topology), releaseProfileSha256=spec(Path(profile[3]))['sha256'],
            tb1Generation=top['tb1Generation'], workers=[], sourceProducer=0,
            sourceDirectory=str(root/'claim-worker-launch/producer-requests')), native, profile, origin)
        assignment = view['view']['currentGeneration']['assignment']
        check_workers(root, temp, base, top, assignment, plan, treasury, report, peers)
    return dict(scope='offline-first-final-v1', genesis=genesis, selected=point['sink'],
                daa=point['daa'], blue=point['blue'], planSha256=sha256(w.encode(plan)).hexdigest(),
                workers=ONE.workers, provider=1, jobs=1, signaturesCreated=0, transactionsSubmitted=0,
                finalVerified=False, resumeAuthorized=False)


def check_workers(root, temp, base, top, assignment, plan, treasury, report, peers):
    folder = root/'miner-worker-preparation'
    series = read(folder/'paid-series.json')
    job = series['assignments'][0]
    require(job['assignment'] == assignment and job['shared_exec'] is False, 'wrong EXEC assignment')
    path = temp/'series.json'
    path.write_bytes(w.encode(dict(series, assignments=[job])))
    miner = read(folder/'miner-worker.json')
    require(miner['manifest'] == spec(folder/'paid-series.json') and miner['modelIds'][0] == job_plan.SMOL,
            'stale miner manifest')
    workers = base['workers']
    workers.append(dict(miner, manifest=spec(path), modelIds=miner['modelIds'][:1]))
    reg = read(folder/job['request'])
    directory = root/'panel-worker-preparation/job-0'
    labels = ['replay-'+a['actor'] for a in read(folder/job['panel_signers'])]+['final','award']
    for label in labels:
        request = directory/(label+'-request.json')
        op = read(request)['operation']
        replay = op['stage'] == 'replay'
        workers.append(dict(command='follow-paid-claim',
            node=op['responsibility']['bond']['index'] if replay else 0,
            assignment=w.launch.job_selector(assignment), outputPacket=str(directory/(label+'-paid.json')),
            watchUntilDaa=reg['deadline_exclusive'] if replay else reg['quote']['deadline']+1, request=spec(request)))
    checks = []
    end = time.monotonic()+300
    pin,nodes,_,argv,awards,_ = w.launch.prepare_isolated_job(base, plan, authority_inspections=checks,
        preparation_deadline=end, inspection_workers=2)
    require(pin['genesis'] == plan['genesis'] and nodes == top['node'] and awards == {5}
            and len(checks) == len(argv) == ONE.workers and pin['awardSource']['peer'] == peers[0],
            'wrong worker set or producer')
    w.life.check_award_source(pin['awardSource'], single_final=True)
    rows = w.unique(treasury['chain']['requirements'],'label')
    outs = w.unique(report['confirmed']['outputs'],'label')
    bindings = {}
    for auth,stage,index,label in w.labels(plan['jobs']):
        row = rows[label]
        seat = auth['supplier'] if stage == 'supplierResponse' else auth['producer']
        payer = (root/f'node-{1+seat%4}/keys/bond-{seat}-owner.seed'
                 if stage in w.MINER or stage == 'supplierResponse' else root/f'paid-workers-{seat}/fee-payer.seed')
        bindings[wc.funding.point(outs[label])] = (0,stage,index,row['feeCapSompi'],row['allocationTargetSompi'],str(payer))
    require(len(bindings) == ONE.fees and sum(v[4] for v in bindings.values()) == ONE.amount(plan['money']),
            'missing or duplicate first Job inputs')
    w.life.check_supplier_fees(workers[0], plan, bindings)
    for worker,check in zip(workers[1:],checks[1:],strict=True):
        w.life.check_follower_fees(worker,check,bindings)
    provider = read(directory.parent/'provider/close-authority.json')
    grant = provider['entries'][0]
    close = temp/'close.json'
    require(grant['assignment'] == assignment and grant['watch_until_daa'] == plan['jobs'][0]['watchWindow']['panelReleaseDaa']
            and wc.funding.point(read(Path(grant['funding']))['point']) == wc.funding.point(outs['model.providerCloseBlue']),
            'wrong first PANEL grant')
    close.write_bytes(w.encode(dict(provider, entries=[grant])))
    entry = dict(label='panel-provider-close', kind='panel_provider', path=str(close))
    manifest = temp/'provider.json'
    manifest.write_bytes(w.encode(dict(network='devnet-1',genesis=plan['genesis'],inputs=[entry])))
    prefix = list(map(str,argv[0][:-5]))
    env = dict(PATH=os.defpath, HOME=str(temp), RUST_MIN_STACK='67108864', RAYON_NUM_THREADS='2')
    result = parse(w.launch._preflight_output(wc.runtime.provider_inspection(prefix,manifest),
                                             60,end,cwd=temp,env=env))
    require(same(result,dict(scope='offline_paid_inputs', network='devnet-1', genesis=plan['genesis'],
            inputs=[dict(label=entry['label'],path=str(close),ok=True,error=None)],ok=True,
            signaturesCreated=0,transactionsSubmitted=0)), 'provider inspection failed')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('root','tools','genesis','node_sha','cli_sha','report_pin'):
        parser.add_argument(name, type=Path if name in ('root','tools') else str)
    print(json.dumps(inspect(**vars(parser.parse_args())), sort_keys=True))
