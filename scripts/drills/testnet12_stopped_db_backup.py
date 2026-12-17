"""Local cold copy for an already stopped T12 service. Never starts or stops a service.

Pair with testnet12_stopped_seat_backup.sh for non-DB data. The digest of files.json
is the input to testnet12_offline_db_migration.py. No rollback is performed here.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile

BOOT = Path('/proc/sys/kernel/random/boot_id')
ROOT = Path('/root/bmr1-rollout-e4da2f2-20261202')
DB = ROOT / 'active/misaka-testnet-12/datadir'
UNITS = ('misaka-t12-node0.service', 'misaka-t12-seat5.service', 'misaka-t12-seat7.service', 'kaspad-t12.service')


def require(condition, message):
    if not condition:
        raise ValueError(message)


def inventory(db):
    require(db.is_absolute() and db.resolve(strict=True) == db and db.is_dir(), 'indirect database')
    files = {}
    root_device = db.stat().st_dev

    def walk(directory):
        for p in directory.iterdir():
            info = p.lstat()
            require(info.st_dev == root_device, 'nested filesystem')
            if stat.S_ISDIR(info.st_mode):
                walk(p)
            else:
                require(stat.S_ISREG(info.st_mode), 'unexpected database entry')
                files[p.relative_to(db).as_posix()] = info
    walk(db)
    require({p.name for p in db.iterdir()} == {'meta', 'consensus', 'utxoindex'}, 'unexpected store set')
    stores = {Path(k).parent for k in files if Path(k).name == 'CURRENT'}
    locks = {Path(k).parent for k in files if Path(k).name == 'LOCK'}
    require(locks == stores and {Path('meta'), Path('utxoindex')} <= stores
            and any(p.parent == Path('consensus') and p.name.startswith('consensus-') for p in stores),
            'missing store pointers or locks')
    return files


def stopped(unit, db):
    require(unit in UNITS and db == DB and json.loads((ROOT / 'before.json').read_bytes())['unit'] == unit,
            'wrong service')
    props = ('LoadState', 'ActiveState', 'MainPID', 'Result', 'ExecMainStatus', 'InvocationID', 'InactiveEnterTimestampMonotonic')
    raw = subprocess.check_output(['systemctl', 'show', unit, '--property=' + ','.join(props)], text=True)
    state = dict(line.split('=', 1) for line in raw.splitlines())
    require([state[k] for k in props[:5]] == ['loaded', 'inactive', '0', 'success', '0']
            and int(state[props[-1]]) > 0, 'service must be normally stopped')
    locks = [db / k for k in inventory(db) if Path(k).name == 'LOCK']
    result = subprocess.run(['fuser', '-s', *locks], capture_output=True)
    require(result.returncode == 1 and not result.stderr, 'database in use or lock inspection failed')
    state['bootSha256'] = hashlib.sha256(BOOT.read_bytes()).hexdigest()
    return state


def sync_dir(path):
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def save(path, data):
    with path.open('xb') as f:
        f.write(data)
        f.flush()
        os.fsync(f.fileno())


def capture(unit, db, parent, floor):
    require(unit in UNITS and floor >= (64 if unit == 'misaka-t12-seat5.service' else 12) << 30,
            'insufficient reserve')
    require(parent.resolve(strict=True) == parent and parent.is_dir() and not parent.is_relative_to(db),
            'unsafe backup parent')
    state = stopped(unit, db)
    files = inventory(db)
    total = sum(s.st_size for s in files.values())
    require(total > 0 and shutil.disk_usage(parent).free > floor + total + (512 << 20), 'low space')
    dest = Path(tempfile.mkdtemp(prefix='stopped-database.', dir=parent))
    target = dest / 'datadir'
    rows = {}
    for name, st in files.items():
        require(shutil.disk_usage(parent).free > floor + st.st_size + (256 << 20), 'low space during copy')
        src, out = db / name, target / name
        out.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        with os.fdopen(os.open(src, os.O_RDONLY | os.O_NOFOLLOW), 'rb') as f, out.open('xb') as g:
            require(os.path.samestat(os.fstat(f.fileno()), st), 'source replaced')
            shutil.copyfileobj(f, g, 1 << 20)
            g.flush()
            os.fsync(g.fileno())

    def digest(path):
        with path.open('rb') as f:
            return hashlib.file_digest(f, 'sha256').hexdigest()

    require(stopped(unit, db) == state, 'service restarted during copy')
    copy = inventory(target)
    require(files.keys() == copy.keys(), 'different file set')
    for name, st in files.items():
        require(copy[name].st_nlink == 1 and not os.path.samestat(st, copy[name])
                and copy[name].st_size == st.st_size, 'aliased or incomplete copy')
        sha = digest(target / name)
        require(sha == digest(db / name), 'copy differs')
        rows[name] = [st.st_size, sha]
    for folder, _, _ in os.walk(target, topdown=False):
        sync_dir(folder)
    data = json.dumps(rows, sort_keys=True).encode()
    save(dest / 'files.json', data)
    pin = hashlib.sha256(data).hexdigest()
    require(digest(dest / 'files.json') == pin and shutil.disk_usage(parent).free > floor, 'bad manifest or low space')
    require(stopped(unit, db) == state, 'service restarted during verification')
    current = inventory(db)
    require(current.keys() == files.keys() and all(os.path.samestat(s, current[k])
            and s.st_ctime_ns == current[k].st_ctime_ns and s.st_size == current[k].st_size
            for k, s in files.items()), 'source changed')
    receipt = dict(unit=unit, source=str(db), files=len(rows), bytes=total, manifestSha256=pin,
                   stoppedSince=state['InactiveEnterTimestampMonotonic'], bootSha256=state['bootSha256'],
                   databaseOnly=True, deploymentAuthorized=False)
    save(dest / 'verified.json', json.dumps(receipt, sort_keys=True).encode())
    sync_dir(dest)
    sync_dir(parent)
    return dest, receipt


if __name__ == '__main__':
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('unit', choices=UNITS)
    parser.add_argument('parent', type=Path)
    parser.add_argument('--min-free-bytes', type=int, required=True)
    args = parser.parse_args()
    path, result = capture(args.unit, DB, args.parent, args.min_free_bytes)
    print(json.dumps(dict(result, backup=str(path)), sort_keys=True))
