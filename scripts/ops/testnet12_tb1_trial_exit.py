"""Process cleanup only. Must also work in split and recovery child interpreters."""
import os,signal,time,subprocess
from testnet12_public_fence_preflight import require

def group_gone(pgid, until):
    """A just-reaped leader may leave live or exiting children in the group."""
    require(type(pgid) is int and pgid > 1, 'invalid process group')
    while True:
        try:
            os.killpg(pgid, 0)
        except ProcessLookupError:
            return True
        except PermissionError:
            # Some Darwin exits briefly report EPERM. Only ESRCH proves exit.
            pass
        if time.monotonic() >= until:
            return False
        time.sleep(.05)


def stop(worker):
    require(type(worker.pid) is int and worker.pid > 1 and worker.pid!=os.getpgrp(),'invalid helper group')
    live=worker.poll() is None
    try:
        os.killpg(worker.pid,signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        code=worker.wait(timeout=6)
    except subprocess.TimeoutExpired:
        os.killpg(worker.pid,signal.SIGKILL)
        code=worker.wait(timeout=4)
    require(group_gone(worker.pid,time.monotonic()+3),'heartbeat exit unconfirmed')
    return dict(pid=worker.pid,runningBeforeStop=live,exitCode=code)
