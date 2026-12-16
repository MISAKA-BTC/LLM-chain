"""Check one interrupted body sync and its retry on a pinned isolated T12 peer.

The controller must also check the process exits, original DB identity, peer pins,
lease receipts and accepted interval. A log on its own is never a join receipt.
"""
import hashlib
import re

from testnet12_ibd_trace import require


RANGE = re.compile(
    rb"IBD: (\d+) missing block bodies to sync from peer (\S+) "
    rb"\(header sync complete; first ([a-f0-9]{128}) DAA (\d+), last ([a-f0-9]{128}) DAA (\d+)\)$"
)
PROGRESS = re.compile(rb"IBD: Processed (\d+) block bodies \((\d+)%\)")
END = re.compile(rb"IBD with peer (\S+) completed (successfully|with error: .+)$")


# The previous virtual-state batch can still be resolving when SIGTERM
# arrives. RC1 surfaces RuleError::ConsensusExiting separately from a peer
# disconnect. Neither message certifies a clean exit or an IBD result.
LOCAL_EXIT = b"with error: local consensus is exiting; virtual resolution was not completed"
PEER_CLOSE = b"with error: peer connection is closed"


def stable_epoch(status, pin, expected=None):
    epoch = status["importSessionEpoch"]
    require(type(epoch) is int and 0 < epoch < 2**64 and
            (expected is None or (type(expected) is int and epoch == expected)), "wrong import generation")
    require(status["importSessionAvailable"] is True and status["pruningImportStable"] is True
            and status["importSessionPhase"] == "idle" and status["importSessionPoint"] == "", "unstable import")
    require((status["genesisHash"], status["consensusParamsId"], status["consensusScheduleId"]) ==
            (pin["genesis"], pin["params"], pin["schedule"]), "different T12 profile")
    return epoch


def timeout_only(controller, exit_code, wait_call):
    lines = controller.strip().splitlines()
    require(type(exit_code) is int and exit_code == 1 and lines and lines[-1] == "TimeoutError: sink"
            and lines.count("Traceback (most recent call last):") == 1
            and [line.strip() for line in lines if line.strip().startswith("wait(")] == [wait_call],
            "not the designated receiver timeout")


def body_attempt(lines, *, peer, pin, pre_stop_bytes, previous=None):
    """Check the fixed sink's partial range, including shutdown.

    Require a smaller request ending at the same sink. If the sink already
    has all its bodies, the silent empty request (or a relay-only request)
    cannot establish this particular observation.
    """
    retry = previous is not None
    require(type(pre_stop_bytes) is int and pre_stop_bytes > 0, "invalid stop offset")
    digest = hashlib.sha256()
    offset = 0
    endpoint = peer.encode("ascii")
    started = proof = committed = ahead = done = stopped = False
    requests = []
    interrupted_by = None
    for raw in lines:
        require(raw.endswith(b"\n"), "incomplete log")
        require(not offset < pre_stop_bytes < offset + len(raw), "ambiguous stop boundary")
        after_stop = offset >= pre_stop_bytes
        digest.update(raw)
        offset += len(raw)
        require(b"panicked at" not in raw and b"transport capacity unavailable" not in raw, "node failure")
        if b"Kaspad main is returning; process exit pending" in raw:
            require(after_stop and not stopped, "unexpected termination")
            stopped = True
        if b"IBD started with peer " in raw:
            require(not started and not after_stop and raw.rstrip().endswith(b"IBD started with peer " + endpoint),
                    "unexpected IBD session")
            started = True
        if b"Starting IBD with headers proof" in raw:
            require(started and not retry and not proof and not after_stop and
                    raw.rstrip().endswith(b"with peer " + endpoint), "new proof download")
            proof = True
        if b"Committed staging consensus" in raw:
            require(proof and not committed and not after_stop, "unexpected staging")
            committed = True
        if b"syncing ahead from current pruning point" in raw:
            require(started and retry and not ahead and not after_stop, "unexpected sync")
            ahead = True
        if b"missing block bodies to sync from peer" in raw:
            match = RANGE.search(raw)
            require(match and match[2] == endpoint and (ahead or committed) and not done
                    and not after_stop and len(requests) < 2, "unexpected body request")
            total, low, high = map(int, (match[1], match[4], match[6]))
            require(0 < total < 2**64 and low <= high < 2**64, "invalid range")
            if not requests:
                require((match[5].decode(), high) == (pin["block"], pin["daa"]), "target changed")
            requests.append(dict(missing=total, first=match[3].decode(), firstDaa=low, last=match[5].decode(),
                                 lastDaa=high, processed=0, percent=0, finalCount=0, finalPercent=0))
        if match := PROGRESS.search(raw):
            require(requests and not done, "unbound progress")
            current = requests[-1]
            count, percent = int(match[1]), int(match[2])
            require(current["finalCount"] <= count <= current["missing"] and
                    current["finalPercent"] <= percent <= 100, "bad progress")
            current.update(finalCount=count, finalPercent=percent)
            if not after_stop:
                current.update(processed=count, percent=percent)
        if b"IBD with peer " in raw and b" completed" in raw:
            match = END.search(raw)
            require(match and interrupted_by is None, "ambiguous IBD result")
            require(match[1] == endpoint and not done and not stopped, "unexpected peer result")
            if match[2] == b"successfully":
                require(retry and ahead and not after_stop, "success outside retry")
                done = True
            else:
                require(not retry and after_stop and match[2] in (PEER_CLOSE, LOCAL_EXIT), "IBD error")
                interrupted_by = match[2]
    require(stopped, "missing termination")
    if retry:
        require(done and previous["scope"] == "interrupted" and previous["peer"] == peer and
                previous["target"] == pin["block"], "missing retry result or different source")
        old = previous["requests"][0]
        require(requests and all(x["percent"] == 100 and x["processed"] == x["missing"] for x in requests),
                "incomplete resumed bodies")
        new = requests[0]
        require(new["missing"] <= old["missing"] - old["finalCount"] and new["first"] != old["first"],
                "no evidence of saved bodies")
    else:
        require(committed and len(requests) == 1 and 0 < requests[0]["processed"]
                and requests[0]["finalCount"] < requests[0]["missing"],
                "no partial body transfer")
    return dict(scope="resumed" if retry else "interrupted", peer=peer, target=pin["block"],
                logSha256=digest.hexdigest(), logBytes=offset, requests=requests,
                disconnectAfterStop=interrupted_by == PEER_CLOSE, localConsensusExitAfterStop=interrupted_by == LOCAL_EXIT,
                ibdSuccess=done)
