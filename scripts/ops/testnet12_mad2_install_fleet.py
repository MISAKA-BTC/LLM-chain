"""Controller for the four stopped unit installations. Never starts a service.

Use the independently recorded plan hashes, the four preverified unit-specific
SSH sessions and a new private records directory for each phase. Inspect the
on-host files and systemd state before any recovery after a failed operation.
"""
from concurrent.futures import ThreadPoolExecutor
import re
import subprocess

import testnet12_mad2_install as local
import testnet12_mad2_transport as transport
from testnet12_mad2_payments import document, private_directory, require
from testnet12_mad2_stage import PORTS, same
from testnet12_mad2_cutover import digest, store


def run(sessions, operations, plans, expected, locations, records, *, apply=False, installed=None):
    private_directory(records)
    require(type(apply) is bool and not any(records.iterdir())
            and set(sessions) == set(plans) == set(expected) == set(locations) == set(PORTS)
            and len({s[-1] for s in sessions.values()}) == 4, "need four sessions and new record directory")
    recheck = installed is not None
    require(not recheck or (not apply and set(installed) == set(PORTS)), "need four installed receipts")
    files = transport.sources(operations, install=True)
    common = next(iter(plans.values()))
    requests = {}
    for unit in PORTS:
        plan = plans[unit]
        require(plan["unit"] == unit and plan["operations"] == operations and digest(plan) == expected[unit]
                and all(same(plan[k], common[k]) for k in ("source", "barrier", "prior", "release", "tip")),
                "mixed unit installation plans")
        local.frozen.check_pair(unit, plan["pair"], plan["barrier"]["pairPins"][unit])
        db, seat = locations[unit]
        local.location(unit, local.launch.CANDIDATE, db)
        require(re.fullmatch(r"stopped-seat\.[a-zA-Z0-9]{8}", seat), "bad seat basename")
        request = dict(plan=plan, expected=expected[unit], db_name=db, seat_name=seat, apply=apply)
        if recheck:
            receipt = installed[unit]
            effective = receipt["effectiveSha256"]
            require(re.fullmatch("[0-9a-f]{64}", effective) and effective != local.service.PINS[unit][0]
                    and same(receipt, dict(unit=unit, installed=True, planSha256=expected[unit],
                             launcherSha256=plan["launcher"], started=False, activationAllowed=False,
                             signingAuthorized=False, effectiveSha256=effective)), "wrong prior installation")
            request["installed"] = receipt
        requests[unit] = transport.pack(files, request, install=True)
    store(records, "intent.json", dict(operations=operations, expected=expected, apply=apply, locations=locations, recheck=recheck))

    def send(unit):
        archive = requests[unit]
        r = subprocess.run([*sessions[unit], transport.command(archive)], input=archive,
                           capture_output=True, timeout=1200)
        require(r.returncode == 0, f"{unit} installation state unknown, inspect host")
        row = document(r.stdout)
        require(row["unit"] == unit and row["installed"] is (apply or recheck) and row["planSha256"] == expected[unit]
                and row["launcherSha256"] == plans[unit]["launcher"]
                and row["started"] is row["signingAuthorized"] is row["activationAllowed"] is False
                and re.fullmatch("[0-9a-f]{64}", row["effectiveSha256"])
                and (same(row, dict(installed[unit], rechecked=True)) if recheck else
                     (row["effectiveSha256"] != local.service.PINS[unit][0]) is apply), "wrong installation receipt")
        store(records, unit + ".json", row)
        return row

    with ThreadPoolExecutor(4) as pool:
        # map() cancels queued work on the first exception. Finish every
        # already planned request once and preserve all confirmed outcomes.
        jobs = {u: pool.submit(send, u) for u in PORTS}
    missing = [u for u, job in jobs.items() if job.exception() is not None]
    if missing:
        store(records, "incomplete.json", dict(unconfirmed=missing, retryAllowed=False))
        raise ValueError("unconfirmed installation, inspect " + ", ".join(missing)) from jobs[missing[0]].exception()
    rows = {u: job.result() for u, job in jobs.items()}
    store(records, "complete.json", {u: digest(r) for u, r in rows.items()})
    return rows
