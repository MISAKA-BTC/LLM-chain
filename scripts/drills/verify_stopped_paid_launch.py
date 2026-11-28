"""Run Step 5 against a stopped paid trial after the live controller has released its volume lease.

Pass WORK, WORK/result.json, WORK/paid-final or its stopped.json, the market fixture
libtest binary, and an existing scratch directory on the stopped archive's volume.
The trial supplies its canonical held and earlier FPC1 originals. Older trials can
use --paid-materials HELD_FPC1 EXPIRED_FPC1. Each run
writes a new paid-launch-verification-* directory under scratch. After a collection
failure, --reuse-measurement PREVIOUS_RUN reuses its successful measured inputs.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from measure_pruned_market_fixture import paid_capture_paths
from collect_paid_launch_evidence import COURT_ACCOUNTING_TEST, check_accounting_fixture
from paid_moe3_source import publish
from palw_devnet_volume import volume_writer
from paid_profiles import PAID_FAST
from protected_claim_observation import hash64
from rfc12_acceptance_observe import sha256_file


def read(path):
    return json.loads(path.read_bytes())


def trial_inputs(path, scratch):
    path = path.resolve(strict=True)
    if path.is_file() and path.name not in ('result.json', 'stopped.json'):
        raise ValueError('expected the paid work result.json or paid-final/stopped.json')
    base = path.parent if path.is_file() else path
    trial = base if base.name == 'paid-final' else base / 'paid-final'
    stopped = trial / 'stopped.json'
    handoff = read(stopped)['handoff']
    archive, config = ((trial / handoff[key]).resolve(strict=True) for key in ('archiveDb', 'tb1Directory'))
    protected = [trial.parent, archive, config]
    for parent in archive.parents:
        if parent.name == 'db-0':
            # Reopened runs keep their original data root outside trial.parent.
            # It also owns canonical slots, signed packets and exposure journals.
            protected.append(parent.parent)
            break
    if any(scratch.is_relative_to(p) for p in protected) or scratch.stat().st_dev != archive.stat().st_dev:
        raise ValueError('scratch must be outside the paid work, archive and config on the archive volume')
    if path.is_file() and path.name == 'result.json' and base != trial:
        receipt = read(path)
        if (receipt['result'] != read(trial / 'result.json') or receipt['launch']['selectedTip'] != handoff['tip']
                or receipt['launch']['awardBlock'] != handoff['awardBlock']):
            raise ValueError('controller receipt differs from stopped handoff')
    return trial, stopped


def trial_materials(trial, stopped, settlement, explicit, growth):
    manifest = trial / 'freeprompt-originals.json'
    if manifest.is_symlink():
        raise ValueError('canonical originals manifest must belong to the paid trial')
    record = read(stopped)
    handoff = record['handoff']
    root = (trial / handoff['tb1Directory']).resolve(strict=True).parent / 'paid-freeprompt'
    if not manifest.exists():
        if handoff.get('profile') == PAID_FAST:
            raise ValueError('fast paid verification requires the original retention obligations and acceptance times')
        if root.exists() or root.is_symlink():
            raise ValueError('canonical capture directory exists but the trial lacks its originals manifest')
        if explicit is None:
            raise ValueError('trial lacks freeprompt-originals.json; supply its held and expired --paid-materials')
        return paid_capture_paths(explicit, growth), None
    raw = manifest.read_bytes()
    cut = json.loads(raw)
    if not hash64(cut['tip']) == handoff['tip'] == record['selectedTip'] == read(settlement)['selectedTip']:
        raise ValueError('canonical originals do not belong to the stopped settlement tip')
    if root.is_symlink():
        raise ValueError('canonical capture directory must belong to the stopped ledger')
    rows = cut['materials']
    if not isinstance(rows, list) or len(rows) != 2:
        raise ValueError('expected the held and earlier canonical original slots')
    paths = []
    for role, row in zip(('held', 'earlier'), rows):
        claim = hash64(row['claim'])
        slot = root / role
        path = Path(row['path'])
        marker = slot / 'claim'
        if slot.is_symlink() or marker.is_symlink() or path != slot / (claim + '.material') or marker.read_text() != claim:
            raise ValueError(f'canonical {role} original differs from the stopped ledger slot')
        if type(row['originalMtimeNs']) is not int or path.stat().st_mtime_ns != row['originalMtimeNs']:
            raise ValueError(f'canonical {role} original modification time changed')
        paths.append(path)
    paths = paid_capture_paths(paths, growth)
    if explicit is not None:
        supplied = paid_capture_paths(explicit, growth)
        if any(a.name != b.name or not a.samefile(b) for a, b in zip(supplied, paths)):
            raise ValueError('explicit originals differ from the trial manifest')
    return paths, hashlib.sha256(raw).hexdigest()


def invoke(run, stage, script, *args):
    command = [sys.executable, str(Path(__file__).resolve().with_name(script)), *map(str, args)]
    with (run / (stage + '.log')).open('xb') as log:
        code = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, check=False).returncode
    publish(run / (stage + '-exit.json'), dict(command=command, exitCode=code))
    return code


def accounting_fixture(run, binary):
    binary = binary.resolve(strict=True)
    argv = [str(binary), '--exact', COURT_ACCOUNTING_TEST, '--nocapture', '--test-threads=1']
    log = run / 'court-accounting.log'
    with log.open('xb') as stream:
        code = subprocess.run(argv, stdout=stream, stderr=subprocess.STDOUT, timeout=60).returncode
    output = log.read_text()
    marker = 'BMR1 accounting '
    rows = [json.loads(line.split(marker, 1)[1]) for line in output.splitlines() if marker in line]
    if code != 0 or 'test result: ok. 1 passed; 0 failed;' not in output or len(rows) != 1:
        raise ValueError('independent Court accounting test did not pass exactly once; see court-accounting.log')
    record = dict(test=COURT_ACCOUNTING_TEST, command=argv, exitCode=code, binarySha256=sha256_file(binary),
                  logSha256=sha256_file(log), receipt=rows[0])
    check_accounting_fixture(record)
    path = run / 'court-accounting.json'
    publish(path, record)
    return path


def verify(args):
    scratch = args.scratch.resolve(strict=True)
    trial, stopped = trial_inputs(args.source, scratch)
    run = Path(tempfile.mkdtemp(prefix='paid-launch-verification-', dir=scratch))
    print(run, flush=True)
    stage = 'inputs'
    result = dict(exitCode=1)
    try:
        # Probe the parent lease, then let each measurement own its normal volume guard.
        with volume_writer(scratch, 0):
            pass
        binary = args.binary.resolve(strict=True)
        relay, settlement = trial / 'relay.json', trial / 'settlement.json'
        for path in (relay, settlement):
            if not path.is_file():
                raise FileNotFoundError(path)
        (held, expired), manifest_digest = trial_materials(trial, stopped, settlement, args.paid_materials, args.growth_bytes)
        # Include mtimes because actual material ages determine retention eligibility.
        inputs = dict(trial=str(trial), stoppedSha256=sha256_file(stopped), binarySha256=sha256_file(binary),
                      materials=[dict(path=str(p), sha256=sha256_file(p), mtimeNs=p.stat().st_mtime_ns) for p in (held, expired)],
                      growthBytes=args.growth_bytes, timeoutSeconds=args.timeout_seconds)
        if manifest_digest is not None:
            inputs['freePromptOriginalsSha256'] = manifest_digest
        publish(run / 'inputs.json', inputs)
        stage = 'measure'
        restore = run / 'restore.json'
        if args.reuse_measurement:
            old = args.reuse_measurement.resolve(strict=True)
            prior = read(old / 'measurement.json')
            restore = Path(prior['report']).resolve(strict=True)
            if (read(old / 'inputs.json') != inputs or prior['exitCode'] != 0 or prior['sha256'] != sha256_file(restore)):
                raise ValueError('prior successful measurement or its inputs differ')
        else:
            options = ['--timeout-seconds', args.timeout_seconds] if args.timeout_seconds else []
            code = invoke(run, stage, 'measure_pruned_market_fixture.py', binary, scratch, '--fixture', 'all', '--handoff', stopped,
                          '--require-all-assets', '--require-physical-reclaim', '--paid-materials', held, expired,
                          '--growth-bytes', args.growth_bytes, *options, '--output', restore)
            if code:
                result = dict(exitCode=code, error='storage measurement failed; see measure.log and restore.json')
                return run, code
        publish(run / 'measurement.json', dict(exitCode=0, report=str(restore), sha256=sha256_file(restore)))
        options = []
        if read(stopped)['handoff'].get('profile') == PAID_FAST and not read(restore)['stopped']['stoppedSource']['courtCollections']:
            stage = 'court-accounting'
            if args.court_accounting_binary is None:
                raise ValueError('use --court-accounting-binary with the core libtest from the grouped build')
            options = ['--court-accounting', accounting_fixture(run, args.court_accounting_binary)]
        stage = 'collect'
        code = invoke(run, stage, 'collect_paid_launch_evidence.py', trial, relay, settlement, stopped, restore, run / 'summary.json', *options)
        result = dict(exitCode=code)
        if code:
            result['error'] = 'evidence collection failed; see collect.log'
        elif not (run / 'summary.json').is_file():
            raise ValueError('collector returned success without a summary')
        return run, code
    except (OSError, ValueError, KeyError, TypeError, subprocess.TimeoutExpired) as error:
        result = dict(exitCode=1, error=str(error))
        return run, 1
    except KeyboardInterrupt:
        result = dict(exitCode=130, error='interrupted')
        return run, 130
    finally:
        publish(run / 'result.json', dict(stage=stage, **result))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ('source', 'binary', 'scratch'):
        parser.add_argument(name, type=Path)
    parser.add_argument('--court-accounting-binary', type=Path, help='core libtest for the independent normal accounting fixture')
    parser.add_argument('--paid-materials', type=Path, nargs=2, metavar=('HELD_FPC1', 'EXPIRED_FPC1'))
    parser.add_argument('--growth-bytes', type=int, default=256 << 20)
    parser.add_argument('--timeout-seconds', type=int)
    parser.add_argument('--reuse-measurement', type=Path, metavar='PREVIOUS_RUN')
    args = parser.parse_args()
    if args.growth_bytes <= 0 or (args.timeout_seconds is not None and args.timeout_seconds <= 0):
        parser.error('growth and timeout must be positive')
    try:
        _, code = verify(args)
    except (OSError, ValueError, KeyError, TypeError, subprocess.TimeoutExpired) as error:
        print(json.dumps(dict(stage='inputs', error=str(error), exitCode=1)), file=sys.stderr)
        sys.exit(1)
    sys.exit(code if code >= 0 else 128 - code)
