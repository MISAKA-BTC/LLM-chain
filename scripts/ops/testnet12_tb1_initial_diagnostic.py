"""Prepare or start one immutable accelerated G1 diagnosis in an empty local directory.

Use RETRY_SCOPE=isolated-first-award-v1 and PYTHONPATH=scripts/ops:scripts/drills.
Run prepare first. Run start with the reviewed opening digest. The isolated
operator never resumes a failed start, or grants permission for another Job.
"""
import argparse
from hashlib import sha256
import os
from pathlib import Path
import subprocess
import time

import tb1_session
from tb1_short_plan import ENTRY
from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_worker import first_authority as authority, paired_candidate as pin
from testnet12_tb1_edge_worker.scope import AWARD
from testnet12_tb1_first_runner import DRIVER
from testnet12_tb1_first_trial import preflight, run_reviewed
from testnet12_tb1_paired_metal import pinned
from testnet12_tb1_paired_trial import calendar, canonical, document, inputs, issue_once, local, opening_material
from testnet12_tb1_short_candidate import verify

REPO = Path(__file__).resolve().parents[2]
BASE, EXTRA = 47100, 48100
CALENDAR = 'ff3fd7de74c7d41b6197d9446f0330a0da38309c5834a33bbd1f110331083fcc'


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def revision():
    def git(*args):
        return subprocess.check_output(['git', *args], cwd=REPO)
    require(not git('status', '--porcelain') and git('rev-parse', pin.COMMIT+'^{tree}').decode().strip() == pin.TREE
            and sha256(git('show', pin.COMMIT+':Cargo.lock')).hexdigest() == pin.LOCK,
            'different native source or uncommitted operator')
    return git('rev-parse', 'HEAD').decode().strip()


def inventory():
    ops, drills = REPO/'scripts/ops', REPO/'scripts/drills'
    paths = authority.review_paths() | set(ops.glob('testnet12_tb1_*.py'))
    paths.update(ops/name for name in ('t13_recovery_latency.py', 't13_initial_readback.py',
                                        't13_initial_job_readback.py', 'testnet12_mad2_payments.py'))
    paths.update(drills/name for name in ('tb1_session.py', 'devnet_suites.py', 'tb1_short_plan.py', 'mac_paid_devnet_genesis.py',
                                           'testnet12_lifecycle_preflight.py', 'devnet_network_parity.py'))
    return {str(p): digest(p) for p in sorted(paths)}


def ledger(name, root, build, files, operator):
    binary = build['outputs'][local.NODE]['sha256']
    data = tb1_session.create(name, pin.COMMIT, binary)
    profile = dict(scope=AWARD, DB=str(root), genesis=None, native=pin.COMMIT, tree=pin.TREE,
                   network='devnet-1', public=False, accelerated=True, maxSpeed=100, qualification=False,
                   nodes=8, model='SmolLM2-1.7B', jobs=1, paid=[1], maxRequests=3, sourceTurns=True,
                   limits=[3000,7200,45,5554025], binaries=build['outputs'], release=pin.RELEASE,
                   calendar=CALENDAR, assets=inputs.PINS, pythonRevision=operator,
                   sourceFiles=sha256(canonical(files)).hexdigest())
    data['profile'] = canonical(profile).decode()
    for row in data['cases'] + data['tb1']:
        criterion = row.get('criterion') or '、'.join(f'{k}={v}' for k,v in row['expected'].items())
        row['plan'] = (f"{ENTRY[row['id']]}。隔離8台、MSKPDW09、初代1 Jobの加速診断。"
                       "初回復旧からJoint Ready、EXEC、Original、PANEL、G14、Finalを選択枝と原期限で照合。"
                       f"{criterion}。{row['id']}/ に証跡を対応付け、未観測は理由と再開条件を残す。"
                       "実時間の合格へ加算しない。")
    return data


def run(out, build, assets, approval):
    authority.require_first_profile()
    require(__debug__ and os.geteuid() != 0 and os.getenv('RETRY_SCOPE') == AWARD
            and out.is_absolute() and out.parent.resolve(strict=True) == out.parent
            and not out.is_relative_to(REPO) and not out.is_relative_to(build)
            and not build.is_relative_to(out), 'expected dedicated private staging')
    root, plan = out/'network', out/'plan.json'
    require(not os.path.lexists(root) and not os.path.lexists(out/'first-start.json')
            and not any(os.path.lexists(p/'STOP') for p in (out, out.parent, out.parent.parent, build, REPO)),
            'used directory or stop requested')
    operator = revision()
    pinned()
    local.space(out.parent)
    result = verify(build, assets, out.parent)
    artifacts = local.binaries(build)
    files = inventory()
    data = ledger(out.name, root, artifacts, files, operator)
    require(calendar()[2] == CALENDAR, 'unexpected isolated schedule')
    opening = opening_material(data, artifacts, pin.RELEASE, CALENDAR, BASE, EXTRA)
    review = dict(driver=str(DRIVER), files=files, root=str(root), openingSha256=sha256(canonical(opening)).hexdigest())
    if approval is None:
        out.mkdir(mode=0o700)
        issue_once(out/'candidate.json', result)
        issue_once(plan, data)
        issue_once(out/'review.json', review)
    else:
        require(out.resolve(strict=True) == out and digest(out/'review.json') == approval
                and document(out/'review.json') == review and document(plan) == data,
                'changed reviewed opening or session')
    report = tb1_session.audit(plan, ready=True)
    require(len(report['groups']['NOT_RUN']) == 46 and len(report['tb1']['NOT_RUN']) == 6,
            'expected an ungraded diagnostic session')
    preflight(plan, root, build, release=pin.RELEASE)
    if approval is None:
        issue_once(out/'ready.json', report)
        return dict(ready=True, review=digest(out/'review.json'), session=out.name, started=False)
    require(document(out/'ready.json') == report and not os.path.lexists(out/'driver.exit')
            and revision() == operator and inventory() == files, 'changed sources or used observation')
    print('starting isolated G1', out.name, time.time(), flush=True)
    return run_reviewed(plan, root, build, review=review, release=pin.RELEASE, assets=assets,
                        base=BASE, extra_base=EXTRA, stop_paths=(out.parent, out.parent.parent, REPO))


if __name__ == '__main__':
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=('prepare', 'start'))
    for name in ('out','build','artifact','tokenizer','base','frame'):
        parser.add_argument(name, type=Path)
    parser.add_argument('--review')
    args = parser.parse_args()
    require((args.action == 'start') == (args.review is not None), 'start needs a reviewed digest')
    material = inputs.Assets(args.artifact, args.tokenizer, args.build/'readers/inspect-paid-job',
                             args.base, args.frame)
    print(canonical(run(args.out, args.build, material, args.review)).decode())
