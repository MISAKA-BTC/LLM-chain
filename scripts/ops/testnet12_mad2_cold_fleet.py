"""One pass over four independently authenticated seats. Does not change service state."""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
from io import BytesIO
import re
import subprocess
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

import testnet12_mad2_transport as transport
from testnet12_mad2_cold_pair import check_pair, service
from testnet12_mad2_cutover import digest, store
from testnet12_mad2_payments import canonical, document, private_directory, require


def archives(operations, action, previous):
    files = transport.sources(operations, install=True)
    entries = {name + ".py": data for name, data in files.items()}
    for name, source in (("__main__.py", "ops/testnet12_mad2_cold_pair.py"),
                         ("seat.sh", "drills/testnet12_stopped_seat_backup.sh")):
        entries[name] = subprocess.check_output(["git", "show", operations + ":scripts/" + source],
                                                cwd=transport.ROOT)
    requests = {}
    for unit in service.PINS:
        data = BytesIO()
        with ZipFile(data, "w") as archive:
            entries["policy.json"] = canonical(dict(unit=unit, action=action, previous=previous.get(unit)))
            for name, payload in sorted(entries.items()):
                archive.writestr(ZipInfo(name), payload, compress_type=ZIP_DEFLATED)
        requests[unit] = data.getvalue()
    return requests


def validate(unit, row):
    require(set(row) == {"db", "seat", "pair", "pin"}
            and re.fullmatch(r"stopped-database\.[a-z0-9_]{8}", row["db"])
            and re.fullmatch(r"stopped-seat\.[a-zA-Z0-9]{8}", row["seat"]), "wrong backup location")
    check_pair(unit, row["pair"], row["pin"])


def run(sessions, operations, records, *, action="inspect", previous=None, expected=None):
    private_directory(records)
    require(not any(records.iterdir()) and set(sessions) == set(service.PINS)
            and len({s[-1] for s in sessions.values()}) == 4, "need fresh records and four hosts")
    require(action in ("inspect", "capture", "recheck"), "unknown action")
    if action == "recheck":
        require(set(previous) == set(expected) == set(sessions), "incomplete pins")
        for unit, row in previous.items():
            validate(unit, row)
            require(digest(row) == expected[unit], "changed capture")
    else:
        require(previous is expected is None, "unexpected prior record")
    requests = archives(operations, action, previous or {})
    store(records, "intent.json", dict(operations=operations, action=action, expected=expected,
                                      requests={u: sha256(v).hexdigest() for u, v in requests.items()}))

    def send(unit):
        data = requests[unit]
        r = subprocess.run([*sessions[unit], transport.command(data)], input=data,
                           capture_output=True, timeout=1800)
        require(r.returncode == 0, "unconfirmed cold backup response")
        row = document(r.stdout)
        if action == "inspect":
            require(row["unit"] == unit and row["effectiveSha256"] == service.PINS[unit][0]
                    and type(row["pid"]) is int and row["pid"] >= 0, "wrong ordinary unit")
        else:
            validate(unit, row)
            if action == "recheck":
                require(digest(row) == expected[unit], "different generation")
        store(records, unit + ".json", row)
        return row

    with ThreadPoolExecutor(4) as pool:
        jobs = {u: pool.submit(send, u) for u in sessions}
    missing = [u for u, job in jobs.items() if job.exception() is not None]
    if missing:
        store(records, "incomplete.json", dict(unconfirmed=missing, retryAllowed=False))
        raise ValueError("inspect " + ", ".join(missing)) from jobs[missing[0]].exception()
    rows = {u: job.result() for u, job in jobs.items()}
    if action != "inspect":
        require(len({r["pin"] for r in rows.values()}) == 4, "duplicate stopped generation")
    store(records, "complete.json", {u: digest(r) for u, r in rows.items()})
    return rows


def prepare(sessions, operations, records, *, root, receipt, release, tracked, stops):
    """Only after normal stop. Save independent receipts and plans without installing."""
    import testnet12_mad2_install as install
    import testnet12_mad2_isolation as isolation
    from testnet12_mad2_cold_pair import BASE
    from testnet12_mad2_balances import digest as query_digest, QUERY

    private_directory(records)
    require(not any(records.iterdir()) and query_digest(tracked) == QUERY, "wrong records or query")
    require(set(stops) == set(sessions) and all(r["unit"] == u and r["receipt"] == receipt
            and re.fullmatch("[1-9][0-9]*", r["stoppedSince"])
            and re.fullmatch("[0-9a-f]{64}", r["bootSha256"]) for u, r in stops.items()),
            "wrong stop receipts")
    source = install.frozen.capture.restore(root, receipt, operations=operations, release=release)
    require(source["pins"]["node"] == install.frozen.NODE, "different ordinary binary")
    for name in ("capture", "openings", "recheck", "plans"):
        (records / name).mkdir(mode=0o700)
    store(records, "source.json", dict(operations=operations, receipt=receipt, release=release))
    previous = run(sessions, operations, records / "capture", action="capture")
    require(all(row["pair"][k] == stops[u][k] for u, row in previous.items()
                for k in ("bootSha256", "stoppedSince")), "different stopped service generation")
    expected = {u: digest(row) for u, row in previous.items()}
    pins = {u: row["pin"] for u, row in previous.items()}
    store(records, "pins.json", dict(pairs=pins, captures=expected))

    def inspect(unit):
        row = previous[unit]
        archival = source["ordinary_after"][unit]["service"]["archivalFlag"]
        result = isolation.inspect(sessions[unit], operations, unit, db=BASE / row["db"],
                                   pair=row["pair"], pin=pins[unit], tracked=tracked, archival=archival)
        store(records / "openings", unit + ".json", result)
        return result

    with ThreadPoolExecutor(4) as pool:
        jobs = {u: pool.submit(inspect, u) for u in sessions}
    missing = [u for u, job in jobs.items() if job.exception() is not None]
    if missing:
        store(records / "openings", "incomplete.json", dict(unconfirmed=missing, retryAllowed=False))
        raise ValueError("inspect " + ", ".join(missing)) from jobs[missing[0]].exception()
    openings = {u: job.result() for u, job in jobs.items()}
    fresh = run(sessions, operations, records / "recheck", action="recheck", previous=previous, expected=expected)
    plans = install.plans(root, receipt, operations=operations, release=release, pins=pins,
                          pairs={u: row["pair"] for u, row in fresh.items()}, openings=openings)
    locations = {u: [row["db"], row["seat"]] for u, row in fresh.items()}
    for unit, plan in plans.items():
        store(records / "plans", unit + ".json", plan)
    result = dict(expected={u: digest(plan) for u, plan in plans.items()}, locations=locations)
    store(records, "complete.json", result)
    return dict(plans=plans, **result)
