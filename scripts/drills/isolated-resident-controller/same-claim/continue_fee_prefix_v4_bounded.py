#!/opt/homebrew/bin/python3
"""Root-only finite continuation of the original cohort6 fee plan.

Runs the reviewed coordinator one round at a time. It never prepares a new
funding plan or resumes an incomplete intent. The blue forecast is conditional
on native packing and does not confer native admission or alter a deadline.
"""
from pathlib import Path
from contextlib import ExitStack, contextmanager
import fcntl, hashlib, json, math, subprocess, sys, time

ROOT = Path('/Users/wata/Downloads/palw-testnet-work')
E = ROOT / 'rdc-same-claim-settlement-20261210'
PLAN = E / 'continuation-cohort6-physical-fees-v7-01.plan.json'
CONFIG = E / 'continuation-replacement-config-v6-01.json'
OUT = E / 'continuation-cohort6-fees-v4-bounded-01'
PHYSICAL = E / 'continuation-cohort6-physical-fees-v4-01.json'
PINS = {
    'ordinary_fee_coordinator_v4.py': '3d38825044a1ad128dd629807080c21ecd8a108ec2ebc13f45d17913413e9b6f',
    'advance_same_claim_workers_locks_v9.py': 'de26009d496b56076d970d58d8ea1305bd09e08148e419b06e752e72d2929845',
    'prepare_native_worker_scope_locks_v6.py': 'f5cb7f28d6b8a8c0cedde234b3c8c904fd4647a30624ea5ed7ab0ec7e64bc61e',
    PLAN.name: '5a5acf14e8830461fc4da29d275461709c1c84fd4a1ca74bf13f48e00aed9ee9',
    CONFIG.name: '45bcc19049f455d5f57f6dbef0b2173c16370ff54a04ebd893281158b2cca328',
}

def ref(path):
    return {'path': str(path), 'sha256': hashlib.sha256(path.read_bytes()).hexdigest()}

def save(path, value):
    with path.open('x') as handle:
        json.dump(value, handle, indent=2); handle.write('\n')
    return ref(path)

def check_pins():
    for name, digest in PINS.items():
        assert ref(E / name)['sha256'] == digest, name

@contextmanager
def native_locks():
    with ExitStack() as stack:
        for lock in (ROOT / 'mac-devnet-2b67d21d6/target/.palw-native-validation.lock',
                     ROOT / 't12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/fleet.lock'):
            handle = stack.enter_context(lock.open('a+'))
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield

def run(label, argv, locked=False):
    log = OUT / (label + '.log')
    start = time.monotonic()
    with ExitStack() as stack:
        if locked:
            stack.enter_context(native_locks())
        with log.open('xb') as handle:
            result = subprocess.run(argv, stdout=handle, stderr=subprocess.STDOUT)
    receipt = save(OUT / (label + '-exit.json'), {'argv': argv, 'exit': result.returncode,
        'seconds': round(time.monotonic() - start, 2), 'log': ref(log)})
    if result.returncode:
        raise RuntimeError(f'{label} stopped; retain every partial intent: {receipt}')
    return receipt

