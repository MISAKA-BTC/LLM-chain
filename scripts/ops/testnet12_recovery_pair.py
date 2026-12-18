"""Bind a stopped ordinary DB and its seat overlay. No restore or service operation."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import stat
import subprocess

import testnet12_ordinary_launcher as launch
import testnet12_stopped_db_backup as cold
from testnet12_offline_db_migration import verify_tree
from testnet12_public_fence_preflight import unique_object

require = cold.require
LEDGER = Path('/run/misaka-palw/host-ledger-v1')


def sha(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def tree(path):
    """No symlinks, special files or mutable hard links to external data."""
    rows = {}

    def visit(p):
        st = p.lstat()
        row = [st.st_mode, st.st_uid, st.st_gid]
        if stat.S_ISDIR(st.st_mode):
            for child in p.iterdir():
                visit(child)
        else:
            require(stat.S_ISREG(st.st_mode) and st.st_nlink == 1, 'unexpected overlay entry')
            row.extend([st.st_size, sha(p)])
        rows[p.relative_to(path).as_posix()] = row
    visit(path)
    return hashlib.sha256(json.dumps(rows, sort_keys=True).encode()).hexdigest()


def line(path):
    raw = path.read_bytes()
    require(raw.endswith(b'\n') and raw.count(b'\n') == 1, 'invalid overlay record')
    return raw[:-1].decode()


def verify(unit, db, seat, manifest, *, expected=None, check_restored=False, source=launch.ORIGINAL, integrated=False):
    """Initial reading requires the original, still stopped seat. Rechecks use its independent pair digest."""
    require(type(integrated) is bool and (not integrated or
            (source == launch.CANDIDATE and expected is None and not check_restored)), 'wrong installed check')
    require(not check_restored or expected is not None, 'restoration needs independent pair pin')
    require(unit in launch.TEMPLATES and unit in cold.UNITS, 'wrong unit')
    for p in (db, seat):
        require(p.is_absolute() and p.resolve(strict=True) == p and p.is_dir()
                and not p.is_relative_to(cold.DB), 'indirect or live DB path')
    require(not seat.is_relative_to(db) and not db.is_relative_to(seat), 'overlapping backups')
    require({p.name for p in db.iterdir()} == {'datadir', 'files.json', 'verified.json'}, 'unexpected backup layout')
    for name in ('files.json', 'verified.json'):
        st = (db/name).lstat()
        require(stat.S_ISREG(st.st_mode) and st.st_nlink == 1, 'indirect DB record')
    require(source in (launch.ORIGINAL, launch.CANDIDATE), 'unsupported recovery source')
    if source == launch.CANDIDATE:
        import testnet12_mad2_unit as service
        unit_sha, launcher_sha = service.PINS[unit]
        launcher = launch.NEW/'start-candidate'
    else:
        launcher_sha = launch.TEMPLATES[unit]
        launcher = launch.OLD/'start-candidate'
    overlay = tree(seat)
    if source == launch.CANDIDATE:
        require(sha(seat/'unit.conf') == unit_sha, 'wrong ordinary unit')
    epoch = line(seat/'stopped-since')
    boot = line(seat/'boot-sha256')
    require(line(seat/'seat-overlay-verified') == unit and re.fullmatch('[1-9][0-9]*', epoch)
            and re.fullmatch('[0-9a-f]{64}', boot) and int(boot, 16), 'invalid stopped seat')
    require((seat/'network').is_dir() and not (seat/'network/datadir').exists()
            and (seat/'seat-differences').read_bytes() == b'' and (seat/'unit.conf').stat().st_size
            and line(seat/'launcher.path') == str(launcher)
            and sha(seat/'launcher') == launcher_sha, 'different seat or launcher')
    ledger = line(seat/'ledger-state')
    host = seat/'host-ledger'
    if ledger == 'present':
        require({p.name for p in host.iterdir()} == {'host-ledger-v1', 'host-ledger-v1.lock'}
                and all(p.is_file() for p in host.iterdir()), 'incomplete host ledger')
    else:
        require(ledger == 'absent' and unit == launch.RELAY and not host.exists(), 'missing host ledger')
    raw = (db/'files.json').read_bytes()
    require(hashlib.sha256(raw).hexdigest() == manifest, 'different DB manifest')
    files = json.loads(raw, object_pairs_hook=unique_object)
    record = json.loads((db/'verified.json').read_bytes(), object_pairs_hook=unique_object)
    require(record['unit'] == unit and record['source'] == str(cold.DB) and record['databaseOnly'] is True
            and record['deploymentAuthorized'] is False and record['manifestSha256'] == manifest
            and record['stoppedSince'] == epoch and record['bootSha256'] == boot, 'different stop or service')
    result = dict(unit=unit, bootSha256=boot, stoppedSince=epoch, manifestSha256=manifest,
                  receiptSha256=sha(db/'verified.json'), overlaySha256=overlay, ledger=ledger,
                  sourceCommit=source, deploymentAuthorized=False, restored=False)
    pin = hashlib.sha256(json.dumps(result, sort_keys=True).encode()).hexdigest()
    if expected is not None:
        require(pin == expected, 'different recovery pair')
    if expected is None or check_restored:
        state = cold.stopped(unit, cold.DB)
        if source == launch.CANDIDATE:
            unit_state = service.observe(unit, integrated=integrated)
            require(unit_state['pid'] == 0, 'running service')
            launch.check_file(launcher, launcher_sha)
        if not check_restored:
            require(state['bootSha256'] == boot and state['InactiveEnterTimestampMonotonic'] == epoch,
                    'service left original stop')
        config = (seat/'unit.conf').read_bytes()
        if integrated:
            override = service.ordinary.ROOT / (unit + '.d') / service.OVERRIDE
            config += f"\n# {override}\n".encode() + service.BODY
        require(subprocess.check_output(['systemctl', 'cat', unit]) == config,
                'unit drift')
        diff = subprocess.check_output(['rsync', '-aHAXnci', '--numeric-ids', '--delete', '--exclude=/datadir',
                                        '--exclude=/datadir.*', '--exclude=/logs', str(cold.DB.parent)+'/',
                                        str(seat/'network')+'/'])
        require(not diff, 'seat drift')
        live = LEDGER
        if ledger == 'present':
            for p in host.iterdir():
                require(sha(live.parent/p.name) == sha(p), 'host ledger drift')
        else:
            require(not live.exists() and not live.is_symlink(), 'host ledger appeared')
    copies = cold.inventory(db/'datadir')
    require(all(s.st_nlink == 1 for s in copies.values()), 'shared DB inode')
    size = verify_tree(db/'datadir', files)
    require(size == record['bytes'] and len(copies) == record['files'], 'wrong backup totals')
    if expected is None or check_restored:
        require(verify_tree(cold.DB, files) == size and cold.stopped(unit, cold.DB) == state, 'source drift')
        if source == launch.CANDIDATE:
            launch.check_file(launcher, launcher_sha)
            require(service.observe(unit, integrated=integrated) == unit_state, 'ordinary unit changed')
    require(tree(seat) == overlay and sha(db/'files.json') == manifest
            and sha(db/'verified.json') == result['receiptSha256'], 'recovery files changed')
    return dict(result, pairSha256=pin, bytes=size, files=len(copies), stoppedRestoredFilesMatched=check_restored)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('unit', choices=cold.UNITS)
    parser.add_argument('database', type=Path)
    parser.add_argument('seat', type=Path)
    parser.add_argument('manifest_sha256')
    parser.add_argument('--expected-pair', help='Recheck the pinned copies without reading the live service')
    parser.add_argument('--check-restored', action='store_true', help='Also compare stopped files before recovery startup')
    parser.add_argument('--source', choices=(launch.ORIGINAL, launch.CANDIDATE), default=launch.ORIGINAL,
                        help='Full commit of the stopped service, independent of the successor')
    args = parser.parse_args()
    print(json.dumps(verify(args.unit, args.database, args.seat, args.manifest_sha256,
                            expected=args.expected_pair, check_restored=args.check_restored, source=args.source), sort_keys=True))
