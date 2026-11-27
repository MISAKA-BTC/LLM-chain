#!/usr/bin/env python3
"""Export a bounded opening for a selected numerical tile from a local HEX64 replay."""
import argparse
import json
import struct
from pathlib import Path

from check_decoder_work import digest, require, trace_records


def export(replay):
    opening = replay["trace_opening"]
    record, pos, index = (opening[k] for k in ("record", "position", "index"))
    require(0 <= record < len(replay["records"]), "unknown job")
    rec = replay["records"][record]
    positions = rec["trace_positions"]
    require(0 <= pos < len(positions), "unknown position")
    entry = positions[pos]
    require(0 <= index < opening["tiles"] == entry["tiles"], "unknown tile")
    work, spec = rec["work"], replay["decoder_spec"]
    require(work["codec"] == "hex64-work-v1", "incorrect work codec")
    roots = list(zip(work["counts"], map(bytes.fromhex, work["roots"]), strict=True))
    require(len(roots) == 4 and all(len(v) == 64 for _, v in roots), "invalid work headers")
    out = bytearray(b"PALWTOP1")
    for count, root in roots:
        out += struct.pack("<Q", count) + root
    out += struct.pack("<I", entry["tiles"]) + bytes.fromhex(entry["root"])
    first = entry.get("readout_first_tile")
    out += b"\0" if first is None else b"\1" + struct.pack("<Q", first)
    leaves = trace_records(positions, rec["input_ids"], rec["generated"], spec["max_new_tokens"],
                           spec["width"], work["stop"] == "EOS", roots[:3])
    level = [digest("MISAKA/PALW/TIR/hex64-work/leaf/v1", struct.pack("<BQ", 4, i) + leaf)
             for i, leaf in enumerate(leaves)]
    require(len(level) == roots[3][0], "trace count mismatch")
    at = pos
    while len(level) > 1:
        if (at ^ 1) < len(level):
            out += level[at ^ 1]
        level = [digest("misaka-palw/artifact/node/v1", level[i] + level[i+1]) if i+1 < len(level) else level[i]
                 for i in range(0, len(level), 2)]
        at //= 2
    spec_digest, attempt = bytes.fromhex(spec["digest"]), bytes.fromhex(rec["attempt"])
    require(len(spec_digest) == 64 and len(attempt) == 32, "invalid spec or attempt")
    tau = digest("MISAKA/PALW/TIR/hex64-work/root/v1", spec_digest + attempt +
                 struct.pack("<BQ", 4, roots[3][0]) + level[0])
    require(tau == roots[3][1], "position records differ from Trace root")
    ticket = digest("MISAKA/PALW/TIR/hex64-work/ticket/v1", spec_digest + attempt +
                    b"".join(struct.pack("<Q", n) + root for n, root in roots), 32)
    require(ticket.hex() == work["ticket"], "inconsistent ticket")
    raw = bytes.fromhex(opening["tile_hex"])
    require(len(raw) <= 2048 and len(opening["siblings"]) <= 32, "oversized tile opening")
    out += struct.pack("<H", len(raw)) + raw
    for sibling in opening["siblings"]:
        value = bytes.fromhex(sibling)
        require(len(value) == 64, "bad sibling size")
        out += value
    return bytes(out)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("replay", type=Path)
    parser.add_argument("opening", type=Path)
    args = parser.parse_args()
    try:
        data = export(json.loads(args.replay.read_bytes()))
        with args.opening.open("xb") as f:
            f.write(data)
    except (ValueError, TypeError, IndexError, KeyError, OSError, struct.error) as e:
        parser.exit(1, f"{e}\n")