def main():
    assert __debug__ and sys.platform == 'darwin' and sys.version_info >= (3, 11)
    check_pins()
    assert not OUT.exists() and not PHYSICAL.exists()
    sys.path.insert(0, str(E))
    import ordinary_fee_coordinator_v4 as fee
    plan = json.loads(PLAN.read_text()); plan['_ref'] = ref(PLAN)
    assert plan['beforeBlue'] == 5750 and plan['beforeDaa'] == 2957
    assert plan['maximumTransactions'] == 65 and plan['physicalCoinCount'] == 61
    assert plan['maximumTotalOrdinarySendFeesSompi'] == 16250000
    state = fee.progress(plan)
    assert len(state['accepted']) == 11 and len(state['leaves']) == 10
    assert json.loads(Path(state['accepted'][-1]['path']).read_text())['verifiedFourNodes'] is True
    context = fee.CohortContext(CONFIG)
    fee.check_plan(plan, context)
    runtime, runtime_context = fee.runtime(context, plan['runtimeHelper'])
    OUT.mkdir(mode=0o700)
    save(OUT / 'intent.json', {'schema': 'root-original-fee-prefix-continuation-v1',
        'pins': [ref(E / name) for name in PINS], 'acceptedPrefix': state['accepted'],
        'maximumAdditionalRounds': 16, 'oneRoundPerChildProcess': True,
        'remainingReplacementOperations': 22, 'feesMustFinishByBlue': 5670,
        'forecastAssumesAtMostThreePrimaryPerBlock': True, 'packingGuaranteed': False,
        'noDaaConversion': True, 'noAutomaticResigningOrRetry': True})
    base = [sys.executable, '-B', str(E / 'ordinary_fee_coordinator_v4.py'),
            '--cohort-config', str(CONFIG)]
    start = time.monotonic()
    for ordinal in range(16):
        check_pins()
        assert time.monotonic() - start < 7200, 'finite root wall budget exhausted'
        state = fee.progress(plan)
        actions = fee.next_actions(plan, state)
        if not actions:
            break
        assert all(action['kind'] == 'split' for action in actions)
        remaining = [group['count'] - sum(leaf['action'].get('group') == group['id']
            and leaf['action']['kind'] == 'split' for leaf in state['leaves']) for group in plan['groups']]
        assert all(type(count) is int and 0 <= count <= 16 for count in remaining)
        last = json.loads(Path(state['accepted'][-1]['path']).read_text())
        with native_locks():
            held = fee.held(context, runtime, runtime_context, empty=True)
            assert held['checkpoint'] == last['after'], 'outside clock/head drift since the accepted prefix'
            assert all(not node['pendingTransactions'] for node in held['nodes'])
            held_ref = save(OUT / f'held-{ordinal:02d}.json', held)
        minimum = sum(2 + math.ceil(sum(count > step for count in remaining) / 3)
                      for step in range(max(remaining)))
        projection = {'after': last['after'], 'freshHeld': held_ref, 'remainingLeaves': remaining,
            'conditionalMinimumFeeChildren': minimum,
            'conditionalFeeFinishBlue': last['after']['blue'] + minimum,
            'feesMustFinishByBlue': 5670, 'packingGuaranteed': False}
        save(OUT / f'projection-{ordinal:02d}.json', projection)
        assert projection['conditionalFeeFinishBlue'] <= 5670, 'hold before another unsigned round: replacement reserve no longer fits this forecast'
        audit = E / f'continuation-cohort6-fees-v4-bounded-01-round-{ordinal:02d}'
        assert not audit.exists()
        run(f'round-{ordinal:02d}', base + ['execute', '--plan', str(PLAN),
            '--plan-sha256', PINS[PLAN.name], '--rounds', '1', '--pacing-mode', 'workers',
            '--pacing-helper', str(E / 'advance_same_claim_workers_locks_v9.py'),
            '--pacing-helper-sha256', PINS['advance_same_claim_workers_locks_v9.py'],
            '--scope-helper', str(E / 'prepare_native_worker_scope_locks_v6.py'),
            '--scope-helper-sha256', PINS['prepare_native_worker_scope_locks_v6.py'],
            '--out', str(audit), '--execute'])
        done = json.loads((audit / 'completed.json').read_text())
        assert done['plan'] == plan['_ref'] and len(done['accepted']) == 1
        after = fee.progress(plan)
        assert after['accepted'][:-1] == state['accepted']
        assert len(after['leaves']) == len(state['leaves']) + len(actions)
        latest = json.loads(Path(after['accepted'][-1]['path']).read_text())
        print(json.dumps({'round': ordinal, 'accepted': after['accepted'][-1],
            'physicalLeaves': len(after['leaves']), 'blue': latest['after']['blue'],
            'daa': latest['after']['daa']}), flush=True)
    state = fee.progress(plan)
    assert len(state['leaves']) == 61 and not fee.next_actions(plan, state)
    run('physical', base + ['physical', '--plan', str(PLAN), '--plan-sha256', PINS[PLAN.name],
                           '--out', str(PHYSICAL)], locked=True)
    save(OUT / 'completed.json', {'schema': 'root-original-fee-prefix-completed-v1',
        'physical': ref(PHYSICAL), 'accepted': state['accepted'], 'physicalLeaves': 61,
        'newPlanPrepared': False, 'deadlinesChanged': False, 'replacementCompleted': False})
    print(json.dumps({'status': 'PASS', 'physical': ref(PHYSICAL),
                      'completed': ref(OUT / 'completed.json')}), flush=True)

if __name__ == '__main__':
    main()
