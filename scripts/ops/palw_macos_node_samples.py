"""Sample eight pinned macOS nodes once per second. Writes only JSONL to stdout.

CPU percent uses one core as 100%. Disk counters are process-wide bytes
attributed by Darwin, including non-DB activity. No network or ledger access.
Each line covers a full interval following an unreported initial snapshot.
"""
import argparse
import ctypes as ct
import errno
import hashlib
import json
import os
from pathlib import Path
import re
import plistlib
import subprocess
import sys
import time


class Stopped(Exception):
    """The pinned fleet has closed or changed generation."""


class Usage(ct.Structure):
    # Darwin sys/resource.h, struct rusage_info_v2, in ABI order.
    _fields_ = [('uuid', ct.c_uint8 * 16)] + [(field, ct.c_uint64) for field in (
        'user_time system_time pkg_idle_wkups interrupt_wkups pageins wired_size '
        'resident_size phys_footprint proc_start_abstime proc_exit_abstime '
        'child_user_time child_system_time child_pkg_idle_wkups child_interrupt_wkups '
        'child_pageins child_elapsed_abstime diskio_bytesread diskio_byteswritten'
    ).split()]


class Timebase(ct.Structure):
    _fields_ = [('numer', ct.c_uint32), ('denom', ct.c_uint32)]

    def ns(self, ticks):
        return ticks * self.numer // self.denom


class Darwin:
    def __init__(self):
        system = ct.CDLL('/usr/lib/libSystem.B.dylib', use_errno=True)
        self.base = Timebase()
        system.mach_timebase_info.argtypes = [ct.POINTER(Timebase)]
        if system.mach_timebase_info(ct.byref(self.base)) or not self.base.numer or not self.base.denom:
            raise OSError('mach_timebase_info failed')
        self.now = system.mach_absolute_time
        self.now.restype = ct.c_uint64
        proc = ct.CDLL('/usr/lib/libproc.dylib', use_errno=True)
        self.path = proc.proc_pidpath
        self.path.argtypes = [ct.c_int, ct.c_void_p, ct.c_uint32]
        self.usage = proc.proc_pid_rusage
        self.usage.argtypes = [ct.c_int, ct.c_int, ct.POINTER(Usage)]

    def read(self, row, published):
        pid = row['pid']
        path = ct.create_string_buffer(4096)
        data = Usage()
        if self.path(pid, path, len(path)) <= 0 or self.usage(pid, 2, ct.byref(data)) != 0:
            code = ct.get_errno()
            if code in (errno.ESRCH, errno.ENOENT):
                raise Stopped('node exited')
            raise OSError(code, f'libproc failed for pid {pid}')
        if data.proc_exit_abstime or Path(os.fsdecode(path.value)).resolve() != Path(row['executable']).resolve():
            raise Stopped('node exited or executable changed')
        # Reject a stale manifest even if a PID was reused before the baseline.
        age = self.base.ns(self.now() - data.proc_start_abstime)
        if not data.proc_start_abstime or age < 0 or time.time_ns() - age > published:
            raise Stopped('node started after process manifest')
        return data


def check_manifest(rows, digest):
    if (not isinstance(rows, list) or len(rows) != 8
            or any(not isinstance(row, dict) or type(row.get('node')) is not int or row['node'] != i
                   or type(row.get('pid')) is not int or not 0 < row['pid'] <= 2**31 - 1
                   or row.get('binarySha256') != digest or not isinstance(row.get('executable'), str)
                   or not Path(row['executable']).is_absolute() for i, row in enumerate(rows))
            or len({row['pid'] for row in rows}) != 8):
        raise ValueError('expected eight ordered nodes with distinct PIDs and pinned binary SHA256')


def identity(path):
    stat = path.stat()
    return stat.st_dev, stat.st_ino, stat.st_size, stat.st_ctime_ns, stat.st_mtime_ns


def verify_binary(path, digest):
    before = identity(path)
    sha = hashlib.sha256()
    with path.open('rb') as binary:
        for chunk in iter(lambda: binary.read(1024 * 1024), b''):
            sha.update(chunk)
    if sha.hexdigest() != digest or identity(path) != before:
        raise ValueError('node binary SHA256 mismatch or file changed')
    return before


def interval(row, first, last, base, elapsed):
    if (first.proc_start_abstime != last.proc_start_abstime or bytes(first.uuid) != bytes(last.uuid)
            or last.proc_exit_abstime):
        raise Stopped('process generation changed')
    counters = ('user_time', 'system_time', 'diskio_bytesread', 'diskio_byteswritten')
    if elapsed <= 0 or any(getattr(last, field) < getattr(first, field) for field in counters):
        raise Stopped('non-monotonic sample')
    user = base.ns(last.user_time - first.user_time)
    system = base.ns(last.system_time - first.system_time)
    return dict(node=row['node'], pid=row['pid'], startMachTicks=last.proc_start_abstime,
                rssBytes=last.resident_size, userDeltaNs=user, systemDeltaNs=system,
                cpuPercent=100 * (user + system) / elapsed,
                diskReadBytes=last.diskio_bytesread, diskWriteBytes=last.diskio_byteswritten,
                diskReadDeltaBytes=last.diskio_bytesread - first.diskio_bytesread,
                diskWriteDeltaBytes=last.diskio_byteswritten - first.diskio_byteswritten)


