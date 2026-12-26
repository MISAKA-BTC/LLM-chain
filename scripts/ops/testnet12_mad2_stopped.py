"""Recover the actual selected parent of a frozen T12 database, in a private namespace.

The only node started is the pinned ordinary binary on a disposable overlay.
No signer, connection to a public peer, heartbeat submission or service edit.
The archived predecessor mode is diagnostic and cannot pass the live barrier.
"""
from contextlib import closing
import os
from pathlib import Path
import re
import subprocess
import sys
import time
import zipfile

from palw_fleet_pin import selected, hash64, unsigned
import testnet12_mad2_balances as balances
import testnet12_mad2_tip as tip
import testnet12_offline_db_migration as offline
import testnet12_ordinary_launcher as launch
import testnet12_stopped_db_backup as cold
from testnet12_mad2_payments import canonical, document, private_directory, require

NODE = "aef4bb0abb3d19a598f4b97e37cd447adcd420f1d909567220799ed40f29e578"


def location(unit, source, name):
    require(unit in cold.UNITS and source in (launch.ORIGINAL, launch.CANDIDATE)
            and re.fullmatch(r"stopped-database\.[a-z0-9_]{8}", name), "unknown cold generation")
    return Path("/root") / ("palw-update-" + source[:9] + ".prep") / name


def check_backup(path, unit, manifest, receipt):
    private_directory(path)
    require({p.name for p in path.iterdir()} == {"files.json", "verified.json", "datadir"}, "bad backup layout")
    for name, expected in (("files.json", manifest), ("verified.json", receipt)):
        launch.check_file(path / name, expected)
        require((path / name).stat().st_nlink == 1, "shared record")
    row = document((path / "verified.json").read_bytes())
    require(row["unit"] == unit and row["source"] == str(cold.DB) and row["manifestSha256"] == manifest
            and row["databaseOnly"] is True and row["deploymentAuthorized"] is False, "wrong frozen record")
    files = cold.inventory(path / "datadir")
    require(len(files) == row["files"] and sum(f.st_size for f in files.values()) == row["bytes"]
            and all(f.st_nlink == 1 for f in files.values()), "shared or changed frozen database")
    return row


def frozen_checkpoint(rpc, block):
    # A disconnected database cannot meet the live fleet's synchronization test.
    require(rpc.call("getConnectedPeerInfo")["peerInfo"] == [], "unexpected offline peer")
    status = rpc.call("getPalwNodeStatus")
    chain = dict(genesis=status["genesisHash"], params=status["consensusParamsId"],
                 schedule=status["consensusScheduleId"])
    require(chain == tip.gate.IDENTITY, "wrong frozen consensus identity")
    header = selected(rpc, block)
    parent = selected(rpc, header["parent"])
    page = rpc.call("getPalwStateCarriage", dict(blockHash=block, offset=0, limitBytes=1024))
    require(page["available"] is True and page["header"]["hash"] == block
            and page["parentHeader"]["hash"] == header["parent"]
            and unsigned(page["parentHeader"]["daaScore"]) == parent["daa"] <= header["daa"]
            and unsigned(page["offset"]) == 0 and unsigned(page["totalBytes"]) > 0
            and hash64(page["stateRoot"]) == header["palwCommitment"], "wrong frozen parent")
    return dict(header, **chain, parentDaa=parent["daa"], parentStateRoot=page["stateRoot"])


def frozen_balances(rpc, request, clock):
    require(balances.digest(request) == balances.QUERY, "wrong reward query")
    reply = rpc.call("getPalwAcceptanceReads", request)
    require(reply["available"] is True and reply["sink"] == clock["sink"]
            and unsigned(reply["virtualDaa"]) == clock["virtualDaa"], "different reward snapshot")
    digest = balances.digest({key: reply[key] for key in ("outpoints", "reserveBalances")})
    require(digest == balances.BALANCES, "tracked balances changed")
    return dict(balancesSha256=digest, parentsSha256=balances.digest(clock["parents"]))


