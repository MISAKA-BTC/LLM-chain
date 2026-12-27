"""Fresh isolated G1 only. Never consume or complete an existing paired mandate."""
from pathlib import Path
import time

import testnet12_tb1_first_inventory as inventory
import testnet12_tb1_paired_trial as shared
from testnet12_public_fence_preflight import require
from testnet12_tb1_first_runner import FirstRunner, SOURCE
from testnet12_tb1_first_setup import FirstResources
from testnet12_tb1_edge_worker.first_authority import FirstAuthority, require_first_profile
from testnet12_tb1_edge_worker.scope import ONE
from testnet12_tb1_trial_progress import document, read, private_directory


def _fresh(plan,root,commit):
    private_directory(plan.parent)
    binding = inventory.fresh(plan,root)
    original = document(plan)
    require(commit == SOURCE and binding['planSha256'] == shared.job_plan.funding.pin(original),
            'changed first opening plan')
    return original


def preflight(plan, root, build, *, release):
    require_first_profile()
    return shared._preflight(plan,root,build,release=release,fresh=_fresh)


def binding(path, root, genesis, commit):
    require(commit == SOURCE, 'foreign initial build')
    return inventory.binding(path,root,dict(genesis=genesis))


def terminal(root, result, plan, native, start):
    logs = root/'runtime'
    heartbeat = document(logs/'drive/heartbeat-exit.json')
    require(shared.same(result, document(logs/'paid-parent-result.json'))
            and result['firstObservationComplete'] is True and result['sessionComplete'] is False
            and all(result[k] is False for k in ('qualification','settlementVerified','publicReproduction'))
            and result['source'] == native['build']['sourceCommit'] == SOURCE
            and result['genesis'] == native['genesis'] and shared.same(result['verification'], plan)
            and result['started'] == start <= result['finished'] <= time.monotonic() < start+7200
            and shared.same(result['heartbeat'], heartbeat)
            and shared.same(result['lifetime'],shared.lifetime(root,result,heartbeat,ONE))
            and shared.sha256(read(root/'paid-worker-runtime/stopped.json',private=True)).hexdigest()
                == result['workerStopSha256'], 'changed first result or shutdown')


def run_reviewed(plan: Path, root: Path, build: Path, *, review, release, assets, base, extra_base, stop_paths=()):
    runner = FirstRunner(review)
    return shared._run(plan,root,build,release=release,assets=assets,
                       new_authority=lambda:FirstAuthority(plan,root,review),
                       heartbeat=runner.heartbeat,runner=runner,base=base,extra_base=extra_base,
                       stop_paths=stop_paths,initial=True)
