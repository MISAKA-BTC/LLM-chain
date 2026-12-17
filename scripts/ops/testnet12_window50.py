"""Offline refusal records and adjacent periodic samples. Pass the parent of window50.

CAP minus available is a comparison, not an observed lease. Equal samples
bracketing an event do not identify a holder or establish continuous overlap.
"""
import argparse
from base64 import b64decode
from bisect import bisect_right
from collections import Counter
from datetime import datetime
from hashlib import sha256
import json
from pathlib import Path
import zlib

from testnet12_audit_fixtures import require
from testnet12_natural44 import CAP, millis
from testnet12_resume_observations import PEERS, digest
from testnet12_window40 import END as BEGIN, LOGICAL_LIMIT, REQUEST

MANIFEST = "6af3470240f47792be1cefd82cfbd1eb34cd82871d99b62d949fa0cad1452884"
END = "2026-12-16 01:04:00 UTC"
MODE = 1_091_326_322
BASELINE = 2_343_480_007


def load(root):
    folder = root / "window50"
    manifest = (folder / "inputs.sha256").read_bytes()
    require(sha256(manifest).hexdigest() == MANIFEST, "wrong window50 manifest")
    data = {}
    for line in manifest.decode().splitlines():
        pin, name = line.split()
        raw = (folder / name).read_bytes()
        require(sha256(raw).hexdigest() == pin, "changed " + name)
        data[name] = json.loads(zlib.decompress(b64decode(raw)) if name.endswith(".z64") else raw)
    require(len(data) == 11, "missing inputs")
    return data


def cross_check(journal, peers, cross):
    rows = peers["rows"]
    require(peers["pid"] == cross["pid"] == journal["pid"] == 3850459 and len(rows) == 160, "node0 process")
    requests, gaps, doubled = Counter(), Counter(), []
    last = 0
    for i, (peer, event) in enumerate(zip(rows, journal["records"]["proof"], strict=True)):
        ts, need, available, source, index, mono = peer
        require(index == i and type(mono) is int and mono > last and type(source) is int and source in (0, 1)
                and event == [ts, "Transport", need, available, need - available, ""], "peer journal mismatch")
        last = mono
        requests[str((str(source), need))] += 1
        gaps[CAP - available] += 1
        if CAP - available == 2 * MODE:
            doubled.append(i)
    require(requests == cross["requests"] == {"('0', 3139155873)": 88, "('1', 3139155858)": 72}
            and list(gaps.most_common(1)[0]) == cross["mode"] == [MODE, 141]
            and cross["double"] == 2 * MODE and len(doubled) == 8, "different request or cap comparison")
    pairs = []
    for i, j in zip(doubled[::2], doubled[1::2], strict=True):
        first, second = rows[i], rows[j]
        require(j == i + 1 and first[3] != second[3], "not adjacent distinct sources")
        pairs.append(dict(first=first[0], second=second[0], journalGapUS=second[5]-first[5], rows=[i, j]))
    us = [p["journalGapUS"] for p in pairs]
    require(pairs == cross["pairs"] and us == [2492, 805, 40622, 7627], "wrong monotonic gaps")
    return us


def adjacent(times, samples, stamp):
    i = bisect_right(times, stamp)
    if 0 < i < len(times) and samples[i-1][5] == samples[i][5]:
        return samples[i][5]
    return None


