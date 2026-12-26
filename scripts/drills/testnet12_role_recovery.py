#!/usr/bin/env python3
"""Verify a closed ROLE V2 session on private copies. Default is inspection only.

Use Python 3.11+ on the original Mac with --control-dir pointing to the trusted
postrun_role.py directory, --destination an empty directory outside the session,
and --additional-growth-bytes the measured allowance beyond six logical DBs.
--execute starts only isolated node processes. The sole non-read RPC is addPeer
to the copied donor. Preserve the destination, including incomplete runs.
"""
import argparse
from contextlib import closing, contextmanager, ExitStack
import json
import os
import re
import hashlib
import struct
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import sys
import time


class RecoveryStopped(BaseException):
    """Shutdown and capacity signals must escape RPC retry loops."""


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


DARWIN_NODE_STACK_PREFIX = ("/bin/bash", "--noprofile", "--norc", "-c",
            'ulimit -S -s 65520 && exec "$@"', "role-recovery")


def node_stack_prefix():
    """Match the Mac drill launcher. RUST_MIN_STACK only sizes spawned Rust threads."""
    if sys.platform != "darwin":
        return []
    import resource

    minimum = 65_520 * 1024
    soft, hard = resource.getrlimit(resource.RLIMIT_STACK)
    require(hard == resource.RLIM_INFINITY or hard >= minimum, "Mac node stack ceiling below 65520 KiB")
    if soft == resource.RLIM_INFINITY or soft >= minimum:
        return []
    # The Python host may be unable to grow its own main thread stack. The clean
    # child sets its soft limit before exec, preserving its PID and argv verbatim.
    return list(DARWIN_NODE_STACK_PREFIX)



def save(path, value):
    with path.open("x") as stream:
        json.dump(value, stream, indent=2)
        stream.write("\n")
        stream.flush()
        os.fsync(stream.fileno())


def load_controls(directory):
    require(directory.resolve(strict=True) == directory, "use the absolute trusted control path")
    preparation = directory.parent / "preparation"
    sys.dont_write_bytecode = True
    sys.path[:0] = [str(directory), str(preparation)]
    import postrun_role as control
    import role_profile_argv as routes
    require(control.CONTROL == directory and Path(control.__file__) == directory / "postrun_role.py"
            and Path(routes.__file__) == preparation / "role_profile_argv.py", "control import mismatch")
    return control, routes


def ibd_attempt(lines, endpoint, *, closed=False):
    """Only the last attempt may qualify. A partial log line cannot complete it."""
    start = finish = None
    attempts = 0
    for line in lines:
        if not line.endswith("\n"):
            require(not closed or "IBD " not in line, "incomplete final IBD record")
            continue
        if "IBD started with peer " in line:
            attempts += 1
            require(line.rstrip().endswith("IBD started with peer " + endpoint), "unexpected IBD source")
            start, finish = line.strip(), None
        elif "IBD with peer " in line:
            require("IBD with peer " + endpoint + " " in line, "unexpected IBD endpoint")
            if "completed with error" in line:
                start = finish = None
            elif line.rstrip().endswith("completed successfully"):
                require(start is not None, "IBD completion without start")
                finish = line.strip()
    return dict(attempt=attempts, events=[start, finish]) if finish else None


def check_ibd(lines, endpoint):
    observed = ibd_attempt(lines, endpoint)
    return observed["events"] if observed else None


def verify_closed_ibd(lines, endpoint, observed):
    require(observed is not None and ibd_attempt(lines, endpoint, closed=True) == observed,
            "IBD changed between checkpoint and receiver shutdown")


def adjacency(node, other=None, donor_port=None):
    peers = node.rpc.call("getConnectedPeerInfo")["peerInfo"]
    if other is None:
        require(peers == [], "offline node has peers")
        return
    require(isinstance(peers, list), "invalid connected peer response")
    if not peers:
        return None
    require(len(peers) == 1 and peers[0]["id"] == other.peer, "unexpected peer identity")
    address = peers[0]["address"]
    require(address["ip"] == "127.0.0.1" and (donor_port is None or address["port"] == donor_port),
            "unexpected peer endpoint")
    return dict(id=other.peer, address=address)


