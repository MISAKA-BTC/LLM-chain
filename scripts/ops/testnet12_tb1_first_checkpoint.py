"""Read-only first-Job receipt checkpoints. No RPC, wallet, signer or live resume.

Save stdout outside the trial, retain its SHA256 separately, and pass that digest
on recheck. The original bounded private files remain the source of the receipts.
"""
import argparse
import hashlib
from pathlib import Path
import re
import sys

from testnet12_mad2_payments import canonical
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


def recheck(root, raw, trusted_digest):
    require(sha(raw) == trusted_digest, 'checkpoint differs from independent digest')
    old = progress.decode(raw)
    require(old['version'] == VERSION and old['stage'] in STAGES, 'unsupported checkpoint')
    blue = None if old['stage'] == 'JointReady' else old['accepted']['blue']
    current = snapshot(root, old['stage'], blue)
    require(canonical(current)+b'\n' == raw, 'changed source, execution or receipt prefix')
    return current


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('session',type=Path)
    task = parser.add_mutually_exclusive_group(required=True)
    task.add_argument('--stage',choices=STAGES)
    task.add_argument('--recheck',type=Path)
    parser.add_argument('--child-blue',type=int)
    parser.add_argument('--sha256')
    args = parser.parse_args()
    if args.recheck:
        require(args.child_blue is None and re.fullmatch('[0-9a-f]{64}',args.sha256 or ''),
                'recheck needs an independent checkpoint hash')
        data = recheck(args.session, progress.read(args.recheck,private=True),args.sha256)
    else:
        require(args.sha256 is None, 'use --sha256 with --recheck')
        data = snapshot(args.session,args.stage,args.child_blue)
    sys.stdout.buffer.write(canonical(data)+b'\n')


if __name__ == '__main__':
    main()
