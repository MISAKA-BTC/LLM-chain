"""Run one Round 16 receiver phase with time, per-node disk and volume limits."""
import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import time


PHASES = {
    'prepare': ('round16_prepare_closed_receiver', 330),
    'resume': ('round16_resume_closed_receiver_to_archival_tip', 345),
    'disconnect': ('round16_disconnect_during_archival_history_read', 125),
    'verify': ('round16_cold_terminal_receiver_matches_archive', 60),
}


def allocated(path):
    try:
        path.stat()
    except FileNotFoundError:
        return 0
    return int(subprocess.check_output(['du', '-sk', path], stderr=subprocess.DEVNULL).split()[0]) * 1024


def measure(args):
    source = args.source.resolve(strict=True)
    receiver = args.receiver.resolve()
    log = args.log.resolve()
    scratch_parent = receiver.parent
    if source.is_relative_to(receiver) or receiver.is_relative_to(source):
        raise ValueError('receiver must be outside the preserved database tree')
    if log.is_relative_to(source):
        raise ValueError('log must be outside the preserved database tree')
    volumes = {scratch_parent, log.parent}
    if receiver.exists():
        volumes.add(receiver)
    def available():
        return min(shutil.disk_usage(path).free for path in volumes)

    free = available()
    floor = 12 << 30
    if free <= floor:
        raise ValueError('volume has reached the 12 GiB free-space floor')
    test, limit = PHASES[args.phase]
    samples = 0
    archive_peak = receiver_peak = log_peak = combined_peak = 0
    reason = None
    with tempfile.TemporaryDirectory(dir=scratch_parent) as scratch, args.log.open('x') as stream:
        env = dict(os.environ, TMPDIR=scratch, MISAKA_PRIVATE_GENESIS_SUFFIX_DB=str(source),
                   MISAKA_ROUND16_RECEIVER=str(receiver), RUST_MIN_STACK='67108864')
        def sample():
            nonlocal free, samples, archive_peak, receiver_peak, log_peak, combined_peak
            free = min(free, available())
            if free < floor:
                return 'storage floor'
            try:
                archive = allocated(Path(scratch))
                target = allocated(receiver)
                log_bytes = os.fstat(stream.fileno()).st_blocks * 512
            except (OSError, subprocess.CalledProcessError) as error:
                return f'incomplete allocation measurement: {error}'
            combined = archive + target + (0 if log.is_relative_to(receiver) else log_bytes)
            samples += 1
            archive_peak = max(archive_peak, archive)
            receiver_peak = max(receiver_peak, target)
            log_peak = max(log_peak, log_bytes)
            combined_peak = max(combined_peak, combined)
            if max(archive, target) > 30_000_000_000 or combined > 60_000_000_000:
                return 'storage cap'
            return None

        start = time.monotonic()
        reason = sample()
        if reason:
            raise ValueError(reason)
        worker = subprocess.Popen([args.binary.resolve(), test, '--ignored', '--nocapture', '--test-threads=1'],
                                  stdout=stream, stderr=subprocess.STDOUT, env=env, start_new_session=True)
        try:
            while True:
                terminal = worker.poll() is not None
                reason = sample()
                if not reason and time.monotonic() - start > limit:
                    reason = 'phase and shutdown deadline'
                if reason or terminal:
                    break
                time.sleep(1)
        finally:
            if worker.poll() is None:
                os.killpg(worker.pid, signal.SIGTERM)
                try:
                    worker.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    os.killpg(worker.pid, signal.SIGKILL)
            status = worker.wait()
    result = dict(test=test, exit=status, stop=reason, elapsedSeconds=round(time.monotonic() - start, 2),
                  intervalSeconds=1, samples=samples, minimumFreeBytes=free,
                  peakArchiveScratchAllocatedBytes=archive_peak, peakReceiverAllocatedBytes=receiver_peak,
                  peakLogAllocatedBytes=log_peak, peakCombinedAllocatedBytes=combined_peak)
    print(json.dumps(result, indent=2))
    # A mistyped test name otherwise makes the Rust harness exit successfully with zero tests.
    return 0 if status == 0 and not reason and '1 passed; 0 failed' in args.log.read_text() else 1


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('phase', choices=PHASES)
    for name in ('binary', 'source', 'receiver', 'log'):
        parser.add_argument('--' + name, type=Path, required=True)
    raise SystemExit(measure(parser.parse_args()))