def closed(runtime, published):
    return (runtime / 'STOP').exists() or any(
        path.stat().st_mtime_ns >= published
        for pattern in ('native-close-*.json', 'stopped-*.json', 'closure-*.json') for path in runtime.glob(pattern)
    )


def collect(runtime, digest, count):
    manifest = runtime / 'active-processes.json'
    stamp = identity(manifest)
    published = stamp[-1]
    if closed(runtime, published):
        return
    raw = manifest.read_bytes()
    rows = json.loads(raw)
    check_manifest(rows, digest)
    binaries = {path: verify_binary(path, digest) for path in {Path(r['executable']) for r in rows}}
    kernel = Darwin()

    def guard():
        if (identity(manifest) != stamp or closed(runtime, published)
                or any(identity(path) != value for path, value in binaries.items())):
            raise Stopped('manifest or binary changed, or runtime closed')

    def snapshot():
        guard()
        values = [kernel.read(row, published) for row in rows]
        mono, unix = time.monotonic_ns(), time.time_ns()
        guard()
        return mono, unix, values

    previous, _, first = snapshot()
    for i in range(count):
        time.sleep(max(0, previous + 1_000_000_000 - time.monotonic_ns()) / 1e9)
        mono, unix, last = snapshot()
        elapsed = mono - previous
        nodes = [interval(row, a, b, kernel.base, elapsed) for row, a, b in zip(rows, first, last)]
        yield dict(sample=i + 1, unixNs=unix, monotonicNs=mono, elapsedNs=elapsed,
                   binarySha256=digest, manifestSha256=hashlib.sha256(raw).hexdigest(), nodes=nodes)
        previous, first = mono, last


def host_counters(gpu_plist, netstat):
    """Host totals only. lo0 counts both ends of local traffic. Never add Rx to Tx."""
    devices = plistlib.loads(gpu_plist)
    if len(devices) != 1:
        raise ValueError('expected one GPU')
    usage = devices[0]['PerformanceStatistics']['Device Utilization %']
    links = [line.split() for line in netstat.splitlines() if re.match(r'^lo0\s+\d+\s+<Link#\d+>', line)]
    if (len(links) != 1 or len(links[0]) != 10 or type(usage) not in (float, int)
            or not 0 <= usage <= 100 or not all(links[0][i].isdecimal() for i in (5, 8))):
        raise ValueError('invalid GPU or loopback sample')
    return dict(gpuDevicePercent=usage, lo0RxBytes=int(links[0][5]), lo0TxBytes=int(links[0][8]))


def observe_host():
    """Optional passive measurement. Missing data is explicit and never means zero."""
    start = time.monotonic_ns()
    try:
        gpu = subprocess.check_output(['/usr/sbin/ioreg', '-r', '-c', 'AGXAccelerator', '-a'], timeout=0.5)
        net = subprocess.check_output(['/usr/sbin/netstat', '-ibn', '-I', 'lo0'], text=True, timeout=0.5)
        data = host_counters(gpu, net)
    except (OSError, KeyError, ValueError, TypeError, subprocess.SubprocessError, plistlib.InvalidFileException) as exc:
        data = dict(missing=type(exc).__name__)
    return dict(scope='whole host', unixNs=time.time_ns(), elapsedNs=time.monotonic_ns() - start, **data)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--runtime', type=Path, required=True)
    parser.add_argument('--node-sha256', required=True)
    parser.add_argument('--samples', type=int, required=True)
    parser.add_argument('--host-every', type=int, default=0,
                        help='also sample whole-host GPU and lo0 totals every N intervals (0 disables)')
    args = parser.parse_args()
    if args.host_every < 0:
        parser.error('negative host interval')
    if not 1 <= args.samples <= 7200 or not re.fullmatch('[0-9a-f]{64}', args.node_sha256):
        parser.error('expected 1..7200 samples and a lowercase SHA256')
    try:
        for sample in collect(args.runtime, args.node_sha256, args.samples):
            if args.host_every and (sample['sample'] - 1) % args.host_every == 0:
                sample['host'] = observe_host()
            print(json.dumps(sample, separators=(',', ':'), allow_nan=False), flush=True)
    except Stopped as exc:
        print(exc, file=sys.stderr)
    except (OSError, ValueError) as exc:
        parser.error(str(exc))


if __name__ == '__main__':
    main()
