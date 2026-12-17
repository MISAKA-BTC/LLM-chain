"""Pinned proof transfer on a sealed T12 donor. No body replay or public join verdict.

Use the migration input and three pinned declarations, with this checkout’s
scripts/drills on PYTHONPATH. The Linux scheduler provides the same exclusive node/build lock,
resource limits and private unshare --net --mount --propagation private --fork
environment as for the isolated peer drill. No execution without --parent-pid.
"""
import argparse
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import re
import time

from testnet12_ibd_leases import inspect_log
from testnet12_ibd_resume import END, LOCAL_EXIT, PEER_CLOSE
from testnet12_ibd_trace import TRANSPORT_FAILURE_BYTES, initial_headers, inspect, require

RC1 = "d423c70c4d2844ccdb5a9c25bce7171e1a91daa2"
TRACED = "e34d09e6a0f0e8a52d9b7971279a76778a68ac7c"
PREVIOUS = "72c77186e8f480af0c6e9c7693d5e3830a9fc9e5"
BASELINE = "846fca09e88e2e9de623207d595047a1b255fb17"
INTEGRATED = "7ad4e4638f3aba175d4fbdded8594f1297669093"
PAGE_EVIDENCE_COMMITS = (TRACED, PREVIOUS, BASELINE, INTEGRATED)


def verify_candidate(cfg, profile):
    node = cfg["candidateNode"]
    require(cfg["copyMode"] == "overlay" and node["sourceCommit"] == cfg["helperCommit"]
            and node["sourceCommit"] in (RC1, *PAGE_EVIDENCE_COMMITS)
            and node["profileSha256"] == profile, "expected pinned overlay inputs")


def verify_page_evidence(commit, report):
    if commit != RC1:
        require(commit in PAGE_EVIDENCE_COMMITS, "unknown transfer candidate")
        require(report["transfer"].get("decodedPagesMatched") is True, "missing receiver page evidence")


def stopped_prefix(path):
    require(path.stat().st_size <= 64 << 20, "unexpected header log size")
    audit = inspect_log(path)
    exit_file = path.with_name(path.stem + "-exit.json")
    raw = exit_file.read_bytes()
    stop = json.loads(raw)
    trace = path.read_bytes()
    boundary = audit["preStopLogBytes"]
    require(hashlib.sha256(raw).hexdigest() == audit["exitSha256"]
            and hashlib.sha256(trace).hexdigest() == audit["logSha256"]
            and trace[boundary-1:boundary] == b"\n", "changed log or ambiguous stop boundary")
    require(type(stop["pid"]) is int and stop["pid"] > 0 and stop["dbBefore"] == stop["dbAfter"]
            and isinstance(stop["dbBefore"], list) and len(stop["dbBefore"]) == 2
            and all(type(x) is int and x > 0 for x in stop["dbBefore"]), "unbound DB or process")
    times = [stop[k] for k in ("requestMonotonicNs", "waitStartedMonotonicNs", "waitCompletedMonotonicNs")]
    require(all(type(x) is int and x > 0 for x in times) and times == sorted(times), "invalid stop interval")
    require(not TRANSPORT_FAILURE_BYTES.search(trace)
            and not re.search(rb"panicked at|Committed staging consensus|IBD with peer .* completed successfully", trace),
            "node failure or past initial download")
    require(not re.search(rb"IBD started with peer|Starting IBD with headers proof|Received headers proof|"
                          rb"event=pruning_proof|event=proof_page_decoded|Registering p2p flows|P2P Connected to", trace[boundary:]),
            "new transfer during shutdown")
    return trace[:boundary].decode(), trace[boundary:], stop, audit


