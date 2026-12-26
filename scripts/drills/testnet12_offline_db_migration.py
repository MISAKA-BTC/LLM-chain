#!/usr/bin/env python3
"""Check a pinned stopped Testnet-12 DB using ordinary Linux nodes in private namespaces."""
import argparse
from contextlib import closing
from datetime import datetime, timezone
import hashlib
import json
import mmap
import os
from pathlib import Path
import re
import resource
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time

# kaspad/src/daemon.rs resolves app_dir.join(network.to_prefixed()).join(DEFAULT_DATA_DIR).
DATA_DIRECTORY = Path("misaka-testnet-12") / "datadir"
SYSTEM_PATH = "/usr/sbin:/usr/bin:/sbin:/bin"
MIN_FREE = 12 << 30
ARCHIVE_FIELDS = ("backup", "backupManifestSha256", "minimumFreeBytes", "binary", "binarySha256",
                  "profile", "profileSha256", "pin", "pinSha256")
STACK_BYTES = 64 << 20
PORTS = {"p2p": 38420, "wrpc": 38422, "borsh": 38424, "evm": 38426}
BLOCK_FIELDS = ("block", "parent", "daa", "blue", "palwCommitment", "utxoCommitment", "parentStateRoot")


def need(ok, message):
    if not ok:
        raise ValueError(message)


def read(path):
    with Path(path).open("rb") as stream:
        raw = stream.read((4 << 20) + 1)
    need(len(raw) <= 4 << 20, "input JSON is oversized")
    return json.loads(raw)


