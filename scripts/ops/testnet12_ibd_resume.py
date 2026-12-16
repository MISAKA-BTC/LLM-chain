"""Check an interrupted body sync, an optional capacity failure and a retry.

The controller must also check the process exits, original DB identity, peer pins,
lease receipts and accepted interval. A log on its own is never a join receipt.
"""
import hashlib
import re
from datetime import datetime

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
WAIT = re.compile(rb"IBD waiting for compact body ([a-f0-9]{128}) from (\S+): peer connection is closed$")
FLOW_ERROR = re.compile(
    rb'HandleBlockBodyRequests flow error: local transport byte capacity unavailable: '
    rb'code: \'Some resource has been exhausted\', message: "Transport byte budget refused (\d+) bytes '
    rb'\(0 available\): host unmaterialized bytes refused (\d+): (\d+) pending in other processes", '
    rb'disconnecting from peer (127\.0\.0\.1:\d+)\.$'
)
STOP = b"Kaspad main is returning; process exit pending"


def timestamp(line):
    # Same isolated host, distinct process-relative transport clocks.
    match = re.match(rb"\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d{3}[+-]\d\d:\d\d ", line)
    require(match, "missing dated RC1 log timestamp")
    return datetime.fromisoformat(match[0].strip().decode("ascii"))


def source_refusal(lines, pre_stop_bytes, send):
    """Bind one RC1 send to a terminal shared-host refusal, never a recovered retry."""
    require(type(send) is int and 0 < send < 2**64 and type(pre_stop_bytes) is int and pre_stop_bytes > 0,
            "invalid refused send or source stop offset")
    key = str(send).encode()
    digest = hashlib.sha256()
    offset = 0
    events = []
    connected = failure = stopped = None
    for raw in lines:
        require(raw.endswith(b"\n") and not offset < pre_stop_bytes < offset + len(raw), "bad source log boundary")
        after_stop = offset >= pre_stop_bytes
        offset += len(raw)
        digest.update(raw)
        require(b"panicked at" not in raw, "source panic")
        if STOP in raw:
            require(after_stop and stopped is None, "unexpected source termination")
            stopped = timestamp(raw)
        if b"P2P Connected to " in raw:
            match = re.search(rb"P2P Connected to incoming peer (127\.0\.0\.1:(\d+)) \(inbound: 1\)$", raw)
            require(not after_stop and not events and connected is None and match and 0 < int(match[2]) <= 65535,
                    "unexpected source connection")
            connected = match[1]
        if b"transport mono_us=" in raw:
            pairs = re.findall(rb"(\w+)=([^\s]+)", raw.split(b"transport ", 1)[1])
            row = dict(pairs)
            if row.get(b"send") == key or row.get(b"event") == b"refused" or (
                    row.get(b"event") == b"budget_refused" and row.get(b"class") == b"Transport"):
                require(not after_stop and connected and failure is None and len(row) == len(pairs)
                        and len(events) < 6 and row[b"mono_us"].isdigit(), "unexpected admission trace")
                events.append((timestamp(raw), int(row[b"mono_us"]), row))
        if b"flow error:" in raw or b"transport byte capacity unavailable" in raw:
            match = FLOW_ERROR.search(raw)
            require(match and match[4] == connected and failure is None and not after_stop and len(events) == 6,
                    "unexpected source failure")
            failure = timestamp(raw)
            amount, pending, other = map(int, match.groups()[:3])
    require(stopped and failure and failure <= stopped and len(events) == 6, "incomplete source refusal")
    require(all(a[0] <= b[0] and a[1] <= b[1] for a, b in zip(events, events[1:]))
            and events[-1][0] <= failure, "reordered source admission")
    start, price, local, connection, budget, refused = (e[2] for e in events)
    require([e[2].get(b"event") for e in events] ==
            [b"start", b"estimate", b"assign", b"assign", b"budget_refused", b"refused"]
            and refused.get(b"send") == key and start.get(b"message") == b"kaspa_p2p_lib::pb::KaspadMessage"
            and start.get(b"preallocated") == b"false", "wrong transport send")
    encoded = int(price.get(b"encoded", b"0"))
    retained = int(price.get(b"retained", b"0"))
    require(0 < encoded <= 320 << 20 and 0 < retained < 2**64 and 0 < other < 2**64
            and amount == (encoded + (64 << 10)) * 3 == int(price.get(b"codec", b"0"))
            and (local.get(b"scope"), connection.get(b"scope")) == (b"process", b"connection")
            and all(x.get(b"phase") == b"retained" and int(x.get(b"bytes", b"0")) == retained
                    and int(x.get(b"lease", b"0")) > 0 for x in (local, connection))
            and local[b"lease"] != connection[b"lease"], "wrong body size or retained assignments")
    available = int(budget.get(b"local_available", b"0"))
    require(budget.get(b"kind") == b"external" and budget.get(b"class") == b"Transport"
            and budget.get(b"request_pending") == b"true" and refused.get(b"external") == b"true"
            and refused.get(b"scope") == b"process" and refused.get(b"phase") == b"codec"
            and refused.get(b"available") == b"0" and int(budget.get(b"bytes", b"0")) == amount
            and int(refused.get(b"requested", b"0")) == amount <= pending < 2**64
            and pending - amount == int(budget.get(b"pending_bytes", b"-1"))
            and amount <= available < 2**64, "not a shared codec refusal")
    return dict(send=send, encodedBytes=encoded, codecRequested=amount, localAvailable=available,
                externalOtherPending=other, refusedAt=events[-1][0].isoformat(), flowErrorAt=failure.isoformat(),
                logSha256=digest.hexdigest(), logBytes=offset, preStopBytes=pre_stop_bytes)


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


