"""T12 binaries only. Never start services, install launchers or import keys."""
import ctypes
import json
from hashlib import sha256
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
from tempfile import TemporaryDirectory
import zipfile

import testnet12_mad2_unit as unit
import testnet12_ordinary_launcher as launch
from testnet12_mad2_payments import canonical, document, private_directory, require, sync_directory

NAMES = ("kaspad", "misaka", "misaka-dnsseeder")
BUILD = Path("/root/t12-rc-release-d423c70c4-30835/gate322-d5390e931")
LOADER = "/lib64/ld-linux-x86-64.so.2"
CHUNK = 1 << 20


def validate(pins):
    require(set(pins) == set(NAMES) and len(set(pins.values())) == 3
            and all(re.fullmatch("[0-9a-f]{64}", x) and int(x, 16) for x in pins.values()), "bad release pins")


def abi(path):
    # Only after SHA256 and source verification. Do not inherit library search paths.
    require(os.uname().machine == "x86_64", "incompatible CPU")
    with path.open("rb") as stream:
        head = stream.read(20)
    require(head[:7] == b"\x7fELF\x02\x01\x01" and head[18:] == b"\x3e\x00", "wrong ELF machine")
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C"}
    headers = subprocess.check_output(["readelf", "-lW", path], env=env, text=True)
    require(f"[Requesting program interpreter: {LOADER}]" in headers, "unexpected ELF loader")
    libs = subprocess.check_output([LOADER, "--list", path], env=env, text=True)
    require("not found" not in libs and "libc.so.6 => /" in libs, "library resolution failed")


def inspect(root, pins, source):
    validate(pins)
    private_directory(root)
    sizes = {}
    for name in NAMES:
        path = root / name
        meta = path.lstat()
        require(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid() and meta.st_nlink == 1
                and stat.S_IMODE(meta.st_mode) == 0o700, "unsafe binary")
        launch.check_file(path, pins[name], source)
        abi(path)
        sizes[name] = meta.st_size
    return sizes


# d5390e9316, checked before release completion. See linux-inputs-365.json.
FIXED_SHA256 = "7c3fa300296552a154d8a05131afeb4680f07561b07a5c0f10fa035ede57fde2"
RELEASE_START_NS = 1797588097520894482
PENDING = {"output/SHA256SUMS", "release322.log", "release322.metrics"}


def build_receipt(raw, pins):
    """Require the reviewed 20 entries and exactly the three final outputs."""
    validate(pins)
    lines = raw.splitlines(keepends=True)
    require(len(lines) == 23 and all(re.fullmatch(rb"[0-9a-f]{64}  [A-Za-z0-9./-]+\n", line)
                                    for line in lines), "incomplete build inventory")
    entries = {line[66:-1].decode(): line[:64].decode() for line in lines}
    require(len(entries) == len(lines) and PENDING <= entries.keys(), "duplicate or missing build output")
    fixed = b"".join(sorted((line for line in lines if line[66:-1].decode() not in PENDING),
                            key=lambda line: line[66:]))
    require(sha256(fixed).hexdigest() == FIXED_SHA256, "wrong regression or build input")
    sums = "".join(f"{pins[n]}  {n}\n" for n in NAMES).encode()
    require(entries["output/SHA256SUMS"] == sha256(sums).hexdigest(), "wrong release checksums")
    return entries


def finished():
    require((BUILD/"result322").read_bytes() == b"success\n", "build or restoration not confirmed")
    log = (BUILD/"release322.log").read_bytes().splitlines()
    require(log and re.fullmatch(rb" +Finished `release` profile \[optimized\] target\(s\) in [0-9hms. ]+",
                                 log[-1]), "missing release completion")
    last = None
    with (BUILD/"release322.metrics").open("rb") as samples:
        for line in samples:
            row = json.loads(line)
            at = row["at"]
            require(type(at) is int and (at == RELEASE_START_NS if last is None else at > last),
                    "unexpected release sample")
            events = row["stats"]["memory.events"].splitlines()
            require(all(events.count(k+" 0") == 1 and sum(x.startswith(k+" ") for x in events) == 1
                        for k in ("oom", "oom_kill", "oom_group_kill")), "release memory failure")
            last = at
    require(last is not None and last > RELEASE_START_NS, "missing release samples")


