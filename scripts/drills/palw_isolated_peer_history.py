"""Run an isolated historical P2P sync from a fresh receiver or an actual old branch."""
import argparse
from contextlib import ExitStack, closing
import hashlib
import mmap
import json
import os
from pathlib import Path
import re
import select
import shutil
import socket
import stat
import subprocess
import tempfile
import time

from misaka_wrpc_json import WsRpc
from palw_fleet_pin import selected
from protected_claim_observation import hash64, require

GIB = 1024**3
RESERVE = 12 * GIB
STOP_TIMEOUT = 300
KILL_WAIT = 30


def rpc(port, method, params=None):
    with closing(WsRpc(port=port, timeout=60)) as client:
        return client.call(method, params)


def await_sink(processes, port, scratch, deadline, expected=None, *, guard=None):
    while time.monotonic() < deadline:
        if guard is not None:
            guard()
        for proc in processes:
            require(proc.poll() is None, f"node {proc.pid} exited {proc.returncode}")
        require(shutil.disk_usage(scratch).free > RESERVE, "reached 12 GiB free-space floor")
        try:
            dag = rpc(port, "getBlockDagInfo")
        except (ConnectionError, OSError, EOFError):
            time.sleep(2)
            continue
        require(dag["network"] == "testnet-12", "unexpected network")
        if expected is None or dag["sink"] == expected:
            return dag
        time.sleep(5)
    raise RuntimeError(f"timed out waiting for RPC {port} sink {expected}")


# protocol/flows/src/ibd/progress.rs uses a distinct reporter for each
# phase. A body percentage or a timeout is not a header interruption.
HEADER_MARKER = re.compile(rb"IBD: Processed ([0-9]+) block headers \(([0-9]+)%\)")
BODY_MARKER = re.compile(rb"IBD: Processed [0-9]+ block bodies \(")


def check_interrupted_log(log, pre_stop_bytes):
    """Separate a session that already failed from cancellation after SIGTERM."""
    starts, partial, offset = 0, False, 0
    with log.open("rb") as final:
        for entry in final:
            require(not BODY_MARKER.search(entry) and
                    all(int(m[2]) < 100 for m in HEADER_MARKER.finditer(entry)),
                    "receiver completed header download during interruption")
            if offset < pre_stop_bytes:
                prefix = entry[:pre_stop_bytes - offset]
                starts += prefix.count(b"IBD started with peer ")
                require(starts <= 1, "multiple IBD sessions before interruption")
                require(not re.search(rb"IBD with peer .* completed (?:successfully|with error)", prefix),
                        "IBD session ended before interruption")
                if HEADER_MARKER.search(prefix):
                    require(starts == 1, "header progress outside a recorded IBD session")
                    partial = True
            offset += len(entry)
    require(offset >= pre_stop_bytes and partial, "missing pre-stop header evidence")


def interrupt_headers(root, processes, owner, deadline, *, guard=None):
    """Stop only the owned fresh receiver and reject a completed header phase."""
    log = root / "receiver.log"
    with log.open("rb") as stream:
        pending = b""
        while time.monotonic() < deadline:
            if guard is not None:
                guard()
            require(all(p.poll() is None for p in processes), "a peer exited before header interruption")
            require(shutil.disk_usage(root).free > RESERVE, "reached 12 GiB free-space floor")
            chunk = stream.read(65536)
            if not chunk:
                time.sleep(0.05)
                continue
            lines = (pending + chunk).split(b"\n")
            pending = lines.pop()
            require(len(pending) < 1 << 20, "oversized partial receiver log line")
            for line in lines:
                require(not BODY_MARKER.search(line), "receiver reached bodies before interruption")
                match = HEADER_MARKER.search(line)
                if not match:
                    continue
                count, percent = map(int, match.groups())
                require(count > 0 and 0 < percent < 100, "no partial header progress before completion")
                observed = dict(headers=count, daaPercent=percent, observedMonotonicNs=time.monotonic_ns(),
                                pid=processes[0].pid)
                (root / "interrupt-observed.json").write_text(json.dumps(observed))
                owner.close()  # stop_owned waits for exit, process group and DB identity.
                stopped = json.loads((root / "receiver-exit.json").read_text())
                require(stopped["pid"] == observed["pid"] and
                        observed["observedMonotonicNs"] <= stopped["requestMonotonicNs"],
                        "header marker and stop request differ")
                # The receiver might have finished while we read its output.
                # Recheck through EOF after the child's log has closed.
                check_interrupted_log(log, stopped["preStopLogBytes"])
                # A discarded staging generation can be fetched again. The
                # test only establishes interruption and recovery on this DB.
                observed["headerReuseVerified"] = False
                return observed
    raise RuntimeError("no partial header progress within the interruption window")


