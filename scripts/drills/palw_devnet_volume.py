"""Coordinate devnet writers that share a volume under the same local account."""
import argparse
from contextlib import contextmanager
import fcntl
import json
import os
import signal
import subprocess
from pathlib import Path
import shutil
import sys


S3_FREE_FLOOR = 12 << 30
S3_DEFAULT_RUN_GROWTH = 256 << 20


def is_s3_config(config):
    salt = bytes.fromhex(config.get('registration', {}).get('salt', ''))
    return salt.startswith(b'MISAKA/TFO3/S3/')


def live_growth_budget(config, requested):
    return S3_DEFAULT_RUN_GROWTH if requested is None and is_s3_config(config) else requested


def live_free_floor(config, requested):
    return max(S3_FREE_FLOOR, requested) if is_s3_config(config) else requested


def volume_free_bytes(path):
    return shutil.disk_usage(path).free


@contextmanager
def volume_writer(destination, minimum_free, peak_growth=0, *, read_free=volume_free_bytes):
    if min(minimum_free, peak_growth) < 0:
        raise ValueError('volume reserve and planned growth must be nonnegative')
    existing = destination.resolve()
    while not existing.exists():
        existing = existing.parent
    device = existing.stat().st_dev
    locks = Path.home() / '.local' / 'state' / 'misaka-devnet' / 'volume-locks'
    locks.mkdir(mode=0o700, parents=True, exist_ok=True)
    with (locks / str(device)).open('a+') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as error:
            raise ValueError(f'another managed devnet writer holds volume {device}') from error
        free = read_free(existing)
        if free < minimum_free + peak_growth:
            raise ValueError(f'volume {device} has {free} bytes free; planned growth {peak_growth}, reserve {minimum_free}')
        yield lock


def monitored_command(command, destination, minimum_free, peak_growth, lock):
    volume = destination.resolve()
    while not volume.exists():
        volume = volume.parent
    initial = lowest = shutil.disk_usage(volume).free
    if initial < minimum_free + peak_growth:
        raise ValueError('free space changed before the foreground job started')
    worker = subprocess.Popen(command, start_new_session=True, pass_fds=(lock.fileno(),))
    exceeded = False
    try:
        while True:
            current = shutil.disk_usage(volume).free
            lowest = min(lowest, current)
            exceeded = current < minimum_free or initial - lowest >= peak_growth
            if exceeded or worker.poll() is not None:
                break
            try:
                worker.wait(timeout=0.25)
            except subprocess.TimeoutExpired:
                pass
    finally:
        if worker.returncode is None:
            # Stop the entire group before reaping its leader. A linker can
            # continue writing after Cargo exits if only the leader is stopped.
            try:
                os.killpg(worker.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        status = worker.wait()
        lowest = min(lowest, shutil.disk_usage(volume).free)
        exceeded = lowest < minimum_free or initial - lowest >= peak_growth
        print(json.dumps(dict(startFreeBytes=initial, minimumObservedFreeBytes=lowest,
                              peakObservedGrowthBytes=initial-lowest, budgetExceeded=exceeded,
                              commandExitCode=status)), file=sys.stderr)
    if exceeded:
        return 1
    return status if status >= 0 else 128 - status


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--destination', type=Path, required=True)
    parser.add_argument('--min-free-bytes', type=int, required=True)
    parser.add_argument('--peak-growth-bytes', type=int, required=True)
    parser.add_argument('--monitor', action='store_true', help='sample free space and stop the foreground job at its growth budget')
    parser.add_argument('command', nargs=argparse.REMAINDER)
    args = parser.parse_args()
    command = args.command[1:] if args.command[:1] == ['--'] else args.command
    if not command:
        parser.error('a foreground build, model conversion or VM checkpoint command is required')
    if args.monitor and args.peak_growth_bytes <= 0:
        parser.error('--monitor requires a positive growth budget')
    try:
        with volume_writer(args.destination, args.min_free_bytes, args.peak_growth_bytes) as lock:
            if args.monitor:
                return monitored_command(command, args.destination, args.min_free_bytes, args.peak_growth_bytes, lock)
            # The job owns the lock until it exits, including if the invoking shell dies.
            os.set_inheritable(lock.fileno(), True)
            os.execvp(command[0], command)
    except (OSError, ValueError) as error:
        print(str(error), file=sys.stderr)
        return 1


if __name__ == '__main__':
    sys.exit(main())
