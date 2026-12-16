"""Account for traced memory leases at a normal node shutdown, independently of IBD success."""
from collections import Counter, defaultdict
import hashlib
import json
from pathlib import Path
import argparse

from testnet12_ibd_trace import require


def number(raw):
    require(raw.isdigit() and len(raw) <= 20 and int(raw) < 1 << 64, "invalid lease counter")
    return int(raw)


class Bank:
    def __init__(self):
        self.seq = self.used = self.pending = 0
        self.waiting = {}

    def record(self, row, charged=0, promised=0):
        seq = number(row.get(b"seq", b""))
        require(seq > self.seq and seq not in self.waiting, "duplicate bank sequence")
        self.waiting[seq] = (charged, promised, row)
        while self.seq + 1 in self.waiting:
            self.seq += 1
            delta, pending, fields = self.waiting.pop(self.seq)
            self.used += delta
            self.pending += pending
            require(0 <= self.pending <= self.used, "inconsistent bank charge")
            if fields[b"event"] in (b"release", b"materialized"):
                require(number(fields.get(b"pending_after", b"")) == self.pending, "incorrect pending balance")
            if fields[b"event"] == b"release":
                require(number(fields.get(b"reserved_after", b"")) == self.used, "incorrect reserved balance")
        # Untraced mutations (e.g. Cache), missing lines or extreme skew
        # prevent a full audit. Do not buffer the remainder of a large log.
        require(len(self.waiting) < 4096, "bank sequence gap or excessive reordering")


def inspect(lines):
    # Cache allocations are not traced. Different leases can log out of bank
    # sequence order after dropping the usage lock. Track ownership by id.
    active, seen, latest = {}, set(), {}
    banks = defaultdict(Bank)
    counts, charged, returned = Counter(), Counter(), Counter()
    digest = hashlib.sha256()
    size = 0
    shutdown = None
    for index, line in enumerate(lines, 1):
        digest.update(line)
        size += len(line)
        require(line.endswith(b"\n"), "incomplete log line")
        if b"Kaspad main is returning; process exit pending" in line:
            require(shutdown is None, "multiple shutdowns")
            shutdown = size - len(line)
        if b"transport mono_us=" not in line:
            continue
        require(shutdown is None, "trace after shutdown")
        tokens = line.split(b"transport mono_us=", 1)[1].split()
        require(tokens and tokens[0].isdigit(), "missing timestamp")
        fields = [part.split(b"=", 1) for part in tokens[1:] if b"=" in part]
        row = dict(fields)
        event = row.get(b"event")
        require(event is not None, "missing event")
        if event in (b"budget_refused", b"native_refused"):
            banks[number(row.get(b"bank", b""))].record(row)
            continue
        if event not in (b"reserve", b"release", b"materialized", b"split", b"merge", b"grow"):
            require(b"bank" not in row, "unknown bank event")
            continue
        require(len(fields) == len(row), "repeated lease field")

        def n(key):
            return number(row.get(key, b""))

        bank, key = n(b"bank"), n(b"lease")
        require(bank and key, "tracing disabled")
        op = event.decode()
        counts[op] += 1
        if event in (b"reserve", b"split"):
            require(key not in seen, "duplicate lease")
            seen.add(key)
            kind = row.get(b"class")
            require(kind in (b"Transport", b"Native", b"Snapshot"), "unknown memory class")
            amount = n(b"bytes")
            if event == b"reserve":
                require(row.get(b"pending") in (b"true", b"false"), "missing allocation phase")
                pending = amount if row[b"pending"] == b"true" else 0
                charged[kind.decode()] += amount
                banks[bank].record(row, amount, pending)
            else:
                source = active.get(n(b"source"))
                require(source and source[:2] == [bank, kind] and source[2] >= amount, "incorrect split source")
                pending = min(amount, source[3])
                require(n(b"pending_bytes") == pending, "incorrect split phase")
                source[2] -= amount
                source[3] -= pending
            active[key] = [bank, kind, amount, pending]
        entry = active.get(key)
        require(entry and entry[0] == bank and entry[1] == row.get(b"class", entry[1]), f"unknown lease at line {index}")
        label = entry[1].decode()
        if event == b"merge":
            source = active.get(n(b"source"))
            require(source and source is not entry and source[:2] == entry[:2]
                    and source[2:] == [n(b"bytes"), n(b"pending_bytes")], "incorrect transfer")
            entry[2] += source[2]
            entry[3] += source[3]
            source[2:] = [0, 0]  # Its Drop must still be observed.
        elif event == b"grow":
            extra = n(b"additional")
            entry[2] += extra
            entry[3] += extra
            require(entry[2] == n(b"bytes"), "growth differs")
            charged[label] += extra
            banks[bank].record(row, extra, extra)
        elif event in (b"materialized", b"release"):
            require(row.get(b"class") == entry[1] and row.get(b"external_failed") == b"false"
                    and n(b"pending_released") == entry[3], "unconfirmed release")
            banks[bank].record(row, -entry[2] if event == b"release" else 0, -entry[3])
            entry[3] = 0
            if event == b"release":
                require(entry[2] == n(b"bytes"), "release differs")
                returned[label] += entry[2]
                del active[key]
                seq = n(b"seq")
                if bank not in latest or seq > latest[bank][0]:
                    latest[bank] = (seq, n(b"reserved_after"), n(b"pending_after"))
    require(shutdown is not None and not active and charged == returned, "missing shutdown or outstanding reservations")
    require(charged["Native"] > 0 and charged["Transport"] > 0, "missing native or transport trace")
    require(all(not b.waiting and b.used == b.pending == 0 for b in banks.values()), "incomplete bank history")
    # A retry compares this receipt with the one persisted at shutdown.
    # JSON object keys are strings and the three counters form an array.
    releases = {str(bank): list(row) for bank, row in latest.items()}
    return dict(scope="observed-leases-only", observedLeasesReleased=True, leases=len(seen),
                events=counts, chargedBytes=charged, returnedBytes=returned, logBytes=size, shutdownOffset=shutdown,
                logSha256=digest.hexdigest(), lastReleaseSeqReservedPending=releases)


def inspect_log(log):
    exit_file = log.with_name(log.stem + "-exit.json")
    raw = exit_file.read_bytes()
    status = json.loads(raw)
    require(type(status["returncode"]) is int and status["returncode"] == 0 and status["requested"] is True
            and status["exitSignal"] is None and all(status[k] is False for k in
            ("forced", "timedOut", "groupRemaining", "killWaitTimedOut")), "unclean shutdown")
    before = log.stat()
    with log.open("rb") as stream:
        result = inspect(stream)
    after = log.stat()
    length = status["preStopLogBytes"]
    require(type(length) is int and 0 < length <= result["shutdownOffset"], "shutdown precedes stop request")
    require((before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns) ==
            (after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns)
            and after.st_size == result["logBytes"] and raw == exit_file.read_bytes(), "changed during read")
    return dict(result, log=log.name, pid=status["pid"], preStopLogBytes=length, exitSha256=hashlib.sha256(raw).hexdigest())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("logs", type=Path, nargs="+")
    for path in parser.parse_args().logs:
        print(json.dumps(inspect_log(path)), flush=True)