def observe_removal(client, old_tip, processes, root, deadline):
    while time.monotonic() < deadline:
        require(all(proc.poll() is None for proc in processes), "a peer exited before the selected-chain change")
        require(shutil.disk_usage(root).free > RESERVE, "reached 12 GiB free-space floor")
        if not client.buf and not select.select([client.sock], [], [], 5)[0]:
            continue
        opcode, payload = client._recv_frame()
        if opcode in (9, 10):
            continue
        require(opcode == 1, "event subscription closed before the branch change")
        message = json.loads(payload)
        if message.get("method") == "virtualChainChangedNotification":
            event = message["params"]["VirtualChainChanged"]
            if old_tip in event["removedChainBlockHashes"]:
                (root / "observed-removal.json").write_text(json.dumps(event))
                return
    raise RuntimeError("no live notification removed the original tip")


def checked_manifest(src):
    files = sorted(src.rglob("*"))
    require((src / "meta/CURRENT").is_file() and all(not p.is_symlink() for p in files),
            f"expected a stopped datadir without symlinks at {src}")
    locks = [str(p) for p in files if p.name == "LOCK"]
    require(locks and subprocess.run(["fuser", "-s", *locks]).returncode == 1, f"DB locks in use or absent: {src}")
    manifest = {}
    for path in files:
        if path.is_file():
            with path.open("rb") as f:
                manifest[str(path.relative_to(src))] = hashlib.file_digest(f, "sha256").hexdigest()
    return manifest


def copy_database(src, app, table_cache=None):
    # A cold test donor can supply immutable RocksDB tables. Independently copy
    # all writable files and verify the result against the sealed reference.
    dest = app / "misaka-testnet-12/datadir"
    dest.mkdir(parents=True)
    if src is not None:
        original = checked_manifest(src)
        if table_cache is None:
            subprocess.run(["cp", "-a", "--reflink=auto", f"{src}/.", str(dest)], check=True)
        else:
            subprocess.run(["rsync", "-a", "--checksum", "--include=*/", "--include=*.sst", "--exclude=*",
                            f"--link-dest={table_cache}", f"{src}/", f"{dest}/"], check=True)
            subprocess.run(["rsync", "-a", "--exclude=*.sst", f"{src}/", f"{dest}/"], check=True)
        require(original == checked_manifest(dest) == checked_manifest(src), "database changed during copy")
        (app.parent / (app.name + "-input.json")).write_text(json.dumps(original, sort_keys=True))


def db_identity(app):
    # RocksDB files can rotate. Track the directory of this private copy.
    network = app / "misaka-testnet-12"
    for directory in (app, network, network / "datadir"):
        info = directory.lstat()
        require(stat.S_ISDIR(info.st_mode), "database path is not a real directory")
    return [info.st_dev, info.st_ino]


