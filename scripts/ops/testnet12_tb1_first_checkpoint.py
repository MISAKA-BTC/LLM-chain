"""Read-only first-Job receipt checkpoints. No RPC, wallet, signer or live resume.

Save stdout outside the trial, retain its SHA256 separately, and pass that digest
on recheck. The original bounded private files remain the source of the receipts.
"""
import argparse
import hashlib
from pathlib import Path
import re
import sys

from testnet12_mad2_payments import canonical, retained
from testnet12_public_fence_preflight import require, uint
from testnet12_tb1_first_receipt import ORDER, fleet, review
from testnet12_tb1_isolated_rules import generation_bytes, isolated_id

STAGES = ('JointReady', *ORDER)
VERSION = 'isolated-initial-receipts-v1'
progress = fleet.progress


def sha(raw):
    return hashlib.sha256(raw).hexdigest()


def snapshot(root, stage, child_blue=None):
    require(stage in STAGES and (child_blue is None if stage == 'JointReady' else uint(child_blue)),
            'expected a stage and its actual accepting child')
    require(root.is_absolute() and root.resolve(strict=True) == root, 'expected canonical private session')
    files = {}

    def retain(path):
        name = str(path.relative_to(root))
        require(path.resolve(strict=True) == path, 'indirect checkpoint input')
        raw = progress.read(path, private=True)
        digest = sha(raw)
        require(files.setdefault(name, digest) == digest, 'changed checkpoint input')
        return raw

    def read(path):
        return progress.decode(retain(path))

    run = root/'runtime'
    build = read(root/'start.json')
    native = read(root/'after.json')
    plan = read(run/'approved-paid-plan.json')
    topology = read(run/'paid-topology.json')
    control = read(run/'paid-parent-start.json')
    connected = read(root/'connected.json')
    observed = read(run/'observer-report.json')
    wallet = read(run/'setup-wallet/plan.json')
    report = read(run/'setup-wallet/confirmed.json')
    read(root/'plan.json')
    read(root/'trial.json')
    identity = native['genesis']
    generation = native['tb1Generation']
    require(build['build']['commit'] == native['build']['sourceCommit'] == control['source']
            and native['network'] == 'devnet-1' and native['build']['privateIntegrationConfig'] is True
            and native['shortCourtProfile'] is False and native['deferredAwardProfile'] is False
            and identity == control['genesis'] == connected['genesis'] == observed['initial']['genesis']
            == plan['genesis'] == wallet['identity']['genesis'] == generation['rules']['genesis']
            and native['consensusParamsId'] == plan['consensusParams'] == wallet['identity']['consensusParamsId']
            and native['consensusScheduleId'] == plan['consensusSchedule'] == wallet['identity']['consensusScheduleId']
            and native['manifestSha256'] == wallet['manifestSha256'] == plan['manifestSha256'] == build['profile'][2]
            and topology['profile'] == build['profile'] and len(topology['node']) == 8
            and connected['originMs'] == observed['origin'] and observed['epochs'] == [0]*8
            and plan['jobs'][0]['slot'] == 0 and plan['jobs'][0]['selectedPanelSeats'] == 1
            and len(plan['jobs']) in (1, 2) and report['planSha256'] == sha(canonical(wallet)),
            'changed execution identity or funding snapshot')
    require(sha(retain(root/'paid-genesis-v2.borsh')) == plan['manifestSha256']
            and generation_bytes(generation) == retain(root/'generation.json')
            and generation['id'] == isolated_id(generation['rules'])
            and generation['inputSha256'] == files['generation.json'] == topology['tb1Generation']['sha256'],
            'changed private genesis or original generation')
    evidence = review(root, read=read, **(dict(joint_only=True) if stage == 'JointReady'
                                         else dict(through=stage, child_blue=child_blue)))
    receipt = evidence['accepted'][stage]
    require(list(evidence['accepted']) == list(STAGES[:STAGES.index(stage)+1])
            and receipt['acceptingDaa'] == evidence['daa']
            and receipt['acceptingBlock'] == evidence.get('acceptingBlock', evidence['jointChild'])
            and observed['peers'] == read(run/'active.json')['peers'], 'incomplete receipt chain')
    for name, digest in files.items():
        require(sha(progress.read(root/name,private=True)) == digest, 'unstable checkpoint')
    return dict(version=VERSION, stage=stage, accepted=evidence,
                selected=receipt['acceptingBlock'], parent=receipt['parent'], acceptedRoot=receipt['acceptedRoot'],
                source=control['source'], binaries={k:v['sha256'] for k,v in build['build']['outputs'].items()},
                manifest=plan['manifestSha256'], params=plan['consensusParams'], schedule=plan['consensusSchedule'],
                originMs=observed['origin'], model=plan['model']['classId'], jobCount=len(plan['jobs']),
                inputs=files, scope='retained isolated receipt prefix only', qualification=False,
                signingAuthorized=False, resumeAuthorized=False, resubmitAuthorized=False)