def manifest(pins, receipt):
    """Require independent pins for both build evidence and the actual binaries."""
    private_directory(BUILD)
    report = BUILD / "candidate.sha256"
    require(report.resolve(strict=True) == report and report.is_file(), "unexpected report path")
    raw = report.read_bytes()
    require(sha256(raw).hexdigest() == receipt, "build receipt digest mismatch")
    for name, pin in build_receipt(raw, pins).items():
        launch.check_file(BUILD / name, pin)
    finished()
    return inspect(BUILD / "output", pins, unit.SOURCE)


def publish(src, dst):
    # Linux renameat2 NOREPLACE, including the case of an existing empty directory.
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.renameat2(-100, os.fsencode(src), -100, os.fsencode(dst), 1):
        err = ctypes.get_errno()
        raise OSError(err, os.strerror(err))
    sync_directory(dst.parent)


def receive(pins, sizes, stream, service):
    validate(pins)
    require(service in unit.PINS and set(sizes) == set(NAMES)
            and all(type(k) is int and 0 < k <= 1 << 30 for k in sizes.values()), "bad release sizes or unit")
    dest = unit.ROOT
    private_directory(dest.parent)
    require(not os.path.lexists(dest), "existing candidate, inspect before proceeding")
    floor = (64 if service == "misaka-t12-seat5.service" else 12) << 30
    require(shutil.disk_usage(dest.parent).free > floor + sum(sizes.values()), "low space")
    with TemporaryDirectory(dir=dest.parent, prefix=".t12-delivery-") as work:
        root = Path(work) / "release"
        root.mkdir(mode=0o700)
        for name in NAMES:
            count = sizes[name]
            with (root / name).open("xb") as out:
                while count:
                    data = stream.read(min(CHUNK, count))
                    require(data, "short release")
                    out.write(data)
                    count -= len(data)
                out.flush()
                os.fchmod(out.fileno(), 0o700)
                os.fsync(out.fileno())
        require(not stream.read(1), "trailing release bytes")
        require(inspect(root, pins, unit.SOURCE) == sizes, "different release sizes")
        sync_directory(root)
        require(shutil.disk_usage(dest.parent).free > floor, "low space after transfer")
        publish(root, dest)


def main():
    with zipfile.ZipFile(sys.argv[0]) as package:
        policy = document(package.read("policy.json"))
    service, action, pins = policy["unit"], policy["action"], policy["pins"]
    before = unit.observe(service, integrated=False)
    if action == "ordinary":
        sizes = inspect(launch.NEW, pins, launch.CANDIDATE)
        require(not os.path.lexists(unit.ROOT), "existing candidate")
    else:
        require(before["pid"] > 1 and before["generation"], "ordinary service stopped")
        if action in ("manifest", "export"):
            require(service == "misaka-t12-seat5.service", "wrong builder")
            sizes = manifest(pins, policy["receipt"])
            if action == "export":
                require(sizes == policy["sizes"], "wrong build sizes")
                for name in NAMES:
                    with (BUILD / "output" / name).open("rb") as inp:
                        shutil.copyfileobj(inp, sys.stdout.buffer, CHUNK)
                return
        else:
            require(action in ("receive", "verify"), "unknown action")
            if action == "receive":
                receive(pins, policy["sizes"], sys.stdin.buffer, service)
            require(not os.path.lexists(unit.START), "launcher already staged")
            sizes = inspect(unit.ROOT, pins, unit.SOURCE)
            require(sizes == policy["sizes"], "wrong destination sizes")
    require(before == unit.observe(service, integrated=False), "service changed")
    sys.stdout.buffer.write(canonical(dict(unit=service, action=action, active=before["pid"] > 1,
                                          sizes=sizes, pins=pins, glibc=os.confstr("CS_GNU_LIBC_VERSION"),
                                          machine=os.uname().machine, deploymentAuthorized=False)))
