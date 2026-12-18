"""Stage one ordinary T12 launcher locally. Never install a unit or start a node."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import mmap
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

sys.path.append(str(Path(__file__).resolve().parents[1] / "drills"))
import testnet12_candidate_launcher as previous


OLD = Path("/root/palw-node-candidate-2b67d21d6")
ORIGINAL = "2b67d21d62e08d232139eed1afa4c9e1469e9e29"
CANDIDATE = "7ad4e4638f3aba175d4fbdded8594f1297669093"
NEW = Path("/root") / ("palw-node-candidate-" + CANDIDATE[:9])
IBM = "misaka-t12-node0.service"
RELAY = "kaspad-t12.service"
TEMPLATES = {
    IBM: "2398bda0f7432ad3f0370d9872d2524bd52a320f2e4a088d13572acd0179d132",
    RELAY: "cb7767214b39f014948cecd6d8aca76eaa703011dbb632eff29850327384ff41",
    "misaka-t12-seat5.service": "19bcc48b8a6c2b7d4f9ad633a7a6b01c222882912d748871225ce7c06427d486",
    "misaka-t12-seat7.service": "37bc61d9f5f5d16cb588688d88cc197a8cecea160d6cfed8f240de90ea20a21a",
}
MANIFEST = "104105d85a01ec5d9568fd5b6b6176ce335458ef6446adb0c82b7dd3635607bc"


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def check_file(path, digest, commit=None):
    require(path.resolve(strict=True) == path and path.is_file(), "unexpected file path")
    with path.open("rb") as stream:
        actual = hashlib.file_digest(stream, "sha256").hexdigest()
        require(actual == digest, "file digest mismatch")
        if commit is not None:
            with mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as binary:
                require(binary.find(commit.encode("ascii")) != -1, "missing embedded source commit")


def pinned_inputs():
    profile = OLD / "profile.json"
    check_file(profile, previous.PROFILE)
    declarations = OLD / "declarations"
    manifest = (declarations / "SHA256SUMS").read_bytes()
    require(hashlib.sha256(manifest).hexdigest() == MANIFEST, "unexpected declaration manifest")
    inputs = [os.fsencode(f"--override-params-file={profile}")]
    for line in manifest.decode("ascii").splitlines():
        match = re.fullmatch(r"([0-9a-f]{64})  ([0-9a-f]{128})\.declaration", line)
        require(match, "invalid declaration")
        digest, cid = match.groups()
        path = declarations / (cid + ".declaration")
        check_file(path, digest)
        inputs.append(os.fsencode(f"--palw-class-carriage={cid}:{path}"))
    require(len(inputs) == len(set(inputs)) == 4, "expected three class declarations")
    return inputs


ENV_CHECKPOINT = "KASPAD_TRUSTED_CHECKPOINT"
STALE_CHECKPOINT = previous.OLD_CHECKPOINT.partition("=")[2]
CURRENT_CHECKPOINT = previous.NEW_CHECKPOINT.partition("=")[2]


def check_environment(unit, bundle, raw):
    expected = STALE_CHECKPOINT if bundle == OLD else CURRENT_CHECKPOINT
    _check_environment(unit, expected, raw)


def _check_environment(unit, expected, raw):
    # Only the relay inherits a checkpoint from its unit. Other KASPAD_ overrides
    # (including an external WAL directory) are not in this release profile.
    supplied = [item for item in raw.split(b"\0") if item.startswith(b"KASPAD_")]
    require(supplied == ([f"{ENV_CHECKPOINT}={expected}".encode()] if unit == RELAY else []),
            "unrecognized effective node environment")


def live_arguments(unit, bundle, *, recovered=False):
    launcher = NEW / "recover-v8" if recovered else bundle / "start-candidate"
    checkpoint = STALE_CHECKPOINT if bundle == OLD and not recovered else CURRENT_CHECKPOINT
    return _live_arguments(unit, bundle, launcher, checkpoint)


def _live_arguments(unit, bundle, launcher, checkpoint):
    def show(key):
        return subprocess.check_output(["systemctl", "show", unit, "-p", key, "--value"],
                                       stderr=subprocess.DEVNULL, text=True).strip()

    require(show("ActiveState") == "active", "service is not active")
    paths = re.findall(r"\bpath=([^ ;]+)", show("ExecStart"))
    require(paths == [str(launcher)], "wrong active launcher")
    pid = int(show("MainPID"))
    proc = Path("/proc") / str(pid)
    require(pid > 1 and (proc / "exe").samefile(bundle / "kaspad"), "wrong running binary")
    _check_environment(unit, checkpoint, (proc / "environ").read_bytes())
    argv = (proc / "cmdline").read_bytes()
    require(argv.endswith(b"\0") and int(show("MainPID")) == pid, "unit changed")
    return pid, argv[:-1].split(b"\0")[1:]


def capture(script):
    # The shared helper silences stdout. Also suppress inherited Bash stderr
    # (including syntax errors), which could otherwise expose a local argument.
    saved = os.dup(2)
    try:
        with open(os.devnull, "wb") as sink:
            os.dup2(sink.fileno(), 2)
            return previous.read_arguments(script)
    finally:
        os.dup2(saved, 2)
        os.close(saved)


def transform(unit, template, digest, live, inputs, *, recovered=False):
    require(unit in TEMPLATES and re.fullmatch("[0-9a-f]{64}", digest) and (digest == previous.NODE) == recovered,
            "invalid candidate identity")
    require(template.rstrip().endswith(previous.FINAL_EXEC), "unexpected final exec")
    target = OLD if recovered else NEW
    new = previous.replace_once(template, f"BIN={OLD}/kaspad\n", f"BIN={target}/kaspad\n")
    if unit == RELAY:
        guard = '[[ $(sha256sum "$BIN" | cut -d" " -f1) == ' + previous.NODE + ' ]] || exit 78'
    else:
        guard = "EXPECT_SHA=" + previous.NODE
    require(guard + "\n" in template and template.count(previous.NODE) == 1, "unexpected binary guard")
    new = previous.replace_once(new, previous.NODE, digest)
    new, n = re.subn(r"""(?<![^\s(])(?:'--yes'|"--yes"|--yes)(?=[\s)])""", "", new)
    require(n == 1, "unexpected confirmation flag")
    # The installed relay unit still exports the previous params ID. Preserve
    # its DAA and hash on both the upgrade and the restored-v8 launcher.
    if unit == RELAY:
        new = previous.replace_once(new, previous.FINAL_EXEC,
                                    f'[[ -z ${{{ENV_CHECKPOINT}+x}} || ${{{ENV_CHECKPOINT}:-}} == {STALE_CHECKPOINT} '
                                    f'|| ${{{ENV_CHECKPOINT}:-}} == {CURRENT_CHECKPOINT} ]] || exit 78\n'
                                    f'export {ENV_CHECKPOINT}={CURRENT_CHECKPOINT}\n' + previous.FINAL_EXEC)
    else:
        new = previous.replace_once(new, previous.FINAL_EXEC,
                                    '[[ -z ${KASPAD_TRUSTED_CHECKPOINT+x} ]] || exit 78\n' + previous.FINAL_EXEC)
    # The relay does not have the seat launchers' environment guard.
    new = previous.replace_once(new, previous.FINAL_EXEC,
                                '[[ -z ${KASPAD_RESET_DB+x} && -z ${KASPAD_NONINTERACTIVE+x} && -z ${KASPAD_CONFIGFILE+x} ]] || exit 78\n'
                                + previous.FINAL_EXEC)
    flags = [arg.partition(b"=")[0] for arg in live]
    require(flags.count(b"--yes") == live.count(b"--yes") == 1 and b"--reset-db" not in flags,
            "unsafe database flags")
    require(b"--rocksdb-wal-dir" not in flags, "external WAL not covered by this release")
    require(b"--configfile" not in flags and not any(re.match(rb"^-(?!-)[^=]*C", f) for f in flags),
            "configuration file can override database guards")
    require([a for a, f in zip(live, flags) if f in (b"--override-params-file", b"--palw-class-carriage")] == inputs,
            "unexpected paid profile or declarations")
    checkpoints = [a for a, f in zip(live, flags) if f == b"--trusted-checkpoint"]
    require(checkpoints == ([previous.NEW_CHECKPOINT.encode()] if unit == IBM else []), "unexpected checkpoint")
    require(capture(template) == live, "running arguments differ from launcher")
    require(capture(new) == [a for a in live if a != b"--yes"], "unexpected candidate arguments")
    return new


def recovery_script(unit, template, live, inputs):
    # Use this only with the verified pre-upgrade DB. Keep the safety guards on both paths.
    return transform(unit, template, previous.NODE, live, inputs, recovered=True)


def source_inputs(unit, commit, digest):
    require(unit in TEMPLATES and re.fullmatch("[0-9a-f]{64}", digest), "invalid unit or digest")
    require(commit in (ORIGINAL, CANDIDATE), "unknown ordinary source")
    if commit == ORIGINAL:
        check_file(OLD / "kaspad", previous.NODE, ORIGINAL)
        require(digest == previous.NODE, "wrong original digest")
    else:
        require(digest != previous.NODE, "original binary is not a candidate")
        with ThreadPoolExecutor(2) as pool:
            original = pool.submit(check_file, OLD / "kaspad", previous.NODE, ORIGINAL)
            candidate = pool.submit(check_file, NEW / "kaspad", digest, CANDIDATE)
            original.result()
            candidate.result()
        require(os.access(NEW / "kaspad", os.X_OK), "candidate is not executable")
    template = (OLD / "start-candidate").read_bytes()
    require(hashlib.sha256(template).hexdigest() == TEMPLATES[unit], "unknown installed launcher")
    return template.decode(), pinned_inputs()


def inspect_running(unit, commit, digest, *, recovered=False):
    """Check the effective executable, launcher and arguments. Never report private argv."""
    require(not recovered or commit == ORIGINAL, "recovery inspection requires the original source")
    bundle = OLD if commit == ORIGINAL else NEW
    template, inputs = source_inputs(unit, commit, digest)
    live_mode = {"recovered": True} if recovered else {}
    pid, live = live_arguments(unit, bundle, **live_mode)
    from testnet12_ordinary_service import observation
    first = observation(unit, pid, live)
    expected = template
    original = capture(template)
    if recovered:
        expected = recovery_script(unit, template, original, inputs)
    elif commit == CANDIDATE:
        expected = transform(unit, template, digest, original, inputs)
    launcher_sha = hashlib.sha256(expected.encode()).hexdigest()
    check_file(NEW / "recover-v8" if recovered else bundle / "start-candidate", launcher_sha)
    require(live == (original if commit == ORIGINAL and not recovered else [a for a in original if a != b"--yes"]),
            "running arguments differ from launcher")
    require(live_arguments(unit, bundle, **live_mode) == (pid, live), "running service changed")
    last = observation(unit, pid, live)
    require(first == last, "service identity changed")
    stale = unit == RELAY and commit == ORIGINAL and not recovered
    mode = {"recoveredLauncher": True, "snapshotVerified": False} if recovered else {}
    return dict(unit=unit, sourceCommit=commit, binarySha256=digest, launcherSha256=launcher_sha,
                service=first, inheritedCheckpointMismatch=stale,
                profileSha256=previous.PROFILE, declarationsSha256=MANIFEST, argumentsMatched=True,
                diagnosticOnly=True, deploymentAuthorized=False, activationAllowed=False, **mode)


def stage(unit, digest, recovery=False):
    template, inputs = source_inputs(unit, CANDIDATE, digest)
    pid, live = live_arguments(unit, OLD)
    candidate = (recovery_script(unit, template, live, inputs) if recovery else
                 transform(unit, template, digest, live, inputs))
    require(live_arguments(unit, OLD) == (pid, live), "running service changed")
    # Publish only a complete file. Linking fails if any destination already exists.
    with tempfile.NamedTemporaryFile(dir=NEW) as out:
        out.write(candidate.encode())
        out.flush()
        os.fchmod(out.fileno(), 0o700)
        os.fsync(out.fileno())
        os.link(out.name, NEW / ("recover-v8" if recovery else "start-candidate"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--unit", required=True, choices=sorted(TEMPLATES))
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--commit", required=True, choices=(ORIGINAL, CANDIDATE))
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--inspect-running", action="store_true", help="check the live service without staging")
    action.add_argument("--inspect-recovered", action="store_true", help="check a live recover-v8 service without attesting to the restored snapshot")
    action.add_argument("--stage", action="store_true", help="stage the ordinary candidate launcher")
    action.add_argument("--recovery", action="store_true", help="stage the guarded legacy launcher for restored v8 only")
    args = parser.parse_args()
    try:
        if args.inspect_running or args.inspect_recovered:
            report = inspect_running(args.unit, args.commit, args.sha256, recovered=args.inspect_recovered)
            print(json.dumps(report, sort_keys=True))
            return int(report["inheritedCheckpointMismatch"])
        require(args.commit == CANDIDATE, "staging requires the integrated source")
        stage(args.unit, args.sha256, args.recovery)
    except (OSError, ValueError, RuntimeError, KeyError, TypeError, IndexError, subprocess.SubprocessError) as exc:
        reason = type(exc).__name__
        print("launcher check refused:", reason, file=sys.stderr)
        return 1
    print("Ordinary launcher staged, service unchanged.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
