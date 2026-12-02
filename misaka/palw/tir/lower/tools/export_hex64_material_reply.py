#!/usr/bin/env python3
"""Encode TB1MREP1 for one requested HEX64 Trace position from a retained Original or matching G14 replay journal."""
import argparse
import json
import struct
from pathlib import Path

from check_decoder_work import digest, hash64, require, trace_records, work_ticket
from export_ticket_tile import work_path


def export(journal, claim, actor, index, status=None):
    header = json.loads(journal.readline())
    require(header["version"] == 1, "unknown Original journal")
    start = journal.tell()
    last = None
    for line in journal:
        last = line
    require(last is not None, "missing Original result")
    result = json.loads(last)
    if "original" in header:
        require(status is not None and header["original"] == status["originalBlock"]
                and header["claim"] == claim, "replay differs from the selected Original")
        require(result.keys() == {"body", "answer"}, "replay recorded a mismatch")
    else:
        require(result["claim"] == claim, "journal is for a different Claim")
    hash64(claim)
    actor_bytes = hash64(actor)
    spec = hash64(header["descriptor"])
    attempt = bytes.fromhex(header["attempt"])
    require(len(attempt) == 32, "invalid attempt")
    body, answer = result["body"], result["answer"]
    require(len(body["counts"]) == len(body["roots"]) == 4, "invalid work headers")
    roots = list(zip(body["counts"], map(hash64, body["roots"])))
    require(work_ticket(spec, attempt, roots) == bytes(body["ticket"]), "invalid retained Ticket")
    inputs = header["inputTokens"]
    count, root = roots[3]
    if status is not None:
        require((claim, actor, index) == (status["claim"], status["actor"], status["traceIndex"]),
                "material request coordinates differ")
        require(type(index) is int and type(status["traceCount"]) is int and 0 <= index < count, "invalid material request position")
        require((status["descriptor"], status["attempt"], status["traceRoot"], status["traceCount"])
                == (spec.hex(), attempt.hex(), root.hex(), count), "journal differs from the selected material request")
        require(type(status["reviewDaa"]) is int and type(status["requestDeadline"]) is int
                and 0 <= status["reviewDaa"] < status["requestDeadline"], "material request closed at review")
    require(len(inputs) == roots[0][0] > 0 and len(answer) == roots[1][0] > 0
            and count == len(inputs) + len(answer), "invalid retained Trace geometry")
    journal.seek(start)
    def positions():
        for i in range(count - 1):
            row = json.loads(journal.readline())
            item = {k: row[k] for k in ("position", "root", "tiles")}
            if row["readoutFirstTile"] is not None:
                item["readout_first_tile"] = row["readoutFirstTile"]
            yield item
        require(journal.readline() == last and not journal.read(1), "unexpected Original journal rows")

    # The committed Readout count fixes the number of tiles per decision.
    tiles, remainder = divmod(roots[2][0], len(answer))
    require(tiles > 0 and not remainder, "invalid Readout geometry")
    records = trace_records(positions(), inputs, answer, header["decodeLimit"], tiles * 64,
                            header["eos"] == answer[-1], roots[:3])
    record, path, top = work_path(4, count, index, records)
    require(digest("MISAKA/PALW/TIR/hex64-work/root/v1", spec + attempt + struct.pack("<BQ", 4, count) + top)
            == root, "journal differs from committed Trace root")
    return b"TB1MREP1" + actor_bytes + struct.pack(">H", len(record)) + record + path


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("journal", type=Path)
    parser.add_argument("--request-status", type=Path, help="JSON from the selected material_request_status operation")
    parser.add_argument("claim", nargs="?")
    parser.add_argument("actor", nargs="?")
    parser.add_argument("index", nargs="?", type=int)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    status = None
    if args.request_status:
        if any(v is not None for v in (args.claim, args.actor, args.index)):
            parser.error("use either --request-status or CLAIM ACTOR INDEX")
        status = json.loads(args.request_status.read_bytes())
        args.claim, args.actor, args.index = status["claim"], status["actor"], status["traceIndex"]
    elif any(v is None for v in (args.claim, args.actor, args.index)):
        parser.error("expected CLAIM ACTOR INDEX or --request-status")
    with args.journal.open("rb") as stream:
        payload = export(stream, args.claim, args.actor, args.index, status)
    with args.output.open("xb") as out:
        out.write(payload)