def stop_owned(proc, record, *, timeout=STOP_TIMEOUT, app=None, expected_db=None, progress_log=None):
    # Only a parent wait can establish the child's exit. The shutdown banner and
    # thread samples can precede both a clean exit and a late crash.
    evidence = dict(pid=proc.pid, requested=False, returncode=None, exitSignal=None, groupRemaining=None,
                    requestMonotonicNs=None, waitStartedMonotonicNs=None, waitCompletedMonotonicNs=None,
                    timeoutSeconds=timeout, timedOut=False, timeoutMonotonicNs=None, forced=False,
                    killRequestedMonotonicNs=None, killWaitTimedOut=False, dbBefore=expected_db, dbAfter=None)
    try:
        if proc.poll() is None:
            if progress_log is not None:
                try:
                    evidence["preStopLogBytes"] = progress_log.stat().st_size
                except OSError as err:
                    # Never lose ownership of the live child over a log error.
                    evidence["preStopLogError"] = err.errno
            evidence["requestMonotonicNs"] = time.monotonic_ns()
            proc.terminate()
            # Popen can discover an already-exited child in terminate's own poll.
            evidence["requested"] = proc.returncode is None
        evidence["waitStartedMonotonicNs"] = time.monotonic_ns()
        try:
            code = proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            evidence.update(timedOut=True, timeoutMonotonicNs=time.monotonic_ns())
            if proc.poll() is None:
                evidence.update(forced=True, killRequestedMonotonicNs=time.monotonic_ns())
                proc.kill()  # Only the child we spawned, never a PID from a file.
            try:
                code = proc.wait(timeout=KILL_WAIT)
            except subprocess.TimeoutExpired:
                evidence["killWaitTimedOut"] = True
                raise
        evidence.update(waitCompletedMonotonicNs=time.monotonic_ns(), returncode=code,
                        exitSignal=-code if code < 0 else None)
        try:
            os.killpg(proc.pid, 0)
        except ProcessLookupError:
            evidence["groupRemaining"] = False
        else:
            evidence["groupRemaining"] = True
        if app is not None:
            evidence["dbAfter"] = db_identity(app)
    finally:
        record.write_text(json.dumps(evidence))
    require(evidence["requested"] and not evidence["timedOut"] and not evidence["forced"]
            and code == 0 and evidence["groupRemaining"] is False,
            f"node shutdown failed: {record.name}, exit={code}, groupRemaining={evidence['groupRemaining']}")
    require("preStopLogError" not in evidence, "could not bind receiver log to stop request")
    require(evidence["dbAfter"] == expected_db, "database identity changed during node lifetime")


def start(stack, binary, app, p2p, port, peers, archival, params_file=None, *, label=None,
          stop_timeout=STOP_TIMEOUT, expected_db=None):
    identity = db_identity(app)
    require(expected_db is None or identity == expected_db, "database identity changed before start")
    label = label or app.name
    log_path = app.parent / (label + ".log")
    log = stack.enter_context(log_path.open("xb"))
    proc = subprocess.Popen([
        str(binary), "--testnet", "--netsuffix=12", f"--appdir={app}", "--utxoindex", "--nogrpc",
        "--nodnsseed", "--disable-upnp", f"--listen=127.0.0.1:{p2p}", f"--rpclisten-json=127.0.0.1:{port}",
        "--palw-host-memory-share=3221225472", "--ram-scale=0.1", "--async-threads=2",
        *([f"--override-params-file={params_file}"] if params_file else []),
        *peers, *(["--archival"] if archival else []),
    ], cwd=app.parent, start_new_session=True, stdin=subprocess.DEVNULL,
        env={"PATH": os.environ["PATH"], "HOME": str(app.parent), "TMPDIR": str(app.parent)}, stdout=log, stderr=subprocess.STDOUT)
    stack.callback(stop_owned, proc, app.parent / (label + "-exit.json"),
                   timeout=stop_timeout, app=app, expected_db=identity, progress_log=log_path)
    return proc


