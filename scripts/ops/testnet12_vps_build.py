"""Run one foreground build on the T12 seat, under a dedicated systemd service.

Set PYTHONPATH to scripts/drills. Give the enclosing service CPUWeight=1000,
KillMode=mixed and enough stop time for Cargo shutdown and seat recovery.
The caller handles fleet synchronization checks. Never use this for deployment.
"""
import argparse
import fcntl
import json
import os
from pathlib import Path
import signal
import subprocess as sp
import time

import testnet12_stopped_db_backup as cold
from testnet12_tb1_maintenance import MaintenanceHold, before_build_stop


def state(unit):
    return sp.check_output(['systemctl', 'show', unit, '-p', 'ActiveState', '--value'], text=True).strip()


def build(unit, command, cancelled):
    cold.require(unit in cold.UNITS and json.loads((cold.ROOT / 'before.json').read_bytes())['unit'] == unit,
                 'seat mismatch')
    original = state(unit)
    print(unit, 'prior state', original, flush=True)
    cold.require(original in ('active', 'inactive'), 'unstable service')
    # Outside the recovery block: a refused stop must not issue even
    # an idempotent start, including when the RPC projection is missing.
    if original == 'active':
        if cancelled:
            return 128 + cancelled[0]
        try:
            before_build_stop(unit)
        except Exception as error:
            reason = str(error) if isinstance(error, MaintenanceHold) else type(error).__name__
            print(unit, 'maintenance deferred before stop:', reason, flush=True)
            return os.EX_TEMPFAIL
        if cancelled:
            return 128 + cancelled[0]
    try:
        if original == 'active':
            sp.run(['systemctl', 'stop', unit], check=True)
        stopped = cold.stopped(unit, cold.DB)
        print(unit, 'closed', stopped['InactiveEnterTimestampMonotonic'], flush=True)
        if cancelled:
            return 128 + cancelled[0]
        proc = sp.Popen(command, start_new_session=True)
        try:
            while proc.poll() is None:
                if cancelled:
                    return 128 + cancelled[0]
                cold.require(state(unit) == 'inactive', 'seat restarted during build')
                time.sleep(2)
            cold.require(cold.stopped(unit, cold.DB) == stopped, 'seat generation changed')
            return proc.returncode
        finally:
            if proc.poll() is None:
                try:
                    os.killpg(proc.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
                proc.wait()
    finally:
        if original == 'active':
            sp.run(['systemctl', 'start', unit], check=True)
            cold.require(state(unit) == 'active', 'seat restart failed')
            print(unit, 'active, check RPC synchronization', flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('unit', choices=cold.UNITS)
    parser.add_argument('command', nargs='+')
    args = parser.parse_args()
    cancelled = []
    for sig in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
        signal.signal(sig, lambda number, frame: cancelled.append(number))
    with Path('/run/misaka-t12-build.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        return build(args.unit, args.command, cancelled)


if __name__ == '__main__':
    raise SystemExit(main())
