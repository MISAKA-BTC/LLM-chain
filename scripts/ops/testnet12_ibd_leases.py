"""Account for traced memory leases at a normal node shutdown, independently of IBD success."""
from collections import Counter, defaultdict
import hashlib
import json
from pathlib import Path
import argparse

from testnet12_ibd_trace import require


REFUSALS = (b"budget_refused", b"native_refused")
CLASSES = (b"Transport", b"Native", b"Snapshot")


def number(raw):
    require(raw.isdigit() and len(raw) <= 20 and int(raw) < 1 << 64, "invalid lease counter")
    return int(raw)


class Bank:
    def __init__(self):
        self.seq = self.used = self.pending = 0
        self.waiting = {}
        self.classes = Counter()
        self.limits = {}
        self.refusals = Counter()
        self.first_refusal = {}

    def refusal(self, row):
        # Same locked snapshot as MemoryBudget::charge_observed. No charge
        # occurs on either local failure or a subsequent external veto.
        def n(key):
            return number(row.get(key, b""))

        def flag(key, expected):
            require(row.get(key) == (b"true" if expected else b"false"), f"incorrect {key!r}")

        def reading(key):
            return None if row.get(key) == b"NA" else n(key)

        kind = row.get(b"class")
        native = row[b"event"] == b"native_refused"
        require(kind in CLASSES and native == (kind == b"Native"), "incorrect refusal class")
        require(row.get(b"request_pending") in (b"true", b"false"), "missing refusal phase")
        for label in (*CLASSES, b"Cache"):
            require(n(label.lower() + b"_bytes") == self.classes[label], "incorrect class balance")
        require(n(b"pending_bytes") == self.pending, "incorrect refusal pending")
        probe = reading(b"probe_bytes")
        flag(b"probe_measured", probe is not None)
        live = None if probe is None else max(0, probe - self.pending)
        require(reading(b"live_left") == live, "incorrect live headroom")
        # The probe is supplied by the caller. Its auxiliary measurements
        # have no universal formula relating them to available headroom.
        for key in (b"host_bytes", b"cgroup_bytes", b"lazyfree_age_ms"):
            reading(key)
        n(b"lazyfree_eligible_bytes")
        require(row.get(b"lazyfree_status"), "missing probe status")

        cap, other = (b"native", b"class") if native else (b"class", b"native")
        require(other + b"_left" not in row and b"min_" + other not in row, "ambiguous class limit")
        total, left = n(b"total_left"), n(cap + b"_left")
        for label, limit in ((b"total", total + self.used), (kind, left + self.classes[kind])):
            require(limit < 1 << 64 and self.limits.setdefault(label, limit) == limit, "inconsistent bank limit")
        minimum = min(total, left) if live is None else min(total, left, live)
        require(n(b"local_available") == minimum, "incorrect local availability")
        flag(b"min_total", total == minimum)
        flag(b"min_" + cap, left == minimum)
        flag(b"min_live", live == minimum)
        require(row.get(b"kind") == (b"local" if n(b"bytes") > minimum else b"external"), "incorrect refusal kind")

        # Count one decision even when multiple local ceilings tie. External
        # vetoes occurred after local admission and have no local cause.
        reason = "external"
        if row[b"kind"] == b"local":
            reason = "+".join(name for name, value in (("total", total), ("class", left), ("live", live))
                              if value == minimum)
        key = kind.decode() + ":" + reason
        self.refusals[key] += 1
        # Bank sequence, not log write order, determines the first refusal.
        if key not in self.first_refusal:
            self.first_refusal[key] = dict(seq=self.seq, requestedBytes=n(b"bytes"), localAvailableBytes=minimum,
                                           pendingBytes=self.pending, hostBytes=reading(b"host_bytes"),
                                           cgroupBytes=reading(b"cgroup_bytes"))

    def record(self, row, charged=0, promised=0, kind=None):
        seq = number(row.get(b"seq", b""))
        require(seq > self.seq and seq not in self.waiting, "duplicate bank sequence")
        self.waiting[seq] = (charged, promised, row, kind or row.get(b"class"))
        while self.seq + 1 in self.waiting:
            self.seq += 1
            delta, pending, fields, label = self.waiting.pop(self.seq)
            if fields[b"event"] in REFUSALS:
                self.refusal(fields)
                continue
            self.used += delta
            self.pending += pending
            self.classes[label] += delta
            require(0 <= self.pending <= self.used <= self.limits.get(b"total", (1 << 64) - 1)
                    and 0 <= self.classes[label] <= self.limits.get(label, (1 << 64) - 1), "inconsistent bank charge")
            if fields[b"event"] in (b"release", b"materialized"):
                require(number(fields.get(b"pending_after", b"")) == self.pending, "incorrect pending balance")
            if fields[b"event"] == b"release":
                require(number(fields.get(b"reserved_after", b"")) == self.used, "incorrect reserved balance")
        # Untraced mutations (e.g. Cache), missing lines or extreme skew
        # prevent a full audit. Do not buffer the remainder of a large log.
        require(len(self.waiting) < 4096, "bank sequence gap or excessive reordering")


