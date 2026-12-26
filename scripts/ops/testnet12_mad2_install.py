"""Install the reviewed T12 MAD2 start path on one normally stopped ordinary host.

Call only from the authenticated controller after the four cold openings agree.
The operator must retain the independent plan digest outside the transfer.
Never start, sign, submit, overwrite an existing file or automatically retry.
"""
from hashlib import sha256
import os
import re
import subprocess
from tempfile import NamedTemporaryFile

import testnet12_mad2_bundle as bundle
import testnet12_mad2_dispatch as dispatch
import testnet12_mad2_stopped_match as frozen
import testnet12_mad2_unit as service
import testnet12_recovery_pair as recovery
from testnet12_mad2_payments import document, private_directory, require, sync_directory
from testnet12_mad2_stage import check_tip, launch, same
from testnet12_mad2_stopped import cold, location


def plans(root, expected, *, operations, release, pins, pairs, openings):
    barrier = frozen.match(root, expected, operations=operations, release=release, pins=pins,
                           pairs=pairs, openings=openings)
    inputs = frozen.capture.restore(root, expected, operations=operations, release=release)
    return {r["unit"]: dict(unit=r["unit"], operations=operations, source=service.SOURCE, barrier=barrier,
                            prior=inputs["pins"], release=release, tip=inputs["tip"].hex(),
                            preview=r["launcherPreviewSha256"], launcher=inputs["launchers"][r["unit"]],
                            pair=pairs[r["unit"]]) for r in inputs["previews"]}


def publish(path, data, mode):
    """Create complete bytes on the target filesystem with no replacement."""
    with NamedTemporaryFile(dir=path.parent, prefix=".t12-install-") as tmp:
        tmp.write(data)
        tmp.flush()
        os.fchmod(tmp.fileno(), mode)
        os.fsync(tmp.fileno())
        os.link(tmp.name, path)
    sync_directory(path.parent)
    launch.check_file(path, sha256(data).hexdigest())
    st = path.stat()
    require(st.st_nlink == 1 and st.st_uid == os.geteuid() and st.st_mode & 0o7777 == mode, "unsafe installation")


def stopped(unit, pair):
    row = cold.stopped(unit, cold.DB)
    require(row["bootSha256"] == pair["bootSha256"]
            and row["InactiveEnterTimestampMonotonic"] == pair["stoppedSince"], "different stop")
    if unit == launch.IBM:
        dispatch.empty_inbox()
    return row


def install(plan, expected, *, db_name, seat_name, apply=False, installed=None):
    """With apply=False execute all pre-write checks, including a fresh stopped pair verification."""
    require(type(apply) is bool and frozen.capture.digest(plan) == expected, "different installation plan")
    require(installed is None or (apply is False and isinstance(installed, dict)), "conflicting installation phase")
    unit = plan["unit"]
    barrier = plan["barrier"]
    pins = barrier["pairPins"]
    require(unit in service.PINS and set(pins) == set(service.PINS) and len(set(pins.values())) == 4
            and all(re.fullmatch("[a-f0-9]{64}", p) and int(p, 16) for p in [barrier["receipt"], *pins.values()])
            and barrier["matched"] == 4 and barrier["diagnosticOnly"] is True
            and barrier["deploymentAuthorized"] is barrier["activationAllowed"] is barrier["signingAuthorized"] is False
            and plan["source"] == service.SOURCE and plan["prior"]["node"] == frozen.NODE, "incomplete cold review")
    pair = plan["pair"]
    frozen.check_pair(unit, pair, pins[unit])
    db = location(unit, launch.CANDIDATE, db_name)
    require(re.fullmatch(r"stopped-seat\.[a-zA-Z0-9]{8}", seat_name), "wrong seat location")
    seat = db.parent / seat_name
    directory = service.ordinary.ROOT / (unit + ".d")
    target = directory / service.OVERRIDE
    private_directory(service.ROOT)
    require(directory.resolve(strict=True) == directory and directory.is_dir()
            and directory.stat().st_uid == os.geteuid() and not directory.stat().st_mode & 0o022
            and (installed is not None or (not os.path.lexists(service.START) and not os.path.lexists(target))),
            "unsafe or prior installation")
    before = stopped(unit, pair)
    state = service.observe(unit, integrated=installed is not None)
    require(state["pid"] == 0, "service not stopped")
    tip = bytes.fromhex(plan["tip"])
    require(sha256(tip).hexdigest() == plan["prior"]["tip"], "different tip")
    report = document(tip)
    cp = report["before"]["checkpoint"]
    require(barrier["selected"] == cp["block"] and same(barrier["daa"], cp["daa"])
            and same(barrier["virtual"], report["candidate"]["daa"]), "different frozen parent")
    script, _, stage = bundle.prepare(unit, plan["prior"], plan["release"], plan["preview"])
    check_tip(report, stage)
    data = script.encode()
    require(sha256(data).hexdigest() == plan["launcher"], "changed integrated launcher")
    preview = service.ROOT / ("preview-" + plan["launcher"])
    launch.check_file(preview, plan["launcher"])
    meta = preview.stat()
    require(meta.st_uid == os.geteuid() and meta.st_nlink == 1 and meta.st_mode & 0o7777 == 0o600,
            "unsafe preview")
    # expected=None checks the actual stopped DB and seat, not only the archived files.
    current = recovery.verify(unit, db, seat, pair["manifestSha256"], source=launch.CANDIDATE,
                              integrated=installed is not None)
    require(same(pair, current), "different recovery pair")
    require(stopped(unit, pair) == before and service.observe(unit, integrated=installed is not None) == state, "unit drift")
    if installed is not None:
        receipt = dict(unit=unit, installed=True, planSha256=expected, effectiveSha256=state["effectiveSha256"],
                       launcherSha256=plan["launcher"], started=False, activationAllowed=False, signingAuthorized=False)
        require(same(receipt, installed), "different installation receipt")
        for path, mode, content in ((service.START, 0o700, data), (target, 0o644, service.BODY)):
            info = path.lstat()
            require(info.st_mode == 0o100000 | mode and info.st_uid == os.geteuid() and info.st_nlink == 1
                    and path.read_bytes() == content, "changed installed file")
        require(stopped(unit, pair) == before and service.observe(unit, integrated=True) == state,
                "changed after installation")
        return dict(receipt, rechecked=True)
    if apply:
        publish(service.START, data, 0o700)
        require(stopped(unit, pair) == before and service.observe(unit, integrated=False) == state, "unit drift")
        publish(target, service.BODY, 0o644)
        subprocess.run(["systemctl", "daemon-reload"], check=True, timeout=60)
        state = service.observe(unit, integrated=True)
        launch.check_file(service.START, plan["launcher"])
        require(state["pid"] == 0 and stopped(unit, pair) == before, "stop changed after installation")
    return dict(unit=unit, installed=apply, planSha256=expected, effectiveSha256=state["effectiveSha256"],
                launcherSha256=plan["launcher"], started=False, activationAllowed=False, signingAuthorized=False)


def main():
    import sys
    import zipfile
    from testnet12_mad2_payments import canonical
    os.umask(0o077)
    with zipfile.ZipFile(sys.argv[0]) as archive:
        request = document(archive.read("policy.json"))
    require(set(request) - {"installed"} == {"plan", "expected", "db_name", "seat_name", "apply"}, "bad unit request")
    print(canonical(install(**request)).decode())