def check_shutdown(tail, receiver):
    completed = warning = False
    for line in tail.splitlines():
        if b"IBD with peer " in line and b" completed" in line:
            match = END.search(line)
            require(receiver and not completed and match and match[1] == b"127.0.0.1:42911"
                    and match[2] in (PEER_CLOSE, LOCAL_EXIT), "unexpected IBD result at shutdown")
            completed = True
        if b"IBD with headers proof from " in line and b"was unsuccessful" in line:
            require(receiver and not completed and not warning and line.endswith(
                b"IBD with headers proof from 127.0.0.1:42911 was unsuccessful (peer connection is closed)"),
                "unexpected proof failure at shutdown")
            warning = True


def audit_transfer(source_log, receiver_log):
    from palw_isolated_peer_history import check_interrupted_log

    source, source_tail, donor, sent = stopped_prefix(source_log)
    receiver, receiver_tail, child, received = stopped_prefix(receiver_log)
    check_shutdown(source_tail, False)
    check_shutdown(receiver_tail, True)
    require("was unsuccessful" not in source and "was unsuccessful" not in receiver, "pre-stop transfer failure")
    require(child["pid"] != donor["pid"] and child["dbBefore"] != donor["dbBefore"]
            and child["waitCompletedMonotonicNs"] <= donor["requestMonotonicNs"], "overlapping or mixed exit records")
    check_interrupted_log(receiver_log, received["preStopLogBytes"])
    headers, percent = initial_headers(source, receiver, 42911)
    transfer = inspect(source, receiver)
    return dict(scope="initial-header-transfer-only", transfer=transfer, headers=headers, daaPercent=percent,
                exceedsLegacyLimit=transfer["legacyOrdinaryMinBytes"] > 320 << 20,
                sender=sent, receiver=received, fullSyncVerified=False, publicJoinVerified=False)


def check_budget(root, cfg, *, starting=False):
    import testnet12_offline_db_migration as m

    available = int(next(row.split()[1] for row in Path("/proc/meminfo").read_text().splitlines()
                         if row.startswith("MemAvailable:"))) * 1024
    free = m.check_space(root, cfg)
    require(free >= 64 << 30 and available >= (16 if starting else 6) << 30, "isolated peer resource reserve")


def exercise(root, cfg, declarations, parent):
    import palw_isolated_peer_history as peer
    import testnet12_offline_db_migration as m

    def guard():
        check_budget(root, cfg)

    check_budget(root, cfg, starting=True)
    m.prepare_process_limits()
    backup = Path(cfg["backup"])
    m.save(root / "namespace.json", m.isolated(parent, backup))
    app, overlay = m.overlay_copy(root, cfg)
    m.save(root / "overlay.json", overlay)
    receiver = root / "receiver"
    peer.copy_database(None, receiver)
    node, cp = cfg["candidateNode"], cfg["checkpoint"]
    binary, profile = Path(node["path"]), Path(node["profile"])
    flags = ["--nologfiles", "--loglevel=info,kaspa_core::memory_budget::transport=debug"]
    # A compatible v8/v9 metadata upgrade needs no blanket deletion consent.
    # Refuse a reset even on the writable donor overlay.
    require((app / m.DATA_DIRECTORY).is_mount() and os.statvfs(backup / "datadir").f_flag & os.ST_RDONLY,
            "missing isolated donor overlay")
    donor = ["--outpeers=0"]
    for cid, digest, filename in declarations:
        path = root / (cid + ".declaration")
        with path.open("xb") as out:
            out.write(Path(filename).read_bytes())
        require(m.sha(path) == digest, "declaration changed")
        donor.append(f"--palw-class-carriage={cid}:{path}")

    def start(owner, directory, p2p, label, peers):
        guard()
        args = flags + peers + [f"--evm-rpc-listen=127.0.0.1:{p2p+4}", f"--rpclisten-borsh=127.0.0.1:{p2p+3}"]
        return peer.start(owner, binary, directory, p2p, p2p+1, args, label == "source", profile, label=label,
                          expected_db=peer.db_identity(directory), stop_timeout=cfg["shutdownTimeoutSeconds"])

    pin = {**cp, "genesis": cfg["genesis"], "params": node["params"], "schedule": node["schedule"]}
    pin["parentState"] = pin.pop("parentStateRoot")
    with ExitStack() as servers:
        server = start(servers, app, 42911, "source", donor)
        deadline = time.monotonic() + cfg["startupTimeoutSeconds"]
        peer.await_sink([server], 42912, root, deadline, cp["block"], guard=guard)
        m.active_db_used(server.pid, app / m.DATA_DIRECTORY)
        require(peer.pinned(42912, cp["block"]) == pin, "donor differs from checkpoint")
        peer.check_source_adoption(root, [cid for cid, _, _ in declarations], (root / "source.log").read_text())
        m.save(root / "source-pin.json", pin)
        with ExitStack() as clients:
            child = start(clients, receiver, 42921, "receiver", ["--connect=127.0.0.1:42911"])
            observed = peer.interrupt_headers(root, [child, server], clients, time.monotonic()+1800, guard=guard)
        require(server.poll() is None and peer.pinned(42912, cp["block"]) == pin, "donor changed during transfer")
    guard()
    require(m.sha(backup / "files.json") == cfg["backupManifestSha256"]
            and m.verify_tree(backup / "datadir", m.read(backup / "files.json")) == overlay["bytes"], "donor changed")
    result = audit_transfer(root / "source.log", root / "receiver.log")
    verify_page_evidence(node["sourceCommit"], result)
    require((result["sender"]["pid"], result["receiver"]["pid"]) == (server.pid, child.pid)
            and all(result[k] == observed[k] for k in ("headers", "daaPercent")), "different trial")
    return dict(result, pin=pin, sourceCommit=node["sourceCommit"], nodeSha256=node["sha256"],
                profileSha256=node["profileSha256"], backupManifestSha256=cfg["backupManifestSha256"])