def inspect(lines, *, refusals=False):
    return _inspect(lines, loopback=False, refusals=refusals)


def inspect_loopback_leases(lines):
    """Transport-only test binary. Never returns a node shutdown receipt."""
    return _inspect(lines, loopback=True)


def _inspect(lines, *, loopback, refusals=False):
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
        if loopback and line.startswith(b"test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;"):
            require(shutdown is None, "multiple test results")
            shutdown = size - len(line)
        if b"Kaspad main is returning; process exit pending" in line:
            require(not loopback, "node trace in loopback test")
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
        if event not in REFUSALS and event not in (b"reserve", b"release", b"materialized", b"split", b"merge", b"grow"):
            require(b"bank" not in row, "unknown bank event")
            continue
        require(len(fields) == len(row) and b"mono_us" not in row, "repeated lease field")

        def n(key):
            return number(row.get(key, b""))

        bank = n(b"bank")
        require(bank, "tracing disabled")
        if event in REFUSALS:
            banks[bank].record(row)
            continue
        key = n(b"lease")
        require(key, "tracing disabled")
        op = event.decode()
        counts[op] += 1
        if event in (b"reserve", b"split"):
            require(key not in seen, "duplicate lease")
            seen.add(key)
            kind = row.get(b"class")
            require(kind in CLASSES, "unknown memory class")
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
            banks[bank].record(row, extra, extra, entry[1])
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
    if loopback:
        require(set(charged) == {"Transport"} and charged["Transport"] > 0, "expected transport-only reservations")
    else:
        require(charged["Native"] > 0 and charged["Transport"] > 0, "missing native or transport trace")
    require(all(not b.waiting and b.used == b.pending == 0 for b in banks.values()), "incomplete bank history")
    # A retry compares this receipt with the one persisted at shutdown.
    # JSON object keys are strings and the three counters form an array.
    releases = {str(bank): list(row) for bank, row in latest.items()}
    if loopback:
        return dict(scope="synthetic-loopback-leases", leases=len(seen), chargedBytes=charged["Transport"],
                    returnedBytes=returned["Transport"], lastReleaseSeqReservedPending=releases, logSha256=digest.hexdigest())
    result = dict(scope="observed-leases-only", observedLeasesReleased=True, leases=len(seen),
                events=counts, chargedBytes=charged, returnedBytes=returned, logBytes=size, shutdownOffset=shutdown,
                logSha256=digest.hexdigest(), lastReleaseSeqReservedPending=releases)
    if refusals:
        result["refusalsByBank"] = {str(key): dict(bank.refusals) for key, bank in banks.items()}
        result["firstRefusalByBank"] = {str(key): bank.first_refusal for key, bank in banks.items()}
    return result


def inspect_log(log, *, refusals=False):
    exit_file = log.with_name(log.stem + "-exit.json")
    raw = exit_file.read_bytes()
    status = json.loads(raw)
    require(type(status["returncode"]) is int and status["returncode"] == 0 and status["requested"] is True
            and status["exitSignal"] is None and all(status[k] is False for k in
            ("forced", "timedOut", "groupRemaining", "killWaitTimedOut")), "unclean shutdown")
    before = log.stat()
    with log.open("rb") as stream:
        result = inspect(stream, refusals=refusals)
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
    parser.add_argument("--refusals", action="store_true", help="include verified rejection counts by bank and limiting resource")
    args = parser.parse_args()
    for path in args.logs:
        print(json.dumps(inspect_log(path, refusals=args.refusals)), flush=True)