def pinned(port, block):
    with closing(WsRpc(port=port, timeout=90)) as client:
        header = selected(client, block)
        page = client.call("getPalwStateCarriage", dict(blockHash=block, offset=0, limitBytes=1024))
        require(page["available"] and page["header"]["hash"] == block and page["parentHeader"]["hash"] == header["parent"]
                and page["totalBytes"] > 0 and page["offset"] == 0, "pinned state unavailable")
        status = client.call("getPalwNodeStatus")
        require(status["importSessionAvailable"] and status["pruningImportStable"] and
                status["importSessionPhase"] in ("legacy-stable", "idle"), "incomplete import")
        return {**header, "parentState": hash64(page["stateRoot"]), "genesis": status["genesisHash"],
                "params": status["consensusParamsId"], "schedule": status["consensusScheduleId"]}


def receiver_epoch(port, *, expected=None):
    # The import epoch is local to one DB. Never compare it across peers.
    status = rpc(port, "getPalwNodeStatus")
    epoch = status["importSessionEpoch"]
    require(status["importSessionAvailable"] is True and status["pruningImportStable"] is True
            and type(epoch) is int and 0 <= epoch < 2**64
            and status["importSessionPhase"] == ("legacy-stable" if epoch == 0 else "idle"), "unstable receiver import generation")
    require(expected is None or epoch == expected, "reopened receiver import generation differs")
    return epoch


def archival_samples(port, pin, auxiliary=None, *, expected=None):
    blocks = [pin["genesis"], pin["parent"], pin["block"]]
    if auxiliary is not None:
        blocks.append(hash64(auxiliary["blockHash"]))
    samples = {}
    for block in dict.fromkeys(blocks):
        body = rpc(port, "getBlock", {"hash": block, "includeTransactions": True})["block"]
        require(body["header"]["hash"] == block and body["verboseData"]["isHeaderOnly"] is False
                and body["transactions"], f"archival receiver lost body at {block}")
        sample = dict(txMerkleRoot=hash64(body["header"]["hashMerkleRoot"]),
                      transactionIds=[hash64(tx["verboseData"]["transactionId"]) for tx in body["transactions"]],
                      # An unchanged transaction ID does not bind every signature or the mass.
                      transactionHashes=[hash64(tx["verboseData"]["hash"]) for tx in body["transactions"]],
                      evmPayloadSha256=hashlib.sha256(bytes(body["evmPayload"])).hexdigest())
        if auxiliary is not None and block == auxiliary["blockHash"]:
            require(body["verboseData"]["isChainBlock"] is True and sample["txMerkleRoot"] == auxiliary["txMerkleRoot"]
                    and sample["transactionIds"] == auxiliary["transactionIds"],
                    "archival receiver lacks the referenced transactions")
        samples[block] = sample
    if expected is not None:
        require(samples == expected, "reopened archival body samples differ")
    return samples


def check_source_declarations(profile_digest, entries):
    """Validate the fixed public bundle before staging a large donor DB."""
    declarations = {}
    for cid, digest, _ in entries:
        require(re.fullmatch(r"[0-9a-f]{128}", cid) and cid not in declarations, "invalid or duplicate class ID")
        require(re.fullmatch(r"[0-9a-f]{64}", digest), "invalid source declaration digest")
        declarations[cid] = digest
    # The 24618 profile names this package. Other isolated profiles have
    # different registries and must not inherit its classes.
    if profile_digest == "39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9":
        manifest = "".join(f"{digest}  {cid}.declaration\n" for cid, digest in sorted(declarations.items()))
        require(hashlib.sha256(manifest.encode("ascii")).hexdigest() ==
                "104105d85a01ec5d9568fd5b6b6176ce335458ef6446adb0c82b7dd3635607bc",
                "testnet12-palw-24618 donor requires all three pinned --source-declaration entries")
    return declarations