def peer_window(data, host):
    journal, memory, report = (data[k][host] for k in ("journal.json", "memory.json", "paired.json"))
    precise, live = data["precise-18h.json"][host], data["live.json"][host]
    watch = precise["watch"]
    require(precise == data[f"18-{host}.z64"] and watch["identities"] == 1
            and watch["initialVersion"]["instance"][0] == memory["pid"] == journal["pid"] == report["pid"]
            and PEERS[host] == journal["unit"] == memory["unit"] == precise["unit"] == live["unit"]
            and live["first"] == live["last"] == data["live.json"]["a"]["first"]
            and journal["start"] == memory["begin"] == BEGIN and journal["end"] == memory["end"] == END
            and not journal["events"] and memory["starts"] == 0, "mixed process or interval")
    samples = memory["memory"]
    times = [float(r[0]) for r in samples]
    begin, end = millis(BEGIN)/1000, millis(END)/1000
    require(memory["keys"] == "budget_limit reserved retained pending transport native snapshot cache".split()
            and len(samples) == report["n"] == (64 if host == "a" else 63)
            and times == sorted(set(times)) and begin <= times[0] < times[-1] < end, "memory interval")
    for _, limit, reserved, retained, pending, transport, native, snapshot, cache in samples:
        require(0 <= reserved == retained + pending == transport + native + snapshot + cache <= limit
                and 0 <= transport <= CAP and (host != "a" or limit == LOGICAL_LIMIT), "reservation totals")
    periodic = Counter(str(r[5]) for r in samples)
    require(periodic == report["periodicTransport"], "different reservation samples")
    proof = journal["records"].get("proof", [])
    delays = journal["records"].get("defer", [])
    require(len(proof) == report["proof"] == dict(a=181, b=0, c=160, d=182)[host]
            and len(delays) == len(memory["delays"]) == report["deferred"] == (126 if host == "a" else 0)
            and (host != "b" or journal["scanned"] == 963), "journal counts")
    stable, deltas, native_gaps = Counter(), Counter(), []
    for events, kind in ((proof, "Transport"), (delays, "Native")):
        last = begin
        for i, (ts, label, need, available, missing, point) in enumerate(events):
            stamp = datetime.fromisoformat(ts).timestamp()
            require(last <= stamp < end and label == kind and 0 <= available < need and missing == need - available,
                    "invalid refusal")
            last = stamp
            baseline = adjacent(times, samples, stamp)
            if kind == "Transport":
                if baseline is not None:
                    stable[str(baseline)] += 1
                    deltas[baseline, CAP - available - baseline] += 1
            else:
                logged, _, reason, request, free = memory["delays"][i]
                # Journal receipt can lag the embedded timestamp by more than a millisecond.
                # Associate by ordinal, amounts and point within the same process window.
                require(digest(point) and point.startswith("3e778e5a") and [point] == memory["points"] == report["points"]
                        and reason == "P" and need == request == REQUEST and free == available
                        and stamp <= float(logged) < end
                        and (not i or float(memory["delays"][i-1][0]) < float(logged)), "different pruning refusal")
                if baseline is not None:
                    native_gaps.append(missing - baseline)
    require(stable == report["stablePairs"] and [[b, d, n] for (b, d), n in deltas.most_common(5)] == report["commonDeltas"]
            and len(native_gaps) == report["nativePairs"]
            and ([min(native_gaps), max(native_gaps)] if native_gaps else []) == report["nativeGapMinusBaseline"],
            "adjacent reservation comparison")
    return dict(transportRefusals=len(proof), periodicTransportBytes=dict(periodic), equalBrackets=sum(stable.values()),
                nativeDeferrals=len(delays), nativeEqualBrackets=len(native_gaps))


def inspect(data):
    gaps = cross_check(data["journal.json"]["c"], data["peers.json"], data["cross.json"])
    peers = {host: peer_window(data, host) for host in PEERS}
    require(peers["a"]["periodicTransportBytes"][str(BASELINE)] == 61 and peers["a"]["nativeEqualBrackets"] == 110,
            "relay95 comparison")
    return dict(begin=BEGIN, end=END, peers=peers, transportCapBytes=CAP, modalCapMinusAvailable=MODE,
                modalRecords=141, doubleRecords=8, distinctSourcePairs=len(gaps), journalGapUS=gaps,
                overlapsEarlierWindow=True, reservationOwners=None, overlapDuration=None, requestedBlocks=None,
                uniqueSyncCount=None, causalLinkVerified=False, recoveryVerified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(inspect(load(parser.parse_args().root)), sort_keys=True))
