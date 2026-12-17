"""Observe one Linux isolated peer's SIGTERM shutdown. Never send a signal.

The parent owns the exit receipt. This reader only observes the process,
worker names, log banner and advisory database locks. Times are observation
bounds on CLOCK_MONOTONIC, not the actual instant a worker exited.
"""
import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import select
import time

from testnet12_ibd_trace import require

BANNER = b"Kaspad main is returning; process exit pending"


def lock_ids(pid, lines):
    result = set()
    for line in lines:
        row = line.split()
        if len(row) == 8 and row[1:5] == ["POSIX", "ADVISORY", "WRITE", str(pid)] and row[-2:] == ["0", "EOF"]:
            result.add(row[5])
    return result


def initial_locks(proc, db):
    names = {}
    for fd in (proc / "fd").iterdir():
        try:
            path = fd.readlink()
            if path.name != "LOCK" or not path.is_relative_to(db):
                continue
            info = fd.stat()
        except FileNotFoundError:
            continue
        key = f"{os.major(info.st_dev):02x}:{os.minor(info.st_dev):02x}:{info.st_ino}"
        names[key] = str(path.relative_to(db))
    require(len(names) == 3 and {p.split("/")[0] for p in names.values()} == {"consensus", "meta", "utxoindex"},
            "missing an active database lock")
    return names


def finish(status, pid, db_identity, start, last_alive, exited, disappeared, locks_empty, marker, workers):
    require(type(status["pid"]) is int and status["pid"] == pid and status["requested"] is True
            and type(status["returncode"]) is int and status["returncode"] == 0 and status["exitSignal"] is None
            and all(status[k] is False for k in ("forced", "timedOut", "groupRemaining", "killWaitTimedOut"))
            and status["dbBefore"] == status["dbAfter"] == db_identity and isinstance(status["dbBefore"], list)
            and len(status["dbBefore"]) == 2 and all(type(n) is int and n > 0 for n in status["dbBefore"]),
            "invalid parent stop receipt")
    request, wait, closed = (status[k] for k in ("requestMonotonicNs", "waitStartedMonotonicNs", "waitCompletedMonotonicNs"))
    require(all(type(n) is int for n in (request, wait, closed)) and start < request <= wait <= closed,
            "invalid stop interval")
    require(start <= last_alive < exited <= disappeared and request <= min(exited, locks_empty, marker),
            "inconsistent observation order")
    require(type(status["preStopLogBytes"]) is int and status["preStopLogBytes"] > 0, "missing log boundary")
    return dict(scope="one isolated peer shutdown only", pid=pid, requestNs=request,
                waitCompletedNs=closed, parentElapsedNs=closed-request, db=status["dbAfter"],
                pidfdReadyObservedNs=exited, pidGoneObservedNs=disappeared,
                lastPidfdNotReadyNs=last_alive, locksGoneObservedNs=locks_empty,
                bannerObservedNs=marker, workerSamplesAfterBanner=workers,
                ibdSuccessProven=False)


def watch(args):
    pid, log = args.pid, args.log
    proc = Path("/proc") / str(pid)
    now = time.monotonic_ns
    start = now()
    fd = os.pidfd_open(pid)
    poll = select.poll()
    poll.register(fd, select.POLLIN)
    receipt = log.with_name(log.stem + "-exit.json")
    require(not receipt.exists() and not poll.poll(0) and (proc/"exe").resolve(strict=True) == args.binary
            and (proc/"fd/1").resolve(strict=True) == log and (proc/"stat").read_text().split()[21] == str(args.ticks),
            "wrong peer, stale receipt or process already exited")
    require((proc/"ns/net").readlink() != Path("/proc/1/ns/net").readlink(), "expected an isolated network")
    require(args.db.is_absolute() and ".." not in args.db.parts, "invalid isolated database path")
    # The sender may see an overlay that is absent in the observer's mount namespace.
    info = (proc / "root" / args.db.relative_to("/")).stat()
    identity = [info.st_dev, info.st_ino]
    names = initial_locks(proc, args.db)
    locks = set(names)
    def held():
        return locks & lock_ids(pid, Path("/proc/locks").read_text().splitlines())
    require(held() == locks, "initial lock set differs")
    print(json.dumps(dict(pid=pid, ticks=args.ticks, initialLocks=names, db=identity, startNs=start)), flush=True)
    if args.check:
        os.close(fd)
        return
    marker = exited = disappeared = locks_empty = None
    last_alive = start
    workers = samples = 0
    last_state = None
    last_workers = {}
    deadline = start + args.timeout * 10**9
    with log.open("rb") as stream:
        origin = stream.seek(0, os.SEEK_END)
        pending = b""
        while now() < deadline:
            stamp = now()
            if exited is None:
                if poll.poll(0):
                    exited = now()
                else:
                    last_alive = stamp
            if marker is None:
                # The banner may span reads. Keep only a bounded suffix.
                chunk = pending + stream.read(1 << 20)
                if BANNER in chunk:
                    marker = now()
                pending = chunk[-len(BANNER):]
            held_now = held()
            if not held_now and locks_empty is None:
                locks_empty = now()
            if locks_empty is not None:
                require(not held_now, "lock reappeared")
            if not proc.exists():
                if exited is None and poll.poll(0):
                    exited = now()
                if exited is not None and disappeared is None:
                    disappeared = now()
                if exited and marker and locks_empty and receipt.is_file() and receipt.stat().st_size:
                    break
            elif exited is None:
                tasks = Counter()
                try:
                    for task in (proc/"task").iterdir():
                        if task.name != str(pid):
                            tasks[(task/"comm").read_text().strip()] += 1
                except (ProcessLookupError, FileNotFoundError):
                    # A torn scan is not evidence of worker disappearance.
                    tasks = None
                if tasks is not None:
                    if marker and tasks:
                        workers += 1
                    for key in tasks:
                        last_workers[key] = stamp
                    state = (tasks, held_now, bool(marker))
                    if state != last_state:
                        print(json.dumps(dict(observedNs=stamp, throughNs=now(), tasks=tasks, locks=sorted(held_now),
                                              banner=bool(marker))), flush=True)
                        last_state = state
            samples += 1
            time.sleep(0.05 if stamp >= args.fast_from_ns or marker or exited else 2)
        else:
            raise TimeoutError("shutdown observations incomplete")
        require(os.path.samestat(log.stat(), os.fstat(stream.fileno())), "log replaced")
    os.close(fd)
    raw = receipt.read_bytes()
    status = json.loads(raw)
    require(origin <= status["preStopLogBytes"], "late observer")
    with log.open("rb") as stream:
        stream.seek(status["preStopLogBytes"])
        require(BANNER in stream.read(8 << 20), "missing banner after request")
    require(not proc.exists() and not held() and receipt.read_bytes() == raw, "closure changed")
    report = finish(status, pid, identity, start, last_alive, exited, disappeared, locks_empty, marker, workers)
    print(json.dumps(dict(report, startTicks=args.ticks, samples=samples, lastWorkerScanStartNs=last_workers,
                          exitSha256=hashlib.sha256(raw).hexdigest())), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("pid", "ticks", "fast-from-ns", "timeout"):
        parser.add_argument("--" + flag, required=True, type=int)
    for flag in ("log", "db", "binary"):
        parser.add_argument("--" + flag, required=True, type=Path)
    parser.add_argument("--check", action="store_true")
    watch(parser.parse_args())
