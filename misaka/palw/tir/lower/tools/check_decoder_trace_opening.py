#!/usr/bin/env python3
"""Check one local decoder Readout fragment against a pinned producer report, without model weights."""
import argparse
import hashlib
import json
import struct
from pathlib import Path


def require(test, message):
    if not test:
        raise ValueError(message)


def hash64(key, data):
    return hashlib.blake2b(data, key=key, digest_size=64).digest()


def check(report, opening, rows_path, record, position, lane):
    spec = report["decoder_spec"]
    records = report["records"]
    require(0 <= record < len(records), "record outside report")
    run = records[record]
    decision = position - (len(run["input_ids"]) - 1)
    require(0 <= decision < len(run["generated"]), "position has no decision")
    width = spec["width"]
    require(0 <= lane < width and lane % 64 == 0, "unaligned lane or outside Readout")
    trace = run["trace_positions"][position]
    index = trace["readout_first_tile"] + lane // 64
    size = trace["tiles"]
    require(trace["position"] == position and 0 <= index < size <= 0xffffffff, "invalid trace geometry")
    require([opening[k] for k in ("record", "position", "index", "tiles")] == [record, position, index, size],
            "opening names another tile")
    lanes = min(64, width - lane)
    header = struct.pack("<IIBHHBBIIB", position, spec["slot"], spec["block"], spec["layer"], spec["node"],
                         2, 1, width, lane, lanes)
    require(len(opening["tile_hex"]) == 2 * (len(header) + 4 * lanes), "incorrect tile size")
    frame = bytes.fromhex(opening["tile_hex"])
    require(frame.startswith(header), "incorrect Readout producer")
    row = sum(len(r["generated"]) for r in records[:record]) + decision
    with rows_path.open("rb") as f:
        f.seek(4 * (row * width + lane))
        expected = f.read(4 * lanes)
    require(frame[len(header):] == expected, "Readout fragment mismatch")
    name = b"MISAKA/PALW/TIR/local-decoder-trace/tile/v1"
    node = hash64(b"misaka-palw/artifact/leaf/v1", struct.pack("<I", len(name)) + name +
                  struct.pack("<III", 0xffffffff, 0, len(frame)) + frame)
    siblings = opening["siblings"]
    require(len(siblings) <= 32 and all(len(v) == 128 for v in siblings), "invalid sibling path")
    consumed, at, n = 0, index, size
    while n > 1:
        if at ^ 1 < n:
            require(consumed < len(siblings), "missing sibling")
            other = bytes.fromhex(siblings[consumed])
            consumed += 1
            node = hash64(b"misaka-palw/artifact/node/v1", other + node if at % 2 else node + other)
        at //= 2
        n = (n + 1) // 2
    require(consumed == len(siblings), "trailing sibling")
    root = hash64(b"MISAKA/PALW/TIR/local-decoder-trace/position/v1",
                  bytes.fromhex(spec["digest"]) + struct.pack("<IQ", position, size) + node)
    require(root.hex() == trace["root"], "opening disagrees with pinned position root")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("producer", type=Path)
    parser.add_argument("replay", type=Path)
    parser.add_argument("readout", type=Path)
    for name in ("record", "position", "lane"):
        parser.add_argument(name, type=int)
    args = parser.parse_args()
    try:
        check(json.loads(args.producer.read_bytes()), json.loads(args.replay.read_bytes())["trace_opening"],
              args.readout, args.record, args.position, args.lane)
    except (ValueError, KeyError, IndexError, OSError, TypeError, struct.error) as error:
        parser.exit(1, f"{error}\n")
    print("Readout tile matched the pinned position root")
