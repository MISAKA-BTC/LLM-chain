#!/usr/bin/env python3
"""Encode TB1MREP1 for one requested HEX64 Trace position in a retained Original journal."""
import argparse
import json
import struct
from pathlib import Path

from check_decoder_work import digest, hash64, require, trace_records, work_ticket
from export_ticket_tile import work_path


def export(journal, claim, actor, index):
    header = json.loads(journal.readline())
    require(header["version"] == 1, "unknown Original journal")
    start = journal.tell()
    last = None
    for line in journal:
        last = line
    require(last is not None, "missing Original result")
    result = json.loads(last)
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
    parser.add_argument("claim")
    parser.add_argument("actor")
    parser.add_argument("index", type=int)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    with args.journal.open("rb") as stream:
        payload = export(stream, args.claim, args.actor, args.index)
    with args.output.open("xb") as out:
        out.write(payload)