def body_attempt(lines, *, peer, pin, pre_stop_bytes, previous=None,
                 source_lines=None, source_pre_stop_bytes=None, refused_send=None):
    """Check the fixed sink's partial range, including shutdown.

    Require a smaller request ending at the same sink. If the sink already
    has all its bodies, the silent empty request (or a relay-only request)
    cannot establish this particular observation. Supply all three source
    arguments only to record a failed first retry on the same isolated host.
    """
    retry = previous is not None
    failure = source_lines is not None
    require(failure == (source_pre_stop_bytes is not None) == (refused_send is not None)
            and (not failure or (retry and previous["scope"] == "interrupted")), "wrong source evidence")
    refusal = source_refusal(source_lines, source_pre_stop_bytes, refused_send) if failure else None
    connected = started_at = waiting = closed = None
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
        require(b"panicked at" not in raw and not re.search(rb"transport (?:byte )?capacity unavailable", raw), "node failure")
        if STOP in raw:
            require(after_stop and not stopped, "unexpected termination")
            if failure:
                require(closed and closed <= timestamp(raw), "missing pre-stop receiver disconnect")
            stopped = True
        if failure and b"P2P Connected to " in raw:
            require(not after_stop and connected is None and not started and
                    raw.rstrip().endswith(b"P2P Connected to outgoing peer " + endpoint + b" (outbound: 1)"),
                    "unexpected receiver connection")
            connected = timestamp(raw)
        if b"IBD started with peer " in raw:
            require(not started and not after_stop and raw.rstrip().endswith(b"IBD started with peer " + endpoint),
                    "unexpected IBD session")
            if failure:
                started_at = timestamp(raw)
                require(connected and connected <= started_at, "missing receiver connection")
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
            if failure:
                require(not requests and started_at <= timestamp(raw) <= datetime.fromisoformat(refusal["refusedAt"]),
                        "refusal outside resumed sink request")
            requests.append(dict(missing=total, first=match[3].decode(), firstDaa=low, last=match[5].decode(),
                                 lastDaa=high, processed=0, percent=0, finalCount=0, finalPercent=0))
        if b"IBD waiting for compact body " in raw and not after_stop:
            match = WAIT.search(raw)
            require(failure and match and match[2] == endpoint and requests and not waiting
                    and datetime.fromisoformat(refusal["refusedAt"]) <= timestamp(raw), "unexpected body disconnect")
            waiting = timestamp(raw)
            refusal.update(waitingHash=match[1].decode(), receiverWaitingAt=waiting.isoformat())
        if match := PROGRESS.search(raw):
            require(requests and not done and not waiting and not stopped and interrupted_by is None, "unbound progress")
            current = requests[-1]
            count, percent = int(match[1]), int(match[2])
            require(current["finalCount"] <= count <= current["missing"] and
                    current["finalPercent"] <= percent <= 100, "bad progress")
            current.update(finalCount=count, finalPercent=percent)
            if not after_stop:
                current.update(processed=count, percent=percent)
        if b"IBD with peer " in raw and b" completed" in raw:
            match = END.search(raw)
            require(match and interrupted_by is None and closed is None, "ambiguous IBD result")
            require(match[1] == endpoint and not done and not stopped, "unexpected peer result")
            if match[2] == b"successfully":
                require(retry and not failure and ahead and not after_stop, "success outside retry")
                done = True
            elif failure:
                require(waiting and waiting <= timestamp(raw) and not after_stop and match[2] == PEER_CLOSE,
                        "unexpected resumed IBD failure")
                closed = timestamp(raw)
                refusal["receiverClosedAt"] = closed.isoformat()
            else:
                require(not retry and after_stop and match[2] in (PEER_CLOSE, LOCAL_EXIT), "IBD error")
                interrupted_by = match[2]
    require(stopped, "missing termination")
    extra = {}
    if retry:
        require((done or closed) and previous["scope"] in ("interrupted", "capacity-interrupted")
                and previous["ibdSuccess"] is False and previous["peer"] == peer and
                previous["target"] == pin["block"] and len(previous["requests"]) == 1 and requests,
                "missing retry result or different source")
        old = previous["requests"][0]
        new = requests[0]
        if failure:
            require(closed and new["finalCount"] < new["missing"], "not a partial resumed range")
            extra["sourceRefusal"] = refusal
            extra["preStopBytes"] = pre_stop_bytes
        else:
            require(all(x["percent"] == 100 and x["processed"] == x["missing"] for x in requests),
                    "incomplete resumed bodies")
        same = new["missing"] == old["missing"]
        require(old["last"] == pin["block"] and old["lastDaa"] == pin["daa"]
                and new["missing"] <= old["missing"] - old["finalCount"]
                and ((not same and new["first"] != old["first"]) or
                     (same and previous["scope"] == "capacity-interrupted" and old["finalCount"] == 0
                      and new["first"] == old["first"] and new["firstDaa"] == old["firstDaa"])),
                "resumed range regressed or changed")
        extra.update(previousLogSha256=previous["logSha256"], sameRangeAsPrevious=same,
                     fewerMissingThanPrevious=not same)
        if previous["scope"] == "capacity-interrupted":
            extra.update(initialLogSha256=previous["previousLogSha256"],
                         previousSourceLogSha256=previous["sourceRefusal"]["logSha256"])
    else:
        require(committed and len(requests) == 1 and 0 < requests[0]["processed"]
                and requests[0]["finalCount"] < requests[0]["missing"],
                "no partial body transfer")
    return dict(scope="capacity-interrupted" if failure else ("resumed" if retry else "interrupted"), peer=peer, target=pin["block"],
                logSha256=digest.hexdigest(), logBytes=offset, requests=requests,
                disconnectAfterStop=interrupted_by == PEER_CLOSE, localConsensusExitAfterStop=interrupted_by == LOCAL_EXIT,
                ibdSuccess=done, **extra)
