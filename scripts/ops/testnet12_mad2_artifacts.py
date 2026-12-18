"""T12 binaries only. Never start services, install launchers or import keys."""
import ctypes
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


def manifest(pins, receipt):
    """Require independent pins for both build evidence and the actual binaries."""
    validate(pins)
    report = BUILD / "candidate.sha256"
    launch.check_file(report, receipt)
    sums = "".join(f"{pins[n]}  {n}\n" for n in NAMES).encode()
    require(report.read_bytes().splitlines()[0] == sha256(sums).hexdigest().encode() + b"  output/SHA256SUMS"
            and (BUILD / "output/SHA256SUMS").read_bytes() == sums, "wrong release checksums")
    subprocess.run(["sha256sum", "--quiet", "-c", report], cwd=BUILD, check=True)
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
