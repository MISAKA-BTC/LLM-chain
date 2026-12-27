"""Preconnect four T12 guards. Require an explicit stop and a fresh common point."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from io import BytesIO
import re
import subprocess
from zipfile import ZipFile, ZIP_DEFLATED

import testnet12_mad2_cutover as archive
import testnet12_mad2_transport as transport
from testnet12_mad2_window import Channel, PORTS
from testnet12_mad2_payments import canonical, document, private_directory, require


class Guard(Channel):
    command = staticmethod(transport.command)
    binding = None

    def receive(self):
        row = super().receive()
        if self.binding is None:
            self.binding = row.pop("binding")
            require(re.fullmatch("[0-9a-f]{64}", self.binding), "missing ordinary binding")
        return row

    def check(self, point):
        require(self.seq == 0, "already inspected")
        self.seq = 1
        self.process.stdin.write(canonical(dict(binding=self.binding, point=point))+b"\n")
        self.process.stdin.flush()
        row = self.receive()
        generation = row["generation"]
        require(re.fullmatch("[0-9a-f]{64}", generation["bootSha256"])
                and all(type(generation[k]) is int and generation[k] > 0 for k in ("activeSince", "execSince")),
                "missing guard generation")
        require(row["unit"] == self.unit and row["binding"] == self.binding
                and re.fullmatch("[0-9a-f]{64}", row["token"]), "unexpected guard reply")
        return row

    def stop(self, token):
        require(self.mode == "stop" and self.seq == 1, "stop unavailable")
        self.seq = 2
        raw, _ = self.process.communicate(canonical(dict(stop=token))+b"\n", timeout=320)
        require(self.process.returncode == 0, "stop unconfirmed")
        row = document(raw)
        require(row["unit"] == self.unit and row["token"] == token
                and re.fullmatch("[0-9a-f]{64}", row["bootSha256"])
                and re.fullmatch("[1-9][0-9]*", row["stoppedSince"]), "wrong stop receipt")
        return row


def _sources(operations):
    files = transport.sources(operations, native=True)
    files.update(transport.sources(operations, window=True))
    files.update(transport.sources(operations, install=True))
    for module in ("testnet12_mad2_stop_guard", "testnet12_mad2_cold_pair", "testnet12_mad2_stop_reconcile",
                   "testnet12_tb1_maintenance"):
        files[module] = subprocess.check_output(["git", "show", operations+":scripts/ops/"+module+".py"],
                                                cwd=transport.ROOT)
    return files


def _pack(files, entry, policy):
    data = BytesIO()
    with ZipFile(data, "w", compression=ZIP_DEFLATED) as z:
        for name, payload in files.items():
            z.writestr(name+".py", payload)
        z.writestr("__main__.py", files[entry])
        z.writestr("policy.json", canonical(policy))
    return data.getvalue()


@contextmanager
def connect(operations, sessions, peers, node, *, mode="inspect"):
    require(mode in ("inspect", "stop") and set(sessions) == set(peers) == set(PORTS)
            and len({s[-1] for s in sessions.values()}) == len(set(peers.values())) == 4,
            "need four different ordinary hosts")
    files = _sources(operations)

    def start(unit):
        policy = dict(unit=unit, node=node, peer=peers[unit], mode=mode)
        data = _pack(files, "testnet12_mad2_stop_guard", policy)
        guard = Guard(sessions[unit], data, peers[unit])
        guard.unit, guard.mode, guard.operations = unit, mode, operations
        return guard

    with ThreadPoolExecutor(4) as pool:
        jobs = {u: pool.submit(start, u) for u in PORTS}
        try:
            yield {u: j.result() for u, j in jobs.items()}
        finally:
            for j in jobs.values():
                if not j.exception():
                    pool.submit(j.result().close)


def run(guards, records, *, operations, root, receipt, release, stop=False):
    private_directory(records)
    require(type(stop) is bool and not any(records.iterdir()) and set(guards) == set(PORTS),
            "wrong guard set or record directory")
    inputs = archive.restore(root, receipt, operations=operations, release=release)
    report = document(inputs["tip"])
    cp, candidate = report["before"]["checkpoint"], report["candidate"]
    point = dict(block=cp["block"], daa=cp["daa"], virtual=candidate["daa"], parents=candidate["parents"])
    for unit, guard in guards.items():
        require(guard.unit == unit and guard.operations == operations
                and guard.mode == ("stop" if stop else "inspect")
                and guard.binding == archive.digest(inputs["ordinary_after"][unit]), "wrong ordinary service")
    archive.store(records, "intent.json", dict(receipt=receipt, operations=operations, point=point, stop=stop))
    with ThreadPoolExecutor(4) as pool:
        checks = {u: pool.submit(g.check, point) for u, g in guards.items()}
        rows = {u: j.result() for u, j in checks.items()}
        archive.fleet.check_closing({u: r["point"] for u, r in rows.items()}, report)
        require(len({r["token"] for r in rows.values()}) == 4, "duplicate acknowledgement")
        archive.store(records, "checked.json", rows)
        if not stop:
            return rows

        def issue(unit):
            result = guards[unit].stop(rows[unit]["token"])
            generation = rows[unit]["generation"]
            require(result["bootSha256"] == generation["bootSha256"]
                    and int(result["stoppedSince"]) > generation["activeSince"], "different stop generation")
            result["receipt"] = receipt
            archive.store(records, unit+".json", result)
            return result
        jobs = {u: pool.submit(issue, u) for u in PORTS}
    missing = [u for u, j in jobs.items() if j.exception() is not None]
    if missing:
        archive.store(records, "incomplete.json", dict(unconfirmed=missing, retryAllowed=False))
        raise ValueError("inspect stop state on " + ", ".join(missing)) from jobs[missing[0]].exception()
    stopped = {u: j.result() for u, j in jobs.items()}
    archive.store(records, "complete.json", stopped)
    return stopped


def inspect_after_stop(sessions, operations, records, *, checked, confirmed, receipt):
    """Fresh observations only. Never send a stop or infer permission to start."""
    from testnet12_mad2_stop_reconcile import reconcile
    private_directory(records)
    require(not any(records.iterdir()) and set(sessions) == set(checked) == set(PORTS)
            and set(confirmed) <= set(PORTS) and len({s[-1] for s in sessions.values()}) == 4,
            "need four distinct hosts and new records")
    files = _sources(operations)
    archive.store(records, "intent.json", dict(operations=operations, receipt=receipt,
                                              checked=archive.digest(checked), confirmed=archive.digest(confirmed)))

    def inspect(unit):
        data = _pack(files, "testnet12_mad2_stop_reconcile", dict(unit=unit, expected=checked[unit]["generation"]))
        response = subprocess.run([*sessions[unit], transport.command(data)], input=data,
                                  timeout=150, capture_output=True)
        require(response.returncode == 0, "unconfirmed inspection on " + unit)
        row = document(response.stdout)
        require(row["unit"] == unit and row["startAuthorized"] is False, "wrong host or permissions")
        archive.store(records, unit+".json", row)
        return row

    with ThreadPoolExecutor(4) as pool:
        jobs = {u: pool.submit(inspect, u) for u in PORTS}
    missing = [u for u in jobs if jobs[u].exception() is not None]
    if missing:
        archive.store(records, "incomplete.json", dict(unconfirmed=missing, retryAllowed=False))
        raise ValueError("inspect hosts " + ", ".join(missing)) from jobs[missing[0]].exception()
    result = reconcile(checked, confirmed, {u: job.result() for u, job in jobs.items()}, receipt)
    archive.store(records, "complete.json", result)
    return result
