"""Audit one isolated T12 header transfer. This does not certify a synced node."""
import argparse
from collections import defaultdict
import json
from pathlib import Path
import re


def require(ok, why):
    if not ok:
        raise ValueError(why)


def inspect(source, receiver):
    lines = receiver.splitlines()
    starts = [i for i, line in enumerate(lines) if "Starting IBD with headers proof with peer " in line]
    receipts = [(i, match) for i, line in enumerate(lines) if
                (match := re.search(r"Received headers proof with overall (\d+) headers \((\d+) unique\)", line))]
    require(len(starts) == len(receipts) == 1 and starts[0] < receipts[0][0], "missing or ambiguous transfer")
    count, unique = map(int, receipts[0][1].groups())
    require(0 < unique <= count <= 256*2000, "impossible header count")

    sends = defaultdict(lambda: defaultdict(list))
    releases = defaultdict(list)
    for i, line in enumerate(source.splitlines()):
        if "transport mono_us=" not in line:
            continue
        e = dict(re.findall(r"(\w+)=([^ ]+)", line))
        if e.get("event") == "release" and e.get("class") == "Transport":
            releases[e["lease"]].append((i, int(e["bytes"]), e["bank"]))
        elif "send" in e:
            sends[e["send"]][e["event"]].append((i, e))

    pages, connections, leases = [], set(), set()
    headers = 0
    for group in sends.values():
        if not group["pruning_proof"]:
            continue
        (a, start), = group["start"]
        (b, price), = group["estimate"]
        (c, proof), = group["pruning_proof"]
        (z, result), = group["encode_result"]
        require(a < b < c < z and result["success"] == proof["paged"] == "true", "incomplete page")
        connections.add(start["connection"])
        headers += int(proof["with_palw"]) + int(proof["without_palw"])
        encoded, retained, codec = (int(price[k]) for k in ("encoded", "retained", "codec"))
        # encoded includes the KaspadMessage envelope. The inner proof's
        # 8 MiB bound is enforced by ProofSender and ProofReceiver.
        require(0 < encoded <= 320 << 20 and retained > 0 and codec > 0, "invalid frame")
        expected = {(scope, phase) for scope in ("process", "connection") for phase in ("retained", "codec")}
        for pos, allocation in group["assign"]:
            key = allocation["scope"], allocation["phase"]
            lease, amount = allocation["lease"], int(allocation["bytes"])
            require(c < pos < z and key in expected and lease not in leases and amount == int(price[key[1]]),
                    "inconsistent lease")
            expected.remove(key)
            leases.add(lease)
            (end, released, bank), = releases[lease]
            require(end > pos and released == amount and (bank == start["connection"]) == (key[0] == "connection"),
                    "unmatched release")
        require(not expected, "missing reservation")
        pages.append((encoded, retained+codec))
    require(headers == count and len(connections) == 1 and 1 < len(pages) <= 1024, "mixed or incomplete pages")
    return dict(scope="single-transfer-only", pages=len(pages), headerSlots=count, uniqueHeaders=unique,
                encodedBytes=sum(size for size, _ in pages), maximumFrameBytes=max(size for size, _ in pages),
                maximumPerPageProcessReservationBytes=max(cost for _, cost in pages), releasedLeases=len(leases))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("receiver", type=Path)
    args = parser.parse_args()
    print(json.dumps(inspect(args.source.read_text(), args.receiver.read_text()), indent=2))
