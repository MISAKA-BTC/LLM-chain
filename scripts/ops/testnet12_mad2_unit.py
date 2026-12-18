"""Verify the installed ordinary unit or its single MAD2 override, without writing either."""
from hashlib import sha256
from pathlib import Path
import subprocess

import testnet12_ordinary_unit as ordinary

require = ordinary.require
SOURCE = "d5390e9316250a653c6dcc225e08e7c2f62485cf"
ROOT = Path("/root") / ("palw-node-candidate-" + SOURCE[:9])
START = ROOT / "start-mad2"
OVERRIDE = "z" * 82 + "-mad2-" + SOURCE[:9] + ".conf"
BODY = f"[Service]\nExecStart=\nExecStart={START}\n".encode()

# 7ad4e4638, checked against the original units and transformed launchers on each host.
# Each entry pins systemctl cat (including prior drop-ins), then start-candidate.
PINS = {
    "kaspad-t12.service": (
        "cdb7ba12d897f1612b156f1984b3136b9b87caad76130e3d47959d82c1ffba0a",
        "7c6e496fd5a755015a06dd5a18d6930d5b464752049d3913b106d2541a8ad380",
    ),
    "misaka-t12-node0.service": (
        "dd00024468dbde0a7ac7bfd088d5e33cec8242189368f7a772d1349ba90a2a7c",
        "4dae01cfd1a192573104110aff056cc09ab232d1dc8ca17a6550e679e0ab636a",
    ),
    "misaka-t12-seat5.service": (
        "d2d2c08d2e09258c5c7556e138d25c9aaea4e7a5ec40e5b1c4d092c868142223",
        "a0c9547846176129fd3b60f5539ee2a455367f148716f1149ff8e91849e6074d",
    ),
    "misaka-t12-seat7.service": (
        "4f3b4db9e726a3a706b921c9de93a5ff4cf6c9bdeed43b7a0159cbe54a6d8bbe",
        "cae3fc6b6c63574b82a665d8c67f71c52f80aed7a579470061e02340b46623ab",
    ),
}


def check(unit, props, data, *, integrated):
    require(unit in PINS and type(integrated) is bool, "unknown service or mode")
    fragment = ordinary.ROOT / unit
    directory = ordinary.ROOT / (unit + ".d")
    require(props["LoadState"] == "loaded" and props["NeedDaemonReload"] == "no"
            and props["FragmentPath"] == str(fragment), "unit not loaded from expected fragment")
    launcher = START if integrated else ordinary.LAUNCHERS["candidate"]
    prefix = f"{{ path={launcher} ; argv[]={launcher} ; ignore_errors=no ; "
    command = props["ExecStart"]
    require(command.startswith(prefix) and command.count("path=") == 1, "effective command changed")
    paths = props["DropInPaths"].split()
    headers = [line[2:].decode() for line in data.splitlines() if line.startswith(b"# /") and line.endswith(b".conf")]
    require(paths == headers and len(paths) == len(set(paths)), "drop-in list changed")
    base = data
    if integrated:
        override = directory / OVERRIDE
        suffix = f"\n# {override}\n".encode() + BODY
        require(paths and paths[-1] == str(override) and data.endswith(suffix), "wrong MAD2 override")
        base = data[:-len(suffix)]
        paths = paths[:-1]
    require(paths and paths[-1] == str(directory / ordinary.OVERRIDE)
            and sha256(base).hexdigest() == PINS[unit][0], "different ordinary unit")
    return dict(unit=unit, integrated=integrated, effectiveSha256=sha256(data).hexdigest(),
                launcher=str(launcher), deploymentAuthorized=False)


def observe(unit, *, integrated):
    require(unit in PINS, "unknown service")
    fields = "LoadState,NeedDaemonReload,FragmentPath,DropInPaths,ExecStart,InvocationID,MainPID,NRestarts"

    def read():
        raw = subprocess.check_output(["systemctl", "show", unit, "--property=" + fields], text=True)
        return dict(line.split("=", 1) for line in raw.splitlines())

    props = read()
    data = subprocess.check_output(["systemctl", "cat", unit])
    result = check(unit, props, data, integrated=integrated)
    require(data == subprocess.check_output(["systemctl", "cat", unit]) and props == read(),
            "unit changed during inspection")
    return dict(result, generation=props["InvocationID"], pid=int(props["MainPID"]), restarts=int(props["NRestarts"]))
