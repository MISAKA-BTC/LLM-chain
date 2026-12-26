"""Offline consistency of the isolated crossing. Never a replacement for native block validation."""
import os
import hashlib
import json

from paid_archive_file import read_public
from paid_devnet_checkpoint_four import check_reopen, require_archival
from paid_native_pq_crossing import EMPTY_EXTENSION, check_terminal, progress
from protected_claim_observation import hash64, require, unsigned


def check_fence(row, score, activation):
    require(unsigned(row["virtualDaa"]) == score and unsigned(row["activationDaa"]) == activation
            and row["armed"] is (score >= activation), "inconsistent native fence")


def extension_anchor(source, saved):
    """A completed, verified original crossing is the only accepted empty extension base."""
    trial = saved["isolatedNativeCrossing"]
    raw = read_public(source, "crossing/progress.jsonl", 16 << 20)
    end = progress.decode(raw.splitlines()[-1])
    terminal = end["stoppedAt"]
    clock = progress.decode(read_public(source, "crossing/clock", 1024))
    checkpoint = progress.decode(read_public(source, "reopened-checkpoint.json", 1 << 20))
    require(checkpoint["checkpoint"] == saved["checkpoint"] and checkpoint["money"] == saved["money"]
            and clock["genesis"] == saved["checkpoint"]["genesis"] and clock["timestampMs"] == end["requestedMs"]
            and trial["publicMeasurement"] is False and saved["comparedShutdownIdentities"] is True,
            "wrong active parent")
    check_terminal(checkpoint, trial["activationDaa"], terminal)
    return dict(extension=True, originMs=trial["originMs"], timestampMs=clock["timestampMs"], terminal=terminal,
                checkpoint=checkpoint, epochs=[0]*4, sha256=hashlib.sha256(raw).hexdigest())