def sample(rpc, tracked):
    """Only observe stored state. An isolated node has no live synchronized template."""
    clock = tip.boundary(rpc)
    block, virtual = clock["sink"], clock["virtualDaa"]
    cp = frozen_checkpoint(rpc, block)
    require(cp["daa"] <= virtual and block in clock["parents"], "wrong stopped chain")
    epoch = clock["importState"]["importSessionEpoch"]
    root = tip.post_root(rpc, cp, epoch)
    kernel = tip.kernel_rows(rpc, virtual)
    rows = {bytes.fromhex(r["key"]): bytes.fromhex(r["row"]) for r in kernel["rows"] if r["table"] == 212}
    tracked_view = frozen_balances(rpc, tracked, clock)
    require(tip.post_root(rpc, cp, epoch) == root and frozen_checkpoint(rpc, block) == cp
            and tip.boundary(rpc) == clock, "stopped state changed")
    return dict(checkpoint=cp, virtual=virtual, parents=clock["parents"], importEpoch=epoch,
                nativePostStateRoot=root, history=tip.gate.history_counts(rows), courtRows=len(rows),
                kernel={k: kernel[k] for k in ("totalRows", "rowsSha256", "ledgerRoot", "auxRoot")},
                tracked=tracked_view, connectedPeers=0)


def boot(area, app, cfg, tracked, archival):
    binary = launch.NEW / "kaspad"
    launch.check_file(binary, NODE, launch.CANDIDATE)
    inputs = launch.pinned_inputs()
    args = offline.argv_for(binary, app, launch.OLD / "profile.json")
    args.extend(os.fsdecode(v) for v in inputs[1:])
    if archival:
        args.append("--archival")
    require(os.fsdecode(inputs[0]) in args and "--yes" not in args and "--reset-db" not in args, "unsafe boot")
    offline.ports_free()
    env = dict(PATH=offline.SYSTEM_PATH, HOME=str(area), LANG="C", RUST_MIN_STACK=str(offline.STACK_BYTES))
    with (area / "trial.log").open("xb") as log:
        proc = subprocess.Popen(args, cwd=area, env=env, stdout=log, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        try:
            deadline = time.monotonic() + 150
            while True:
                require(proc.poll() is None, "offline process exited")
                offline.check_space(area, cfg)
                try:
                    rpc = tip.WsRpc(host="127.0.0.1", port=offline.PORTS["wrpc"], timeout=3)
                except (OSError, RuntimeError):
                    require(time.monotonic() < deadline, "offline startup deadline")
                    time.sleep(0.3)
                    continue
                with closing(rpc):
                    rpc.sock.settimeout(60)
                    offline.active_db_used(proc.pid, app / offline.DATA_DIRECTORY)
                    state = sample(rpc, tracked)
                    offline.active_db_used(proc.pid, app / offline.DATA_DIRECTORY)
                    break
        finally:
            status, how = offline.stop(proc, 60)
    require(status == 0 and how == "sigint", "unclean offline shutdown")
    offline.ports_free()
    launch.check_file(binary, NODE, launch.CANDIDATE)
    require(inputs == launch.pinned_inputs(), "changed declaration or profile")
    return state


def run(area, parent, *, unit, source, name, manifest, receipt, tracked, archival):
    start = time.monotonic()
    require(type(archival) is bool and balances.digest(tracked) == balances.QUERY, "unknown storage or balance query")
    private_directory(area)
    db = location(unit, source, name)
    require(db.resolve(strict=True) == db and not area.is_relative_to(db) and not db.is_relative_to(area),
            "invalid snapshot or scratch")
    cfg = dict(backup=str(db), backupManifestSha256=manifest, minimumFreeBytes=(64 if unit == cold.UNITS[1] else 12) << 30)
    offline.prepare_process_limits()
    offline.check_space(area, cfg)
    offline.isolated(parent, db)
    before = check_backup(db, unit, manifest, receipt)
    app, copy = offline.overlay_copy(area, cfg)
    require(copy["bytes"] == before["bytes"] and copy["files"] == before["files"], "incomplete overlay")
    state = boot(area, app, cfg, tracked, archival)
    require(check_backup(db, unit, manifest, receipt) == before
            and offline.verify_tree(db / "datadir", offline.read(db / "files.json")) == before["bytes"],
            "changed cold generation")
    offline.check_space(area, cfg)
    return dict(unit=unit, backupSource=source, reopenedWith=launch.CANDIDATE, binarySha256=NODE, archival=archival,
                manifestSha256=manifest, receiptSha256=receipt, state=state, privateLoopback=True,
                readOnlyLower=True, files=before["files"], bytes=before["bytes"], cleanShutdown=True,
                elapsedMs=round((time.monotonic()-start)*1000), deploymentAuthorized=False,
                signingAuthorized=False, activationAllowed=False)


def main():
    os.umask(0o077)
    with zipfile.ZipFile(sys.argv[0]) as package:
        cfg = document(package.read("policy.json"))
    print(canonical(run(Path.cwd(), int(sys.argv[1]), **cfg)).decode())