def original_record(control, rpc, row, closing):
    block = control.selected(rpc, row["sink"])
    require(block["palwCommitment"] == row["stateRoot"] and block["parent"] == row["selectedParent"],
            "wrong Original commitment")
    original = control.selected(rpc, row["originalBlock"])
    require(original["blue"] < block["blue"], "invalid Original order")
    source = control.read_committed_court_rows(rpc, dict(block, parentStateRoot=block["palwCommitment"]))
    key = bytes.fromhex(row["claim"])
    require(source.get(b"R" + key) == struct.pack("<64sQ", bytes.fromhex(row["originalBlock"]), row["deadline"])
            and source.get(b"FOW1G14A" + key) == bytes.fromhex(row["originalBlock"]), "wrong retained Original")
    # Read the actual expiry row. An empty award view alone cannot show that the reservation was released.
    expiry = closing.get(b"G14AXRD5" + key)
    window = closing.get(b"G14AWNW5" + key)
    expired = None
    if expiry is not None:
        require(len(expiry) == 80 and window == expiry[:72] and b"MOE3r" + key not in closing,
                "inconsistent unawarded reservation")
        reservation, end, released = struct.unpack("<64sQQ", expiry)
        expired = dict(reservation=reservation.hex(), expiresAtDaa=end, releasedRewardBudgetSompi=str(released))
    markers = [k[8:].hex() for k, v in closing.items()
               if k.startswith(b"FOW1G14F") and len(k) == 72 and v[:64] == key]
    return dict(claim=row["claim"], slot=row["slot"], original=original, child=block, deadline=row["deadline"],
                closingParentFinalMarkers=markers, closingParentAwardPresent=b"MOE3r" + key in closing, expired=expired)


def final_record(control, rpc, observed):
    """Read the historical parent commitment even after the current lifecycle row disappears."""
    block = observed["sink"]
    child = control.selected(rpc, block)
    require(child["palwCommitment"] == observed["stateRoot"], "wrong Final state commitment")
    parent = control.selected(rpc, child["parent"])
    require(parent["daa"] >= observed["finalDaa"], "parent precedes Final")
    rows = control.read_committed_court_rows(rpc, dict(child, parentStateRoot=child["palwCommitment"]))
    # Table 212. PublicFinalReceipt Borsh layout in qf1_terminal_court.rs.
    marker = bytes.fromhex(observed["finalMarker"])
    receipt = rows.get(b"FOW1G14F" + marker)
    require(receipt is not None and len(receipt) == 396, "missing or malformed public Final receipt")
    claim, approval, actor, duty, miner_tx, miner_index, payout, daa = struct.unpack("<64s64s64s64s64sI64sQ", receipt)
    require(claim.hex() == observed["claim"] and approval.hex() == observed["approvalBlock"]
            and actor.hex() == observed["actor"] and daa == observed["finalDaa"], "wrong Final receipt")
    original_header = control.selected(rpc, observed["originalBlock"])
    approval_header = control.selected(rpc, observed["approvalBlock"])
    require(original_header["blue"] < approval_header["blue"] <= parent["blue"] < child["blue"]
            and approval_header["daa"] <= daa,
            "wrong selected Original/approval/Final order")
    require(control.selected(rpc, block) == child, "Final checkpoint changed")
    return dict(child=child, committedParent=parent, approval=approval_header, original=original_header,
                claim=claim.hex(), finalMarker=marker.hex(), finalDaa=daa, actor=actor.hex(), duty=duty.hex(),
                miner=dict(txid=miner_tx.hex(), index=miner_index), payout=payout.hex(),
                receiptSha256=hashlib.sha256(receipt).hexdigest())


