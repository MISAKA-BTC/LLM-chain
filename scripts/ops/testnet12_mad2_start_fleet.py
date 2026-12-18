"""Recheck all four stopped installations and optionally issue one start per unit."""
from concurrent.futures import ThreadPoolExecutor
import re
import subprocess

import testnet12_mad2_install_fleet as fleet
from testnet12_mad2_stop_fleet import _pack
from testnet12_mad2_payments import document, private_directory, require
from testnet12_mad2_cutover import digest, store


def run(sessions, operations, plans, expected, locations, records, *, installed, start=False):
    private_directory(records)
    require(type(start) is bool and not any(records.iterdir()) and installed is not None, "need fresh start records")
    checks = records / "checks"
    checks.mkdir(mode=0o700)
    rows = fleet.run(sessions, operations, plans, expected, locations, checks, installed=installed)
    if not start:
        return rows
    files = fleet.transport.sources(operations, install=True)
    entry = "testnet12_mad2_start"
    files[entry] = subprocess.check_output(["git", "show", operations+":scripts/ops/"+entry+".py"],
                                           cwd=fleet.transport.ROOT)
    requests = {}
    for unit in fleet.PORTS:
        require(fleet.same(rows[unit], dict(installed[unit], rechecked=True))
                and digest(plans[unit]) == expected[unit], "different checked unit")
        requests[unit] = _pack(files, entry, dict(plan=plans[unit], expected=expected[unit], checked=rows[unit]))
    store(records, "intent.json", dict(operations=operations, expected=expected, start=True))

    def send(unit):
        archive = requests[unit]
        r = subprocess.run([*sessions[unit], fleet.transport.command(archive)], input=archive,
                           capture_output=True, timeout=480)
        require(r.returncode == 0, "unconfirmed start")
        row = document(r.stdout)
        require(row["unit"] == unit and row["planSha256"] == expected[unit] and row["started"] is True
                and row["signingAuthorized"] is False and type(row["pid"]) is int and row["pid"] > 0
                and re.fullmatch("[0-9a-f]{32}", row["generation"]), "wrong start receipt")
        store(records, unit+".json", row)
        return row

    with ThreadPoolExecutor(4) as pool:
        jobs = {u: pool.submit(send, u) for u in requests}
    missing = [u for u, job in jobs.items() if job.exception() is not None]
    if missing:
        store(records, "incomplete.json", dict(unconfirmed=missing, retryAllowed=False))
        raise ValueError("inspect start state on " + ", ".join(missing)) from jobs[missing[0]].exception()
    result = {u: j.result() for u, j in jobs.items()}
    store(records, "complete.json", result)
    return result