def main():
    import palw_isolated_peer_history as peer
    import testnet12_offline_db_migration as m
    from testnet12_candidate_launcher import PROFILE

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, required=True)
    parser.add_argument("--input-sha256", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--source-declaration", nargs=3, action="append", required=True)
    parser.add_argument("--parent-pid", type=int, help="execute only in a private Linux namespace")
    args = parser.parse_args()
    os.umask(0o077)
    drills = Path(__file__).resolve().parents[1] / "drills"
    require(Path(peer.__file__).resolve().parent == drills and Path(m.__file__).resolve().parent == drills,
            "expected transfer helpers from this checkout")
    path, output = m.canonical(args.input), m.canonical(args.output)
    require(m.sha(path) == args.input_sha256, "migration input changed")
    cfg = m.validate(path, output)
    node = cfg["candidateNode"]
    verify_candidate(cfg, PROFILE)
    peer.check_source_declarations(PROFILE, args.source_declaration)
    for _, digest, filename in args.source_declaration:
        require(m.sha(m.canonical(Path(filename))) == digest, "wrong declaration")
    m.helpers(cfg)
    m.check_space(output, cfg)
    require(not any(output.iterdir()) and m.sha(path) == args.input_sha256, "used output or changed input")
    if args.parent_pid is None:
        print("checked transfer inputs only")
        return
    require(args.parent_pid > 1 and m.namespace_ids(args.parent_pid) == m.namespace_ids(1)
            and all(m.namespace_ids("self")[k] != m.namespace_ids(1)[k] for k in ("net", "mnt")),
            "expected isolated child of the scheduler")
    require(m.system([m.tool("findmnt"), "-n", "-o", "PROPAGATION", "-T", cfg["backup"]]).strip() == "private",
            "unsafe backup mount propagation")
    result = exercise(output, cfg, args.source_declaration, args.parent_pid)
    require(m.sha(path) == args.input_sha256 and m.check_binary(node) == Path(node["path"]), "input changed")
    m.save(output / "header-transfer.json", dict(result, inputSha256=args.input_sha256))
    m.sync_directory(output)
    if not result["exceedsLegacyLimit"]:
        raise SystemExit("transfer recorded, legacy size above 320 MiB not demonstrated")


if __name__ == "__main__":
    main()
