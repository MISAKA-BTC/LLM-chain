"""Reclaim old Rust codegen intermediates in explicitly named local Cargo targets."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import shutil
import stat
import tempfile
import time

MIN_AGE = 6 * 3600
FREE_TARGET = 16 << 30
CACHE_TAG = b'Signature: 8a477f597d28d172789f06886806bc55'


def prune(target, free_target=None):
    if free_target is None:
        free_target = FREE_TARGET
    result = dict(target=str(target), removed=0, allocatedBytes=0)
    if not target.exists():
        return dict(result, status='absent')
    if not target.is_absolute() or target.resolve() != target or target.name != 'target':
        raise ValueError(f'expected an absolute local Cargo target directory: {target}')
    marker = target / 'CACHEDIR.TAG'
    if marker.is_symlink() or not marker.is_file() or not marker.read_bytes().startswith(CACHE_TAG):
        raise ValueError(f'missing Cargo cache signature: {target}')
    free = shutil.disk_usage(target).free
    result['startFreeBytes'] = free
    if free >= free_target:
        return dict(result, status='sufficient-space', endFreeBytes=free)
    cutoff = time.time() - MIN_AGE
    profile = target / 'debug'
    deps = profile / 'deps'
    if profile.is_symlink() or deps.is_symlink():
        raise ValueError(f'redirected Cargo build directory: {target}')
    if not deps.is_dir():
        return dict(result, status='absent')
    with os.fdopen(os.open(profile / '.cargo-lock', os.O_RDWR | os.O_NOFOLLOW), 'r+') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return dict(result, status='build-active')
        for path in deps.glob('*.rcgu.o'):
            info = path.lstat()
            if not stat.S_ISREG(info.st_mode) or info.st_mtime >= cutoff:
                continue
            path.unlink()
            result['removed'] += 1
            result['allocatedBytes'] += info.st_blocks * 512
            if result['removed'] % 64 == 0 and shutil.disk_usage(target).free >= free_target:
                break
    return dict(result, status='checked', endFreeBytes=shutil.disk_usage(target).free)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('targets', nargs='+', type=Path)
    parser.add_argument('--free-target-bytes', type=int, default=FREE_TARGET,
                        help='stop reclaiming eligible files when this much volume space is available')
    parser.add_argument('--report', type=Path, help='atomically replace the last local maintenance report')
    args = parser.parse_args()
    if args.free_target_bytes <= 0:
        parser.error('free-space target must be positive')
    results = []
    for target in args.targets:
        try:
            results.append(prune(target, args.free_target_bytes))
        except (OSError, ValueError) as error:
            results.append(dict(target=str(target), status='error', error=str(error)))
    report = json.dumps(dict(unixTime=int(time.time()), freeTargetBytes=args.free_target_bytes, results=results))
    if args.report:
        with tempfile.NamedTemporaryFile('w', dir=args.report.parent, delete=False) as tmp:
            tmp.write(report + '\n')
        os.replace(tmp.name, args.report)
    print(report)
    return int(any(row['status'] == 'error' for row in results))


if __name__ == '__main__':
    raise SystemExit(main())
