"""Audit one isolated multi-page T12 header transfer or a single legacy frame. This does not certify a synced node."""
import argparse
from collections import defaultdict
import json
from pathlib import Path
import re


# Old and current ProtocolError displays are terminal. A budget refusal trace
# alone can be followed by a successful bounded retry.
TRANSPORT_FAILURE = r"transport (?:byte )?capacity unavailable"
TRANSPORT_FAILURE_BYTES = re.compile(TRANSPORT_FAILURE.encode("ascii"))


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


def varint_len(n):
    return max(1, (n.bit_length() + 6) // 7)


def inner_bytes(total, tag_bytes):
    # Invert a single canonical protobuf length-delimited field.
    for width in range(1, 6):
        size = total - tag_bytes - width
        if size > 0 and varint_len(size) == width:
            return size
    raise ValueError("invalid proof framing")


def paged_sizes(frames):
    """Recover inner proof sizes and bound the legacy response without materializing it."""
    levels = route_width = None
    previous = 0
    proof_sizes, counts = [], []
    for encoded, proof, span in frames:
        field, width = int(proof["response_field_bytes"]), int(proof["response_varint_bytes"])
        require(proof["header_format"] == "compressed" and 1 <= width <= 5 and field == width + 2,
                "wrong paged response route")
        require(span and len(span) == int(proof["level_count"]) <= 256
                and all(type(n) is int and n >= 0 for n in span), "invalid proof levels")
        if levels is None:
            levels = [0] * len(span)
            route_width = width
        require(width == route_width, 'response route width changed')
        slots = sum(span)
        require(len(span) == len(levels) and slots > 0 and not any(span[:previous])
                and slots == int(proof["with_palw"]) + int(proof["without_palw"]), "inconsistent proof slots")
        previous = max(i for i, n in enumerate(span) if n)
        levels = [a + b for a, b in zip(levels, span)]
        # KaspadMessage.response_id = 101, pruningPointProof = 49. No request_id.
        size = inner_bytes(encoded - field, 2)
        require(size <= 8 << 20, "page exceeds proof budget")
        proof_sizes.append(size)
        counts.append(slots)
    return legacy_bounds(levels, proof_sizes, counts)


def legacy_bounds(levels, proof_sizes, counts):
    # PruningPointProofMessage.page = 2
    payloads = [(inner_bytes(size, 1), slots) for size, slots in zip(proof_sizes, counts, strict=True)]
    require(sum(proof_sizes) <= 2 << 30 and levels[0] > 0, "invalid total proof budget or first level")

    # Every page repeats the packed level lengths. fixed64 stream_id is nonzero,
    # and the offset is omitted only on the first pull. Field 4 and legacy
    # field 1 both have single-byte header tags and the same serialized headers.
    packed = sum(map(varint_len, levels))
    metadata = 9 + 1 + varint_len(packed) + packed
    offset = header_bytes = 0
    for payload, slots in payloads:
        size = payload - metadata - (1 + varint_len(offset) if offset else 0)
        require(size >= slots * 2, "missing embedded headers")
        header_bytes += size
        offset += slots

    # The trace does not separate bytes per level. Bound each length prefix
    # conservatively and include empty level arrays. Ordinary legacy IBD has id 0.
    def envelope(body):
        return 2 + varint_len(body) + body

    low = envelope(header_bytes + sum(1 + varint_len(n * 2) for n in levels))
    high = envelope(header_bytes + sum(1 + varint_len(header_bytes if n else 0) for n in levels))
    verdict = "over-limit" if low > 320 << 20 else "within-limit" if high <= 320 << 20 else "indeterminate"
    return dict(maximumProofBytes=max(proof_sizes), totalProofBytes=sum(proof_sizes),
                legacyOrdinaryMinBytes=low, legacyOrdinaryMaxBytes=high, legacyOrdinarySize=verdict)


DECODED = "event=proof_page_decoded"
PAGE = re.compile(
    r"transport mono_us=\d+ event=proof_page_decoded stream=(\d+) offset=(\d+) end=(\d+) page=(\d+) "
    r"proof_bytes=(\d+) unique=(\d+) complete=(true|false) compressed=true levels=(\[(?:\d+(?:, \d+)*)?\])$")


def inspect_received(receiver, *, frames=None):
    """One ordinary IBD receive interval. Sizes exclude the route, envelope and compression."""
    count, unique = proof_receipt(receiver)
    lines = receiver.splitlines()
    start = next(i for i, s in enumerate(lines) if "Starting IBD with headers proof with peer " in s)
    finish = next(i for i, s in enumerate(lines) if "Received headers proof with overall " in s)
    return _decoded(lines, start, finish, count, unique, frames)


def _decoded(lines, start, finish, count, unique, frames):
    rows = [(i, PAGE.search(s)) for i, s in enumerate(lines) if DECODED in s]
    require(1 < len(rows) <= 1024 and (frames is None or len(frames) == len(rows)), "missing or mixed pages")
    stream = None
    previous = seen = 0
    sizes, counts = [], []
    for index, (line, match) in enumerate(rows):
        require(start < line < finish and match, "unexpected page record")
        current, offset, end, page, size, distinct = map(int, match.groups()[:6])
        if stream is None:
            stream = current
        require(0 < current == stream < 1 << 64 and offset == previous < end <= count
                and page == index+1 and 0 < size <= 8 << 20, "invalid stream or position")
        require(0 < distinct <= unique and seen <= distinct <= seen + end - offset, "invalid unique count")
        final = page == len(rows)
        levels = json.loads(match[8])
        require((match[7] == "true") == final == (end == count) and bool(levels) == final,
                "incomplete or premature assembly")
        if frames is not None:
            encoded, proof, span = frames[index]
            require(proof.get("stream") == str(current) and proof.get("offset") == str(offset)
                    and end - offset == sum(span) and inner_bytes(encoded - int(proof["response_field_bytes"]), 2) == size,
                    "sent and received pages differ")
        sizes.append(size)
        counts.append(end - offset)
        previous, seen = end, distinct
    require(seen == unique and 0 < len(levels) <= 256 and sum(levels) == count, "final shape mismatch")
    if frames is not None:
        require(levels == list(map(sum, zip(*(span for _, _, span in frames), strict=True))), "sent level counts differ")
    return dict(scope="decoded-pages-only", pages=len(rows), headerSlots=count, uniqueHeaders=unique,
                fullSyncVerified=False, **legacy_bounds(levels, sizes, counts))


def inspect(source, receiver, *, legacy_ibd=False):
    count, unique = proof_receipt(receiver)
    return _transfer(source, receiver, count, unique, legacy_ibd, lambda frames: inspect_received(receiver, frames=frames))


def _transfer(source, receiver, count, unique, legacy_ibd, decoded):
    sends = defaultdict(lambda: defaultdict(list))
    releases = defaultdict(list)
    for i, line in enumerate(source.splitlines()):
        if "transport mono_us=" not in line:
            continue
        e = dict(re.findall(r"(\w+)=([^ ]+)", line))
        if e.get("event") == "release" and e.get("class") == "Transport":
            releases[e["lease"]].append((i, int(e["bytes"]), e["bank"]))
        elif "send" in e:
            if e["event"] == "pruning_proof" and not legacy_ibd:
                match = re.search(r"sent_per_level=(\[[0-9, ]+\])\s*$", line)
                require(match is not None, "missing page level spans")
                e["span"] = json.loads(match[1])
            sends[e["send"]][e["event"]].append((i, e))

    pages, connections, leases = [], set(), set()
    headers = 0
    frames = []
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
        with_palw, without = int(proof["with_palw"]), int(proof["without_palw"])
        require(min(with_palw, without) >= 0 and with_palw + without > 0, "invalid header counts")
        headers += with_palw + without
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
        if not legacy_ibd:
            frames.append((encoded, proof, proof["span"]))
        pages.append((encoded, retained+codec))
    require(headers == count and len(connections) == 1 and
            (len(pages) == 1 if legacy_ibd else 1 < len(pages) <= 1024), "mixed or incomplete pages")
    if legacy_ibd:
        require(DECODED not in receiver, "unexpected paged receiver")
        return dict(scope="legacy-ibd-response-only", frames=1, headerSlots=count, uniqueHeaders=unique,
                    encodedBytes=pages[0][0], processReservationBytes=pages[0][1], releasedLeases=len(leases))
    sizes = paged_sizes(frames)
    # Retain historical two-log reports. Never silently downgrade a new trace.
    if DECODED in receiver or any("stream" in proof or "offset" in proof for _, proof, _ in frames):
        decoded(frames)
        sizes["decodedPagesMatched"] = True
    return dict(scope="single-transfer-only", pages=len(pages), headerSlots=count, uniqueHeaders=unique,
                encodedBytes=sum(size for size, _ in pages), maximumFrameBytes=max(size for size, _ in pages),
                maximumPerPageProcessReservationBytes=max(cost for _, cost in pages), releasedLeases=len(leases),
                **sizes)


def inspect_loopback(log):
    """Single Rust integration test only. No node, database or history claims."""
    from testnet12_ibd_leases import inspect_loopback_leases
    lines = log.splitlines()
    test = "test t12_proof_pages_cross_loopback_with_the_normal_router_and_frame_limit ... "
    starts = [i for i, line in enumerate(lines) if line.startswith(test)]
    ends = [(i, re.fullmatch(r"T12 loopback pages=(\d+) response_protobuf_bytes=(\d+) grpc_body_bytes=(\d+)", line))
            for i, line in enumerate(lines) if "T12 loopback" in line]
    results = [i for i, line in enumerate(lines) if line.startswith("test result:")]
    require(len(starts) == len(ends) == len(results) == 1 and starts[0] < ends[0][0] < results[0] and ends[0][1]
            and lines[results[0]].startswith("test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;")
            and "panicked at" not in log and "IBD started with peer" not in log, "wrong loopback result")
    pages, protobuf, grpc = map(int, ends[0][1].groups())
    transfer = _transfer(log, log, 64_000, 997, False,
                         lambda frames: _decoded(lines, starts[0], ends[0][0], 64_000, 997, frames))
    require(transfer.get("decodedPagesMatched") is True and pages == transfer["pages"]
            and protobuf == transfer["encodedBytes"] >= 502_155_152 and grpc > 320 << 20,
            "insufficient loopback transfer")
    leases = inspect_loopback_leases(log.encode().splitlines(keepends=True))
    return dict(transfer, scope="synthetic-loopback-only", grpcBodyBytes=grpc, allTransport=leases,
                fullSyncVerified=False, realHistoryVerified=False, publicJoinVerified=False)


def initial_headers(source, receiver, port):
    """Check a single v108 loopback connection through initial header progress."""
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
        require(not re.search(rf"panicked at|{TRANSPORT_FAILURE}|IBD with peer .* completed", log),
                "peer error or IBD ended before stop")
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
    return int(progress[1]), int(progress[2])


def mixed_checkpoint(source, receiver, *, rc1_sender, port=42911):
    """DAA 24338 only. Supply the receiver prefix before the controlled stop.

    The driver separately pins both executable hashes and the donor sink.
    The old sender has no per-frame accounting trace.
    """
    require(type(rc1_sender) is bool and type(port) is int and 0 < port <= 65535, "invalid mode")
    headers, percent = initial_headers(source, receiver, port)
    require(proof_receipt(receiver) == (49375, 49150), "wrong checkpoint proof counts")
    if rc1_sender:
        transfer = inspect(source, receiver, legacy_ibd=True)
    else:
        require("event=pruning_proof" not in source and DECODED not in receiver, "unexpected page telemetry")
        transfer = dict(scope="receiver-observation-only", frames=None, headerSlots=49375, uniqueHeaders=49150,
                        encodedBytes=None, processReservationBytes=None, releasedLeases=None)
    return dict(scope="mixed-initial-headers-only", protocol=108, rc1Sender=rc1_sender, transfer=transfer,
                headers=headers, daaPercent=percent)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, nargs="?")
    parser.add_argument("receiver", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--legacy-ibd", action="store_true", help="RC1 sender to a legacy ordinary IBD receiver")
    mode.add_argument("--loopback", action="store_true", help="one synthetic test log recorded with --nocapture")
    args = parser.parse_args()
    if args.source is None and args.legacy_ibd:
        parser.error("legacy IBD requires the source log")
    if args.loopback:
        if args.source is not None:
            parser.error("loopback takes one integration test log")
        result = inspect_loopback(args.receiver.read_text())
    elif args.source is None:
        result = inspect_received(args.receiver.read_text())
    else:
        result = inspect(args.source.read_text(), args.receiver.read_text(), legacy_ibd=args.legacy_ibd)
    print(json.dumps(result, indent=2))