def observed_finals(runtime, genesis, commit):
    """Join the original replay and Final stdout records without relying on an award report."""
    workers = runtime / "ordinary-workers"
    require(workers.resolve(strict=True) == workers, "unexpected worker evidence path")
    sources = {}
    remaining = 16 << 20

    def read(name, limit):
        nonlocal remaining
        path = workers / name
        require(path.is_file() and not path.is_symlink(), "missing or indirect worker evidence")
        limit = min(limit, remaining)
        with path.open("rb") as stream:
            raw = stream.read(limit + 1)
        require(len(raw) <= limit, "oversized worker evidence")
        remaining -= len(raw)
        sources[str(path)] = hashlib.sha256(raw).hexdigest()
        return raw

    manifest = json.loads(read("manifest.json", 2 << 20))
    binary = manifest["workerBinary"]
    require(manifest["genesis"] == genesis and manifest["sourceCommit"] == commit
            and isinstance(manifest["workers"], list) and 0 < len(manifest["workers"]) <= 256,
            "different worker manifest")
    originals, approvals, finals = {}, {}, {}
    for index, worker in enumerate(manifest["workers"]):
        if worker["command"] not in ("mine-paid-series", "follow-paid-claim"):
            continue
        launch = json.loads(read(f"worker-{index}-started.json", 65536))
        require(type(launch["index"]) is int and launch["index"] == index and launch["sourceCommit"] == commit
                and launch["executable"] == binary["path"] and launch["binarySha256"] == binary["sha256"],
                "different worker binary or index")
        for line in read(f"worker-{index}.stdout", 4 << 20).splitlines():
            row = json.loads(line)
            outcome = row.get("outcome")
            if outcome not in ("original_included", "g14_approved", "public_final"):
                continue
            fields = ["sink", "stateRoot", "claim", "originalBlock"]
            require((outcome == "original_included") == (worker["command"] == "mine-paid-series"),
                    "unexpected worker command for outcome")
            if outcome == "original_included":
                table = originals
                fields.append("selectedParent")
                require(type(row["slot"]) is int and row["slot"] in (0, 1) and
                        type(row["deadline"]) is int and 0 <= row["deadline"] < 2**64, "invalid Original slot or deadline")
            elif outcome == "g14_approved":
                table = approvals
                fields.extend(("approvalBlock", "actor"))
            else:
                table = finals
                fields.extend(("approvalBlock", "finalMarker"))
                require(type(row["finalDaa"]) is int and 0 <= row["finalDaa"] < 2**64, "invalid Final DAA")
            for field in fields:
                require(type(row[field]) is str and re.fullmatch(r"[0-9a-f]{128}", row[field]) and int(row[field], 16),
                        f"invalid worker field {field}")
            require(table.setdefault(row["claim"], row) == row, "conflicting worker outcomes")
    require(len(originals) == 2 and {row["slot"] for row in originals.values()} == {0, 1}
            and len({row["originalBlock"] for row in originals.values()}) == 2,
            "missing or repeated miner Originals")
    require(finals and finals.keys() <= approvals.keys() <= originals.keys(), "missing or conflicting replay")
    observations = []
    for claim, row in sorted(finals.items()):
        approval = approvals[claim]
        require(approval["originalBlock"] == row["originalBlock"] == originals[claim]["originalBlock"]
                and row["approvalBlock"] == approval["approvalBlock"], "inconsistent Final references")
        require(all(row["finalMarker"] != prior["finalMarker"] for prior in observations), "reused Final marker")
        observations.append(dict(row, actor=approval["actor"]))
    return sorted(originals.values(), key=lambda r: r["slot"]), observations, sources


class Node:
    def __init__(self, child, ports, log):
        self.child, self.ports, self.log = child, ports, log

    def sink(self):
        require(self.child.poll() is None, "node exited prematurely")
        return self.rpc.call("getBlockDagInfo")["sink"]

    def tip(self, control):
        block = self.sink()
        header = control.selected(self.rpc, block)
        carriage = self.rpc.call("getPalwStateCarriage", dict(blockHash=block, offset=0, limitBytes=1024))
        require(carriage["available"] and carriage["header"]["hash"] == block
                and carriage["parentHeader"]["hash"] == header["parent"] and carriage["totalBytes"] > 0
                and carriage["stateRoot"] == header["palwCommitment"] and self.sink() == block,
                "selected tip or committed state differs")
        return header


def stable_import_epoch(rpc):
    status = rpc.call("getPalwNodeStatus")
    epoch = status.get("importSessionEpoch")
    require(type(epoch) is int and 0 <= epoch < 2**64
            and status.get("importSessionAvailable") is True and status.get("pruningImportStable") is True
            and status.get("importSessionPhase") == ("legacy-stable" if epoch == 0 else "idle"),
            "unstable or unavailable pruning import")
    return epoch


