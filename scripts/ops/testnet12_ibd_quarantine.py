"""Read-only evidence for a *previously quarantined* isolated T12 receiver.

A stale tip or a lone node also reports unsynced. Require the explicit startup
record, healthy persistence and three negative RPC answers on each boot. Neither
a successful replay nor this observation is permission to participate.
"""
import hashlib
import json
from pathlib import Path
import time

from testnet12_ibd_resume import stable_epoch
from testnet12_ibd_shutdown import BANNER
from testnet12_ibd_trace import require

RESTORE = b"Chain participation restored as "
QUARANTINE = RESTORE + b"quarantined from the previous run: this node will NOT mine, attest, or report itself synced"
INVALID = (b"--clear-quarantine", b"Could not persist chain-participation state",
           b"Could not read the stored chain-participation state", b"Stored chain-participation state ",
           b"panicked at")
METHODS = ("getInfo", "getServerInfo", "getSyncStatus")
STATUS_FIELDS = ("genesisHash", "consensusParamsId", "consensusScheduleId", "importSessionEpoch",
                 "importSessionAvailable", "pruningImportStable", "importSessionPhase", "importSessionPoint")


def sample(client):
    """One connection, sequential observations. Caller binds the socket to the node PID."""
    start = time.monotonic_ns()
    status = client.call("getPalwNodeStatus")
    row = {name: client.call(name) for name in METHODS}
    after = client.call("getPalwNodeStatus")
    return dict(startNs=start, endNs=time.monotonic_ns(), replies=row,
                before={k: status[k] for k in STATUS_FIELDS}, after={k: after[k] for k in STATUS_FIELDS})


def check_samples(rows, pin, epoch, stop):
    require(type(epoch) is int and 0 < epoch < 2**64, "missing pinned generation")
    require(type(stop) is int and stop > 0 and isinstance(rows, list) and rows, "missing pre-stop samples")
    last = 0
    identity = None
    for row in rows:
        a, b = row["startNs"], row["endNs"]
        require(type(a) is int and type(b) is int and last < a <= b < stop, "overlap or late RPC")
        last = b
        for status in (row["before"], row["after"]):
            stable_epoch(status, pin, epoch)
        replies = row["replies"]
        require(set(replies) == set(METHODS) and all(replies[k].get("isSynced") is False for k in METHODS),
                "missing or positive sync response during quarantine")
        info, server = replies["getInfo"], replies["getServerInfo"]
        require(server["networkId"] == "testnet-12" and info["isUtxoIndexed"] is True and server["hasUtxoIndex"] is True,
                "wrong isolated receiver")
        peer, version = info["p2pId"], info["serverVersion"]
        require(isinstance(peer, str) and peer and isinstance(version, str) and version and version == server["serverVersion"]
                and identity in (None, (peer, version)), "changed node or version")
        identity = (peer, version)
    return len(rows)


def check_log(lines, boundary, through):
    """Stream the whole log, including errors after the stop request."""
    require(type(boundary) is int and type(through) is int and 0 < through <= boundary, "wrong log interval")
    offset = restores = banners = 0
    digest = hashlib.sha256()
    for line in lines:
        require(line.endswith(b"\n") and not any(token in line for token in INVALID),
                "incomplete log, override or persistence failure")
        end = offset + len(line)
        require(not offset < boundary < end, "ambiguous stop boundary")
        if RESTORE in line:
            require(QUARANTINE in line and end <= through and line.count(RESTORE) == 1, "missing early quarantine")
            restores += 1
        if BANNER in line:
            require(offset >= boundary, "premature shutdown")
            banners += line.count(BANNER)
        offset = end
        digest.update(line)
    require(restores == banners == 1, "missing or repeated restore or exit")
    return digest.hexdigest()


def boot(log, observation, pin, epoch, db):
    log = Path(log)
    path = log.with_name(log.stem + "-exit.json")
    raw = path.read_bytes()
    stop = json.loads(raw)
    pid = stop["pid"]
    require(type(pid) is int and pid > 0 and type(observation["pid"]) is int and observation["pid"] == pid
            and type(observation["ticks"]) is int and observation["ticks"] > 0
            and type(stop["returncode"]) is int and stop["returncode"] == 0 and stop["requested"] is True
            and stop["exitSignal"] is None and all(stop[k] is False for k in
            ("forced", "timedOut", "groupRemaining", "killWaitTimedOut")), "not a clean stop of observed receiver")
    require(all(isinstance(pair, list) and len(pair) == 2 and all(type(v) is int and v > 0 for v in pair)
                and pair == db for pair in (db, stop["dbBefore"], stop["dbAfter"], observation["db"])), "DB changed")
    start, wait, done = (stop[k] for k in ("requestMonotonicNs", "waitStartedMonotonicNs", "waitCompletedMonotonicNs"))
    require(all(type(v) is int for v in (start, wait, done)) and start <= wait <= done, "invalid stop order")
    rows = observation["samples"]
    count = check_samples(rows, pin, epoch, start)
    before = log.stat()
    with log.open("rb") as stream:
        digest = check_log(stream, stop["preStopLogBytes"], observation["beforeSampleLogBytes"])
    after = log.stat()
    require((before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns) ==
            (after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns) and raw == path.read_bytes(), "record changed")
    return dict(pid=pid, startTicks=observation["ticks"], db=db, rounds=count, epoch=epoch,
                firstSampleNs=rows[0]["startNs"], waitCompletedNs=done, logSha256=digest,
                stopSha256=hashlib.sha256(raw).hexdigest(), binarySha256=observation["binarySha256"])


def verify_pair(first, second, expected_binary):
    require(first["waitCompletedNs"] < second["firstSampleNs"] and first["startTicks"] < second["startTicks"]
            and first["db"] == second["db"] and first["epoch"] == second["epoch"]
            and first["binarySha256"] == second["binarySha256"] == expected_binary, "mixed or overlapping boots")
    return dict(scope="quarantine across isolated replay and standalone restart", boots=[first, second],
                quarantineObserved=True, participationRestored=False, syncCompletionVerified=False, publicJoinVerified=False)
