"""Monotonic observation bounds for the isolated G1 driver. Run before startup.

These are receipt publication times on this host. Neither the private consensus
clock nor a DAA conversion measures elapsed time. No polling of nodes or keys.
"""
import argparse
import json
import time
from pathlib import Path

from testnet12_public_fence_preflight import require
from testnet12_tb1_first_checkpoint import ORDER, sha, recheck
from testnet12_tb1_trial_progress import read, decode
from t13_initial_readback import accepted_transaction, snapshot

DRIVE = 'runtime/drive/'
FILES = {
    'Recovery': 'initial/recovery-receipt.json',
    'Keys': 'initial/submitted-and-confirmed.json',
    'JointReady': DRIVE + 'generation-1-joint.json',
    **{s: DRIVE + f'first-job-{s}.json' for s in ORDER},
}


def interval(start, end):
    """Conservative interval between the first and last file publications."""
    a, b = start
    c, d = end
    require(all(type(t) is int and t >= 0 for t in (a,b,c,d))
            and a <= b <= d and a <= c <= d, 'invalid monotonic observation')
    return {'lowerMs': max(c-b, 0)//1_000_000, 'upperMs': (d-a+999_999)//1_000_000}


def observe(root, ended, emit, *, now=time.monotonic_ns, pause=time.sleep):
    start = lower = now()
    require(not root.exists() and not ended.exists(), 'start observer before the new drive')
    entries = {}
    emit(dict(event='armed', startNs=lower))
    while len(entries) < len(FILES):
        stopped = ended.exists()
        for stage, path in FILES.items():
            if stage in entries:
                continue
            before = now()
            try:
                raw = read(root/path, private=True)
                doc = decode(raw)
            except (ValueError, UnicodeError):
                # The driver creates an exclusive file before the first write.
                # Keep the old lower bound until a complete record is readable.
                if stopped:
                    raise
                break
            except FileNotFoundError:
                lower = before
                break
            upper = now()
            # Validate complete records. Original files are published once.
            if stage == 'Recovery':
                accepted_transaction(doc)
            if stage in ORDER:
                require([s['stage'] for s in doc['steps']] == list(ORDER[:ORDER.index(stage)+1]),
                        'wrong first Job stage')
            row = dict(stage=stage, boundsNs=[lower,upper], sha256=sha(raw))
            entries[stage] = row
            emit(row)
            # Multiple stages can appear in the same polling interval.
        if stopped or len(entries) == len(FILES):
            break
        require(now()-start <= 7500*10**9,
                'observation limit')
        pause(.25)
    return entries


def report(root, ledger, entries, receipts):
    require(list(entries) == list(FILES)[:len(entries)], 'not a receipt prefix')
    result = dict(observed=list(entries), publicMeasurement=False, qualification=False,
                  basis='local monotonic file visibility', verifiedThrough=None, elapsed={})
    if not entries:
        return result
    def original(stage):
        raw = read(root/FILES[stage], private=True)
        require(sha(raw) == entries[stage]['sha256'], 'receipt changed after observation')
        return decode(raw)
    first = original('Recovery')
    accepted_transaction(first)
    selected = first['accepted']['selected']
    result.update(verifiedThrough='Recovery', recoveryBlue=selected['blue'], recoveryDaa=selected['daa'])
    if 'Keys' not in entries or not (root/'runtime/observer-report.json').is_file():
        return result
    original('Keys')
    restart = snapshot(root, ledger)
    require(restart['keys'] == 4 and restart['acceptances'] == 5
            and restart['inputs'][FILES['Recovery']] == entries['Recovery']['sha256'], 'different initial recovery')
    auth = decode(read(root/'initial/recovery-audited.json', private=True))['view']['initialRecovery']
    require(auth['authorizationBlock'] == selected['parent'], 'wrong authorization block')
    result.update(verifiedThrough='Keys', genesis=restart['genesis'], source=restart['source'])
    previous = 'Recovery'
    claim = None
    for stage in list(entries)[1:]:
        if stage != 'Keys':
            original(stage)
            raw = read(receipts/(stage+'.json'), private=True)
            digest = read(receipts/(stage+'.sha256'), private=True).decode().strip()
            check = recheck(root, raw, digest, check_worker=stage in ORDER)
            proof = check['accepted']
            require(check['stage'] == stage and check['source'] == restart['source']
                    and proof['genesis'] == restart['genesis'] and proof['assignment'] == auth['assignment']
                    and proof['blue'] > selected['blue'] and proof['daa'] >= selected['daa'],
                    'different receipt history')
            if proof.get('claim') is not None:
                require(claim in (None, proof['claim']), 'changed claim')
                claim = proof['claim']
            if stage == 'Final':
                require(claim is not None and proof['claim'] == claim, 'missing Final claim')
                result.update(claim=claim, finalBlue=proof['blue'], finalDaa=proof['daa'])
        result['elapsed'][stage] = dict(
            fromRecovery=interval(entries['Recovery']['boundsNs'],entries[stage]['boundsNs']),
            fromPrevious=interval(entries[previous]['boundsNs'],entries[stage]['boundsNs']))
        previous = result['verifiedThrough'] = stage
    return result


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('root', 'ledger', 'receipts'):
        parser.add_argument(key, type=Path)
    args = parser.parse_args()
    out = args.ledger.parent
    with (out/'latency.jsonl').open('x') as log:
        rows = observe(args.root, out/'driver.exit', lambda r: print(json.dumps(r), file=log, flush=True))
    # Checkpoints are emitted by the separate read-only history observer.
    # Wait only for completion of its last observation after driver shutdown.
    if len(rows) > 2:
        deadline = time.monotonic()+120
        while not (args.receipts/(list(rows)[-1]+'.sha256')).is_file() and time.monotonic()<deadline:
            time.sleep(1)
    print(json.dumps(report(args.root, args.ledger, rows, args.receipts), indent=2))
