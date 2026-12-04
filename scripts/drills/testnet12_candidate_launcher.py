"""Prepare the approved testnet-12 launcher without installing a unit or starting a node."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import shlex
import subprocess
import tempfile

OLD_BIN = "/root/bmr1-rollout-e4da2f2-20261202/kaspad"
HOTFIX = "c06b3e6b60f22d1a2bef92fcebc1f07d3a1fb4dcd17a1e3064df67b56009ae87"
NODE = "145099f419dcf57e74d34d84bc2fb0c23a0a0e4899b79007f63b1def8572d05a"
PROFILE = "39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9"
CHECKPOINT = ("--trusted-checkpoint=21645:"
              "a26dbd3aa7cc57523c72be688fb7aa81c7347303c775b36b61d8bfc238eac0deca1ed61e0a00a8f9858db8a127e030317499dbead8770a7cc0f967dfcb1f520e:")
OLD_CHECKPOINT = CHECKPOINT + "edf472294c89dab0e64e625dbdfcd039b91081b05f89eacf8ba2aa25baa3a189"
NEW_CHECKPOINT = CHECKPOINT + "448983ffa0f2894f09516b529a3734fdaeea071d888859185d5a0ef7d146623d"
FINAL_EXEC = 'exec "$BIN" "${ARGS[@]}"'


def replace_once(script, before, after):
    if script.count(before) != 1:
        raise ValueError("unexpected installed launcher structure")
    return script.replace(before, after)


def read_arguments(script):
    # Run the original shell checks but intercept its unique final exec. Keep arguments local.
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / "args"
        capture = r"""printf '%s\0' "${ARGS[@]}" > """ + shlex.quote(str(out))
        command = replace_once(script, FINAL_EXEC, capture)
        subprocess.run(["bash", "-n"], input=command.encode(), check=True)
        subprocess.run(["bash", "-s"], input=command.encode(), stdout=subprocess.DEVNULL, check=True)
        data = out.read_bytes()
        if not data.endswith(b"\0"):
            raise ValueError("launcher did not reach its final exec")
        return data[:-1].split(b"\0")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("template", "bundle", "declarations", "output"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--unit", required=True)
    args = parser.parse_args()
    bundle = args.bundle.resolve(strict=True)
    unit_start = subprocess.check_output(["systemctl", "show", args.unit, "-p", "ExecStart", "--value"], text=True)
    configured = re.findall(r"\bpath=([^ ;]+)", unit_start)
    if configured != [str(args.template.resolve(strict=True))]:
        raise ValueError("template is not the active unit launcher")
    template = args.template.read_text()
    pid = int(subprocess.check_output(["systemctl", "show", args.unit, "-p", "MainPID", "--value"]))
    proc = Path("/proc") / str(pid)
    live = (proc / "cmdline").read_bytes().rstrip(b"\0").split(b"\0")
    if pid <= 1 or (proc / "exe").resolve() != Path(OLD_BIN):
        raise ValueError("unit is not running the Hotfix")
    original = read_arguments(template)
    if live[1:] != original:
        raise ValueError("installed launcher does not reproduce the live Hotfix arguments")
    if any(a.split(b"=")[0] in (b"--override-params-file", b"--palw-class-carriage") for a in original):
        raise ValueError("live profile or class declarations need reconciliation")
    raw_manifest = args.declarations.read_bytes()
    if hashlib.sha256(raw_manifest).hexdigest() != "104105d85a01ec5d9568fd5b6b6176ce335458ef6446adb0c82b7dd3635607bc":
        raise ValueError("unexpected candidate declaration set")
    manifest = raw_manifest.decode("ascii").splitlines()
    if len(manifest) != 3 or len(set(manifest)) != 3:
        raise ValueError("expected three distinct class declarations")
    checks = [(NODE, bundle / "kaspad"), (PROFILE, bundle / "profile.json")]
    additions = [f"--override-params-file={bundle / 'profile.json'}"]
    for line in manifest:
        match = re.fullmatch(r"([0-9a-f]{64})  ([0-9a-f]{128})\.declaration", line)
        if not match:
            raise ValueError("invalid declaration manifest")
        digest, class_id = match.groups()
        path = bundle / "declarations" / (class_id + ".declaration")
        checks.append((digest, path))
        additions.append(f"--palw-class-carriage={class_id}:{path}")
    guards = []
    for expected, path in checks:
        with path.open("rb") as file:
            if hashlib.file_digest(file, "sha256").hexdigest() != expected:
                raise ValueError(f"digest mismatch for {path.name}")
        guards.append(f"[[ $(sha256sum {shlex.quote(str(path))} | cut -d' ' -f1) == {expected} ]] || exit 78")
    candidate = replace_once(template, "BIN=" + OLD_BIN, "BIN=" + shlex.quote(str(bundle / "kaspad")))
    candidate = replace_once(candidate, HOTFIX, NODE)
    extra = "ARGS+=(" + shlex.join(additions) + ")"
    candidate = replace_once(candidate, FINAL_EXEC, "\n".join([*guards[1:], extra, FINAL_EXEC]))
    expected_args = original.copy()
    checkpoints = [arg for arg in original if arg.split(b"=")[0] == b"--trusted-checkpoint"]
    if checkpoints or args.unit == "misaka-t12-node0.service":
        if args.unit != "misaka-t12-node0.service" or checkpoints != [OLD_CHECKPOINT.encode()]:
            raise ValueError("unrecognized operator checkpoint")
        candidate = replace_once(candidate, OLD_CHECKPOINT, NEW_CHECKPOINT)
        expected_args[original.index(checkpoints[0])] = NEW_CHECKPOINT.encode()
    if read_arguments(candidate) != [*expected_args, *map(os.fsencode, additions)]:
        raise ValueError("candidate arguments differ from the running seat and approved additions")
    with args.output.open("x") as file:
        os.fchmod(file.fileno(), 0o700)
        file.write(candidate)
    print(f"{args.unit}: verified {len(original)} live arguments, pinned candidate and three declarations; "
          f"checkpoint profile bindings updated: {len(checkpoints)}")


if __name__ == "__main__":
    main()