def check_source_adoption(root, declarations, startup_log):
    for cid in declarations:
        expected = f"[palw-class-carriage] adopted the declaration for class {cid} from {root / (cid + '.declaration')}"
        require(sum(line.endswith(expected) for line in startup_log.splitlines()) == 1,
                f"donor did not authenticate declaration for {cid}")


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--binary", type=Path, required=True)
    ap.add_argument("--sha256", required=True)
    ap.add_argument("--commit", required=True)
    ap.add_argument("--params-file", type=Path, help="candidate's approved non-mainnet consensus overrides")
    ap.add_argument("--params-sha256", help="expected SHA256 of the exact override file")
    ap.add_argument("--source-declaration", nargs=3, metavar=("CLASS_ID", "SHA256", "PATH"), action="append", default=[],
                    help="authenticate this declaration on the isolated donor using the candidate node")
    ap.add_argument("--source-db", type=Path, required=True, help="sealed canonical datadir")
    ap.add_argument("--source-archival", action="store_true",
                    help="preserve archival mode on the donor copy, independently of the receiver's --archival")
    ap.add_argument("--donor-table-cache", type=Path, help="reuse immutable SSTs from a stopped disposable donor in this scratch directory")
    ap.add_argument("--interrupt-headers", action="store_true",
                    help="stop a fresh receiver during header download, then continue with its exact DB")
    ap.add_argument("--old-db", type=Path, help="sealed off-branch datadir for reorg")
    ap.add_argument("--old-tip", type=hash64)
    ap.add_argument("--pin", type=hash64, required=True, help="expected source tip")
    ap.add_argument("--receiver-checkpoint", help="operator checkpoint in DAA:block-hash:params-id form")
    ap.add_argument("--archival", action="store_true", help="start receiver in archival mode")
    ap.add_argument("--archival-reference", type=Path, help="check the retained historical body against a captured peer")
    ap.add_argument("--scratch", type=Path, required=True)
    ap.add_argument("--timeout", type=int, default=21600)
    ap.add_argument("--stop-timeout", type=int, default=STOP_TIMEOUT,
                    help="seconds per owned child before forced cleanup and failed verification")
    args = ap.parse_args()
    require(args.stop_timeout > 0, "positive shutdown timeout required")
    require({n for _, n in socket.if_nameindex()} == {"lo"}, "loopback-only network namespace required")
    require(not (args.interrupt_headers and args.old_db), "header interruption requires an empty receiver")
    require(bool(args.old_db) == bool(args.old_tip), "old DB and exact old tip must be supplied together")
    require(re.fullmatch(r"[0-9a-f]{40}", args.commit) and re.fullmatch(r"[0-9a-f]{64}", args.sha256), "invalid commit/digest")
    require(args.archival or args.archival_reference is None, "archival reference requires archival receiver")
    declarations = check_source_declarations(args.params_sha256, args.source_declaration)
    binary = args.binary.resolve(strict=True)
    with binary.open("rb") as f:
        require(hashlib.file_digest(f, "sha256").hexdigest() == args.sha256, "candidate digest differs")
    with binary.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as mapped:
        require(mapped.find(args.commit.encode("ascii")) >= 0, "candidate lacks embedded full commit")
    source = args.source_db.resolve(strict=True)
    old = args.old_db.resolve(strict=True) if args.old_db else None
    scratch = args.scratch.resolve(strict=True)
    datasets = [source] + ([old] if old else [])
    require(all(not scratch.is_relative_to(d) for d in datasets), "scratch must lie outside the source databases")
    sizes = [int(subprocess.check_output(["du", "--apparent-size", "-sB1", d]).split()[0]) for d in datasets]
    copy_bytes = sum(sizes)
    table_cache = None
    if args.donor_table_cache:
        table_cache = args.donor_table_cache.resolve(strict=True)
        relative = table_cache.relative_to(scratch).parts
        require(len(relative) == 4 and relative[0].startswith("palw-peer-history.")
                and relative[1:] == ("source", "misaka-testnet-12", "datadir")
                and table_cache not in datasets, "cache must be a separate isolated donor")
        cached = checked_manifest(table_cache)
        for name, digest in checked_manifest(source).items():
            if name.endswith(".sst") and cached.get(name) == digest and (table_cache / name).stat().st_dev == scratch.stat().st_dev:
                copy_bytes -= (source / name).stat().st_size
    require(shutil.disk_usage(scratch).free > RESERVE + copy_bytes + max(sizes) + 2*GIB, "insufficient copy and sync space")
    root = Path(tempfile.mkdtemp(prefix="palw-peer-history.", dir=scratch))
    print(f"Retained evidence and private DB copies: {root}", flush=True)
    require(bool(args.params_file) == bool(args.params_sha256), "profile and its expected digest must be supplied together")
    profile = None
    if args.params_file:
        raw = args.params_file.read_bytes()
        require(hashlib.sha256(raw).hexdigest() == args.params_sha256, "candidate profile digest differs")
        profile = root / "profile.json"
        profile.write_bytes(raw)
    donor_args = ["--outpeers=0"]
    for class_id, expected_digest, filename in args.source_declaration:
        raw = Path(filename).read_bytes()
        require(hashlib.sha256(raw).hexdigest() == expected_digest, "source declaration digest differs")
        dest = root / f"{class_id}.declaration"
        dest.write_bytes(raw)
        donor_args.append(f"--palw-class-carriage={class_id}:{dest}")
    copy_database(source, root / "source", table_cache)
    copy_database(old, root / "receiver")
    receiver_db = db_identity(root / "receiver")
    deadline = time.monotonic() + args.timeout
    with ExitStack() as stack:
        connections = ["--connect=127.0.0.1:42911"]
        if args.receiver_checkpoint:
            require(re.fullmatch(r"[0-9]+:[0-9a-f]{128}:[0-9a-f]{64}", args.receiver_checkpoint), "invalid receiver checkpoint")
            connections.append("--trusted-checkpoint=" + args.receiver_checkpoint)
        first_owner = stack.enter_context(ExitStack()) if args.interrupt_headers else stack
        recv = start(first_owner, binary, root/"receiver", 42921, 42922, connections, args.archival, profile,
                     stop_timeout=args.stop_timeout, expected_db=receiver_db)
        before = await_sink([recv], 42922, root, deadline)
        (root / "before.json").write_text(json.dumps(before))
        expected = args.old_tip or rpc(42922, "getPalwNodeStatus")["genesisHash"]
        require(before["sink"] == expected and expected != args.pin, "receiver did not start at expected original state")
        if args.old_tip:
            initial_epoch = receiver_epoch(42922)
            observer = stack.enter_context(closing(WsRpc(port=42922, timeout=60)))
            observer.call("subscribe", {"VirtualChainChanged": {"include_accepted_transaction_ids": True}})
        server = start(stack, binary, root/"source", 42911, 42912, donor_args, args.source_archival, profile,
                       stop_timeout=args.stop_timeout)
        # The receiver may already be connected. Observe the short header
        # window immediately, then check the donor before opening a retry.
        interruption = None
        if args.interrupt_headers:
            interruption = interrupt_headers(root, [recv, server], first_owner, deadline)
        source_watch = [server] if interruption else [recv, server]
        require(await_sink(source_watch, 42912, root, deadline)["sink"] == args.pin, "source DB is not at pin")
        if declarations:
            check_source_adoption(root, declarations, (root / "source.log").read_text())
        if interruption:
            recv = start(stack, binary, root/"receiver", 42921, 42922, connections, args.archival, profile,
                         label="resumed", stop_timeout=args.stop_timeout, expected_db=receiver_db)
            resumed = await_sink([recv, server], 42922, root, deadline)
            (root / "resumed-first.json").write_text(json.dumps(resumed))
        if args.old_tip:
            observe_removal(observer, args.old_tip, [recv, server], root, deadline)
            observer.close()
        await_sink([recv, server], 42922, root, deadline, args.pin)
        actual, reference = pinned(42922, args.pin), pinned(42912, args.pin)
        require(actual == reference, "pin differs on receiver and source")
        if args.receiver_checkpoint:
            daa, block, fingerprint = args.receiver_checkpoint.split(":")
            with closing(WsRpc(port=42922, timeout=60)) as client:
                checkpoint = selected(client, block)
            require(checkpoint["daa"] == int(daa) and actual["params"] == fingerprint,
                    "completed receiver does not match the operator checkpoint")
        if args.archival:
            auxiliary = (json.loads(args.archival_reference.read_text())["auxiliaryBodySource"]
                         if args.archival_reference else None)
            samples = archival_samples(42922, actual, auxiliary)
            if auxiliary is not None:
                ids = samples[auxiliary["blockHash"]]["transactionIds"]
                (root / "archival-referenced-transaction-ids.json").write_text(json.dumps(ids))
            (root / "archival-body-samples.json").write_text(json.dumps(samples))
            counts = {block: len(sample["transactionIds"]) for block, sample in samples.items()}
            (root / "archival-sampled-body-counts.json").write_text(json.dumps(counts))
        # Check the actual accepted transaction IDs for the last step on both independently executed views.
        common = dict(startHash=actual["parent"], includeAcceptedTransactionIds=True)
        interval = rpc(42922, "getVirtualChainFromBlock", common)
        require(interval == rpc(42912, "getVirtualChainFromBlock", common)
                and args.pin in interval["addedChainBlockHashes"] and not interval["removedChainBlockHashes"]
                and any(row["acceptingBlockHash"] == args.pin for row in interval["acceptedTransactionIds"]), "acceptance mismatch")
        (root / "accepted.json").write_text(json.dumps(interval))
        epoch = receiver_epoch(42922)
        if args.old_tip:
            require(initial_epoch == epoch,
                    "receiver imported a new pruning generation during branch replacement")
            change = rpc(42922, "getVirtualChainFromBlock", dict(startHash=args.old_tip, includeAcceptedTransactionIds=True))
            removed = change["removedChainBlockHashes"]
            require(removed and removed[0] == args.old_tip and change["addedChainBlockHashes"], "old selected tip never left")
            (root / "reorg-first-page.json").write_text(json.dumps(change))
        report = dict(receiverCheckpoint=args.receiver_checkpoint, sourceDeclarations=declarations, commit=args.commit, sha256=args.sha256, paramsSha256=args.params_sha256, before=expected, final=actual, archival=args.archival,
                      sourceArchival=args.source_archival, removedFirstPage=len(removed) if args.old_tip else 0)
    # Both original children have now been reaped. Reopen the exact receiver
    # without a donor so a missing import cannot be repaired behind the check.
    with ExitStack() as stack:
        isolated = ["--outpeers=0", *connections[1:]]
        reopened = start(stack, binary, root/"receiver", 42921, 42922, isolated, args.archival, profile, label="reopened",
                         stop_timeout=args.stop_timeout, expected_db=receiver_db)
        require(await_sink([reopened], 42922, root, deadline)["sink"] == args.pin, "reopened receiver lost tip")
        require(pinned(42922, args.pin) == actual, "reopened receiver pin differs")
        require(rpc(42922, "getVirtualChainFromBlock", common) == interval, "reopened acceptance mismatch")
        if args.archival:
            archival_samples(42922, actual, auxiliary, expected=samples)
            report["archivalBodiesRechecked"] = True
        report["receiverImportEpoch"] = receiver_epoch(42922, expected=epoch)
    report["receiverReopened"] = True
    report["exits"] = {name: json.loads((root / (name + "-exit.json")).read_text())
                       for name in ("source", "receiver", "reopened")}
    if interruption:
        report["interruptedHeaders"] = interruption
        report["exits"]["resumed"] = json.loads((root / "resumed-exit.json").read_text())
    (root / "verified.json").write_text(json.dumps(report, indent=2))
    print(json.dumps(report), flush=True)


if __name__ == "__main__":
    main()