def shutdown_observation():
    return dict(requestMonotonicNs=None, signalReturnedMonotonicNs=None,
                waitStartedMonotonicNs=None, waitCompletedMonotonicNs=None, timeoutMonotonicNs=None,
                terminateRequestedMonotonicNs=None, terminateReturnedMonotonicNs=None,
                terminateWaitStartedMonotonicNs=None, terminateWaitCompletedMonotonicNs=None,
                terminateTimeoutMonotonicNs=None, killRequestedMonotonicNs=None, killReturnedMonotonicNs=None,
                killWaitStartedMonotonicNs=None, killWaitCompletedMonotonicNs=None,
                pidGoneObservedMonotonicNs=None)


def observe_reaped_pid(child, evidence):
    # One probe after reaping. A reused PID or an inaccessible process does
    # not establish absence. This timestamp is an upper bound, not exit time.
    if child.returncode is not None:
        try:
            os.kill(child.pid, 0)
        except ProcessLookupError:
            evidence["pidGoneObservedMonotonicNs"] = time.monotonic_ns()
        except OSError:
            pass


def stop(child, evidence=None):
    if evidence is None:
        evidence = shutdown_observation()
    require(child.poll() is None, "node exited before requested shutdown")
    evidence["requestMonotonicNs"] = time.monotonic_ns()
    child.send_signal(signal.SIGINT)
    # A return from Popen.send_signal is not proof of receipt by the node.
    evidence["signalReturnedMonotonicNs"] = time.monotonic_ns()
    evidence["waitStartedMonotonicNs"] = time.monotonic_ns()
    try:
        code = child.wait(timeout=240)
    except subprocess.TimeoutExpired:
        evidence["timeoutMonotonicNs"] = time.monotonic_ns()
        evidence["terminateRequestedMonotonicNs"] = time.monotonic_ns()
        child.terminate()
        evidence["terminateReturnedMonotonicNs"] = time.monotonic_ns()
        evidence["terminateWaitStartedMonotonicNs"] = time.monotonic_ns()
        try:
            child.wait(timeout=30)
        except subprocess.TimeoutExpired:
            evidence["terminateTimeoutMonotonicNs"] = time.monotonic_ns()
            evidence["killRequestedMonotonicNs"] = time.monotonic_ns()
            child.kill()
            evidence["killReturnedMonotonicNs"] = time.monotonic_ns()
            evidence["killWaitStartedMonotonicNs"] = time.monotonic_ns()
            child.wait()
            evidence["killWaitCompletedMonotonicNs"] = time.monotonic_ns()
        else:
            evidence["terminateWaitCompletedMonotonicNs"] = time.monotonic_ns()
        raise
    evidence["waitCompletedMonotonicNs"] = time.monotonic_ns()
    return code