def history(events, manifest, ids, *, interrupted=False, prior=None):
    activation = unsigned(manifest["nativePqTrial"]["activationDaa"])
    recovery = unsigned(manifest["recoveryDaa"])
    first, *body, last = events
    origin = unsigned(first["originMs"])
    stamp = origin
    if interrupted:
        require(prior is None and len(body) > 60 and "point" in body[-60]
                and all(r.get("clockAcknowledged") == 4 for r in body[-59:] + [last]),
                "expected an interrupted sixty-step wait")
        body.append(last)
    if prior:
        stamp = prior["timestampMs"]
        require(prior["originMs"] == origin and first["priorSha256"] == prior["sha256"], "wrong retained clock origin")
    else:
        require("priorSha256" not in first, "missing prior session")
    require(first["genesis"] == manifest["genesis"] and first["peers"] == ids and len(set(ids)) == len(ids) == 4
            and unsigned(first["nativeActivation"]) == activation and unsigned(first["recovery"]) == recovery == 40
            and 40 < activation <= 128 and first["privateClock"] is True and unsigned(first["requestedMs"]) == stamp,
            "wrong clock session")
    points, ticks, epochs, unique = [], [], None, set()
    repairs = {}
    for row in body:
        if "startupAttempt" in row:
            attempt = row["startupAttempt"]
            require(points and epochs == [0]*4 and attempt["action"] in ("relay", "reconnect") and attempt["leaf"] in ids[1:]
                    and attempt["hub"] == ids[0] and attempt["genesis"] == manifest["genesis"]
                    and attempt["parent"] == points[-1] and row["requestedMs"] == stamp
                    and "point" not in row and "clockAcknowledged" not in row, "unexpected startup context")
            name = 'startup-{}-{}-{}.json'.format(attempt["action"], points[-1]["sink"], ids.index(attempt["leaf"]))
            require(name not in repairs, "duplicate startup repair")
            repairs[name] = (len(points), attempt)
            continue
        if "clockAcknowledged" in row:
            require(points and unsigned(row["clockAcknowledged"]) == 4 and row["permittedParent"] == points[-1]["sink"]
                    and unsigned(row["virtualDaa"]) == points[-1]["virtual"]
                    and unsigned(row["requestedMs"]) == stamp + progress.HEARTBEAT_INTERVAL_MS
                    and row["requestedMs"] <= origin + (unsigned(row["whenNs"])//1_000_000-origin)*100
                    and "point" not in row, "wrong clock acknowledgement")
            stamp = row["requestedMs"]
            ticks.append(stamp)
            continue
        point = row["point"]
        require(unsigned(row["requestedMs"]) == stamp and hash64(point["sink"]) not in unique
                and unsigned(point["daa"]) <= unsigned(point["virtual"]) <= point["daa"]+1
                and unsigned(point["blue"]) >= 0 and unsigned(point["timestamp"]) > 0, "invalid progress point")
        if prior and prior.get("extension") is True:
            require(point["timestamp"] <= stamp + 132_000, "extension header exceeds observed clock lead")
        unique.add(point["sink"])
        current = [unsigned(item) for item in row["importEpochs"]]
        require(len(current) == 4 and (epochs is None or current == epochs), "changed import epoch")
        epochs = current
        require(len(row["fences"]) == 4, "missing native fence")
        for fence in row["fences"]:
            check_fence(fence, point["virtual"], activation)
        if points:
            progress.verify_child(points[-1], point)
            hash64(point["parentRoot"])
        elif prior:
            require(point == prior["terminal"] and current == prior["epochs"], "different resumed parent or epoch")
        else:
            require(point["sink"] == manifest["genesis"] and point["daa"] == 0, "missing initial genesis")
        points.append(point)
    cuts = {cut + d for cut in (recovery, activation) for d in (-1, 0, 1)}
    if interrupted:
        require(len(points) >= 3 and points[-1]["daa"] == points[-1]["virtual"] == activation-1
                and points[-2]["daa"] < activation-1 and epochs == [0]*4, "not the last pre-activation checkpoint")
        cuts.remove(activation)
        cuts.remove(activation+1)
    else:
        require(len(points) >= 3 and unsigned(last["count"]) == len(points)-1 <= 3*activation+8
                and unsigned(last["requestedMs"]) == stamp and last["stoppedAt"] == points[-1]
                and last["privateClock"] is True and last["publicMeasurement"] is False
                and points[-2]["daa"] >= activation and points[-1]["daa"] > activation, "uncommitted final activation")
        if prior and prior.get("extension") is True:
            require(len(points) == EMPTY_EXTENSION+1 and points[0]["daa"] >= activation
                    and all(b["blue"] == a["blue"]+1 for a,b in zip(points, points[1:])),
                    "not a complete active empty extension")
            cuts = set()
        elif prior:
            cuts = {activation-1, activation, activation+1}
    for key in ("daa", "virtual"):
        require(cuts <= {p[key] for p in points}, "missing activation boundary observations")
    for index, attempt in repairs.values():
        require(index < len(points) and (
                (attempt["observed"] == points[index] and points[index]["blue"] == points[index-1]["blue"]+1) or
                (attempt["action"] == "reconnect" and attempt["observed"] == points[index-1])),
                "relay evidence does not match selected child")
    return points, ticks, cuts, {name: row for name, (_, row) in repairs.items()}


def verify_history(home, manifest, phases, snapshots, read, verify_phase):
    prior = interrupted_history(home/"interrupted", manifest, verify_phase) if os.path.lexists(home/"interrupted") else None
    return segment(home, manifest, phases, snapshots, read, verify_phase, prior=prior)


def interrupted_history(home, manifest, verify_phase):
    def read(name):
        return json.loads(read_public(home, name+".json", 1 << 20))
    require(read("inspection")["manifest"] == manifest, "different interrupted profile")
    return segment(home, manifest, None, None, read, verify_phase, interrupted=True)


def segment(home, manifest, phases, snapshots, read, verify_phase, *, prior=None, interrupted=False):
    folder = home / "crossing"
    require(not os.path.lexists(folder/"heartbeat-permit.json"), "outstanding heartbeat permit")
    raw = read_public(home, "crossing/progress.jsonl", 16 << 20)
    require(raw.endswith(b"\n"), "partial progress record")
    events = [progress.decode(line) for line in raw.splitlines()]
    ids = events[0]["peers"] if interrupted else [p["peer"] for p in phases["heartbeat"]]
    points, ticks, cuts, repairs = history(events, manifest, ids, interrupted=interrupted, prior=prior)
    connected = progress.decode(read_public(home, "connected.json", 16384))
    require(connected["genesis"] == manifest["genesis"] and connected["peers"] == ids
            and unsigned(connected["originMs"]) == events[0]["originMs"], "different clock identity")
    require({p.name for p in folder.glob("startup-*")} == set(repairs), "unreconciled startup attempt")
    for name, record in repairs.items():
        require(read_public(home, "crossing/"+name, 32768) == progress.canonical(record), "startup intent changed")
    terminal = points[-1]
    activation = manifest["nativePqTrial"]["activationDaa"]
    if not interrupted:
        require(all(p["sink"] == terminal["sink"] for p in phases["heartbeat"]), "wrong pre-restart sink")
    require(read_public(home, "crossing/heartbeat-permit.submitted-child", 128).hex()
            == terminal["parent"]+terminal["sink"], "last submission differs from selected child")
    clock = progress.decode(read_public(home, "crossing/clock", 1024))
    require(clock == dict(version=1, genesis=manifest["genesis"], timestampMs=events[-1]["requestedMs"]),
            "retained clock differs")
    verify_clock_logs(home, events[0]["requestedMs"], clock["timestampMs"], ticks, interrupted)
    if interrupted:
        anchor = read(f"boundary-{len(points)-1:03d}-checkpoint")
        money = anchor["money"]
    else:
        money = snapshots["reopened"]["money"]
        for record in snapshots.values():
            check_terminal(record, activation, terminal)
            for node in record["nodes"]:
                check_fence(node["nativeFence"], terminal["virtual"], activation)
        if prior and prior.get("extension") is True:
            restored = read("restored-checkpoint")
            verify_phase(manifest, read("restored"), restored)
            check_reopen(prior["checkpoint"], restored)
            require(restored["money"] == money and [r["peer"] for r in restored["nodes"]] == ids
                    and all(n["virtualDaa"] == points[0]["virtual"] for n in restored["nodes"]), "wrong active stores")
            for node in restored["nodes"]:
                check_fence(node["nativeFence"], points[0]["virtual"], activation)
        elif prior:
            resumed = read("resumed-checkpoint")
            cold = read("resumed")
            require(resumed["diagnosticOnly"] is True and [r["peer"] for r in cold] == ids
                    and all(r["sink"] == points[0]["sink"] and type(r["synced"]) is bool for r in cold),
                    "missing cold diagnostic")
            for node in resumed["nodes"]:
                require(type(node["synced"]) is bool and node["sink"] == points[0]["sink"]
                        and unsigned(node["importEpoch"]) == 0, "invalid cold import")
                require_archival(node["storage"], manifest["genesis"])
            check_reopen(prior["checkpoint"], resumed)
            require(resumed["money"] == money and [r["peer"] for r in resumed["nodes"]] == ids
                    and all(n["virtualDaa"] == points[0]["virtual"] for n in resumed["nodes"]), "different resumed stores")
    checked = []
    for count, point in enumerate(points[1:], 1):
        before = points[count-1]
        if count != 1 and not any(before["daa"] < cut <= point["daa"] for cut in cuts) and before["daa"] < activation:
            continue
        name = f"boundary-{count:03d}"
        record = read(name + "-checkpoint")
        verify_phase(manifest, read(name), record)
        at = record["checkpoint"]
        require(record["money"] == money and at["block"] == point["sink"] and at["parent"] == before["sink"]
                and unsigned(at["parentDaa"]) == before["daa"] and unsigned(at["blue"]) == point["blue"]
                and unsigned(at["daa"]) == point["daa"] and at["parentStateRoot"] == point["parentRoot"]
                and [node["peer"] for node in record["nodes"]] == ids
                and all(unsigned(node["virtualDaa"]) == point["virtual"] for node in record["nodes"]),
                "boundary differs from native progress")
        if not interrupted and point == terminal:
            for snapshot in snapshots.values():
                check_reopen(record, snapshot)
        checked.append(point["daa"])
    report = dict(relayAttempts=sum(r["action"] == "relay" for r in repairs.values()),
                reconnectAttempts=sum(r["action"] == "reconnect" for r in repairs.values()),
                originMs=events[0]["originMs"], selectedChildren=len(points)-1, acknowledgedSteps=len(ticks), boundaryDaa=checked,
                terminalVirtual=terminal["virtual"], activationDaa=activation, publicMeasurement=False)
    if interrupted:
        report.update(terminal=terminal, checkpoint=anchor, timestampMs=clock["timestampMs"], sha256=hashlib.sha256(raw).hexdigest(),
                      epochs=events[-61]["importEpochs"])
    elif prior and prior.get("extension") is True:
        report.update(extendedFrom=prior["terminal"]["sink"], priorSha256=prior["sha256"])
    elif prior:
        report["interruptedPrefix"] = {k: v for k,v in prior.items() if k not in ("checkpoint", "terminal")}
    return report


def verify_clock_logs(home, start_ms, stop_ms, ticks, interrupted=False):
    for i in range(1, 5):
        logs = sorted(p for p in (home/f"node-{i}").glob("*.log") if p.stem.isdecimal())
        require(len(logs) == (1 if interrupted else 2), "wrong number of native sessions")
        sessions = [(logs[0], start_ms, ticks)]
        if not interrupted:
            sessions.append((logs[1], stop_ms, []))
        for log, start, expected in sessions:
            lines = read_public(home, log.relative_to(home), 64 << 20).splitlines()
            starts = [int(match[1]) for line in lines if (match := progress.START.fullmatch(line))]
            acks = []
            for line in lines:
                if b"[private-historical-clock]" in line:
                    match = progress.ACK.fullmatch(line)
                    require(match and int(match[2]) >= int(match[1]), "invalid native clock acknowledgement")
                    acks.append(int(match[1]))
            require(starts == [start] and acks == expected, "live clock history differs")
