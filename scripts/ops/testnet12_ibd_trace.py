"""Audit one isolated T12 header transfer. This does not certify a synced node."""
import argparse
from collections import defaultdict
import json
from pathlib import Path
import re


def require(ok, why):
    if not ok:
        raise ValueError(why)


def proof_receipt(receiver):
    lines = receiver.splitlines()
    starts = [i for i, line in enumerate(lines) if "Starting IBD with headers proof with peer " in line]
    receipts = [(i, match) for i, line in enumerate(lines) if
                (match := re.search(r"Received headers proof with overall (\d+) headers \((\d+) unique\)", line))]
    require(len(starts) == len(receipts) == 1 and starts[0] < receipts[0][0], "missing or ambiguous transfer")
    count, unique = map(int, receipts[0][1].groups())
    require(0 < unique <= count <= 256*2000, "impossible header count")

    return count, unique


def inspect(source, receiver, *, legacy_ibd=False):
    count, unique = proof_receipt(receiver)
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
        require(a < b < c < z and result["success"] == "true"
                and proof["paged"] == ("false" if legacy_ibd else "true"), "wrong mode or incomplete frame")
        if legacy_ibd:
            # 2b67d21d6 ordinary IBD uses make_message!, hence no response field.
            require(proof["header_format"] == "compressed" and proof["response_field_bytes"] == "0"
                    and proof["response_varint_bytes"] == "0", "wrong legacy response route")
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
            require(end > z and released == amount and (bank == start["connection"]) == (key[0] == "connection"),
                    "unmatched release")
        require(not expected, "missing reservation")
        pages.append((encoded, retained+codec))
    require(headers == count and len(connections) == 1 and
            (len(pages) == 1 if legacy_ibd else 1 < len(pages) <= 1024), "mixed or incomplete pages")
    if legacy_ibd:
        return dict(scope="legacy-ibd-response-only", frames=1, headerSlots=count, uniqueHeaders=unique,
                    encodedBytes=pages[0][0], processReservationBytes=pages[0][1], releasedLeases=len(leases))
    return dict(scope="single-transfer-only", pages=len(pages), headerSlots=count, uniqueHeaders=unique,
                encodedBytes=sum(size for size, _ in pages), maximumFrameBytes=max(size for size, _ in pages),
                maximumPerPageProcessReservationBytes=max(cost for _, cost in pages), releasedLeases=len(leases))


def mixed_checkpoint(source, receiver, *, rc1_sender, port=42911):
    """DAA 24338 only. Supply the receiver prefix before the controlled stop.

    The driver separately pins both executable hashes and the donor sink.
    The old sender has no per-frame accounting trace.
    """
    require(type(rc1_sender) is bool and type(port) is int and 0 < port <= 65535, "invalid mode")
    endpoint = f"127.0.0.1:{port}"
    for log, outgoing in ((source, False), (receiver, True)):
        registrations = [line.split("Registering p2p flows for peer ", 1)[1] for line in log.splitlines()
                         if "Registering p2p flows for peer " in line]
        require(len(registrations) == 1 and log.count("P2P Connected to ") == 1, "expected one peer")
        match = re.fullmatch(r"(127\.0\.0\.1:(\d+)) for protocol version 108", registrations[0])
        require(match and 0 < int(match[2]) <= 65535, "unexpected network or protocol")
        if outgoing:
            require(match[1] == endpoint, "wrong donor")
        connection = "outgoing peer " + endpoint + " (outbound: 1)" if outgoing else (
            "incoming peer " + match[1] + " (inbound: 1)")
        require("P2P Connected to " + connection in log, "unexpected connection")
        require(not re.search(r"panicked at|transport capacity unavailable|IBD with peer .* completed", log),
                "peer error or IBD ended before stop")
    require(proof_receipt(receiver) == (49375, 49150), "wrong checkpoint proof counts")
    steps = ["Registering p2p flows for peer ", "P2P Connected to outgoing peer ", "IBD started with peer ",
             "Starting IBD with headers proof with peer ", "Received headers proof with overall "]
    previous = -1
    for step in steps:
        position = receiver.find(step)
        require(receiver.count(step) == 1 and position > previous, "ambiguous IBD sequence")
        if step.endswith("with peer "):
            require(receiver[position:].partition("\n")[0] == step + endpoint, "wrong proof peer")
        previous = position
    progress = re.search(r"IBD: Processed (\d+) block headers \((\d+)%\)", receiver)
    require(progress and progress.start() > previous and int(progress[1]) > 0 and 0 < int(progress[2]) < 100,
            "missing initial header progress")
    require(not re.search(r"IBD: Processed \d+ block (?:bodies|headers \(100%)", receiver), "past interruption")
    if rc1_sender:
        transfer = inspect(source, receiver, legacy_ibd=True)
    else:
        require("event=pruning_proof" not in source, "unexpected sender telemetry")
        transfer = dict(scope="receiver-observation-only", frames=None, headerSlots=49375, uniqueHeaders=49150,
                        encodedBytes=None, processReservationBytes=None, releasedLeases=None)
    return dict(scope="mixed-initial-headers-only", protocol=108, rc1Sender=rc1_sender, transfer=transfer,
                headers=int(progress[1]), daaPercent=int(progress[2]))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("receiver", type=Path)
    parser.add_argument("--legacy-ibd", action="store_true", help="RC1 sender to a legacy ordinary IBD receiver")
    args = parser.parse_args()
    print(json.dumps(inspect(args.source.read_text(), args.receiver.read_text(), legacy_ibd=args.legacy_ibd), indent=2))
