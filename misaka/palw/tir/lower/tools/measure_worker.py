"""Elapsed time and per-process peak resident memory of a completed runtime worker."""
import os
import subprocess
import sys
import time


def measure_worker(command, *, env=None):
    start = time.monotonic()
    peak_rss = None
    with subprocess.Popen(command, env=env) as worker:
        if sys.platform in ("darwin", "linux"):
            _, status, usage = os.wait4(worker.pid, 0)
            worker.returncode = os.waitstatus_to_exitcode(status)
            peak_rss = usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)
        else:
            worker.wait()
        if worker.returncode:
            raise subprocess.CalledProcessError(worker.returncode, command)
    return {"seconds": round(time.monotonic() - start, 3), "peak_rss_bytes": peak_rss}
