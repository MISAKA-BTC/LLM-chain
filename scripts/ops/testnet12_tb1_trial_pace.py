"""Read-only pace estimates for the isolated 316 DAA exercise.

Use original local, unmoved request files. File mtimes measure driver progress
only. They never authorize a signature, change a deadline or certify a handover.
"""
import argparse
import json
from pathlib import Path

from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_trial_fleet import check_generation_clock
from testnet12_tb1_trial_progress import document


def measure(plan, requests, sample, seconds):
    proposal = plan['proposal']
    origin = proposal['validFromDaa']
    role = proposal['rounds']['ROLE']
    require(uint(origin) and proposal['serviceFromDaa'] == origin + 16
            and proposal['serviceUntilExclusive'] == role['deadlineExclusiveDaa'] == origin + 316
            and role['releaseFromDaa'] == origin + 284 and plan['successors'] >= 6,
            'expected the isolated 316 DAA schedule')
    view, point = sample['view'], sample['row']
    current = view['currentGeneration']
    n = current['generation']
    require(view['network'] == 'devnet-1' and view['timingInput'] == 'verified_plan'
            and view['initialRecovery']['state'] == 'authorized' and uint(n) and 1 <= n <= 7
            and current['roleDeadlineExclusiveDaa'] == origin + n * 316,
            'different generation or authority')
    check_generation_clock(point, view)
    successor = current.get('successor')
    if successor:
        require(successor['serviceFromDaa'] == origin + n * 316
                and successor['serviceUntilExclusive'] == origin + (n + 1) * 316,
                'different successor interval')
    require(uint(seconds) and seconds > 0 and len(requests) >= 2, 'missing drive window or observations')
    first, started = requests[0]
    last, ended = requests[-1]
    require(point == last, 'snapshot not bound to the measured parent')
    seen = {first['sink']}
    for (a, t), (b, u) in zip(requests, requests[1:]):
        require(digest64(a['sink']) and digest64(b['sink']) and b['parent'] == a['sink']
                and b['sink'] not in seen and uint(a['blue']) and uint(b['blue']) and b['blue'] > a['blue']
                and uint(a['daa']) and uint(b['daa']) and b['daa'] == a['virtual']
                and a['daa'] <= b['daa'] and t < u, 'changed branch, clock or file order')
        seen.add(b['sink'])
    delta = last['daa'] - first['daa']
    require(delta > 0, 'no DAA progress')
    elapsed = ended - started
    def forecast(target):
        remaining = max(0, target - last['daa'])
        estimate = (remaining * elapsed + delta * 10**9 - 1) // (delta * 10**9)
        return dict(daa=target, remainingDaa=remaining, estimatedSecondsFromSample=estimate,
                    exceedsDriverBudgetAtObservedRate=elapsed + estimate * 10**9 > seconds * 10**9)
    # A window opening alone is never a receipt. The G6 ROLE result, G7
    # key(s), accepting child and the independent audit must still be checked.
    return dict(diagnosticOnly=True, generation=n, stage=current['stage'],
                successorKeys=successor['keysRegistered'] if successor else None,
                blue=last['blue'], daa=last['daa'], observedEdges=len(requests)-1,
                elapsedSeconds=elapsed // 10**9, observedDaa=delta, driverSeconds=seconds,
                sixthRoleOpens=forecast(origin + 6 * 316 - 32),
                seventhServiceFrom=forecast(origin + 6 * 316))


def inspect(root, seconds):
    drive = root / 'runtime' / 'drive'
    path = max(drive.glob('view-*.json'), key=lambda f: int(f.stem.split('-')[1]))
    sample = document(path)
    require(path.name == f"view-{sample['row']['blue']}.json", 'changed snapshot name')
    # Follow the selected lineage backwards, ignoring unrelated or later
    # request files. A snapshot may precede the next request by several seconds.
    before = sample['row']
    rows = [(before, path.stat().st_mtime_ns)]
    anchor = document(root / 'standby' / 'accepted-7.json')['child']
    require(digest64(anchor['sink']) and uint(anchor['blue']) and anchor['virtual'] == 154,
            'unexpected starting point')
    seen = set()
    while before['sink'] != anchor['sink']:
        require(uint(before['blue']) and before['blue'] > anchor['blue'] and before['sink'] not in seen,
                'orphaned or cyclic selected edge')
        seen.add(before['sink'])
        parent = before['parent']
        require(digest64(parent), 'invalid parent')
        path = drive / f'request-{parent}.json'
        before = document(path)['before']
        require(before['sink'] == parent and uint(before['blue']) and before['blue'] < rows[-1][0]['blue'],
                'missing or changed selected edge')
        rows.append((before, path.stat().st_mtime_ns))
    require(before == anchor, 'unexpected starting point')
    return measure(document(root / 'plan.json'), rows[::-1], sample, seconds)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root', type=Path)
    parser.add_argument('--driver-seconds', required=True, type=int)
    args = parser.parse_args()
    print(json.dumps(inspect(args.root, args.driver_seconds), sort_keys=True))