class Recovery:
    def __init__(self, args, control, routes, plan):
        self.c, self.routes, self.plan = control, routes, plan
        self.out = args.destination
        self.shutdown_trace = getattr(args, "shutdown_trace", False)
        self.profile, runtime = control.closure()
        available, missing = control.snapshots(self.profile)
        require(available and (not missing or args.allow_partial), "missing original ROLE events")
        require({k: control.digest(v[0]) for k, v in available.items()} == plan["availableEvents"],
                "original records changed")
        self.packet = control.read(control.CONTROL / "launch-evidence.json")
        self.review = control.read(Path(self.packet["profile"]["path"]))
        routes.validate_native_metadata(self.review, self.profile)
        require(self.review["sessionRoot"] == str(control.SESSION), "wrong session")
        cfg = control.read(Path(self.packet["candidateLock"]["path"]))
        routes.bind_runtime_config(self.review, cfg)
        self.topology = control.SESSION / "local-nodes.json"
        self.rows = routes.configured_nodes(self.review, "successor", control.read(self.topology))
        require(len(self.rows) == 8 and all(row["seat"] == i and
                f"--appdir={control.SESSION}/node-{i}/db" in row["argv"] and "--utxoindex" in row["argv"]
                for i, row in enumerate(self.rows, 1)), "unrecognized DB layout")
        require("--archival" in self.rows[0]["argv"], "node 1 was not archival")
        self.base = args.base_port
        reserved = {port for row in self.rows for port in row["ports"].values()}
        require(1024 <= self.base <= 65536 - 40 and reserved.isdisjoint(range(self.base, self.base + 40)),
                "recovery ports overlap source or are out of range")
        self.sources = {Path(k): v for k, v in plan["sourceInventories"].items()}
        self.origin = control.SESSION / "variable-clock/origin.json"
        self.original = control.SESSION / "variable-clock/clock.json"
        self.clock = self.out / "clock.json"
        command = control.read(self.original)
        self.origin_ms = control.read(self.origin)
        require(type(self.origin_ms) is int and command["version"] == 1 and
                command["genesis"] == self.profile["genesis"] and command["timestampMs"] >= self.origin_ms,
                "invalid retained clock")
        launch_clock = control.SESSION / "launch-clock.json"
        require(control.read(launch_clock) == dict(mode="accelerated", command=str(self.original),
                                                  originMs=self.origin_ms), "clock origin differs")
        self.pins = {str(p): control.digest(p) for p in (self.origin, self.original, self.topology, launch_clock)}
        # The normal native opener refuses a populated appdir without its original policy marker.
        for i in range(1, 5):
            path = control.SESSION / f"node-{i}/db/rfc12-private-probe-v1.json"
            marker = control.read(path)
            require(all(marker[k] == self.profile[k] for k in ("network", "genesis", "consensusParamsId"))
                    and marker["skipProofOfWork"] is False, "wrong native DB marker")
            self.pins[str(path)] = control.digest(path)
        for record in (self.review["tools"]["node"], self.review["economics"],
                       self.review["roleReleaseV2"]["pin"], self.packet["profile"],
                       dict(path=self.review["profile"][1], sha256=self.review["profile"][2])):
            self.pins[record["path"]] = record["sha256"]
        # Preserve the full original launch chain even when a second binary
        # is being compared on independent copies of the closed database.
        self.binary = self.review["tools"]["node"]["path"]
        if args.candidate_node is not None:
            path = args.candidate_node
            require(path.resolve(strict=True) == path and path.is_file() and os.access(path, os.X_OK)
                    and not path.is_relative_to(control.SESSION) and str(path) not in self.pins,
                    "use an independent absolute candidate binary path")
            require(control.digest(path) == args.candidate_sha256, "candidate digest differs")
            self.binary = str(path)
            self.pins[self.binary] = args.candidate_sha256
        self.seen = set()
        self.expected = None
        self.final_observations = []
        if args.worker_finals:
            self.originals, self.final_observations, worker_pins = observed_finals(
                runtime, self.profile["genesis"], control.COMMIT)
            self.pins.update(worker_pins)
        self.expected_claims = None
        self.check_inputs()

    def check_inputs(self):
        for path, sha in self.pins.items():
            require(self.c.digest(Path(path)) == sha, f"changed input {path}")

    def capacity(self, *_):
        for path in (self.out, self.c.SESSION):
            if shutil.disk_usage(path).free < self.plan["floorBytes"]:
                signal.setitimer(signal.ITIMER_REAL, 0)
                raise RecoveryStopped(f"free space floor at {path}")

    def clone(self, index):
        src = self.c.SESSION / f"node-{index}/db/misaka-devnet-1/datadir"
        app = self.out / f"copy-{index}"
        dest = app / "misaka-devnet-1/datadir"
        dest.parent.mkdir(parents=True)
        marker = src.parent.parent / "rfc12-private-probe-v1.json"
        shutil.copyfile(marker, app / marker.name)
        require(self.c.digest(app / marker.name) == self.pins[str(marker)], "native marker changed")
        self.c.no_open(src)
        expected = self.sources[src]
        require(self.c.inventory(src) == expected, "source changed before clone")
        subprocess.run(["/bin/cp", "-cR", str(src), str(dest)], check=True, timeout=900)
        self.c.no_open(src)
        require(self.c.inventory(src) == self.c.inventory(dest) == expected, "clone verification failed")
        for file in src.rglob("*"):
            require(not file.samefile(dest / file.relative_to(src)), "source inode shared with clone")
        save(self.out / f"copy-{index}.json", dict(source=str(src), destination=str(dest), inventory=expected))
        return app

    @contextmanager
    def launch(self, label, app, slot, archival, donor=False, receiver=False):
        prefix = node_stack_prefix()
        self.capacity()
        self.check_inputs()
        flags = self.routes.PORT_FLAGS
        ports = {name: self.base + 5 * slot + i for i, name in enumerate(flags)}
        with ExitStack() as stack:
            for port in ports.values():
                stack.enter_context(socket.socket()).bind(("127.0.0.1", port))
        tail = ["--devnet", "--nodnsseed", "--disable-upnp", "--outpeers=0",
                f"--maxinpeers={int(donor)}", "--utxoindex", "--nologfiles", "--ram-scale=0.1",
                f"--appdir={app}", *(f"--{flag}=127.0.0.1:{ports[k]}" for k, flag in flags.items())]
        if getattr(self, "shutdown_trace", False):
            tail.append("--loglevel=INFO,kaspa_utils::shutdown_trace=debug")
        if receiver:
            tail.append("--unsaferpc")
        if archival:
            tail.append("--archival")
        argv = [self.binary,
                *self.routes.assemble_argv(self.review, "successorNodes", tail)]
        env = dict(HOME=str(self.out), PATH="/usr/bin:/bin", RUST_MIN_STACK="67108864", KASPA_TEST_CLOCK_ISOLATED="1",
                   MISAKA_PAID_DEVNET_CLOCK=str(self.clock), MISAKA_PAID_DEVNET_CLOCK_FROM_MS=str(self.origin_ms))
        log = self.out / f"{label}.log"
        with log.open("xb") as stream:
            child = subprocess.Popen(prefix + argv, env=env, cwd=self.out, stdin=subprocess.DEVNULL,
                                     stdout=stream, stderr=subprocess.STDOUT, start_new_session=True)
            node = Node(child, ports, log)
            observed = False
            try:
                save(self.out / f"{label}-start.json", dict(argv=argv, stackPrefix=prefix, pid=child.pid, startedNs=time.time_ns()))
                deadline = time.monotonic() + 240
                while True:
                    require(child.poll() is None and time.monotonic() < deadline, f"{label} startup failed")
                    try:
                        node.rpc = self.c.WsRpc(port=ports["json"], timeout=15)
                        break
                    except (OSError, RuntimeError):
                        time.sleep(.4)
                with closing(node.rpc):
                    listeners = ("json", "p2p") if donor else ("json",)
                    for role in listeners:
                        listener = subprocess.check_output(
                            ["/usr/sbin/lsof", "-nP", "-a", "-p", str(child.pid),
                             f"-iTCP:{ports[role]}", "-sTCP:LISTEN", "-Fn"], text=True, timeout=15)
                        require(f"n127.0.0.1:{ports[role]}" in listener.splitlines(), "listener ownership differs")
                    node.peer = node.rpc.call("getInfo")["p2pId"]
                    require(node.peer and node.peer not in self.seen, "reused recovery peer")
                    self.seen.add(node.peer)
                    adjacency(node)
                    save(self.out / f"{label}-ready.json", dict(peer=node.peer, sink=node.sink(), pid=child.pid))
                    yield node
                    observed = True
            finally:
                blocked = signal.pthread_sigmask(signal.SIG_BLOCK, {
                    signal.SIGALRM, signal.SIGTERM, signal.SIGHUP, signal.SIGINT})
                try:
                    evidence = shutdown_observation()
                    shutdown_start = time.monotonic_ns()
                    exited, completed = None, False
                    try:
                        exited = child.poll() is not None
                        code = child.returncode if exited else stop(child, evidence)
                        completed = not exited and code == 0
                    finally:
                        # Preserve the exit evidence even when stop() reaped a
                        # timed-out process and re-raised its TimeoutExpired.
                        checked_ns = time.monotonic_ns()
                        ended_ns = time.time_ns()
                        observe_reaped_pid(child, evidence)
                        save(self.out / f"{label}-exit.json", dict(
                            pid=child.pid, endedNs=ended_ns, exitCode=child.returncode,
                            exitedBeforeStop=exited, waitCompleted=child.returncode is not None,
                            stopToCheckNs=checked_ns - shutdown_start, shutdownFailed=not completed,
                            logSha256=self.c.digest(log), **evidence))
                finally:
                    signal.pthread_sigmask(signal.SIG_SETMASK, blocked)
                # Keep the original startup/RPC error when the child has already exited.
                if observed:
                    require(not exited and code == 0, f"{label} exited early or failed shutdown (exit {code})")
                self.c.no_open(app / "misaka-devnet-1/datadir")

    def compare(self, node, mode, archival):
        epoch = stable_import_epoch(node.rpc)
        tip = node.tip(self.c)
        require(tip["block"] != self.profile["genesis"] and self.expected in (None, tip), "different restored tip")
        result = self.c.compare(node.ports["json"], mode)
        require(result["peer"] == node.peer and result["archival"] is archival
                and result["status"] == "MATCHED_AVAILABLE_CHECKPOINTS_ONLY"
                and result["missingEvents"] == self.plan["missingEvents"]
                and len(result["observed"]) == len(self.plan["availableEvents"])
                and {r["event"]: r["referenceSha256"] for r in result["observed"]} == self.plan["availableEvents"],
                "missing, duplicated or mismatched checkpoints")
        if self.final_observations:
            closing = self.c.read_committed_court_rows(node.rpc, dict(tip, parentStateRoot=tip["palwCommitment"]))
            claims = dict(originals=[original_record(self.c, node.rpc, row, closing) for row in self.originals],
                          finals=[final_record(self.c, node.rpc, row) for row in self.final_observations])
            canonical = json.dumps(claims, sort_keys=True, allow_nan=False)
            require(self.expected_claims in (None, canonical), "restored claims differ")
        synced = node.rpc.call("getInfo")["isSynced"]
        require(node.tip(self.c) == tip and stable_import_epoch(node.rpc) == epoch, "checkpoint or import changed")
        save(node.log.with_suffix(".json"), dict(tip=tip, checkpoints=result, importEpoch=epoch, isSynced=synced))
        if self.final_observations:
            save(node.log.with_suffix(".claims.json"), dict(tip=tip, peer=node.peer, claims=claims,
                                                          liveQualification=False))
            self.expected_claims = canonical
        self.expected = tip

    def sync(self, donor, receiver, mode):
        require(receiver.sink() == self.profile["genesis"], "receiver did not start at genesis")
        adjacency(donor)
        endpoint = dict(ip="127.0.0.1", port=donor.ports["p2p"])
        receiver.rpc.call("addPeer", dict(peerAddress=endpoint, isPermanent=False))
        deadline = time.monotonic() + 1200
        while time.monotonic() < deadline:
            require(donor.sink() == self.expected["block"], "donor tip changed")
            remote = adjacency(receiver, donor, endpoint["port"])
            local = adjacency(donor, receiver)
            if remote and local and receiver.sink() == self.expected["block"]:
                with receiver.log.open(errors="replace") as stream:
                    observed = ibd_attempt(stream, f"127.0.0.1:{endpoint['port']}")
                if observed:
                    self.compare(receiver, mode + "-ibd", mode == "archival")
                    require(adjacency(receiver, donor, endpoint["port"]) == remote
                            and adjacency(donor, receiver) == local and donor.tip(self.c) == self.expected,
                            "IBD peers or donor changed")
                    return dict(donor=remote, receiver=local, **observed)
            time.sleep(1)
        raise TimeoutError(mode + " IBD unverified")

    def run(self):
        save(self.out / "inputs.json", dict(plan=self.plan, pins=self.pins, profile=self.profile,
                                            runnerSha256=self.c.digest(Path(__file__).resolve()),
                                            controlSha256=self.c.digest(Path(self.c.__file__))))
        shutil.copyfile(self.original, self.clock)
        self.clock.chmod(0o400)
        self.pins[str(self.clock)] = self.pins[str(self.original)]
        try:
            # Finish all four restart comparisons before opening either empty receiver.
            for i in (2, 3, 4, 1):
                app = self.clone(i)
                with self.launch(f"restart-{i}", app, i - 1, "--archival" in self.rows[i-1]["argv"],
                                 donor=i == 1) as node:
                    adjacency(node)
                    self.compare(node, "restart", "--archival" in self.rows[i-1]["argv"])
                    adjacency(node)
                    if i == 1:
                        for slot, mode in enumerate(("pruned", "archival")):
                            db = self.out / (mode + "-db")
                            db.mkdir()
                            with self.launch(mode, db, 4 + 2 * slot, mode == "archival", receiver=True) as receiver:
                                record = self.sync(node, receiver, mode)
                            # Only the complete log of the stopped receiver can close the IBD observation.
                            endpoint = f"127.0.0.1:{node.ports['p2p']}"
                            with receiver.log.open(errors="replace") as stream:
                                verify_closed_ibd(stream, endpoint, {k: record[k] for k in ("attempt", "events")})
                            final_hash = self.c.digest(receiver.log)
                            require(final_hash == self.c.read(self.out / f"{mode}-exit.json")["logSha256"],
                                    "receiver log changed after shutdown")
                            save(self.out / f"{mode}-ibd.json", dict(record, closedLogSha256=final_hash))
                            with self.launch(mode + "-offline", db, 5 + 2 * slot, mode == "archival") as reopened:
                                self.compare(reopened, mode + "-ibd", mode == "archival")
                                adjacency(reopened)
                            adjacency(node)
        finally:
            self.check_inputs()
            for path, inventory in self.sources.items():
                self.c.no_open(path)
                require(self.c.inventory(path) == inventory, "original DB changed")
                self.c.no_open(path)
            save(self.out / "preserved.json", dict(sources=self.plan["sourceInventories"], pins=self.pins))
        if self.final_observations:
            require(self.expected_claims is not None, "missing restored claims")
            save(self.out / "claims.json", dict(claims=json.loads(self.expected_claims), tip=self.expected,
                                                peerCount=len(self.seen), liveQualification=False))
        return dict(status="PARTIAL" if self.plan["missingEvents"] else "MATCHED", tip=self.expected,
                    missingEvents=self.plan["missingEvents"], recoveryPeers=sorted(self.seen),
                    tipBasis="FOUR_REOPENED_SOURCES", restartCopies=4, offlineReopened=["pruned", "archival"], reorg="UNOBSERVED")