def sha(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()



def backup_manifest_sha(backup):
    fd = os.open(backup / "files.json", os.O_RDONLY | os.O_NOFOLLOW | os.O_NOATIME)
    with os.fdopen(fd, "rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def exact_hex(value, width, label):
    need(type(value) is str and re.fullmatch(f"[0-9a-f]{{{width}}}", value) is not None
         and int(value, 16) != 0, f"invalid {label}")
    return value


def canonical(value):
    path = Path(value)
    need(path.is_absolute() and path.resolve(strict=True) == path, f"expected canonical absolute path: {path}")
    return path


def only_fields(row, names, label):
    need(isinstance(row, dict) and row.keys() == set(names), f"invalid {label} fields")


def check_binary(row):
    only_fields(row, ("path", "sha256", "sourceCommit", "params", "schedule", "profile", "profileSha256"), "node binary")
    profile = canonical(row["profile"])
    need(profile.is_file() and sha(profile) == exact_hex(row["profileSha256"], 64, "profile SHA-256"),
         "consensus profile SHA-256 differs")
    path = canonical(row["path"])
    need(path.is_file() and os.access(path, os.X_OK), "candidate node is not executable")
    need(sha(path) == exact_hex(row["sha256"], 64, "node SHA-256"), "node SHA-256 differs")
    for field, width in (("sourceCommit", 40), ("params", 64), ("schedule", 64)):
        exact_hex(row[field], width, field)
    with path.open("rb") as stream, mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as image:
        need(len(image) >= 64 and image[:6] == b"\x7fELF\x02\x01" and struct.unpack_from("<H", image, 18)[0] == 62,
             "expected Linux ELF64 little-endian x86-64 node")
        need(image.find(row["sourceCommit"].encode()) >= 0, "embedded full source commit is missing")
    return path


def validate(input_path, output_parent):
    cfg = read(input_path)
    cfg.setdefault("copyMode", "full")
    need(cfg["copyMode"] in ("full", "overlay"), "invalid copy mode")
    optional = ("expectedPostStateRoot",) if "expectedPostStateRoot" in cfg else ()
    if optional:
        exact_hex(cfg["expectedPostStateRoot"], 128, "stopped post-state root")
    only_fields(cfg, (*optional, "copyMode", "backup", "backupManifestSha256", "helperCheckout", "helperCommit",
                     "baselineNode", "candidateNode", "genesis", "checkpoint", "minimumFreeBytes",
                     "startupTimeoutSeconds", "shutdownTimeoutSeconds"), "migration input")
    backup = canonical(cfg["backup"])
    need(backup.name.startswith("stopped-database.") and backup.is_dir(), "expected an existing stopped backup")
    need((backup / "datadir").is_dir() and not (backup / "datadir").is_symlink(), "invalid backup datadir")
    need((backup / "files.json").is_file() and not (backup / "files.json").is_symlink()
         and backup_manifest_sha(backup) == exact_hex(cfg["backupManifestSha256"], 64, "backup manifest SHA-256"),
         "frozen backup manifest differs")
    need(output_parent.is_dir() and output_parent != backup
         and not output_parent.is_relative_to(backup) and not backup.is_relative_to(output_parent),
         "work output must be separate from the frozen backup")
    helper_root = canonical(cfg["helperCheckout"])
    need((helper_root / "scripts/drills/testnet12_migration_copy.py").is_file(), "existing DB copy helper missing")
    exact_hex(cfg["helperCommit"], 40, "helper checkout commit")
    first, next_node = [check_binary(cfg[key]) for key in ("baselineNode", "candidateNode")]
    need(first != next_node and cfg["baselineNode"]["sha256"] != cfg["candidateNode"]["sha256"],
         "baseline and candidate must be distinct pinned binaries")
    need(not any(path.is_relative_to(backup) for path in (input_path, helper_root, first, next_node)),
         "binary, helper and control files must be outside the frozen backup")
    exact_hex(cfg["genesis"], 128, "public T12 genesis")
    checkpoint = cfg["checkpoint"]
    only_fields(checkpoint, BLOCK_FIELDS, "required selected checkpoint")
    for field in ("block", "parent", "palwCommitment", "utxoCommitment", "parentStateRoot"):
        exact_hex(checkpoint[field], 128, field)
    need(checkpoint["block"] != cfg["genesis"], "an existing non-genesis checkpoint is required")
    need(all(type(checkpoint[key]) is int and 0 < checkpoint[key] < 1 << 64 for key in ("daa", "blue")),
         "an existing positive DAA and Blue score are required")
    need(type(cfg["minimumFreeBytes"]) is int and cfg["minimumFreeBytes"] >= MIN_FREE,
         "work volume reserve must be at least 12 GiB")
    for field in ("startupTimeoutSeconds", "shutdownTimeoutSeconds"):
        need(type(cfg[field]) is int and 0 < cfg[field] <= 600, f"invalid {field}")
    return cfg


def tool(name):
    result = shutil.which(name, path=SYSTEM_PATH)
    need(result is not None, f"required Linux tool unavailable: {name}")
    return result


def system(args):
    return subprocess.check_output(args, text=True, timeout=30)


def namespace_ids(pid):
    return {kind: os.readlink(f"/proc/{pid}/ns/{kind}") for kind in ("net", "mnt")}


def isolated(parent, backup):
    parent_ns, child_ns = namespace_ids(parent), namespace_ids("self")
    need(all(parent_ns[kind] != child_ns[kind] for kind in parent_ns), "private network and mount namespaces required")
    ip = tool("ip")
    link_cmd = [ip, "-json", "link", "show"]
    need([row["ifname"] for row in json.loads(system(link_cmd))] == ["lo"], "network namespace has a non-loopback interface")
    system([ip, "link", "set", "dev", "lo", "up"])
    rows = json.loads(system(link_cmd))
    need([row["ifname"] for row in rows] == ["lo"] and "UP" in rows[0]["flags"], "private loopback unavailable")
    for family in ("-4", "-6"):
        need(not json.loads(system([ip, "-json", family, "route", "show", "table", "main"])),
             "network namespace has a main-table route")
    mount = tool("mount")
    system([mount, "--bind", str(backup), str(backup)])
    system([mount, "-o", "remount,bind,ro", str(backup)])
    need(all(os.statvfs(path).f_flag & os.ST_RDONLY for path in (backup, backup / "datadir", backup / "files.json")),
         "frozen backup is not read-only in the execution namespace")
    return dict(parent=parent_ns, child=child_ns, interfaces=["lo"], backupReadOnly=True)


def save(path, value):
    with path.open("x", encoding="utf-8") as stream:
        json.dump(value, stream, indent=2, sort_keys=True)
        stream.write("\n")
        stream.flush()
        os.fsync(stream.fileno())


def check_space(run, cfg):
    free = shutil.disk_usage(run).free
    need(free >= cfg["minimumFreeBytes"], f"work volume below reserve: {free}")
    return free


def make_copy(run, cfg, tag, prepare_copy):
    check_space(run, cfg)
    area = run / tag
    area.mkdir(mode=0o700)
    if cfg.get("copyMode") == "overlay":
        return overlay_copy(area, cfg)
    verified = prepare_copy(Path(cfg["backup"]), cfg["backupManifestSha256"], area, cfg["minimumFreeBytes"])
    receipt = read(verified / "copy-verified.json")
    need(receipt["backup"] == cfg["backup"] and receipt["manifestSha256"] == cfg["backupManifestSha256"]
         and receipt["files"] > 0 and receipt["bytes"] > 0, "invalid verified-copy receipt")
    appdir = area / "app"
    appdir.mkdir(mode=0o700)
    source = verified / "datadir"
    need(all((source / child).is_dir() for child in ("consensus", "meta", "utxoindex")),
         "copied DB layout doesn't match ordinary T12 stores")
    target = appdir / DATA_DIRECTORY
    target.parent.mkdir(mode=0o700)
    source.rename(target)
    return appdir, dict(receipt, datadir=str(target))


def verify_tree(directory, manifest):
    from testnet12_migration_copy import file_inventory

    files = file_inventory(directory)
    need(files and files.keys() == manifest.keys(), "stopped DB file set mismatch")
    total = 0
    for name, info in files.items():
        size, digest = manifest[name]
        need(type(size) is int and info.st_size == size and sha(directory / name) == digest,
             f"stopped DB file changed: {name}")
        total += size
    need(total > 0, "empty stopped DB")
    return total


def overlay_copy(area, cfg):
    # Called only after isolated() installs a private read-only backup mount.
    source = Path(cfg["backup"]) / "datadir"
    need(os.statvfs(source).f_flag & os.ST_RDONLY, "overlay requires a read-only lower tree")
    need(not any(c in str(path) for path in (source, area) for c in ",:\\\n"),
         "unsupported overlay path")
    manifest = read(source.parent / "files.json")
    need(sha(source.parent / "files.json") == cfg["backupManifestSha256"], "backup manifest changed")
    appdir = area / "app"
    target = appdir / DATA_DIRECTORY
    upper, work = area / "upper", area / "work"
    for path in (upper, work, target):
        path.mkdir(mode=0o700, parents=True)
    options = f"lowerdir={source},upperdir={upper},workdir={work}"
    system([tool("mount"), "-t", "overlay", "overlay", "-o", options, str(target)])
    need(target.is_mount() and not os.statvfs(target).f_flag & os.ST_RDONLY, "missing writable overlay")
    need(all((target / name).is_dir() for name in ("consensus", "meta", "utxoindex")), "missing DB stores")
    total = verify_tree(target, manifest)
    check_space(area, cfg)
    return appdir, dict(backup=cfg["backup"], manifestSha256=cfg["backupManifestSha256"],
                        files=len(manifest), bytes=total, datadir=str(target), upper=str(upper))


def argv_for(binary, appdir, profile):
    # --yes also approves deleting a mismatched DB. Keep every boot non-approving:
    # trial supplies EOF and a clean environment, including on restart and recovery.
    return [str(binary), "--testnet", "--netsuffix=12", f"--override-params-file={profile}", f"--appdir={appdir}",
            "--nodnsseed", "--disable-upnp", "--outpeers=0", "--maxinpeers=0",
            "--nogrpc", "--utxoindex", "--unsaferpc", "--nologfiles",
            f"--listen=127.0.0.1:{PORTS['p2p']}", f"--rpclisten-json=127.0.0.1:{PORTS['wrpc']}",
            f"--rpclisten-borsh=127.0.0.1:{PORTS['borsh']}", f"--evm-rpc-listen=127.0.0.1:{PORTS['evm']}"]


def ports_free():
    for port in PORTS.values():
        with socket.socket() as probe:
            # A previous loopback connection can still be in TIME_WAIT.
            probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            probe.bind(("127.0.0.1", port))


def economic_snapshot(rpc, checkpoint, *, expected_next_daa=None, expected_post_root=None):
    vesting = rpc.call("getPalwRewardVesting", dict(
        bond="", payoutAddress="", claimId="", limit=1, after="", execAfter=""))
    native = vesting["native"]
    need(vesting["available"] is True and native["available"] is True,
         "chain-wide reward accounting unavailable")
    need(type(checkpoint["daa"]) is int and type(native["tipDaa"]) is int
         and native["tipDaa"] == checkpoint["daa"], "vesting evaluation point differs")
    if expected_next_daa is not None:
        need(type(native["nextDaa"]) is int and native["nextDaa"] == expected_next_daa,
             "vesting evaluation point differs")
    exact_hex(vesting["stateRoot"], 128, "reward accounting state root")
    if expected_post_root is not None:
        need(vesting["stateRoot"] == expected_post_root, "vesting root differs from stopped post-state")

    def amount(source, key):
        value = source.get(key)
        need(isinstance(value, str) and len(value) <= 39 and re.fullmatch(r"0|[1-9][0-9]*", value)
             and int(value) < 1 << 128, f"invalid smallest-unit amount for {key}")
        return value

    totals = {}
    for source, fields in (
        (vesting, ("outstandingSompi", "execSliceSompi", "execKernelFeeSompi",
                   "reporterPendingSompiOfQuery", "reporterAwardedSompiOfQuery")),
        (native, ("createdSompi", "movedSompi", "burnedSompi", "liveSompi", "latchedSompi")),
    ):
        for key in fields:
            totals[key] = amount(source, key)
    # palw_reward_vesting_read_v2 computes sums before pagination. The
    # unfiltered query accounts for every leg, even on a one-row page.
    live, latched = int(totals["liveSompi"]), int(totals["latchedSompi"])
    need(int(totals["createdSompi"]) == int(totals["movedSompi"]) + int(totals["burnedSompi"]) + live,
         "native vesting counters do not conserve assets")
    auxiliary = int(totals["execSliceSompi"]) + int(totals["execKernelFeeSompi"])
    pending = amount(vesting, "queryExecPendingSompi")
    ready = amount(vesting, "queryExecReadySompi")
    need(int(amount(vesting, "queryOutstandingSompi")) == int(totals["outstandingSompi"]) == live + auxiliary
         and int(pending) + int(ready) == auxiliary, "chain-wide vesting or EXEC amounts differ")
    counts = {}
    # Zero auxiliary value forces both amounts to zero. Preserve the
    # existing zero-EXEC migration receipts byte-for-byte in that case.
    if auxiliary:
        need(type(native.get("nextDaa")) is int and 0 <= native["nextDaa"] < 1 << 64, "invalid EXEC evaluation point")
        counts["nextDaa"] = native["nextDaa"]
        totals.update(queryExecPendingSompi=pending, queryExecReadySompi=ready)
    for source, fields in (
        (vesting, ("lockedSources", "execRowsTotal")),
        (native, ("tipDaa", "liveRows", "latchedRows", "reporterPendingRows", "reporterAwardedRows")),
    ):
        for key in fields:
            value = source[key]
            need(type(value) is int and 0 <= value < 1 << 64, f"invalid accounting count for {key}")
            counts[key] = value
    need(counts["latchedRows"] <= counts["liveRows"] and latched <= live
         and (not live or counts["liveRows"]) and (not latched or counts["latchedRows"])
         and (not auxiliary or counts["execRowsTotal"])
         and counts["lockedSources"] <= counts["liveRows"] + counts["execRowsTotal"]
         and (not int(totals["reporterPendingSompiOfQuery"]) or counts["reporterPendingRows"])
         and (not int(totals["reporterAwardedSompiOfQuery"]) or counts["reporterAwardedRows"]),
         "vesting amounts differ from row inventory")
    # Query the complete prefix to include pending anchors older than the tip.
    settlement = rpc.call("getPalwSettlement", dict(daaScore=0))
    need(settlement["available"] is True and type(settlement["sinkDaa"]) is int
         and settlement["sinkDaa"] == checkpoint["daa"] and type(settlement["daaScore"]) is int
         and settlement["daaScore"] == 0, "settlement did not originate at the pinned sink")
    frontier = {key: settlement[key] for key in (
        "safeFrontierDaa", "safeFrontierBlueScore", "settled", "depth", "depthIsLowerBound",
        "pendingAnchors", "uncertifiedFinalAnchors")}
    need(all(type(frontier[k]) is bool for k in ("settled", "depthIsLowerBound"))
         and all(type(frontier[k]) is int and 0 <= frontier[k] < 1 << 64 for k in
                 ("safeFrontierDaa", "safeFrontierBlueScore", "depth", "pendingAnchors", "uncertifiedFinalAnchors"))
         and frontier["safeFrontierDaa"] <= checkpoint["daa"], "invalid settlement frontier")
    retirement = settlement.get("dnsRetiredAt")
    snapshot = settlement.get("nativeSettlement")
    if retirement is not None or snapshot is not None:
        need(type(retirement) is int and 0 <= retirement <= checkpoint["daa"]
             and isinstance(snapshot, dict) and type(snapshot.get("retirementDaa")) is int
             and snapshot["retirementDaa"] == retirement, "native settlement retirement differs")
        # Equal DAA scores can belong to different selected branches.
        need(exact_hex(snapshot.get("generation"), 128, "native settlement generation") == checkpoint["block"],
             "native settlement generation differs from pinned sink")
        frontier["dnsRetiredAt"] = retirement
        frontier["native"] = {key: snapshot[key] for key in (
            "generation", "retirementDaa", "rulesetId", "policyId", "frontier", "latest", "safe", "finalized", "uniqueWork")}
    return dict(vestingStateRoot=vesting["stateRoot"], amounts=totals, counts=counts, settlement=frontier)


def obligation_snapshot(rows):
    """Compare every authenticated Court row, including opaque legacy records."""
    duty_prefix = b"TB1/common-service/v1/"
    version_prefix = b"TB1/common-service-version/v2/"
    digest = hashlib.sha256()
    duties = {}
    for key, value in sorted(rows.items()):
        digest.update(struct.pack("<QQ", len(key), len(value)))
        digest.update(key)
        digest.update(value)
        if key.startswith(version_prefix):
            need(duty_prefix + key[len(version_prefix):] in rows, "ROLE version has no assignment")
        if not key.startswith(duty_prefix):
            continue
        assignment = key[len(duty_prefix):]
        need(len(assignment) == 64 and len(value) == 552, "invalid ROLE contract length")
        service, deadline, exposure = struct.unpack_from("<3Q", value, 528)
        version = rows.get(version_prefix + assignment)
        if version is not None:
            need(len(version) == 104 and version[40:] == hashlib.sha3_512(
                b"MISAKA/TB1/common-service-release/v2" + assignment + version[:40] + value
            ).digest(), "ROLE version commitment mismatch")
        duties[assignment.hex()] = dict(
            version=2 if version is not None else 1, serviceUntilExclusive=service,
            evidenceUntilExclusive=deadline, exposureSompi=exposure,
            contractSha256=hashlib.sha256(value).hexdigest(),
        )
    return dict(courtRows=len(rows), courtRowsSha256=digest.hexdigest(), roleAssignments=duties)


class CheckedCarriage:
    """Keep helper revisions that conflate unavailable and moved pages distinguishable."""
    def __init__(self, rpc, checkpoint, deadline):
        self.rpc = rpc
        self.checkpoint = checkpoint
        self.deadline = deadline
        self.waits = []

    def call(self, method, *args, **kwargs):
        if method != "getPalwStateCarriage":
            return self.rpc.call(method, *args, **kwargs)
        request = args[0]
        offset = request["offset"]
        block, parent = self.checkpoint["block"], self.checkpoint["parent"]
        need(request["blockHash"] == block, "carriage read outside stopped checkpoint")
        while True:
            page = self.rpc.call(method, *args, **kwargs)
            if page.get("available") is True:
                need(page["offset"] == offset and page["header"]["hash"] == block
                     and page["parentHeader"]["hash"] == parent and page["stateRoot"] == self.checkpoint["parentStateRoot"],
                     "state page moved or root changed")
                return page
            reason = page.get("reason")
            message = f"state page unavailable at {block} offset {offset}: {reason!r}"
            # Only retry a named, temporarily unavailable parent at startup.
            # A partial page stream, changed generation or other error is fatal.
            need(page.get("available") is False and offset == 0 and len(self.waits) < 6
                 and reason == f"carriage parent state {parent} is unavailable", message)
            delay = 0.25 * 2 ** len(self.waits)
            need(time.monotonic() + delay < self.deadline, message)
            self.waits.append(dict(offset=offset, reason=reason, delay=delay))
            time.sleep(delay)
            need(time.monotonic() < self.deadline and self.rpc.call("getBlockDagInfo")["sink"] == block,
                 "carriage startup budget expired or selected tip moved")


def evaluation_point(dag, checkpoint):
    # Mirror palw_next_block_daa_for_reads, even when EXEC liabilities are zero.
    virtual = dag.get("virtualDaaScore")
    parents = dag.get("virtualParentHashes")
    need(type(virtual) is int and 0 <= virtual < 1 << 64, "invalid virtual DAA")
    need(type(parents) is list and parents, "missing virtual parents")
    parents = sorted(exact_hex(value, 128, "virtual parent") for value in parents)
    need(len(set(parents)) == len(parents) and dag["sink"] == checkpoint["block"] in parents,
         "duplicate virtual parent or different selected sink")
    return dict(virtualDaa=virtual, parents=parents, nextDaa=max(virtual, min(checkpoint["daa"] + 1, (1 << 64) - 1)))


def observe(rpc, cfg, node, selected_header):
    from paid_devnet_resume import read_committed_court_rows
    from palw_devnet_spent import pinned_carriage

    before = rpc.call("getPalwNodeStatus")
    dag = rpc.call("getBlockDagInfo")
    need(before["genesisHash"] == cfg["genesis"] and dag["network"] == "testnet-12",
         "node did not open public T12 history")
    need(before["consensusParamsId"] == node["params"] and before["consensusScheduleId"] == node["schedule"],
         "runtime consensus fingerprints differ from this binary's pins")
    need(before["importSessionAvailable"] and before["pruningImportStable"]
         and before["importSessionPhase"] in ("legacy-stable", "idle"), "pruning import is not stable")
    need(dag["sink"] == cfg["checkpoint"]["block"], "stopped DB selected sink differs from the pinned checkpoint")
    checkpoint = selected_header(rpc, dag["sink"])
    carriage = pinned_carriage(rpc, dag["sink"])
    need(carriage["parent"] == checkpoint["parent"], "carriage and header name different parents")
    checkpoint["parentStateRoot"] = carriage["root"]
    need(checkpoint == cfg["checkpoint"], "existing checkpoint DAA, roots or selected parent differ")
    obligations = obligation_snapshot(read_committed_court_rows(rpc, checkpoint))
    point = evaluation_point(dag, checkpoint)
    economic = economic_snapshot(rpc, checkpoint, expected_next_daa=point["nextDaa"],
                                 expected_post_root=cfg.get("expectedPostStateRoot"))
    peers = rpc.call("getConnectedPeerInfo")
    need(peers.get("peerInfo") == [], "offline node has a peer")
    after = rpc.call("getPalwNodeStatus")
    after_dag = rpc.call("getBlockDagInfo")
    fields = ("genesisHash", "consensusParamsId", "consensusScheduleId", "importSessionEpoch",
              "importSessionPhase", "pruningImportStable", "importSessionAvailable")
    need(all(after[key] == before[key] for key in fields) and after_dag["sink"] == dag["sink"],
         "selected DB or import generation changed during observation")
    need(evaluation_point(after_dag, checkpoint) == point, "virtual reward evaluation changed during observation")
    return dict(checkpoint=checkpoint, evaluationPoint=point, parentCarriage=carriage, obligations=obligations,
                economicSnapshot=economic, genesis=before["genesisHash"], params=before["consensusParamsId"],
                schedule=before["consensusScheduleId"], importEpoch=before["importSessionEpoch"], peers=0)


def active_db_used(pid, target):
    directory = Path(f"/proc/{pid}/fd")
    for entry in directory.iterdir():
        try:
            value = Path(os.readlink(entry))
        except FileNotFoundError:
            continue
        if value.is_relative_to(target / "consensus") and value.name == "LOCK":
            return
    raise ValueError("the pinned node is not holding the copied consensus DB lock")


def stop(process, timeout):
    if process.poll() is not None:
        return process.returncode, "exited-before-sigint"
    process.send_signal(signal.SIGINT)
    try:
        return process.wait(timeout=timeout), "sigint"
    except subprocess.TimeoutExpired:
        process.terminate()
        try:
            return process.wait(timeout=5), "sigterm-fallback"
        except subprocess.TimeoutExpired:
            process.kill()
            return process.wait(timeout=5), "sigkill-fallback"


def trial(run, cfg, tag, node, appdir, WsRpc, selected_header):
    ports_free()
    started = time.monotonic()
    binary = check_binary(node)
    args = argv_for(binary, appdir, node["profile"])
    home = run / (tag + "-home")
    home.mkdir(mode=0o700)
    env = dict(PATH=SYSTEM_PATH, HOME=str(home), LANG="C", RUST_MIN_STACK=str(STACK_BYTES))
    process = None
    with (run / (tag + ".log")).open("xb") as log:
        process = subprocess.Popen(args, cwd=home, env=env, stdout=log, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        try:
            deadline = time.monotonic() + cfg["startupTimeoutSeconds"]
            while True:
                need(process.poll() is None, f"{tag} exited before RPC became ready")
                check_space(run, cfg)
                try:
                    rpc = WsRpc(host="127.0.0.1", port=PORTS["wrpc"], timeout=3)
                except (OSError, RuntimeError) as error:
                    need(time.monotonic() < deadline, f"{tag} RPC readiness timeout: {error}")
                    time.sleep(0.25)
                    continue
                with closing(rpc):
                    rpc.sock.settimeout(60)
                    checked = CheckedCarriage(rpc, cfg["checkpoint"], deadline)
                    try:
                        observation = observe(checked, cfg, node, selected_header)
                    finally:
                        save(run / (tag + "-carriage-waits.json"), checked.waits)
                active_db_used(process.pid, appdir / DATA_DIRECTORY)
                break
        finally:
            code, shutdown = stop(process, cfg["shutdownTimeoutSeconds"])
            save(run / (tag + "-exit.json"), dict(pid=process.pid, code=code, shutdown=shutdown))
        ports_free()
        need(code == 0 and shutdown == "sigint", f"{tag} did not shut down normally: {shutdown}/{code}")
        check_space(run, cfg)
    return dict(observation, argv=args, pid=process.pid, binary=node, exitCode=code, stopSignal=shutdown,
                seconds=round(time.monotonic() - started, 3))


def helpers(cfg):
    root = cfg["helperCheckout"]
    git = tool("git")
    need(system([git, "-C", root, "rev-parse", "--verify", "HEAD"]).strip() == cfg["helperCommit"]
         and not system([git, "-C", root, "status", "--porcelain", "--untracked-files=all"]).strip(),
         "DB preparation/observation helper checkout differs from the pinned clean revision")
    sys.path.insert(0, str(Path(root) / "scripts/drills"))
    from misaka_wrpc_json import WsRpc
    from palw_fleet_pin import selected
    from tb1_recovery_request import GENESIS
    from testnet12_migration_copy import prepare
    need(cfg["genesis"] == GENESIS, "the pinned genesis differs from the public T12 product helper")
    return prepare, WsRpc, selected


def interrupted(_signal, _frame):
    raise KeyboardInterrupt("offline migration interrupted")


def sync_directory(path):
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def prepare_process_limits():
    signal.signal(signal.SIGTERM, interrupted)
    signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGINT, signal.SIGTERM})
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    need(hard == resource.RLIM_INFINITY or hard >= 4096, "below the ordinary node's minimum 4096 file descriptors")
    desired = 8192 if hard == resource.RLIM_INFINITY else min(hard, 8192)
    if soft != resource.RLIM_INFINITY and soft < desired:
        resource.setrlimit(resource.RLIMIT_NOFILE, (desired, hard))
    soft, hard = resource.getrlimit(resource.RLIMIT_STACK)
    need(hard == resource.RLIM_INFINITY or hard >= STACK_BYTES, "inherited stack ceiling is below 64 MiB")
    if soft != resource.RLIM_INFINITY and soft < STACK_BYTES:
        resource.setrlimit(resource.RLIMIT_STACK, (STACK_BYTES, hard))


def run_in_namespace(cfg, run, parent, input_digest):
    prepare_process_limits()
    applied = isolated(parent, Path(cfg["backup"]))
    prepare_copy, rpc_client, selected = helpers(cfg)
    free_before = check_space(run, cfg)
    saved_manifest = sha(Path(cfg["backup"]) / "files.json")
    baseline, baseline_copy = make_copy(run, cfg, "legacy", prepare_copy)
    candidate, candidate_copy = make_copy(run, cfg, "candidate", prepare_copy)
    need(baseline != candidate, "baseline and candidate stores overlap")
    trials = [
        trial(run, cfg, "legacy-open", cfg["baselineNode"], baseline, rpc_client, selected),
        trial(run, cfg, "candidate-open", cfg["candidateNode"], candidate, rpc_client, selected),
        trial(run, cfg, "candidate-restart", cfg["candidateNode"], candidate, rpc_client, selected),
    ]
    # The first legacy boot can write to its own store. Reconstruct the pinned
    # stopped generation after candidate shutdown, with a new empty upper layer
    # in overlay mode. Never open the migrated candidate with the old executable.
    recovery, recovery_copy = make_copy(run, cfg, "recovery", prepare_copy)
    need(recovery not in (baseline, candidate) and
         all(recovery_copy[k] == baseline_copy[k] == candidate_copy[k]
             for k in ("manifestSha256", "files", "bytes")), "recovery is not a fresh copy of the same generation")
    trials.append(trial(run, cfg, "legacy-recovery", cfg["baselineNode"], recovery, rpc_client, selected))
    need(all(row["evaluationPoint"] == trials[0]["evaluationPoint"] for row in trials),
         "virtual reward evaluation differs across migration")
    need(all(row["economicSnapshot"] == trials[0]["economicSnapshot"] for row in trials),
         "vesting amounts, obligation counts or settlement frontier changed across migration")
    need(all(row["obligations"] == trials[0]["obligations"] for row in trials),
         "authenticated Court rows or ROLE contracts changed across migration")
    need(all(row["parentCarriage"] == trials[0]["parentCarriage"] for row in trials),
         "selected parent's serialized state differs between legacy, candidate, restart or recovery")
    need(all(row["checkpoint"] == cfg["checkpoint"] for row in trials),
         "legacy and candidate checkpoint observations differ")
    need(sha(Path(cfg["backup"]) / "files.json") == saved_manifest == cfg["backupManifestSha256"],
         "frozen input manifest changed")
    if cfg["copyMode"] == "overlay":
        backup = Path(cfg["backup"])
        verify_tree(backup / "datadir", read(backup / "files.json"))
    save(run / "receipt.json", dict(
        schema="misaka.offline-db-migration/v3", outcome="verified", runnerSha256=sha(__file__),
        observedAt=datetime.now(timezone.utc).isoformat(), inputSha256=input_digest,
        helperCommit=cfg["helperCommit"], genesis=cfg["genesis"], checkpoint=cfg["checkpoint"],
        namespace=applied, sourceBackup=cfg["backup"], sourceManifestSha256=saved_manifest,
        copyMode=cfg["copyMode"], copies=dict(legacy=baseline_copy, candidate=candidate_copy, recovery=recovery_copy),
        recoveryScope="stopped-datadir-only", trials=trials,
        freeBefore=free_before, freeAfter=check_space(run, cfg),
    ))
    sync_directory(run)


def check_archive_memory(required, proc=Path("/proc"), root=Path("/sys/fs/cgroup")):
    # Same Linux physical and ancestor limits, rounding and Native class reserve
    # as core/src/memory_budget.rs. A lower bound from a previous refusal can
    # reject an undersized job early. It never authorizes any allocation.
    need(type(required) is int and 0 < required < 2**64, "invalid Native byte floor")
    memory = {r[0]: int(r[1]) * 1024 for line in (proc / "meminfo").read_text().splitlines()
              if (r := line.split()) and r[0] in ("MemTotal:", "MemAvailable:") and r[2:] == ["kB"]}
    need("MemTotal:" in memory and "MemAvailable:" in memory, "missing Linux memory information")
    capacity = memory["MemTotal:"]
    groups = [line[3:] for line in (proc / "self/cgroup").read_text().splitlines() if line.startswith("0::/")]
    need(len(groups) == 1 and ".." not in Path(groups[0]).parts, "missing unified cgroup path")
    group = root / groups[0].lstrip("/")
    while True:
        ceiling = group / "memory.max"
        if group != root or ceiling.exists():
            limit = ceiling.read_text().strip()
            if limit != "max":
                capacity = min(capacity, int(limit))
        if group == root:
            break
        group = group.parent
    total = capacity // 10 * 7
    native = total - min(total // 8, 128 << 20)
    need(native >= required, f"insufficient archive Native budget: {native} < {required}")
    need(memory["MemAvailable:"] >= required, "insufficient available RAM for archive replay")
    return dict(requiredBytes=required, effectiveBytes=capacity, nativeLimitBytes=native,
                availableBytes=memory["MemAvailable:"])


def archive_inputs(path, output, *, first_daa=None):
    cfg = read(path)
    memory = check_archive_memory(cfg.pop("minimumNativeBytes")) if "minimumNativeBytes" in cfg else None
    through = None
    if "leadHistoryThroughBlock" in cfg:
        need(first_daa is not None, "common block requires Lead history mode")
        through = exact_hex(cfg.pop("leadHistoryThroughBlock"), 128, "common selected block")
    only_fields(cfg, ARCHIVE_FIELDS, "archival preflight")
    if memory is not None:
        cfg["memoryPreflight"] = memory
    backup = canonical(cfg["backup"])
    need(backup_manifest_sha(backup) == exact_hex(cfg["backupManifestSha256"], 64, "backup digest"),
         "unexpected archive manifest")
    need(output.is_dir() and not output.is_relative_to(backup) and not backup.is_relative_to(output)
         and not path.is_relative_to(backup), "work area must be separate from backup")
    for key in ("binary", "profile", "pin"):
        source = canonical(cfg[key])
        need(source.is_file() and not source.is_relative_to(backup)
             and sha(source) == exact_hex(cfg[key + "Sha256"], 64, key), f"changed archival input: {key}")
    need(os.access(cfg["binary"], os.X_OK), "archive tool is not executable")
    need(type(cfg["minimumFreeBytes"]) is int and cfg["minimumFreeBytes"] >= MIN_FREE, "insufficient reserve")
    cfg["checkpoint"] = pin = read(cfg["pin"])
    only_fields(pin, ("genesis", "params", "schedule", "block", "parent", "blue", "daa",
                      "utxoCommitment", "parentStateRoot", "vestingStateRoot"), "independent pin")
    for key in ("genesis", "params", "schedule", "block", "parent", "utxoCommitment", "parentStateRoot", "vestingStateRoot"):
        exact_hex(pin[key], 64 if key in ("params", "schedule") else 128, key)
    need(all(type(pin[k]) is int and 0 < pin[k] < 2**64 for k in ("blue", "daa")), "invalid pinned scores")
    if first_daa is not None:
        need(type(first_daa) is int and 0 < first_daa <= pin["daa"], "invalid Lead history start DAA")
        cfg["leadHistoryFirstDaa"] = first_daa
    if through is not None:
        cfg["leadHistoryThroughBlock"] = through
    return cfg


def check_exec_budget(report, count):
    # Older saved receipts do not cover EXEC. Keep them readable without
    # inferring an empty journal. New reports inspect every selected delta.
    if "execBudget" not in report:
        return
    budget = report["execBudget"]
    only_fields(budget, ("checkedBlocks", "writes", "owners"), "EXEC history")
    need(count(budget, "checkedBlocks") == report["checkedBlocks"] and isinstance(budget["owners"], list),
         "incomplete EXEC history")
    seen = set()
    total = 0
    kinds = ("reservations", "offers", "handoffs", "updates", "deletions")
    for owner in budget["owners"]:
        only_fields(owner, ("model", "counts"), "EXEC owner")
        model = owner["model"]
        if model is not None:
            exact_hex(model, 128, "EXEC budget model")
        need(model not in seen, "duplicate EXEC budget owner")
        seen.add(model)
        counts = owner["counts"]
        only_fields(counts, (*kinds, "rewardReductions", "windowReleases", "closes", "consumptions", "earliestWrite"),
                    "EXEC history counts")
        writes = sum(count(counts, key) for key in kinds)
        total += writes
        need(writes > 0 and count(counts, "windowReleases") <= counts["updates"] + counts["deletions"]
             and all(count(counts, k) <= counts["updates"] for k in ("rewardReductions", "closes", "consumptions")),
             "inconsistent EXEC history counts")
        event = counts["earliestWrite"]
        only_fields(event, ("block", "daa", "blue", "reservation", "fundingTransaction", "fundingIndex", "origin",
                            "acceptedDaa", "expiresAt", "oldRewardSompi", "newRewardSompi"), "earliest EXEC write")
        for key in ("block", "reservation", "fundingTransaction"):
            exact_hex(event[key], 128, "EXEC " + key)
        at_tip = event["block"] == report["block"]
        need(report["firstDaa"] <= count(event, "daa") <= report["daa"] and 0 < count(event, "blue") <= report["blue"]
             and (event["blue"] == report["blue"]) == at_tip and (not at_tip or event["daa"] == report["daa"])
             and event["block"] != report["priorBlock"] and (at_tip or report["checkedBlocks"] > 1)
             and count(event, "acceptedDaa") <= event["daa"] and count(event, "expiresAt") > event["acceptedDaa"]
             and count(event, "fundingIndex") < 2**32, "invalid EXEC write point or funding")
        origin = event["origin"]
        need(origin in ("moe2Exec", "moe2ExecBound", "fastJobOffer", "fastExecBound"), "unknown EXEC budget origin")
        old, new = event["oldRewardSompi"], event["newRewardSompi"]
        for key in ("oldRewardSompi", "newRewardSompi"):
            if event[key] is not None:
                count(event, key)
        if old is None:
            kind = {"fastJobOffer": "offers", "fastExecBound": "handoffs"}.get(origin, "reservations")
            need(new is not None and counts[kind] > 0 and event["daa"] < event["expiresAt"]
                 and (origin == "fastExecBound" or event["acceptedDaa"] == event["daa"]), "invalid EXEC insertion")
        elif new is None:
            need(counts["deletions"] > 0, "missing EXEC deletion")
        else:
            need(counts["updates"] > 0 and (old <= new or counts["rewardReductions"] > 0), "missing EXEC update")
    need(total == count(budget, "writes"), "inconsistent EXEC journal totals")


# Diagnostic extension. An interval of first-EXEC events can disprove non-use
# but cannot establish it, even with four matching tips.
_EXEC_EVENTS = (
    "registration", "proposal", "decisionYes", "decisionNo", "approval",
    "marketOpening", "marketRemoval", "openingRank", "capitalAssignment",
    "allocation", "allocationSnapshot", "blockReservation", "activity", "firstLead", "firstExec",
)
_EXEC_TOTALS = ("unattributedActivityWrites", "unattributedFirstLeadWrites", "auxiliaryWrites")


def _exec_evidence(report, count):
    if "firstExecEvidence" not in report:
        return
    evidence = report["firstExecEvidence"]
    only_fields(evidence, ("version", "checkedBlocks", *_EXEC_TOTALS, "models"), "first EXEC evidence")
    need(count(evidence, "version") == 1 and count(evidence, "checkedBlocks") == report["checkedBlocks"]
         and isinstance(evidence["models"], list), "incomplete first EXEC evidence")
    for key in _EXEC_TOTALS:
        count(evidence, key)
    previous = ""
    for row in evidence["models"]:
        only_fields(row, ("model", "repeatedArtifact", "unused", "reservedWrites", *_EXEC_EVENTS), "model history")
        model = exact_hex(row["model"], 128, "budget model")
        need(model > previous and type(row["repeatedArtifact"]) is bool, "duplicate or unordered model")
        previous = model
        count(row, "reservedWrites")
        for key in _EXEC_EVENTS:
            rec = row[key]
            only_fields(rec, ("writes", "earliest"), "event summary")
            event = rec["earliest"]
            need((count(rec, "writes") == 0) == (event is None), "missing or spurious event")
            if event is None:
                continue
            only_fields(event, ("block", "blue", "daa", "index", "details"), "earliest event")
            block = exact_hex(event["block"], 128, "event block")
            count(event, "index")
            daa, blue = count(event, "daa"), count(event, "blue")
            need(isinstance(event["details"], dict) and block != report["priorBlock"]
                 and report["firstDaa"] <= daa <= report["daa"] and 0 < blue <= report["blue"]
                 and (report["checkedBlocks"] > 1 or block == report["block"])
                 and (block != report["block"] or (daa, blue) == (report["daa"], report["blue"])),
                 "event outside first EXEC history")
        need(row["unused"] is (False if row["activity"]["writes"] else None),
             "first EXEC interval cannot establish non-use")


def _exec_extension(part, report):
    key = "firstExecEvidence"
    need((key in part) == (key in report), "mixed first EXEC evidence versions")
    if key not in part:
        return
    early, full = part[key], report[key]
    need(all(early[k] <= full[k] for k in _EXEC_TOTALS), "decreasing first EXEC totals")
    rows = {r["model"]: r for r in full["models"]}
    for before in early["models"]:
        after = rows.get(before["model"])
        need(after and before["reservedWrites"] <= after["reservedWrites"]
             and (not before["repeatedArtifact"] or after["repeatedArtifact"]), "lost first EXEC history")
        for name in _EXEC_EVENTS:
            initial, final = before[name], after[name]
            need(initial["writes"] <= final["writes"] and (not initial["writes"] or
                 json.dumps(initial["earliest"], sort_keys=True) == json.dumps(final["earliest"], sort_keys=True)),
                 "inconsistent first EXEC event")


def check_lead_history(report, pin, first_daa):
    # A selected chain can skip or repeat a DAA. Its predecessor must be
    # strictly below the requested interval, even if the first DAA is skipped.
    def count(row, key):
        value = row.get(key)
        need(type(value) is int and 0 <= value < 2**64, f"invalid Lead history {key}")
        return value

    fields = ("genesis", "params", "schedule", "block", "blue", "daa", "vestingStateRoot", "utxoCommitment")
    need(isinstance(report, dict) and report.get("scope") == "selected_lead_history_only"
         and report.get("activationAllowed") is False and report.get("ledgerWrites") is False
         and all(type(report.get(k)) is type(pin[k]) and report[k] == pin[k] for k in fields),
         "wrong Lead history scope or anchor")
    exact_hex(report.get("historyDigest"), 128, "Lead history digest")
    prior = exact_hex(report.get("priorBlock"), 128, "Lead history predecessor")
    blocks = count(report, "checkedBlocks")
    need(count(report, "firstDaa") == first_daa and count(report, "priorDaa") < first_daa <= pin["daa"]
         and 0 < blocks <= pin["blue"] and prior != pin["block"] and (blocks == 1) == (prior == pin["parent"]),
         "incomplete Lead history interval")
    check_exec_budget(report, count)
    _exec_evidence(report, count)
    unknown = report.get("unattributed")
    only_fields(unknown, ("missingBudget", "attempts", "riders"), "unattributed Lead history")
    need(sum(count(unknown, k) for k in unknown) == count(report, "unattributedAttempts"),
         "unattributed Lead history totals differ")
    need(isinstance(report.get("models"), list), "missing Lead history models")
    seen = set()
    for row in report["models"]:
        need(isinstance(row, dict) and isinstance(row.get("counts"), dict), "invalid Lead history model row")
        model = exact_hex(row.get("model"), 128, "Lead history model")
        need(model not in seen, "duplicate Lead history model")
        seen.add(model)
        counts = row["counts"]
        attempts = count(counts, "attempts")
        need(count(counts, "mergedAttempts") <= attempts and count(counts, "riders") + attempts > 0
             and "earliestAttempt" in counts, "invalid Lead history counts")
        if "classMismatches" in counts:
            need(count(counts, "classMismatches") <= attempts + counts["riders"], "invalid class mismatch count")
        earliest = counts["earliestAttempt"]
        if attempts == 0:
            need(earliest is None, "unexpected earliest Attempt")
            continue
        need(isinstance(earliest, dict) and first_daa <= count(earliest, "daa") <= pin["daa"]
             and 0 < count(earliest, "blue") <= pin["blue"], "invalid earliest Attempt")
        for key in ("claim", "class", "acceptedBlock", "carryingBlock"):
            exact_hex(earliest.get(key), 128, key)
        at_tip = earliest["acceptedBlock"] == pin["block"]
        need((earliest["blue"] == pin["blue"]) == at_tip and (not at_tip or earliest["daa"] == pin["daa"])
             and earliest["acceptedBlock"] != prior and (at_tip or blocks > 1),
             "earliest Attempt conflicts with the selected interval")
        need(type(earliest.get("dedicatedDebit")) is bool and "epoch" in earliest,
             "missing Lead history debit type")
        if earliest["dedicatedDebit"]:
            need(earliest["epoch"] is None, "dedicated debit has an ordinary epoch")
        else:
            need(count(earliest, "epoch") <= earliest["daa"], "invalid ordinary debit epoch")
        merged = earliest["carryingBlock"] != earliest["acceptedBlock"]
        need((merged and counts["mergedAttempts"] > 0) or (not merged and counts["mergedAttempts"] < attempts),
             "inconsistent earliest Attempt carrier")
        for key in ("reservedBlockUnits", "reservedRewardSompi"):
            count(earliest, key)


def _check_history_extension(part, report):
    """A later release can reduce the live balance, never erase its earlier write."""
    need(all(report["unattributed"][k] >= v for k, v in part["unattributed"].items()),
         "unattributed history changed category")
    for early, full, event, fields in (
        (part["models"], report["models"], "earliestAttempt", ("attempts", "mergedAttempts", "riders")),
        (part["execBudget"]["owners"], report["execBudget"]["owners"], "earliestWrite",
         ("reservations", "offers", "handoffs", "updates", "deletions", "rewardReductions",
          "windowReleases", "closes", "consumptions")),
    ):
        previous = {r["model"]: r["counts"] for r in early}
        later = {r["model"]: r["counts"] for r in full}
        need(previous.keys() <= later.keys(), "history lost a budget owner")
        for owner, counts in later.items():
            base = previous.get(owner, {})
            need(all(counts[k] >= base.get(k, 0) for k in fields), "history lost a budget event")
            if event == "earliestAttempt":
                extra = counts["attempts"] - base.get("attempts", 0)
                need(counts["mergedAttempts"] - base.get("mergedAttempts", 0) <= extra,
                     "changed earlier merged Attempt attribution")
                if "classMismatches" in base or "classMismatches" in counts:
                    need("classMismatches" in counts and (not base or "classMismatches" in base)
                         and 0 <= counts["classMismatches"] - base.get("classMismatches", 0)
                         <= extra + counts["riders"] - base.get("riders", 0), "changed earlier class attribution")
            if base.get(event) is not None:
                need(counts[event] == base[event], "earliest accepted event changed")
            elif counts[event] is not None:
                need(counts[event]["blue"] > part["blue"] and counts[event]["daa"] >= part["daa"],
                     "new event predates the common cutoff")


def check_common_history(report, pin, first, through):
    """Keep the full stopped tip bound, even if the shared cutoff is earlier."""
    check_lead_history(report, pin, first)
    if through is None:
        need("commonPrefix" not in report, "unexpected common prefix")
        return
    exact_hex(through, 128, "common selected block")
    common = report.get("commonPrefix")
    only_fields(common, ("pin", "history"), "common prefix")
    anchor, part = common["pin"], common["history"]
    only_fields(anchor, ("genesis", "params", "schedule", "block", "parent", "blue", "daa",
                         "utxoCommitment", "parentStateRoot", "vestingStateRoot"), "common pin")
    for name in ("block", "parent", "utxoCommitment", "parentStateRoot", "vestingStateRoot"):
        exact_hex(anchor[name], 128, name)
    need(all(anchor[k] == pin[k] for k in ("genesis", "params", "schedule"))
         and anchor["block"] == through and anchor["parent"] != through
         and all(type(anchor[k]) is int and 0 < anchor[k] <= pin[k] for k in ("blue", "daa")),
         "different common anchor")
    check_lead_history(part, anchor, first)
    need("commonPrefix" not in part and "execBudget" in part and "execBudget" in report
         and all(part[k] == report[k] for k in ("priorBlock", "priorDaa"))
         and part["execBudget"]["writes"] <= report["execBudget"]["writes"]
         and part["unattributedAttempts"] <= report["unattributedAttempts"],
         "different common interval")
    _exec_extension(part, report)
    skipped = report["checkedBlocks"] - part["checkedBlocks"]
    if through == pin["block"]:
        need(anchor == pin and part == {k: v for k, v in report.items() if k != "commonPrefix"},
             "common tip does not reproduce full history")
    else:
        need(0 < skipped <= pin["blue"] - anchor["blue"] and (skipped == 1) == (through == pin["parent"])
             and anchor["parent"] not in (pin["block"], pin["parent"]),
             "out of order common prefix")
        need(skipped != 1 or pin["parentStateRoot"] == anchor["vestingStateRoot"],
             "direct child does not commit the common post-state")
        _check_history_extension(part, report)
    return anchor, part


def archive_in_namespace(cfg, run, parent, input_digest):
    prepare_process_limits()
    backup = Path(cfg["backup"])
    scope = isolated(parent, backup)
    if "memoryPreflight" in cfg:
        save(run / "memory-preflight.json", cfg["memoryPreflight"])
    area = run / "archive"
    area.mkdir(mode=0o700)
    app, copied = overlay_copy(area, cfg)
    for key in ("binary", "profile", "pin"):
        need(sha(cfg[key]) == cfg[key + "Sha256"], f"changed {key} before audit")
    first = cfg.get("leadHistoryFirstDaa")
    name = "lead-history" if first is not None else "market"
    mode = ["--lead-history", str(first)] if first is not None else []
    through = cfg.get("leadHistoryThroughBlock")
    if through is not None:
        need(first is not None, "common block requires Lead history mode")
        mode.extend(["--through", through])
    report_path = run / f"{name}.json"
    started = time.monotonic()
    try:
        with report_path.open("xb") as out, (run / f"{name}.log").open("xb") as err:
            status = subprocess.run([cfg["binary"], *mode, app / DATA_DIRECTORY, cfg["profile"], cfg["pin"]],
                                    stdin=subprocess.DEVNULL, stdout=out, stderr=err, cwd=area).returncode
    finally:
        need(sha(backup / "files.json") == cfg["backupManifestSha256"], "archive manifest changed")
        total = verify_tree(backup / "datadir", read(backup / "files.json"))
        need(total == copied["bytes"], "archive changed")
        save(run / "preserved.json", dict(manifestSha256=cfg["backupManifestSha256"], bytes=total,
                                          files=copied["files"], namespace=scope))
    need(status == 0, f"archival audit unavailable (exit {status}), inspect {name}.log")
    report = read(report_path)
    pin = cfg["checkpoint"]
    if first is not None:
        check_common_history(report, pin, first, through)
        receipt = dict(schema="misaka.selected-lead-history/v1", scope=report["scope"], ledgerWrites=False,
                       firstDaa=first, historyDigest=report["historyDigest"], checkedBlocks=report["checkedBlocks"],
                       priorBlock=report["priorBlock"], priorDaa=report["priorDaa"],
                       unattributedAttempts=report["unattributedAttempts"])
        if through is not None:
            receipt["leadHistoryThroughBlock"] = through
    else:
        need(report["activationAllowed"] is False and report["scope"] == "recorded_market_liabilities_only"
             and all(report[k] == pin[k] for k in ("genesis", "params", "schedule", "block", "blue", "daa", "vestingStateRoot")),
             "wrong market audit scope or anchor")
        exact_hex(report["reconciliation"], 128, "market reconciliation")
        need(all(type(report[k]) is int and report[k] == 0 for k in ("openOrders", "unpaidRefunds", "unpaidSales", "unsettledLegs")),
             "recorded liabilities remain")
        receipt = dict(schema="misaka.recorded-market-audit/v1", marketSettlementVerified=False)
    save(run / "receipt.json", dict(receipt, activationAllowed=False, inputSha256=input_digest, pinSha256=cfg["pinSha256"],
         binarySha256=cfg["binarySha256"], profileSha256=cfg["profileSha256"],
         reportSha256=sha(report_path), sourceManifestSha256=cfg["backupManifestSha256"],
         seconds=time.monotonic() - started, freeAfter=check_space(run, cfg)))
    sync_directory(run)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, required=True)
    parser.add_argument("--output-parent", type=Path, required=True, help="writable work volume outside the backup")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--market-archive", action="store_true", help="only inspect recorded liabilities on a fresh overlay")
    mode.add_argument("--lead-history", type=int, metavar="FIRST_DAA",
                      help="inspect selected Lead history from this positive DAA on a fresh overlay using the archive input schema")
    parser.add_argument("--execute", action="store_true", help="run the private Linux migration verification")
    parser.add_argument("--namespace-child-of", type=int, help=argparse.SUPPRESS)
    parser.add_argument("--child-input-sha256", help=argparse.SUPPRESS)
    args = parser.parse_args()
    need(sys.platform == "linux" and os.uname().machine == "x86_64", "run on the isolated Linux x86-64 verification host")
    os.umask(0o077)
    signal.signal(signal.SIGTERM, interrupted)
    path = canonical(args.input)
    output = canonical(args.output_parent)
    input_pin = sha(path)
    archive = args.market_archive or args.lead_history is not None
    cfg = archive_inputs(path, output, first_daa=args.lead_history) if archive else validate(path, output)
    check_space(output, cfg)
    if args.namespace_child_of is not None:
        need(args.execute and args.namespace_child_of > 1 and input_pin == args.child_input_sha256
             and output.name.startswith("migration-run-") and not any(output.iterdir()),
             "invalid or used migration namespace input")
        try:
            execute = archive_in_namespace if archive else run_in_namespace
            execute(cfg, output, args.namespace_child_of, input_pin)
        except BaseException as error:
            failure = dict(outcome="failed", inputSha256=input_pin, expectedCheckpoint=cfg["checkpoint"], reason=str(error))
            if args.lead_history is not None:
                failure.update(scope="selected_lead_history_only", firstDaa=args.lead_history, activationAllowed=False)
            save(output / "failed.json", failure)
            sync_directory(output)
            raise
        return
    if not args.execute:
        preview = dict(outcome="inputs-checked-only", inputSha256=input_pin,
                       expectedCheckpoint=cfg["checkpoint"], backup=cfg["backup"])
        if args.lead_history is not None:
            preview.update(scope="selected_lead_history_only", firstDaa=args.lead_history, activationAllowed=False)
        print(json.dumps(preview))
        return
    run = Path(tempfile.mkdtemp(prefix="migration-run-", dir=output))
    command = [tool("unshare"), "--net", "--mount", "--propagation", "private", "--fork", "--kill-child=SIGTERM",
               sys.executable, "-B", str(Path(__file__).resolve()), "--input", str(path),
               "--output-parent", str(run), "--execute", "--namespace-child-of", str(os.getpid()),
               "--child-input-sha256", input_pin]
    if args.market_archive:
        command.append("--market-archive")
    elif args.lead_history is not None:
        command.extend(["--lead-history", str(args.lead_history)])
    process = subprocess.Popen(command, start_new_session=True, stdin=subprocess.DEVNULL,
                               env=dict(PATH=SYSTEM_PATH, LANG="C", HOME=str(run)))
    try:
        code = process.wait()
    except KeyboardInterrupt:
        os.killpg(process.pid, signal.SIGTERM)
        try:
            process.wait(timeout=15 if archive else cfg["shutdownTimeoutSeconds"] + 15)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()
        raise
    if code != 0 or not (run / "receipt.json").is_file():
        raise SystemExit(f"migration verification failed ({code}); evidence directory: {run}")
    print(run / "receipt.json")


if __name__ == "__main__":
    main()
