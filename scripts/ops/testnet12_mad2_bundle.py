"""Bind the reviewed 7ad4e4638 MAD2 launcher to the journal-capable integration build.

This only reconstructs a script and inspects processes. Supply authenticated
SHA256 pins from the completed release outside the staged directory. Do not
install a diagnostic preview or enable a packet before a fresh cutover check.
"""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import os
from pathlib import Path
import re
import subprocess

import testnet12_mad2_unit as service_unit
from testnet12_mad2_handoff import launch, require, reviewed_script, same
from testnet12_ordinary_service import profile_observation

SOURCE = service_unit.SOURCE
ROOT = service_unit.ROOT
PACKET = Path("/root/testnet12-mad2-service/registrant-smol-1/first/heartbeat.json")
ENV = "MISAKA_HEARTBEAT_MAD2_PACKET"
LEGACY = "MISAKA_T12_HEARTBEAT_MAD2_PACKET"


def check_release(pins):
    require(set(pins) == {"kaspad", "misaka", "misaka-dnsseeder"} and len(set(pins.values())) == 3,
            "incomplete or duplicate release")
    def check(name):
        digest = pins[name]
        require(re.fullmatch("[0-9a-f]{64}", digest) and int(digest, 16), "bad artifact pin")
        path = ROOT / name
        launch.check_file(path, digest, SOURCE)
        require(os.access(path, os.X_OK) and not path.stat().st_mode & 0o022, "unsafe executable")

    with ThreadPoolExecutor(3) as pool:
        list(pool.map(check, pins))


def packet_environment(unit, data):
    expected = [f"{ENV}={PACKET}".encode()] if unit == launch.IBM else []
    actual = [v for v in data.split(b"\0") if v.partition(b"=")[0] in (ENV.encode(), LEGACY.encode())]
    require(unit in launch.TEMPLATES and actual == expected, "unexpected packet source")


def prepare(unit, prior, pins, preview, *, prepared=None):
    """Verify both profile decoders and the exact earlier per-host preview."""
    require(set(prior) == {"node", "seeder", "profile", "native", "tip"}, "missing ordinary pins")
    # The ordinary decoder uses only the old, independently pinned executables.
    # Join the release checks before invoking any integrated executable.
    with ThreadPoolExecutor(1) as pool:
        verified = pool.submit(check_release, pins)
        script, identity, stage = reviewed_script(unit, prior["node"], prior["seeder"], prior["profile"],
                                                  prior["native"], prepared=prepared)
        verified.result()
    require(sha256(script.encode()).hexdigest() == preview, "wrong prior launcher")
    profile = launch.NEW / f"mad2-{prior['profile']}.json"
    native = subprocess.run([str(ROOT / "misaka-dnsseeder"), "--network-id", "testnet-12", "--check-profile",
                             "--override-params-file", str(profile)], check=True, timeout=60,
                            env={"PATH": "/usr/bin:/bin"}, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL).stdout
    require(sha256(native).hexdigest() == prior["native"], "successor profile decoder differs")
    replace = launch.previous.replace_once
    updated = replace(script, f"BIN={launch.NEW}/kaspad\n", f"BIN={ROOT}/kaspad\n")
    updated = replace(updated, prior["node"], pins["kaspad"])
    guard = f"[[ -z ${{{ENV}+x}} && -z ${{{LEGACY}+x}} ]] || exit 78\n"
    if unit == launch.IBM:
        guard += f"export {ENV}={PACKET}\n"
    final = launch.previous.FINAL_EXEC
    updated = replace(updated, final, guard + final)
    require(launch.capture(updated) == launch.capture(script), "candidate changed node arguments")
    launch.check_file(profile, prior["profile"])
    check_release(pins)
    return updated, identity, stage


def inspect(unit, prior, pins, preview, approved_launcher):
    script, identity, stage = prepare(unit, prior, pins, preview)
    path = ROOT / "start-mad2"
    require(sha256(script.encode()).hexdigest() == approved_launcher, "different integrated launcher")
    checkpoint = (launch.previous.CHECKPOINT + identity["params"]).partition("=")[2]
    expected = launch.capture(script)

    return _observe(unit, prior, pins, approved_launcher, identity, stage, expected, checkpoint, path)


def _observe(unit, prior, pins, approved_launcher, identity, stage, expected, checkpoint, path):
    def read():
        state = service_unit.observe(unit, integrated=True)
        launch.check_file(path, approved_launcher)
        pid, args = launch._live_arguments(unit, ROOT, path, checkpoint)
        require(args == expected, "integrated arguments changed")
        packet_environment(unit, (Path("/proc") / str(pid) / "environ").read_bytes())
        require(state["pid"] == pid and state["generation"], "unit process changed")
        return pid, profile_observation(unit, pid, args, identity), state

    pid, service, state = read()
    check_release(pins)
    launch.check_file(launch.NEW / f"mad2-{prior['profile']}.json", prior["profile"])
    require(same(read(), (pid, service, state)), "integrated service changed")
    return dict(unit=unit, sourceCommit=SOURCE, binarySha256=pins["kaspad"], cliSha256=pins["misaka"],
                seederSha256=pins["misaka-dnsseeder"], profileSha256=prior["profile"], nativeSha256=prior["native"],
                launcherSha256=approved_launcher, **identity, activationDaa=stage["activation_daa"], service=service,
                diagnosticOnly=True, activationAllowed=False, deploymentAuthorized=False, signingAuthorized=False)