def interrupt(signum, _frame):
    raise RecoveryStopped(f"signal {signum}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--control-dir", type=Path, required=True)
    parser.add_argument("--destination", type=Path, required=True)
    parser.add_argument("--additional-growth-bytes", type=int, required=True)
    parser.add_argument("--base-port", type=int, default=41800)
    parser.add_argument("--execute", action="store_true")
    parser.add_argument("--allow-partial", action="store_true", help="diagnostics only, missing events still fail")
    parser.add_argument("--shutdown-trace", action="store_true",
                        help="collect worker, join and DB diagnostics on the isolated node")
    parser.add_argument("--candidate-node", type=Path, help="isolated recovery comparison only, requires --candidate-sha256")
    parser.add_argument("--candidate-sha256", help="independently recorded SHA-256 of the comparison node")
    parser.add_argument("--worker-finals", action="store_true",
                        help="verify retained G14 Final receipts against the closed session's ordinary workers")
    args = parser.parse_args()
    if (args.candidate_node is None) != (args.candidate_sha256 is None):
        parser.error("candidate node and SHA-256 must be supplied together")
    os.umask(0o077)
    if args.execute:
        node_stack_prefix()
    require(args.additional_growth_bytes > 0 and not any(args.destination.iterdir()), "need allowance and empty destination")
    c, routes = load_controls(args.control_dir)
    plan = c.prepare(args.destination, args.additional_growth_bytes)
    print(json.dumps(plan, indent=2), flush=True)
    require(plan["capacityGate"] == "MEETS_SUPPLIED_BOUND", "insufficient destination capacity")
    recovery = Recovery(args, c, routes, plan)
    recovery.capacity()
    if args.candidate_node is not None:
        comparison = dict(original=recovery.review["tools"]["node"],
                          candidate=dict(path=recovery.binary, sha256=args.candidate_sha256))
        # Inspection stdout is one plan consumed by the recovery launcher.
        print(json.dumps(comparison), file=sys.stdout if args.execute else sys.stderr, flush=True)
        if args.execute:
            save(args.destination / "comparison.json", comparison)
    if not args.execute:
        return int(bool(plan["missingEvents"]))
    for sig in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
        signal.signal(sig, interrupt)
    signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGINT, signal.SIGTERM, signal.SIGHUP, signal.SIGALRM})
    signal.signal(signal.SIGALRM, recovery.capacity)
    signal.setitimer(signal.ITIMER_REAL, 1, 1)
    try:
        result = recovery.run()
    except BaseException as err:
        save(args.destination / "failure.json", dict(status="UNVERIFIED", reason=repr(err)))
        raise
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
    save(args.destination / "result.json", result)
    print(json.dumps(result, indent=2))
    return int(result["status"] != "MATCHED")


if __name__ == "__main__":
    sys.exit(main())
