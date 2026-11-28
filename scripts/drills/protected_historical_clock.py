"""Owned-process clock barrier for isolated protected-v3 integration.

The caller supplies the exact exported genesis and explicit node arguments.
Each requested step waits for every owned node's clock acknowledgement. This
is observation-time coordination only: the caller must separately read native
chain agreement, registrations and claim transitions before requesting a step.
No DAA, accepted row, block, funding or service capacity is synthesized here.
"""
from paid_profiles import PAID_PROFILES
import json
import math
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
import time


HEARTBEAT_INTERVAL_MS = 120_000


def checkpoint_db_preset(run_dir, peer):
    override = os.environ.get('KASPAD_ROCKSDB_PRESET')
    if override:
        return override
    log = run_dir / 'clock' / f'peer-{peer}.log'
    if log.is_file():
        with log.open(errors='replace') as stream:
            for line in stream:
                match = re.search(r'\[INFO \] Using RocksDB preset: (default|hdd|private-palw) - ', line)
                if match:
                    return match[1]
                if 'Consensus startup:' in line:
                    break
    return None


class ClockBarrierError(RuntimeError):
    pass


class ProtectedHistoricalClock:
    def __init__(self, directory, genesis, genesis_ms, initial_ms, *, profile="protected-v3"):
        if profile not in ("protected-v3", "tb1-v1", "tb1-native-v1", "tb1-short-v1", *PAID_PROFILES):
            raise ValueError("historical observation requires a supported private node profile")
        self.profile = profile
        directory = Path(directory)
        if not directory.is_absolute() or not re.fullmatch(r"[0-9a-f]{128}", genesis):
            raise ValueError("an absolute fresh directory and exact Hash64 genesis are required")
        if (type(genesis_ms) is not int or type(initial_ms) is not int
                or not 0 <= genesis_ms <= initial_ms <= time.time_ns() // 1_000_000):
            raise ValueError("initial time must be between genesis and real wall time")
        directory.mkdir(mode=0o700)
        self.directory = directory.resolve()
        self.path = self.directory / 'clock.json'
        self.genesis, self.current = genesis, initial_ms
        self.peers = {}
        self.sealed = self.broken = self.closed = False
        self._write(initial_ms)

    def _write(self, timestamp):
        body = json.dumps(dict(version=1, genesis=self.genesis, timestampMs=timestamp)).encode()
        fd, name = tempfile.mkstemp(prefix='.clock-', dir=self.directory)
        try:
            with os.fdopen(fd, 'wb') as stream:
                stream.write(body)
                stream.flush()
                os.fsync(stream.fileno())
            os.replace(name, self.path)
        finally:
            if os.path.exists(name):
                os.unlink(name)

    def start_peer(self, name, executable, arguments, *, heartbeat_permit=None, heartbeat_nonce_dir=None, floor_parent=None):
        """Launch and retain the actual Popen handle; never attach by PID alone.

        The native entry point independently checks exact private policy,
        loopback listeners, owned appdir, real PoW and isolated-clock scope.
        """
        if self.closed or self.broken or self.sealed:
            raise ClockBarrierError('the peer set is closed')
        if not re.fullmatch(r'[A-Za-z0-9_-]{1,40}', name) or name in self.peers or len(self.peers) >= 8:
            raise ValueError('one to eight uniquely named peers are supported')
        executable = Path(executable)
        if not executable.is_absolute() or not executable.is_file():
            raise ValueError('node executable must be an absolute file')
        forbidden = ('--private-probe-profile', '--private-probe-clock-file',
                     '--private-probe-export-bootstrap', '--print-private-probe-profile', '--help', '-h')
        if any(arg.split('=', 1)[0] in forbidden for arg in arguments):
            raise ValueError('node mode, private profile and clock are owned by the controller')
        argv = [str(executable), '--private-probe-profile=' + self.profile,
                '--private-probe-clock-file=' + str(self.path), *arguments]
        path = self.directory / (name + '.log')
        env = {**os.environ, 'KASPA_TEST_CLOCK_ISOLATED': '1'}
        for key in ('MISAKA_PRIVATE_FLOOR_PARENT', 'MISAKA_PRIVATE_MOE3_LAUNCH_DIR'):
            env.pop(key, None)
        if floor_parent is not None:
            if self.profile not in PAID_PROFILES or floor_parent.parent != self.directory:
                raise ValueError('floor permit requires the isolated paid clock directory')
            env['MISAKA_PRIVATE_FLOOR_PARENT'] = str(floor_parent)
            env['MISAKA_PRIVATE_MOE3_LAUNCH_DIR'] = str(self.directory)
        env.pop('MISAKA_PRIVATE_HEARTBEAT_PERMIT', None)
        if heartbeat_permit is not None:
            heartbeat_permit = Path(heartbeat_permit)
            if heartbeat_permit.parent != self.directory:
                raise ValueError('heartbeat permit must belong to this clock')
            env['MISAKA_PRIVATE_HEARTBEAT_PERMIT'] = str(heartbeat_permit)
        if heartbeat_nonce_dir is not None:
            heartbeat_nonce_dir = Path(heartbeat_nonce_dir)
            if heartbeat_permit is None or not heartbeat_nonce_dir.is_absolute() or not heartbeat_nonce_dir.is_dir():
                raise ValueError('nonce search needs a permit and an existing absolute work directory')
            env['MISAKA_PRIVATE_HEARTBEAT_NONCE_DIR'] = str(heartbeat_nonce_dir)
        # The native clock writes stderr in parts. Combining file descriptors can splice
        # an unrelated stdout readiness log between requested_ms and observed_ms.
        clock_log = self.directory / (name + '.stderr.log')
        with path.open('xb') as output, clock_log.open('xb') as errors:
            child = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=output, stderr=errors, env=env)
        self.peers[name] = dict(child=child, streams=[dict(reader=p.open('rb'), tail=b'') for p in (path, clock_log)], ack=None)
        return child

    def _alive(self):
        for name, peer in self.peers.items():
            code = peer['child'].poll()
            if code is not None:
                raise ClockBarrierError(f'owned peer {name} exited with {code}')

    def _wait(self, target, startup, timeout):
        if not isinstance(timeout, (int, float)) or not math.isfinite(timeout) or not 0 < timeout <= 60:
            raise ValueError('barrier timeout must be finite and between zero and 60 seconds')
        if startup:
            pattern = re.compile(rb'^\[test-clock\] isolated simulated wall clock starts at (\d+); monotonic timers remain real$')
        else:
            pattern = re.compile(rb'^\[private-historical-clock\] requested_ms=(\d+) observed_ms=(\d+)$')
        deadline = time.monotonic() + timeout
        try:
            while True:
                self._alive()
                for name, peer in self.peers.items():
                    for stream in peer['streams']:
                        data = stream['tail'] + stream['reader'].read(64 * 1024)
                        lines = data.split(b'\n')
                        stream['tail'] = lines.pop()
                        if len(stream['tail']) > 64 * 1024:
                            raise ClockBarrierError(f'owned peer {name} emitted an oversized log line')
                        for line in lines:
                            if b'[private-historical-clock] update refused:' in line:
                                raise ClockBarrierError(f'owned peer {name} refused the clock command')
                            match = pattern.fullmatch(line.rstrip(b'\r'))
                            if match and int(match[1]) == target:
                                if not startup and int(match[2]) < target:
                                    raise ClockBarrierError(f'owned peer {name} did not observe the requested time')
                                peer['ack'] = target
                if all(peer['ack'] == target for peer in self.peers.values()):
                    self._alive()
                    return dict(requestedMs=target, peers={name: peer['child'].pid for name, peer in self.peers.items()},
                                clockAcknowledged=True, chainAgreementVerified=False)
                if time.monotonic() >= deadline:
                    missing = [name for name, peer in self.peers.items() if peer['ack'] != target]
                    raise ClockBarrierError('clock acknowledgement timed out: ' + ', '.join(missing))
                time.sleep(0.02)
        except Exception:
            # A partially observed update cannot be retried as a new step.
            # Retain the command and logs, and force an explicit fresh run.
            self.broken = True
            raise

    def seal(self, timeout=30):
        if self.closed or self.broken or self.sealed or not self.peers:
            raise ClockBarrierError('a fresh nonempty live peer set is required')
        result = self._wait(self.current, True, timeout)
        self.sealed = True
        return result

    def advance_to(self, timestamp, timeout=30):
        if self.closed or self.broken or not self.sealed:
            raise ClockBarrierError('every owned peer must acknowledge startup before stepping')
        if (type(timestamp) is not int or not self.current < timestamp <= self.current + HEARTBEAT_INTERVAL_MS
                or timestamp > time.time_ns() // 1_000_000):
            raise ValueError('advance must be positive, at most one heartbeat interval, and not in the future')
        # Validate timeout before the command is published.
        if not isinstance(timeout, (int, float)) or not math.isfinite(timeout) or not 0 < timeout <= 60:
            raise ValueError('barrier timeout must be finite and between zero and 60 seconds')
        try:
            self._alive()
            self._write(timestamp)
            result = self._wait(timestamp, False, timeout)
        except Exception:
            self.broken = True
            raise
        self.current = timestamp
        return result

    def close(self):
        if self.closed:
            return
        self.closed = True
        paid = self.profile in PAID_PROFILES
        for peer in self.peers.values():
            child = peer['child']
            if child.poll() is None:
                child.send_signal(signal.SIGINT if paid else signal.SIGTERM)
        deadline = time.monotonic() + 240 if paid else None
        exits = {}
        for name, peer in self.peers.items():
            child = peer['child']
            forced = False
            try:
                child.wait(timeout=max(0, deadline - time.monotonic()) if paid else 5)
            except subprocess.TimeoutExpired:
                forced = True
                child.kill()
                child.wait(timeout=5)
            finally:
                for stream in peer['streams']:
                    stream['reader'].close()
            exits[name] = dict(exitCode=child.returncode, forced=forced)
        if paid:
            with (self.directory / 'peer-exits.json').open('x') as out:
                json.dump(exits, out)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()