def _check_worker(root, current):
    """Reconcile one worker prefix against the independently pinned observer inputs."""
    from testnet12_tb1_edge_worker import receipts
    stage = current['stage']
    require(stage in ORDER and current['jobCount'] == 1, 'expected one paid stage')
    pins = current['inputs']
    evidence = current['accepted']

    def read(name):
        path = root/name
        require(path.resolve(strict=True) == path, 'indirect worker input')
        return progress.read(path, private=True)

    def pinned(name):
        require(name in pins, 'outside the accepted prefix')
        raw = read(name)
        require(sha(raw) == pins[name], 'worker input differs from observer')
        return progress.decode(raw)

    plan = 'runtime/approved-paid-plan.json'
    require(pinned(plan).get('observation') == receipts.SINGLE, 'not a single Final plan')
    worker_raw = read(f'runtime/drive/first-job-{stage}.json')
    worker = progress.decode(worker_raw)
    stages = ORDER[:ORDER.index(stage)+1]
    require(worker['assignment'] == evidence['assignment'] and worker['claim'] == evidence['claim']
            and [s['stage'] for s in worker['steps']] == list(stages), 'different worker, claim or stage')
    selected = {}
    for step in worker['steps']:
        accepted = evidence['accepted'][step['stage']]
        require(step['included'] == accepted['parent'] and step['child'] == accepted['acceptingBlock']
                and step['daa'] == accepted['acceptingDaa'], 'worker differs from accepted prefix')
        selected[accepted['parent']] = accepted['acceptingBlock']
    receipts.verify(worker, lambda b: pinned(f'runtime/drive/receipts-{b}.json'),
                    body=lambda b: pinned(f'runtime/drive/body-{b}.json'),
                    genesis=evidence['genesis'], plan_sha=pins[plan], selected=selected)
    return sha(worker_raw)


BUNDLE = 'isolated-single-job-stage-v1'


def stage_record(root, stage, child_blue=None):
    # Do not infer a child from inclusion Blue + 1, or require a later Job.
    current = snapshot(root, stage, child_blue)
    require(current['jobCount'] == 1, 'not a single Job')
    worker_sha = None if stage == 'JointReady' else _check_worker(root, current)
    return dict(version=BUNDLE, workerSha256=worker_sha, checkpoint=current)


def save_stage(root, stage, child_blue, output):
    require(output.is_absolute() and output.parent.resolve(strict=True) == output.parent
            and not output.is_relative_to(root), 'save outside the trial')
    record = stage_record(root, stage, child_blue)
    raw = canonical(record) + b'\n'
    retained(output, raw)
    return dict(stage=stage, sha256=sha(raw), signingAuthorized=False, qualification=False)


def replay_stage(root, raw, trusted_digest, expected):
    require(sha(raw) == trusted_digest, 'checkpoint differs from independent digest')
    record = progress.decode(raw)
    require(record['version'] == BUNDLE and record['checkpoint']['stage'] == expected
            and expected in STAGES, 'different stage or checkpoint version')
    blue = None if expected == 'JointReady' else record['checkpoint']['accepted']['blue']
    current = stage_record(root, expected, blue)
    require(canonical(current) + b'\n' == raw, 'changed worker, execution or receipt prefix')
    return current['checkpoint']


def recheck(root, raw, trusted_digest, *, check_worker=False):
    require(sha(raw) == trusted_digest, 'checkpoint differs from independent digest')
    old = progress.decode(raw)
    require(old['version'] == VERSION and old['stage'] in STAGES, 'unsupported checkpoint')
    blue = None if old['stage'] == 'JointReady' else old['accepted']['blue']
    current = snapshot(root, old['stage'], blue)
    require(canonical(current)+b'\n' == raw, 'changed source, execution or receipt prefix')
    if check_worker:
        _check_worker(root, current)
    return current


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('session',type=Path)
    task = parser.add_mutually_exclusive_group(required=True)
    task.add_argument('--stage',choices=STAGES)
    task.add_argument('--recheck',type=Path)
    parser.add_argument('--child-blue',type=int)
    parser.add_argument('--sha256')
    parser.add_argument('--check-worker', action='store_true',
                        help='also reconcile this single paid stage against its saved worker file')
    parser.add_argument('--save', type=Path, help='persist a single-Job stage outside the session')
    parser.add_argument('--expect-stage', choices=STAGES, help='recheck a saved single-Job stage and worker')
    args = parser.parse_args()
    if args.recheck:
        require(args.child_blue is None and re.fullmatch('[0-9a-f]{64}',args.sha256 or ''),
                'recheck needs an independent checkpoint hash')
        require(args.save is None and not (args.expect_stage and args.check_worker), 'ambiguous verification')
        raw = progress.read(args.recheck, private=True)
        data = (replay_stage(args.session, raw, args.sha256, args.expect_stage) if args.expect_stage
                else recheck(args.session, raw, args.sha256, check_worker=args.check_worker))
    else:
        require(args.sha256 is None and not args.check_worker, 'use --sha256 and --check-worker with --recheck')
        require(args.expect_stage is None, 'use --expect-stage with --recheck')
        data = (save_stage(args.session, args.stage, args.child_blue, args.save) if args.save
                else snapshot(args.session, args.stage, args.child_blue))
    sys.stdout.buffer.write(canonical(data)+b'\n')


if __name__ == '__main__':
    main()
