"""Offline relay95 refusal accounting. Pass the parent of natural44 and window40.

The fixed comparison credits the entire transport cap to the reported minimum
while holding host headroom and other usage constant. Actual capacity released,
the binding limit and successful admission after release are unobserved.
"""
import argparse
from collections import Counter
from datetime import datetime, timezone
import gzip
from hashlib import sha256
import json
from pathlib import Path
import re
from statistics import median

from testnet12_audit_fixtures import read_pinned, require
from testnet12_window40 import END, LOGICAL_LIMIT, PINS, REQUEST

MANIFEST = "29d80ed3bcc668233fe67bd7caed1786cc2afb8dc8025f7947b7eb0c4f47795b"
PRIOR = "7b01aeb31f9c68f7a3629a2b4598a18d0d378e46b708dd80fea21557b8647c19"
CAP = 3 << 30


def load(root):
    folder = root / "natural44"
    manifest = (folder / "inputs.sha256").read_bytes()
    require(sha256(manifest).hexdigest() == MANIFEST, "changed natural44 manifest")
    data = {}
    for line in manifest.decode().splitlines():
        pin, name = line.split()
        blob = (folder / name).read_bytes()
        require(sha256(blob).hexdigest() == pin, "changed " + name)
        if name == "input.gz":
            blob = gzip.decompress(blob)
        data[name] = blob.decode() if name.endswith(".txt") else json.loads(blob)
    data["prior"] = read_pinned(root / "window40/journal.json", PRIOR)["a"]
    data["point"] = read_pinned(root / "window40/prune.json", PINS["prune.json"])["a"]["point"]
    return data


def millis(value):
    return int(datetime.strptime(value, "%Y-%m-%d %H:%M:%S UTC").replace(tzinfo=timezone.utc).timestamp()) * 1000


def deficits(rows):
    residuals = [need - available - CAP for _, need, available in rows if need - available > CAP]
    extra = [min(residuals), median(residuals), max(residuals)] if residuals else []
    return dict(total=len(rows), over=len(residuals), extra=extra,
                worst=max(rows, key=lambda r: r[1] - r[2]), atZeroTransportImpossible=len(residuals))


def overlap(raw, prior):
    begin, end, cutoff = map(millis, (raw["start"], raw["end"], END))
    require(prior["unit"] == "kaspad-t12" and str(prior["pid"]) == raw["pid"] == "1290430"
            and raw["start"] == prior["start"] == "2026-12-15 07:09:19 UTC"
            and prior["end"] == END and raw["end"] == "2026-12-16 00:27:00 UTC"
            and prior["events"] == [], "different process or observation interval")
    for name, category in (("delay", "defer"), ("proof", "proof"), ("other", "deferOther")):
        previous = prior["summary"][category]
        last = begin
        hours = Counter()
        for ts, *args in raw[name]:
            require(type(ts) is int and last <= ts < end, "invalid journal order or timestamp")
            last = ts
            if ts < cutoff:
                hours[datetime.fromtimestamp(ts // 1000, timezone.utc).strftime("%H")] += 1
            if name == "other":
                require(args == ["defer"], "unexpected pruning event")
            else:
                need, available = args
                require(type(need) is type(available) is int and 0 <= available < need
                        and previous["minNeed"] <= need <= previous["maxNeed"], "invalid refusal")
        require(dict(hours) == previous["hours"] and sum(hours.values()) == previous["n"],
                "changed overlapping records")
    return cutoff


def worst_case(data, worst):
    source, detail = data["source.txt"], data["detail.txt"]
    require(source.startswith("2b67d21d62e08d232139eed1afa4c9e1469e9e29\n")
            and ".clamp(DEFAULT_TRANSPORT_BUDGET, MAX_TRANSPORT_BUDGET)" in source
            and "MAX_TRANSPORT_BUDGET: u64 = 3072 * MIB;" in detail
            and "available.min(live.saturating_sub(usage.pending))" in source
            and "available.saturating_sub(128 << 20)" in source, "different budget rules")
    match = re.search(r"^(.+?) \[WARN \] Pruning deferred at ([0-9a-f]{128}): .*Native byte budget refused "
                      r"(\d+) bytes \((\d+) available\)$", detail, re.M)
    require(match is not None, "missing refusal detail")
    logged, point, need, available = match.groups()
    observed = datetime.fromisoformat(logged).astimezone(timezone.utc)
    event = data["prior"]["summary"]["defer"]["largest"]
    # The journal recorded the line one millisecond after its embedded timestamp.
    require(event == [observed.isoformat(timespec="microseconds"), "Native", int(need), int(available),
                      int(need) - int(available), point]
            and worst == [round(observed.timestamp() * 1000) + 1, REQUEST, 1_197_762_909]
            and worst[1:] == event[2:4], "different peak refusal")
    require(data["point"]["hash"] == point and data["point"]["daaScore"] == 6612, "different pruning point")
    return point, event[0]


def inspect(data):
    raw, report = data["input.gz"], data["result.json"]
    cutoff = overlap(raw, data["prior"])
    native, transport = raw["delay"], raw["proof"]
    require(len(transport) == report["proof"] == 1085 and len(raw["other"]) == 3
            and raw["other"] == report["other"], "wrong transport or other deferrals")
    require(raw["start"] == report["begin"] and raw["end"] == report["end"]
            and {r[1] for r in raw["mem"]} == {report["memory"]} == {LOGICAL_LIMIT}
            and report["nativeRequest"] == REQUEST and report["postRequestMaxOthers"] == LOGICAL_LIMIT - REQUEST
            and report["cap"] == CAP, "wrong budget or interval")
    prior = [r for r in native if r[0] < cutoff]
    recent = native[len(prior):]
    overall = deficits(native)
    require((len(native), len(prior), len(recent)) == (2005, 1951, 54)
            and overall == report["all"] and deficits(prior) == report["prior"]
            and deficits(recent) == report["recent"] and report["recent"]["over"] == 0
            and overall["over"] == 421 and overall["extra"] == [32_150_457, 1_702_083_092, 3_072_136_525],
            "wrong fixed-headroom comparison")
    # This earlier subset also has 54 records. Its samples cannot identify
    # the actual transport charge at the instant of a refusal.
    windows = report["low"]["windows"]
    low = [r for r in native if any(start <= r[0] < end for start, end, _ in windows)]
    require(len(low) == 54 and low[-1][0] < cutoff and deficits(low) == report["low"]["deficits"]
            and report["low"]["deficits"]["over"] == 26, "mixed low-transport and recent samples")
    point, logged = worst_case(data, overall["worst"])
    return dict(nativeRefusals=len(native), overlappingNative=len(prior), recentNative=len(recent),
                transportRefusals=len(transport), recentTransport=sum(t >= cutoff for t, *_ in transport),
                otherDeferrals=len(raw["other"]), pruningStartsInExtract=0, recentSince=END,
                transportCapBytes=CAP, stillShortAtFixedHeadroom=overall["over"], recentStillShort=0,
                positiveResidualBytesMinMedianMax=overall["extra"], peakPoint=point, peakDaa=data["point"]["daaScore"], peakUtc=logged,
                requestedBytes=REQUEST, peakAvailableBytes=overall["worst"][2],
                bindingLimit=None, measuredReleaseBytes=None, reservationSuccessAfterRelease=None,
                causalLinkVerified=False, pruningAdvanceVerified=False, ibdRecoveryVerified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(inspect(load(parser.parse_args().root)), sort_keys=True))
