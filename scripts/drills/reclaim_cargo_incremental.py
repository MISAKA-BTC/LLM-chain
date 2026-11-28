"""Reclaim completed rustc incremental sessions in an opted-in Cargo debug profile."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import stat
import tempfile
import time


GIB = 1 << 30
SESSION = re.compile(r'(s-[a-z0-9]+-[a-z0-9]+)-[a-z0-9]+')


def completed_sessions(root):
    candidates = []
    for crate in root.iterdir():
        if crate.is_symlink() or not crate.is_dir():
            continue
        sessions = []
        for path in crate.iterdir():
            match = SESSION.fullmatch(path.name)
            if not match or path.name.endswith('-working') or path.is_symlink() or not path.is_dir():
                continue
            sessions.append((path.stat().st_mtime_ns, path, crate / (match[1] + '.lock')))
        sessions.sort(reverse=True)
        for i, (mtime, path, lock) in enumerate(sessions):
            candidates.append((i == 0, mtime, path, lock))
    return sorted(candidates)


def locked_file(path):
    fd = os.open(path, os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK)
    try:
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            raise ValueError(f'invalid lock file {path}')
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        return os.fdopen(fd, 'r+b')
    except BaseException:
        os.close(fd)
        raise


def reclaim(root, trigger, target):
    if not 0 < trigger <= target:
        raise ValueError('invalid free-space thresholds')
    if root.resolve(strict=True) != root or root.parts[-3:] != ('target', 'debug', 'incremental'):
        raise ValueError('expected a canonical target/debug/incremental directory')
    start = shutil.disk_usage(root).free
    report = dict(start=start, end=start, removed=[], status='sufficient')
    if start >= trigger:
        return report
    try:
        guard = locked_file(root.parent / '.cargo-lock')
    except BlockingIOError:
        return dict(report, status='cargo-busy')
    with guard:
        for _, _, path, lock in completed_sessions(root):
            if shutil.disk_usage(root).free >= target:
                break
            try:
                with locked_file(lock):
                    shutil.rmtree(path)
                    report['removed'].append(str(path.relative_to(root)))
            except (BlockingIOError, FileNotFoundError):
                continue
        report['end'] = shutil.disk_usage(root).free
        report['status'] = 'recovered' if report['end'] >= target else 'insufficient'
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('incremental', type=Path)
    parser.add_argument('--report', type=Path)
    args = parser.parse_args()
    report = reclaim(args.incremental, 20 * GIB + GIB // 4, 21 * GIB)
    # Retain the last pressure event across idle polls, without growing a log.
    if report['status'] != 'sufficient' and args.report:
        with tempfile.NamedTemporaryFile(mode='w', dir=args.report.parent, delete=False) as out:
            json.dump(dict(report, observedAt=int(time.time())), out)
        os.replace(out.name, args.report)
    print(json.dumps({k: len(v) if k == 'removed' else v for k, v in report.items()}))
    return int(report['status'] == 'insufficient')


if __name__ == '__main__':
    raise SystemExit(main())
