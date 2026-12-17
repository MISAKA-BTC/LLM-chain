"""Reopen a stopped same-Claim fleet without loading its retired producer bond."""
import argparse
from contextlib import ExitStack
import fcntl
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import resource
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve()


def require(condition, message):
    if not condition:
        raise ValueError(message)


def load(path):
    return json.loads(path.read_bytes())


def reference(path):
    with path.open("rb") as stream:
        return {"path": str(path), "sha256": hashlib.file_digest(stream, "sha256").hexdigest()}


def save(path, value):
    with path.open("x") as stream:
        json.dump(value, stream, indent=2)
        stream.flush()
        os.fsync(stream.fileno())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("failed_operation", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--exec-reviewed", action="store_true")
    args = parser.parse_args()
    op, out = args.failed_operation.resolve(strict=True), args.out.absolute()
    evidence = op.parent
    require(out.parent == evidence, "operation must be a direct evidence directory")
    source = evidence / "native_stack_exec_v2.py"
    previous = load(op / "native-stack-exec.json")
    require(reference(source) == previous["helper"], "original stack helper differs")
    loader = importlib.util.spec_from_file_location("native_stack", source)
    stack = importlib.util.module_from_spec(loader)
    loader.loader.exec_module(stack)
    spec_file = op / "native-stack-spec.json"
    require(reference(spec_file) == previous["spec"], "original startup specification differs")
    spec = stack.validate_spec(load(spec_file))
    original = spec["argv"]
    require(original[-1] == "--source-producer" and Path(original[2]).name == "start_four.py",
            "expected a single Gen5 source producer")
    actual = original[:-1]
    env = spec["environment"]
    run = Path(env["MISAKA_ISOLATED_RUN_ROOT"])
    topology = load(Path(env["MISAKA_LOCAL_DEVNET_NODES"]))
    require(not topology.get("producerFeeCandidates") and len(topology["node"]) == 4 and
            all(not any(arg.startswith(("--palw-produce", "--palw-fee-outpoint")) for arg in row["argv"])
                for row in topology["node"]), "observer startup would select a producer")
    checkpoint = load(run / env["MISAKA_ISOLATED_RESTART_CHECKPOINT"])["checkpoint"]
    before = load(op / "before.json")
    require(checkpoint == before["checkpoint"] and reference(run / "variable-clock/clock.json")["sha256"] == before["clockSha256"]
            and reference(run / "variable-clock/origin.json") == before["origin"], "clock or checkpoint changed")
    require(not any((run / "variable-clock" / name).exists() for name in ("heartbeat-permit.json", "floor-parent")),
            "a live permit or floor exists")
    bond = load(run / "evidence/mac-devnet-short-court-rolling-three-source-producer-preflight.json")["bond"]
    bond_id = f"{bond['transactionId']}:{bond['index']}"
    keys = evidence / "continuation-replacement-keys-v10-01/keys.json"
    require(reference(keys)["sha256"] == "f8e4ded5e65cf7a4fbc45840347dbcbe3e35476ee1180847561b1c69d0c58966"
            and sum(row["bond"] == bond_id for row in load(keys)["retired"]) == 1, "original producer lacks a retirement receipt")
    record = {"schema": "same-claim-retired-producer-observer-start-v1", "checkpoint": checkpoint,
              "priorSpec": reference(spec_file), "retirementReceipt": reference(keys), "retiredBond": bond_id,
              "argv": actual, "sourceProducer": False, "helper": reference(HERE)}
    if args.exec_reviewed:
        require(load(out / "intent.json") == record, "observer intent differs")
        require(resource.getrlimit(resource.RLIMIT_STACK) == (stack.MAIN_LIMIT, stack.MAIN_LIMIT), "incorrect stack limits")
        save(out / "exec.json", {"pid": os.getpid(), "intent": reference(out / "intent.json")})
        os.chdir(spec["cwd"])
        os.execve(actual[0], actual, env)

    os.umask(0o077)
    with ExitStack() as locks:
        for path in (stack.REPO / "target/.palw-native-validation.lock",
                     evidence.parent / "t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/fleet.lock"):
            lock = locks.enter_context(path.open("r"))
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        require(shutil.disk_usage(run).free >= 24719239750, "native disk floor reached")
        previous_pid = load(op / "launch.json")["launcherPid"]
        require(subprocess.run(["/bin/ps", "-p", str(previous_pid)], capture_output=True).returncode == 1,
                "previous launcher still exists")
        for row in topology["node"]:
            for port in row["ports"].values():
                result = subprocess.run(["/usr/sbin/lsof", "-nP", "-iTCP:" + str(port), "-sTCP:LISTEN"], capture_output=True)
                require(result.returncode == 1 and not result.stdout and not result.stderr, "native port already in use")
        out.mkdir(mode=0o700)
        save(out / "intent.json", record)
        with (out / "launcher.log").open("xb") as log:
            child = subprocess.Popen([str(stack.SHELL), "-f", "-c", stack.SHELL_COMMAND, "retired-producer-observer",
                                      sys.executable, "-B", str(HERE), str(op), str(out), "--exec-reviewed"],
                                     stdout=log, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                                     cwd=spec["cwd"], env=env, start_new_session=True)
        save(out / "started.json", {"pid": child.pid, "intent": reference(out / "intent.json")})
        print(child.pid)


if __name__ == "__main__":
    main()
