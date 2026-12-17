"""Read-only settlement recheck of a pinned, closed two-Job isolated verdict.

Supply the SHA256 of the original controller verdict from the run record.
Reads only data files under the nominated session. No node or worker is run.
The original controller remains responsible for closure, ROLE and timing.
"""
import argparse
import hashlib
import json
from pathlib import Path
from types import SimpleNamespace

from testnet12_dag_parallel import distinct
from testnet12_session_verdict import require, require_uninterrupted, stopped_settlements


def recheck_miner_inputs(workers, pins):
    from testnet12_dag_miner import stopped_miners
    replay = stopped_miners(workers)
    inputs = {str(workers / name): sha for name, sha in replay['inputs'].items()}
    require('replayedPair' in replay and inputs and all(pins.get(path) == sha for path, sha in inputs.items()),
            'changed miner inputs')
    return replay['attempts'], inputs


def recheck(session, verdict_path, expected_sha256):
    require(session.is_absolute() and session.resolve(strict=True) == session, 'indirect session')
    require_uninterrupted(session)
    hashes = {}

    def load(path, expected=None):
        require(path.is_file() and path.resolve(strict=True) == path, 'missing or indirect receipt')
        with path.open('rb') as stream:
            raw = stream.read((16 << 20) + 1)
        require(len(raw) <= 16 << 20, 'oversized receipt')
        actual = hashlib.sha256(raw).hexdigest()
        require(expected == actual, 'receipt differs from original digest')
        hashes[str(path)] = actual
        return json.loads(raw, object_pairs_hook=distinct)

    verdict = load(verdict_path, expected_sha256)
    require(verdict['verified'] is True and type(verdict['processCode']) is int and verdict['processCode'] == 0
            and verdict['publicQualification'] is False and verdict['settlement'] == 'PAIR_RECEIPTS_MATCHED'
            and verdict['scope'] == 'ISOLATED_PAIR_AND_LIVE_ROLE_ONLY', 'no verified isolated settlement')
    pins = verdict['inputs']
    completed_paths = [Path(k) for k in pins if Path(k).name == 'completed.json']
    require(len(completed_paths) == 1 and completed_paths[0].parent.parent == session,
            'missing or ambiguous session runtime')
    runtime = completed_paths[0].parent
    workers = runtime / 'ordinary-workers'

    def read(path):
        require(path.is_relative_to(runtime), 'receipt outside runtime')
        return load(path, pins.get(str(path)))

    def digest(path):
        # The original controller pins the launch manifest. Its miner entry
        # in turn binds the paid series, which older verdicts do not list.
        if str(path) not in hashes:
            read(path)
        return hashes[str(path)]

    completed = read(runtime / 'completed.json')
    award_path = workers / 'award-report.json'
    report = read(award_path)
    require(completed['sourceCommit'] == verdict['sourceCommit']
            and completed['genesis'] == verdict['genesis'] == report['evidence']['genesis']
            and completed['awardReport'] == dict(path=str(award_path), sha256=digest(award_path))
            and [report['evidence'][k]['claim'] for k in ('first', 'second')] == verdict['pair']['claims'],
            'awards differ from the recorded pair')
    attempts = ()
    if 'workerWindow' in report['timingProfile']:
        attempts, miner_inputs = recheck_miner_inputs(workers, pins)
        hashes.update(miner_inputs)
    control = SimpleNamespace(SESSION=session, REQUIRED_SETTLEMENT_POLICY='two-job-v1', read=read, digest=digest)
    status, files = stopped_settlements(control, workers, completed, report, attempts=attempts)
    require(status == 'PAIR_RECEIPTS_MATCHED', 'settlement not observed')
    series = session / 'miner-worker-preparation/paid-series.json'
    series_hash = read(workers / 'reward-observations/start.json')['seriesSha256']
    require(series in files and pins.get(str(series), series_hash) == series_hash, 'different authorized series')
    hashes[str(series)] = series_hash
    require_uninterrupted(session)
    return dict(scope='STOPPED_SETTLEMENT_RECHECK_ONLY', publicQualification=False, settlement=status,
                genesis=verdict['genesis'], sourceCommit=verdict['sourceCommit'], claims=verdict['pair']['claims'],
                inputs=hashes)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('session', type=Path)
    parser.add_argument('verdict', type=Path)
    parser.add_argument('sha256')
    args = parser.parse_args()
    print(json.dumps(recheck(args.session, args.verdict, args.sha256), sort_keys=True))
